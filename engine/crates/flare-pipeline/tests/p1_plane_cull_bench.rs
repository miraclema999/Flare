//! P1 real-geometry benchmark for the plane-group GPU cull work.
//!
//! Opt-in: `FLARE_VULKAN_TEST=1 FLARE_P1_BENCH=1`. Reads the read-only binary
//! exported by `.tmp/export_p1_binary.py` from `D:\Flare\.tmp\p1_scene_1m.bin`
//! and solves P1 window / driver / mixed detector sets against the production
//! 2023 Shanghai catalog (1 minute, min altitude 10 deg).
//!
//! Set `FLARE_P1_BOTH=1` to run legacy GPU and Scheme C2 in one process;
//! `FLARE_P1_VERIFY=1` additionally hashes the full Stage 3/store/face-map/
//! summary outputs and asserts they are identical.

use std::io::Read;

use flare_core::{
    generate, Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange,
    SceneData, SolarCatalog, SolarOptions, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions,
    SolveOutput,
};
use flare_vulkan::VulkanBackend;

const BIN_PATH: &str = r"D:\Flare\.tmp\p1_scene_1m.bin";

fn progress(label: &str) {
    use std::io::Write as _;
    eprintln!("[P1] {label}");
    let _ = std::io::stderr().flush();
}

fn bin_path() -> String {
    std::env::var("FLARE_P1_BIN").unwrap_or_else(|_| BIN_PATH.into())
}
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enabled() -> bool {
    if std::env::var_os("FLARE_VULKAN_TEST").is_some()
        && std::env::var_os("FLARE_P1_BENCH").is_some()
    {
        return true;
    }
    println!("P1 bench skipped: set FLARE_VULKAN_TEST=1 FLARE_P1_BENCH=1");
    false
}

struct Reader {
    data: Vec<u8>,
    offset: usize,
}

impl Reader {
    fn new(path: &str) -> Self {
        let mut data = Vec::new();
        std::fs::File::open(path)
            .unwrap_or_else(|error| panic!("cannot open {path}: {error}"))
            .read_to_end(&mut data)
            .expect("read P1 binary");
        Self { data, offset: 0 }
    }
    fn take(&mut self, count: usize) -> &[u8] {
        let end = self.offset + count;
        assert!(end <= self.data.len(), "P1 binary truncated");
        let slice = &self.data[self.offset..end];
        self.offset = end;
        slice
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
}

struct P1Data {
    scene: SceneData,
    windows: Vec<([f64; 3], [f64; 3], [f64; 3])>,
    drivers: Vec<([f64; 3], [f64; 3], [f64; 3])>,
    face_count: usize,
}

fn load_p1() -> P1Data {
    let path = bin_path();
    let mut reader = Reader::new(&path);
    assert_eq!(reader.take(4), b"FLP1");
    assert_eq!(reader.u32(), 1);
    let vertex_count = reader.u32() as usize;
    let mut vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        vertices.push(Vec3::new(reader.f32(), reader.f32(), reader.f32()));
    }
    let triangle_count = reader.u32() as usize;
    let mut triangles = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangles.push([reader.u32(), reader.u32(), reader.u32()]);
    }
    let mut triangle_materials = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangle_materials.push(reader.u32());
    }
    let mut triangle_faces = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangle_faces.push(reader.u32());
    }
    let mesh_count = reader.u32() as usize;
    let mut mesh_ranges = Vec::with_capacity(mesh_count);
    for _ in 0..mesh_count {
        mesh_ranges.push(MeshRange {
            first_triangle: reader.u32(),
            triangle_count: reader.u32(),
        });
    }
    let mut face_offsets = Vec::with_capacity(mesh_count);
    for _ in 0..mesh_count {
        face_offsets.push(reader.u32());
    }
    let mut source_faces = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        source_faces.push([reader.u32(), reader.u32()]);
    }
    let window_count = reader.u32() as usize;
    let driver_count = reader.u32() as usize;
    let mut windows = Vec::with_capacity(window_count);
    let mut drivers = Vec::with_capacity(driver_count);
    for _ in 0..window_count + driver_count {
        let position = [reader.f64(), reader.f64(), reader.f64()];
        let axis = [reader.f64(), reader.f64(), reader.f64()];
        let eye = [reader.f64(), reader.f64(), reader.f64()];
        let kind = reader.u32();
        let id_len = reader.u32() as usize;
        let _id = reader.take(id_len).to_vec();
        if kind == 0 {
            windows.push((position, axis, eye));
        } else {
            drivers.push((position, axis, eye));
        }
    }
    let face_count = triangle_faces
        .iter()
        .copied()
        .max()
        .map(|value| value as usize + 1)
        .unwrap_or(0);
    let scene = SceneData {
        vertices,
        triangles,
        triangle_materials,
        triangle_faces: (0..triangle_count as u32).collect(),
        source_faces,
        mesh_ranges: mesh_ranges.clone(),
        face_offsets,
        instances: (0..mesh_count as u32).map(Instance::identity).collect(),
        materials: vec![
            // Template material: lowe_16|fresnel_schlick|0.16
            Material::schlick(0.16).expect("glass"), 
            Material { kind: 0, value: 0.0, padding: [0; 2] },
        ],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    };
    P1Data { scene, windows, drivers, face_count }
}

fn catalog() -> SolarCatalog {
    generate(&SolarOptions {
        year: 2023,
        latitude: 31.23,
        longitude: 121.47,
        timezone: 8.0,
        min_altitude: 10.0,
        time_step_minutes: Some(1.0),
        ..SolarOptions::default()
    })
    .expect("production catalog")
}

fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn hash_u32s(mut hash: u64, values: &[u32]) -> u64 {
    hash_bytes(hash, &[]);
    for value in values {
        hash = hash_bytes(hash, &value.to_le_bytes());
    }
    hash
}

fn hash_u16s(mut hash: u64, values: &[u16]) -> u64 {
    for value in values {
        hash = hash_bytes(hash, &value.to_le_bytes());
    }
    hash
}

fn hash_f32s(mut hash: u64, values: &[f32]) -> u64 {
    for value in values {
        hash = hash_bytes(hash, &value.to_bits().to_le_bytes());
    }
    hash
}

fn hash_output(output: &SolveOutput) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    let candidates = &output.candidates;
    for values in [&candidates.detector_index, &candidates.sequence_index, &candidates.time_index] {
        hash = hash_u32s(hash, values);
    }
    hash = hash_bytes(hash, &candidates.severity);
    hash = hash_bytes(hash, &candidates.rule_qualified);
    hash = hash_bytes(hash, &candidates.standard_flags);
    hash = hash_f32s(hash, &candidates.angle_error_degrees);
    hash = hash_f32s(hash, &candidates.luminance);
    hash = hash_f32s(hash, &candidates.theta);
    hash = hash_f32s(hash, &candidates.fill_ratio);
    hash = hash_f32s(hash, &candidates.accept_limit_deg);
    hash = hash_f32s(hash, &candidates.receiver_cosine);
    hash = hash_bytes(hash, format!("{:?}", candidates.geom).as_bytes());
    hash = hash_bytes(hash, format!("{:?}", candidates.s2_evidence).as_bytes());
    hash = hash_bytes(hash, &output.face_severity);
    let events = &output.store.events;
    for values in [&events.detector_index, &events.sequence_index, &events.time_index] {
        hash = hash_u32s(hash, values);
    }
    hash = hash_bytes(hash, &events.severity);
    hash = hash_bytes(hash, &events.rule_qualified);
    hash = hash_bytes(hash, &events.standard_flags);
    hash = hash_u16s(hash, &events.fill_ratio_u16);
    hash = hash_f32s(hash, &events.luminance);
    hash = hash_f32s(hash, &events.theta);
    hash = hash_bytes(hash, format!("{:?}", events.geom).as_bytes());
    hash = hash_bytes(hash, format!("{:?}", events.s2_evidence).as_bytes());
    if let Some(raw_events) = output.gpu_cull.raw_events.as_ref() {
        // Raw GPU events arrive in worklist dispatch order, which differs
        // between group-level and per-triangle paths. Hash the multiset
        // (count + sum + xor of a per-event FNV hash), independent of order.
        let mut sum = 0_u64;
        let mut xor = 0_u64;
        for captured in raw_events {
            let raw = &captured.event;
            let mut event_hash = 0xcbf29ce484222325_u64;
            let mut feed = |bytes: &[u8]| {
                for byte in bytes {
                    event_hash ^= u64::from(*byte);
                    event_hash = event_hash.wrapping_mul(0x100000001b3);
                }
            };
            feed(&captured.detector.to_le_bytes());
            for value in raw.header {
                feed(&value.to_le_bytes());
            }
            for value in raw.path {
                feed(&value.to_bits().to_le_bytes());
            }
            for value in raw.faces {
                feed(&value.to_le_bytes());
            }
            for value in raw.escape {
                feed(&value.to_bits().to_le_bytes());
            }
            sum = sum.wrapping_add(event_hash);
            xor ^= event_hash;
        }
        for value in [raw_events.len() as u64, sum, xor] {
            hash = hash_bytes(hash, &value.to_le_bytes());
        }
    }
    hash = hash_bytes(hash, format!("{:?}", output.summary).as_bytes());
    hash
}

fn run(
    backend: &VulkanBackend,
    p1: &P1Data,
    catalog: &SolarCatalog,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    target_types: &[u8],
    summary_only: bool,
    algorithm: &str,
    verify: bool,
) -> (u64, f64, u64, u64, u64) {
    let settings_mixed = std::env::var("FLARE_P1_SETTINGS_MIXED")
        .map(|value| value != "0")
        .unwrap_or(false);
    if algorithm == "settings" {
        std::env::remove_var("FLARE_GPU_CULL_ALGO");
    } else {
        std::env::set_var("FLARE_GPU_CULL_ALGO", algorithm);
    }
    let stop = std::env::var("FLARE_P1_STOP").unwrap_or_default();
    if stop == "load" {
        progress("stop=load");
        return (0, 0.0, 0, 0, 0);
    }
    progress(&format!("commit_scene algorithm={algorithm}"));
    let handle = backend.commit_scene(p1.scene.clone()).expect("scene");
    if stop == "commit" {
        progress("stop=commit");
        return (0, 0.0, 0, 0, 0);
    }
    progress("prepare_scene");
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis, _))| (*position, *axis, index as u32))
        .collect();
    let trace = TraceOptions::default();
    let prepare_started = std::time::Instant::now();
    let prepared = prepare_scene(
        backend,
        &handle,
        &p1.scene,
        &prepare_detectors,
        64,
        0,
        trace,
        &|| false,
    )
    .expect("prepare");
    let prepare_seconds = prepare_started.elapsed().as_secs_f64();
    progress(&format!(
        "prepare_scene done {prepare_seconds:.3}s groups={} sequences={} first_group_tris={:?}",
        prepared.group_normals.len(),
        prepared.sequences.len(),
        prepared.sequences.iter().map(|sequence| sequence.first().map(|g| prepared.group_triangles[*g as usize].len()).unwrap_or(0)).collect::<Vec<_>>()
    ));
    if stop == "prepare" {
        progress("stop=prepare");
        return (0, 0.0, 0, 0, 0);
    }
    let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
        .map(|index| CullGroup {
            normal: prepared.group_normals[index],
            point: prepared.group_points[index],
        })
        .collect();
    let triangles: Vec<CullTriangle> = p1
        .scene
        .triangles
        .iter()
        .map(|triangle| {
            let point = |slot: u32| {
                let vertex = p1.scene.vertices[slot as usize];
                [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
            };
            CullTriangle {
                a: point(triangle[0]),
                b: point(triangle[1]),
                c: point(triangle[2]),
            }
        })
        .collect();
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    progress("patch areas done");
    if stop == "patch" {
        progress("stop=patch");
        return (0, 0.0, 0, 0, 0);
    }
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis, _)| CullDetector {
            position: *position,
            axis: *axis,
        })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, _, eye)| *eye).collect();
    let receiver_normals: Vec<[f64; 3]> = detectors.iter().map(|(_, axis, _)| *axis).collect();
    let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = catalog.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
    let triangle_faces: Vec<u32> = p1
        .scene
        .source_faces
        .iter()
        .map(|entry| p1.scene.face_offsets[entry[0] as usize] + entry[1])
        .collect();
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
        target_types,
        triangle_faces: &triangle_faces,
        face_count: p1.face_count,
        patch_areas: &patch_areas,
        receiver_normals: &receiver_normals,
        rough: None,
        catalog: Some(catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 2,
        chunk_detectors: 128,
        trace,
        enable_ggx: false,
        cull_backend: 2,
        vram_budget_mb: 0,
        summary_only,
        disk_integration: false,
        fine_facet_mode: 1,
        fine_facet_omega_ratio: 1.0,
        mixed_cull: settings_mixed,
    };
    progress("solve_glare start");
    let started = std::time::Instant::now();
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    let elapsed = started.elapsed().as_secs_f64();
    let event_count = output
        .summary
        .as_ref()
        .map(|summary| summary.total_specular_events)
        .unwrap_or(output.store.events.len() as u64);
    progress(&format!(
        "solve_glare done {elapsed:.3}s events={} c2={} items={} retries={}",
        event_count,
        output.gpu_cull.c2_active,
        output.gpu_cull.worklist_items,
        output.gpu_cull.overflow_retries
    ));
    let hash = if verify { hash_output(&output) } else { 0 };
    println!(
        "P1 [{algorithm}] set_det={} summary={} prepare={:.3}s solve={:.3}s events={} candidates={} \
         c2={} items={} item_attempts={} times={} time_attempts={} blocks_tested={} \
         traced={} trace_candidates={} rays={} retries={} chain={:.4}s \
         stage_gpu=[{:.4},{:.4},{:.4}] readback={:.4}s verify={:.4}s \
         store_s={:.4} ingest={:.4} accept={:.4} hash={:016x}",
        detectors.len(),
        summary_only,
        prepare_seconds,
        elapsed,
        event_count,
        output.counters.candidates,
        output.gpu_cull.c2_active,
        output.gpu_cull.worklist_items,
        output.gpu_cull.worklist_item_attempts,
        output.gpu_cull.worklist_times,
        output.gpu_cull.worklist_time_attempts,
        output.gpu_cull.c2_blocks_tested,
        output.gpu_cull.traced_events,
        output.gpu_cull.trace_candidates,
        output.gpu_cull.ray_queries,
        output.gpu_cull.overflow_retries,
        output.gpu_cull.chain_seconds,
        output.gpu_cull.stage1_gpu_seconds,
        output.gpu_cull.prep_gpu_seconds,
        output.gpu_cull.stage2_gpu_seconds,
        output.gpu_cull.readback_seconds,
        output.gpu_cull.verify_seconds,
        output.timings.total_seconds,
        output.timings.ingest_seconds,
        output.timings.accept_seconds,
        hash,
    );
    backend.release_scene(&handle);
    (
        event_count,
        elapsed,
        output.gpu_cull.worklist_items,
        output.gpu_cull.worklist_times,
        hash,
    )
}

#[test]
fn p1_real_geometry_plane_group_bench() {
    if !enabled() {
        return;
    }
    let timeout_secs = std::env::var("FLARE_P1_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(120);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(timeout_secs));
        use std::io::Write as _;
        eprintln!("[P1] WATCHDOG timeout after {timeout_secs}s; terminating");
        let _ = std::io::stderr().flush();
        #[cfg(windows)]
        unsafe {
            extern "system" {
                fn GetCurrentProcess() -> *mut std::ffi::c_void;
                fn TerminateProcess(handle: *mut std::ffi::c_void, code: u32) -> i32;
            }
            TerminateProcess(GetCurrentProcess(), 124);
        }
        std::process::exit(124);
    });
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let p1 = load_p1();
    let catalog = catalog();
    println!(
        "P1: verts={} tris={} faces={} windows={} drivers={} catalog_samples={} grid_cells={}",
        p1.scene.vertices.len(),
        p1.scene.triangles.len(),
        p1.face_count,
        p1.windows.len(),
        p1.drivers.len(),
        catalog.samples.len(),
        catalog.grid.cell_start.len() - 1,
    );
    let set = std::env::var("FLARE_P1_SET").unwrap_or_else(|_| "mixed".into());
    let mixed: Vec<([f64; 3], [f64; 3], [f64; 3])> = if set == "mixed" {
        p1.windows.iter().chain(p1.drivers.iter()).copied().collect()
    } else {
        Vec::new()
    };
    let selected_all: &[([f64; 3], [f64; 3], [f64; 3])] = match set.as_str() {
        "window" => &p1.windows,
        "driver" => &p1.drivers,
        _ => &mixed,
    };
    let target_types_all: Vec<u8> = match set.as_str() {
        "window" => vec![0; selected_all.len()],
        "driver" => vec![1; selected_all.len()],
        _ => {
            let mut types = vec![0; p1.windows.len()];
            types.resize(p1.windows.len() + p1.drivers.len(), 1);
            types
        }
    };
    let offset = std::env::var("FLARE_P1_DETECTOR_OFFSET")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0)
        .min(selected_all.len());
    let max_detectors = std::env::var("FLARE_P1_MAX_DETECTORS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(selected_all.len() - offset)
        .min(selected_all.len() - offset);
    let selected = &selected_all[offset..offset + max_detectors];
    let target_types = &target_types_all[offset..offset + max_detectors];
    let summary_only = std::env::var("FLARE_P1_SUMMARY")
        .map(|value| value != "0")
        .unwrap_or(true);
    let verify = std::env::var("FLARE_P1_VERIFY")
        .map(|value| value != "0")
        .unwrap_or(false);
    let backend = VulkanBackend::new().expect("Vulkan backend");
    if std::env::var("FLARE_P1_BOTH")
        .map(|value| value != "0")
        .unwrap_or(false)
    {
        let legacy = run(
            &backend, &p1, &catalog, selected, target_types, summary_only, "legacy", verify,
        );
        let c2 = run(
            &backend, &p1, &catalog, selected, target_types, summary_only, "c2", verify,
        );
        println!(
            "P1 compare: events {} -> {} | time {:.3}s -> {:.3}s | items {} -> {} | times {} -> {} | speedup {:.2}x",
            legacy.0, c2.0, legacy.1, c2.1, legacy.2, c2.2, legacy.3, c2.3,
            legacy.1 / c2.1.max(1.0e-9)
        );
        assert_eq!(legacy.0, c2.0, "P1 event count differs between legacy and C2");
        if verify {
            assert_eq!(legacy.4, c2.4, "P1 full-output hash differs");
        }
    } else {
        let algorithm = std::env::var("FLARE_GPU_CULL_ALGO").unwrap_or_else(|_| "c2".into());
        run(
            &backend, &p1, &catalog, selected, target_types, summary_only,
            &algorithm, verify,
        );
    }
}
