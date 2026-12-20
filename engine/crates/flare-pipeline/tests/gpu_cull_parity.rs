//! 1.5.0 G15-02 (engine level): the GPU fused cull must match the 1.4.3 CPU
//! sky-grid track on the same scene in the same process.
//!
//! A horizontal mirror plane with 80 detectors above it and 24 sun directions.
//! Every (detector, sun) pair produces exactly one reflection event, so the
//! event count, per-detector counts and the peak luminance must agree.
//!
//! Set `FLARE_VULKAN_TEST=1` to run it; without a device it fails instead of
//! silently passing.

use flare_core::{
    Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange, SceneData,
    SolarCatalog, SkyGrid, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions,
};
use flare_vulkan::VulkanBackend;

const DNI_LUX: f64 = 100_000.0;
const DNI_W2: f64 = 100_000.0 / 94.0;
const DETECTOR_POSITION_Z: f64 = 2.0;
const BOARD_HALF_SIZE: f64 = 8.0;

/// `FLARE_GPU_CULL`/`FLARE_GPU_OUT_CAP` are process-wide, so the two tests take
/// this lock instead of racing on them.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enabled() -> bool {
    if std::env::var_os("FLARE_VULKAN_TEST").is_some() {
        return true;
    }
    println!("FLARE_VULKAN_TEST is not set: GPU cull parity test skipped");
    false
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

fn board() -> SceneData {
    let half = BOARD_HALF_SIZE as f32;
    let vertices = vec![
        Vec3::new(-half, -half, 0.0),
        Vec3::new(half, -half, 0.0),
        Vec3::new(half, half, 0.0),
        Vec3::new(-half, half, 0.0),
    ];
    SceneData {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        triangle_materials: vec![0, 0],
        triangle_faces: vec![0, 1],
        source_faces: vec![[0, 0], [0, 0]],
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material { kind: 0, value: 1.0, padding: [0; 2] }],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

/// 10 x 8 detectors above the board, all looking straight down.
fn detectors() -> Vec<([f64; 3], [f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..8 {
        for column in 0..10 {
            let x = -3.15 + f64::from(column) * 0.7;
            let y = -2.45 + f64::from(row) * 0.7;
            out.push(([x, y, DETECTOR_POSITION_Z], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

/// 24 suns: azimuth 0..150 step 30, altitude 12..30.
fn catalog() -> SolarCatalog {
    let mut samples = Vec::new();
    let mut index = 0_u32;
    for altitude in [12.0_f64, 18.0, 24.0, 30.0] {
        for azimuth in [0.0_f64, 30.0, 60.0, 90.0, 120.0, 150.0] {
            let altitude_radians = altitude.to_radians();
            let azimuth_radians = azimuth.to_radians();
            let direction = unit([
                azimuth_radians.sin() * altitude_radians.cos(),
                -azimuth_radians.cos() * altitude_radians.cos(),
                altitude_radians.sin(),
            ]);
            samples.push(SolarSample {
                year: 2026,
                month: 6,
                day: 21,
                hour: 8 + index / 6,
                minute: 0.0,
                altitude_degrees: altitude,
                azimuth_degrees: azimuth,
                direction,
                illuminance: DNI_LUX,
                dni_w_m2: DNI_W2,
                hoy: f64::from(index) * 0.1,
            });
            index += 1;
        }
    }
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

#[derive(Debug)]
struct Solved {
    events: u64,
    max_luminance: f64,
    per_detector: Vec<u64>,
    candidates: u64,
    distinct_detectors: usize,
    distinct_times: usize,
    sequences: usize,
    groups: usize,
    gpu_active: bool,
    reason: String,
    worklist_items: u64,
    worklist_times: u64,
    traced_events: u64,
    overflow_retries: u32,
    chain_seconds: f64,
    verify_seconds: f64,
    cull_seconds: f64,
    total_seconds: f64,
    max_angle_error: f64,
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn solve(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    catalog: &SolarCatalog,
    cull_backend: u8,
    trace: TraceOptions,
) -> Solved {
    try_solve(backend, scene_data, detectors, catalog, cull_backend, trace).expect("solve")
}

#[allow(clippy::too_many_arguments)]
fn try_solve(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    catalog: &SolarCatalog,
    cull_backend: u8,
    trace: TraceOptions,
) -> Result<Solved, flare_core::Error> {
    let handle = backend.commit_scene(scene_data.clone()).expect("scene");
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis, _))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        backend,
        &handle,
        &scene_data,
        &prepare_detectors,
        16,
        0,
        TraceOptions::default(),
        &|| false,
    )
    .expect("prepare");
    let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
        .map(|index| CullGroup {
            normal: prepared.group_normals[index],
            point: prepared.group_points[index],
        })
        .collect();
    let triangles: Vec<CullTriangle> = scene_data
        .triangles
        .iter()
        .map(|triangle| {
            let point = |slot: u32| {
                let vertex = scene_data.vertices[slot as usize];
                [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
            };
            CullTriangle { a: point(triangle[0]), b: point(triangle[1]), c: point(triangle[2]) }
        })
        .collect();
    let patch_areas =
        compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis, _)| CullDetector { position: *position, axis: *axis })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, _, eye)| *eye).collect();
    let target_types = vec![0_u8; detectors.len()];
    let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = catalog.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
    let triangle_faces: Vec<u32> = (0..triangles.len() as u32).collect();
    let input = SolveInput {
        detectors: &cull_detectors,
        groups: &groups,
        sequences: &prepared.sequences,
        group_triangles: &prepared.group_triangles,
        group_bounds: &[],
        triangles: &triangles,
        triangle_groups: &prepared.group_of_triangle,
        suns: &suns,
        illuminances: &illuminances,
        dni_w_m2: &dni,
        grid: &catalog.grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &triangle_faces,
        face_count: 0,
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: None,
        catalog: Some(catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 1,
        chunk_detectors: 32,
        trace,
        enable_ggx: false,
        cull_backend,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output =
        solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})?;
    let mut per_detector = vec![0_u64; detectors.len()];
    let mut max_luminance = 0.0_f64;
    let events = &output.store.events;
    for id in 0..events.len() {
        per_detector[events.detector_index[id] as usize] += 1;
        max_luminance = max_luminance.max(f64::from(events.luminance[id]));
    }
    let mut distinct_detectors = std::collections::BTreeSet::new();
    let mut distinct_times = std::collections::BTreeSet::new();
    for index in 0..output.candidates.len() {
        distinct_detectors.insert(output.candidates.detector_index[index]);
        distinct_times.insert(output.candidates.time_index[index]);
    }
    let solved = Solved {
        events: events.len() as u64,
        candidates: output.candidates.len() as u64,
        distinct_detectors: distinct_detectors.len(),
        distinct_times: distinct_times.len(),
        sequences: prepared.sequences.len(),
        groups: groups.len(),
        max_luminance,
        per_detector,
        gpu_active: output.gpu_cull.active,
        reason: output.gpu_cull.reason.clone(),
        worklist_items: output.gpu_cull.worklist_items,
        worklist_times: output.gpu_cull.worklist_times,
        traced_events: output.gpu_cull.traced_events,
        overflow_retries: output.gpu_cull.overflow_retries,
        chain_seconds: output.gpu_cull.chain_seconds,
        verify_seconds: output.gpu_cull.verify_seconds,
        cull_seconds: output.timings.cull_seconds,
        total_seconds: output.timings.total_seconds,
        max_angle_error: output.counters.max_angle_error,
    };
    backend.release_scene(&handle);
    Ok(solved)
}

/// 1.12.4 supplement: auto routing prefers GPU fused even for 1..63 active
/// detectors. The legacy small-scene cutoff is still available explicitly via
/// FLARE_GPU_CULL_MIN_DETECTORS for A/B diagnostics.
#[test]
fn small_detector_auto_routes_to_gpu_unless_old_cutoff_is_requested() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_CULL_MIN_DETECTORS");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let all = detectors();
    for count in [1_usize, 16] {
        let subset = &all[..count];
        let gpu = solve(&backend, board(), subset, &catalog, 0, TraceOptions::default());
        println!(
            "small auto count={count}: active={} reason={:?} events={}",
            gpu.gpu_active, gpu.reason, gpu.events,
        );
        assert!(gpu.gpu_active, "auto count={count} fell back to CPU: {}", gpu.reason);
        assert_eq!(gpu.reason, "gpu fused (auto)");
        assert!(gpu.events > 0);
    }
    std::env::set_var("FLARE_GPU_CULL_MIN_DETECTORS", "64");
    let legacy_cutoff = solve(
        &backend, board(), &all[..1], &catalog, 0, TraceOptions::default(),
    );
    std::env::remove_var("FLARE_GPU_CULL_MIN_DETECTORS");
    assert!(!legacy_cutoff.gpu_active, "explicit old cutoff must use CPU");
    assert!(
        legacy_cutoff.reason.contains("fewer than 64 active detectors"),
        "unexpected cutoff reason: {}",
        legacy_cutoff.reason,
    );
}

#[test]
fn gpu_fused_cull_matches_the_cpu_track() {
    if !enabled() {
        return;
    }
    // The A/B harness controls the track per solve; a suite-wide
    // FLARE_GPU_CULL would override it (and is itself covered by G15-01).
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let cpu = solve(&backend, board(), &detectors, &catalog, 1, TraceOptions::default());
    let gpu = solve(&backend, board(), &detectors, &catalog, 2, TraceOptions::default());
    println!(
        "cpu: events={} candidates={} dets={} times={} seqs={} groups={} cull={:.3}s total={:.3}s\n\
         gpu: active={} reason={:?} events={} candidates={} dets={} times={} items={} \
         wl_times={} traced={} retries={} chain={:.3}s verify={:.3}s total={:.3}s",
        cpu.events, cpu.candidates, cpu.distinct_detectors, cpu.distinct_times,
        cpu.sequences, cpu.groups, cpu.cull_seconds, cpu.total_seconds,
        gpu.gpu_active, gpu.reason, gpu.events, gpu.candidates, gpu.distinct_detectors,
        gpu.distinct_times, gpu.worklist_items, gpu.worklist_times, gpu.traced_events,
        gpu.overflow_retries, gpu.chain_seconds, gpu.verify_seconds, gpu.total_seconds,
    );
    assert!(gpu.gpu_active, "the forced GPU track did not engage: {}", gpu.reason);
    assert_eq!(gpu.overflow_retries, 0, "unexpected overflow on a small scene");
    assert!(gpu.worklist_times >= gpu.traced_events);
    assert!(cpu.events > 0, "the CPU reference produced no events");
    assert!(cpu.max_angle_error > 0.0, "CPU max accepted angle was not collected");
    assert!(gpu.max_angle_error > 0.0,
        "GPU max accepted angle must be collected like the CPU track");
    assert!((cpu.max_angle_error - gpu.max_angle_error).abs() < 1.0e-6,
        "max accepted angle differs: cpu {} vs gpu {}",
        cpu.max_angle_error, gpu.max_angle_error);
    let difference = (gpu.events as f64 - cpu.events as f64).abs() / cpu.events as f64;
    assert!(
        difference < 1.0e-4,
        "event counts differ by {:.6}% (cpu {} vs gpu {})",
        difference * 100.0,
        cpu.events,
        gpu.events
    );
    let luminance_difference = (gpu.max_luminance - cpu.max_luminance).abs()
        / cpu.max_luminance.max(f64::MIN_POSITIVE);
    assert!(
        luminance_difference < 1.0e-4,
        "peak luminance differs by {:.6}% (cpu {:.6} vs gpu {:.6})",
        luminance_difference * 100.0,
        cpu.max_luminance,
        gpu.max_luminance
    );
    for (index, (cpu_count, gpu_count)) in
        cpu.per_detector.iter().zip(gpu.per_detector.iter()).enumerate()
    {
        assert_eq!(
            cpu_count, gpu_count,
            "detector {index} event count: cpu {cpu_count} vs gpu {gpu_count}"
        );
    }
}

/// G15-03: a tiny event buffer must trigger halving retries and still produce
/// exactly the same event set.
#[test]
fn gpu_fused_cull_overflow_halving_is_lossless() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let reference = solve(&backend, board(), &detectors, &catalog, 2, TraceOptions::default());
    let per_detector_max = reference.per_detector.iter().copied().max().unwrap_or(0);
    assert!(per_detector_max > 0, "the reference run produced no events");
    let cap = (per_detector_max * 2).max(2);
    std::env::set_var("FLARE_GPU_OUT_CAP", cap.to_string());
    let halved = solve(&backend, board(), &detectors, &catalog, 2, TraceOptions::default());
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    println!(
        "overflow: cap={} reference events={} retries={} | capped events={} retries={}",
        cap, reference.events, reference.overflow_retries,
        halved.events, halved.overflow_retries,
    );
    assert!(halved.overflow_retries > 0, "the tiny cap did not force a retry");
    assert_eq!(halved.events, reference.events, "halving changed the event set");
    assert_eq!(halved.per_detector, reference.per_detector);
}

/// R3 T20: the fused GPU record has four face slots. A five-bounce request must
/// fall back to the CPU explicitly, with the same result as a CPU solve, never a
/// partial GPU output.
#[test]
fn r3_t20_five_bounces_falls_back_to_cpu() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let five = TraceOptions { max_bounces: 5, ..TraceOptions::default() };
    let cpu = solve(&backend, board(), &detectors, &catalog, 1, five.clone());
    let gpu = solve(&backend, board(), &detectors, &catalog, 2, five);
    println!(
        "T20 five bounces: active={} reason={:?} events={} (cpu {}) retries={}",
        gpu.gpu_active, gpu.reason, gpu.events, cpu.events, gpu.overflow_retries,
    );
    assert!(!gpu.gpu_active, "the five-bounce GPU request silently used the GPU");
    assert!(
        gpu.reason.contains("max_bounces > 4"),
        "unexpected fallback reason: {:?}", gpu.reason
    );
    assert!(gpu.events > 0);
    assert_eq!(gpu.events, cpu.events, "fallback changed the event set");
    assert_eq!(gpu.per_detector, cpu.per_detector);
}

/// Review §7.2 / §9.1 #3: a single-detector output-buffer overflow is now
/// resolved by splitting its global sequence/triangle/time range instead of
/// failing or truncating. The split result must be bit-identical to the
/// full-cap reference and must report the retries.
#[test]
fn r3_t20_single_detector_overflow_splits_losslessly() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let all = detectors();
    let one = [all[0]];
    let reference = solve(&backend, board(), &one, &catalog, 2, TraceOptions::default());
    let per_detector_max = reference.per_detector[0];
    assert!(per_detector_max > 2, "one detector must produce several events");
    let cap = (per_detector_max / 2).max(1);
    std::env::set_var("FLARE_GPU_OUT_CAP", cap.to_string());
    let capped = try_solve(&backend, board(), &one, &catalog, 2, TraceOptions::default())
        .expect("a splittable single-detector overflow must succeed");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    println!(
        "T20 single detector overflow split: cap={} events={} capped_events={} retries={}",
        cap, reference.events, capped.events, capped.overflow_retries,
    );
    assert!(capped.overflow_retries > 0, "the low cap did not force a split");
    assert_eq!(capped.events, reference.events, "split changed the event set");
    assert_eq!(capped.per_detector, reference.per_detector);
}
