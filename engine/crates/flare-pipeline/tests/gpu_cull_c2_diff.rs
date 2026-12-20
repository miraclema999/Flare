//! Strict legacy-GPU vs Scheme-C2-GPU differential test.
//!
//! Run with `FLARE_VULKAN_TEST=1`. Both GPU implementations are forced with
//! `FLARE_GPU_CULL_ALGO=legacy|c2`; raw Stage 2 events (including duplicates
//! and bit-exact fields), Stage 3 candidate columns, the event store, annual
//! face maps and summary rows must be identical.

use flare_core::{
    generate, Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange,
    SceneData, SkyGrid, SolarCatalog, SolarOptions, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, CapturedGpuEvent, SolveInput,
    SolveOptions, SolveOutput,
};
use flare_vulkan::VulkanBackend;

const DNI_LUX: f64 = 100_000.0;
const DNI_W2: f64 = 100_000.0 / 94.0;

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enabled() -> bool {
    if std::env::var_os("FLARE_VULKAN_TEST").is_some() {
        return true;
    }
    println!("FLARE_VULKAN_TEST is not set: GPU cull C2 diff test skipped");
    false
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

/// A 16 m square mirror board split into four 8 m cells, each split into two
/// triangles (8 triangles, one merged plane group). Triangle faces are the
/// identity map, as in the production FFI scene.
fn board() -> SceneData {
    let half = 8.0_f32;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    let mut face = 0_u32;
    for row in 0..2 {
        for column in 0..2 {
            let x0 = -half + column as f32 * 8.0;
            let y0 = -half + row as f32 * 8.0;
            let base = vertices.len() as u32;
            vertices.extend_from_slice(&[
                Vec3::new(x0, y0, 0.0),
                Vec3::new(x0 + 8.0, y0, 0.0),
                Vec3::new(x0 + 8.0, y0 + 8.0, 0.0),
                Vec3::new(x0, y0 + 8.0, 0.0),
            ]);
            triangles.extend_from_slice(&[
                [base, base + 1, base + 2],
                [base, base + 2, base + 3],
            ]);
            triangle_faces.extend_from_slice(&[face, face + 1]);
            source_faces.extend_from_slice(&[[0, face], [0, face + 1]]);
            face += 2;
        }
    }
    let count = triangles.len() as u32;
    SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; count as usize],
        triangle_faces,
        source_faces,
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material { kind: 0, value: 1.0, padding: [0; 2] }],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

fn detectors() -> Vec<([f64; 3], [f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..8 {
        for column in 0..10 {
            // Footprints stay outside the mirror board so the zenith-ray
            // compatibility gate keeps C2 active; oblique suns still hit it.
            let x = -8.05 - column as f64 * 0.1;
            let y = -2.45 + row as f64 * 0.7;
            let z = 2.0 + f64::from((row + column) % 3) * 0.1;
            out.push(([x, y, z], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

/// Original detector grid whose footprints lie inside the mirror board: the
/// zenith-reflected ray hits the first group, so C2 must fall back to the
/// legacy path to preserve its historical event set.
fn central_detectors() -> Vec<([f64; 3], [f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..8 {
        for column in 0..10 {
            let x = -3.15 + column as f64 * 0.7;
            let y = -2.45 + row as f64 * 0.7;
            let z = 2.0 + f64::from((row + column) % 3) * 0.1;
            out.push(([x, y, z], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

fn catalog() -> SolarCatalog {
    let mut samples = Vec::new();
    let mut index = 0_u32;
    for altitude in [12.0_f64, 18.0, 24.0, 30.0, 36.0, 42.0, 80.0] {
        for azimuth in [0.0_f64, 30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0] {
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
                hour: 8 + index / 12,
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

fn solve_with(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    catalog: &SolarCatalog,
    algorithm: &str,
    summary_only: bool,
    fine_facet_mode: u8,
    disk_integration: bool,
    force_face_count: Option<usize>,
) -> SolveOutput {
    solve_with_result(
        backend, scene_data, detectors, catalog, algorithm, summary_only,
        fine_facet_mode, disk_integration, force_face_count,
    )
    .expect("solve")
}

fn solve_with_result(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    catalog: &SolarCatalog,
    algorithm: &str,
    summary_only: bool,
    fine_facet_mode: u8,
    disk_integration: bool,
    force_face_count: Option<usize>,
) -> Result<SolveOutput, String> {
    solve_with_sequence(backend,scene_data,detectors,catalog,algorithm,summary_only,
        fine_facet_mode,disk_integration,force_face_count,None)
}

#[allow(clippy::too_many_arguments)]
fn solve_with_sequence(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    catalog: &SolarCatalog,
    algorithm: &str,
    summary_only: bool,
    fine_facet_mode: u8,
    disk_integration: bool,
    force_face_count: Option<usize>,
    exact_faces: Option<&[usize]>,
) -> Result<SolveOutput, String> {
    std::env::set_var("FLARE_GPU_CULL_ALGO", algorithm);
    std::env::set_var("FLARE_GPU_CAPTURE_EVENTS", "1");
    let handle = backend
        .commit_scene(scene_data.clone())
        .map_err(|error| error.to_string())?;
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
    .map_err(|error| error.to_string())?;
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
            CullTriangle {
                a: point(triangle[0]),
                b: point(triangle[1]),
                c: point(triangle[2]),
            }
        })
        .collect();
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis, _)| CullDetector {
            position: *position,
            axis: *axis,
        })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, _, eye)| *eye).collect();
    let target_types = vec![0_u8; detectors.len()];
    let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = catalog.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
    let triangle_faces = scene_data.triangle_faces.clone();
    let face_count = force_face_count.unwrap_or_else(|| {
        scene_data.source_faces.iter().map(|entry| entry[1]).max().unwrap_or(0) as usize + 1
    });
    let controlled = exact_faces.map(|faces| vec![faces.iter()
        .map(|&f| prepared.group_of_triangle[f]).collect::<Vec<_>>()]);
    let input = SolveInput {
        detectors: &cull_detectors,
        groups: &groups,
        sequences: controlled.as_deref().unwrap_or(&prepared.sequences),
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
        face_count,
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
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend: 2,
        vram_budget_mb: 0,
        summary_only,
        disk_integration,
        fine_facet_mode,
        fine_facet_omega_ratio: 1.0,
        mixed_cull: false,
    };
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .map_err(|error| error.to_string())?;
    backend.release_scene(&handle);
    Ok(output)
}

fn raw_key(event: &CapturedGpuEvent) -> (u32, u32, u32, u32, [u32; 4], [u32; 4], [u32; 4]) {
    let raw = &event.event;
    (
        event.detector,
        raw.header[1],
        raw.header[2],
        raw.header[3],
        [raw.path[0].to_bits(), raw.path[1].to_bits(), raw.path[2].to_bits(), raw.path[3].to_bits()],
        [raw.escape[0].to_bits(), raw.escape[1].to_bits(), raw.escape[2].to_bits(), raw.escape[3].to_bits()],
        raw.faces,
    )
}

fn compare_f32_bits(left: &[f32], right: &[f32], name: &str) {
    assert_eq!(left.len(), right.len(), "{name} length");
    for (index, (a, b)) in left.iter().zip(right.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "{name}[{index}]: {a} vs {b}");
    }
}

fn assert_same_solution(reference: &SolveOutput, split: &SolveOutput, label: &str) {
    assert!(reference.gpu_cull.active && split.gpu_cull.active, "{label}: GPU inactive");
    assert!(split.gpu_cull.overflow_retries > 0, "{label}: no retry was forced");
    let mut left: Vec<_> = reference.gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    let mut right: Vec<_> = split.gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    left.sort();
    right.sort();
    assert_eq!(left, right, "{label}: raw GPU events differ");
    let lc = &reference.candidates;
    let rc = &split.candidates;
    assert_eq!(lc.len(), rc.len(), "{label}: candidate length");
    assert_eq!(lc.detector_index, rc.detector_index, "{label}: detector_index");
    assert_eq!(lc.sequence_index, rc.sequence_index, "{label}: sequence_index");
    assert_eq!(lc.time_index, rc.time_index, "{label}: time_index");
    assert_eq!(lc.severity, rc.severity, "{label}: severity");
    assert_eq!(lc.standard_flags, rc.standard_flags, "{label}: standard_flags");
    assert_eq!(lc.fill_ratio, rc.fill_ratio, "{label}: fill_ratio");
    assert_eq!(lc.accept_limit_deg, rc.accept_limit_deg, "{label}: accept_limit_deg");
    assert_eq!(lc.geom, rc.geom, "{label}: geom");
    compare_f32_bits(&lc.angle_error_degrees, &rc.angle_error_degrees, &format!("{label}: angle_error"));
    compare_f32_bits(&lc.luminance, &rc.luminance, &format!("{label}: luminance"));
    compare_f32_bits(&lc.theta, &rc.theta, &format!("{label}: theta"));
    assert_eq!(reference.store.events.len(), split.store.events.len(), "{label}: store events");
    assert_eq!(reference.face_severity, split.face_severity, "{label}: face_severity");
    assert_eq!(reference.counters.candidates, split.counters.candidates, "{label}: candidates counter");
    assert_eq!(reference.counters.accepted, split.counters.accepted, "{label}: accepted counter");
    assert_eq!(
        format!("{:?}", reference.summary),
        format!("{:?}", split.summary),
        "{label}: summary store differs"
    );
}

fn compare_outputs(legacy: &SolveOutput, c2: &SolveOutput, label: &str) {
    let legacy_capture = legacy
        .gpu_cull
        .raw_events
        .as_ref()
        .expect("legacy raw capture");
    let c2_capture = c2.gpu_cull.raw_events.as_ref().expect("c2 raw capture");
    assert!(!legacy.gpu_cull.c2_active, "{label}: legacy path unexpectedly C2");
    assert!(c2.gpu_cull.c2_active, "{label}: C2 path did not engage ({})", c2.gpu_cull.reason);
    assert!(legacy.gpu_cull.active && c2.gpu_cull.active, "{label}: GPU path inactive");
    let mut legacy_events: Vec<_> = legacy_capture.iter().map(raw_key).collect();
    let mut c2_events: Vec<_> = c2_capture.iter().map(raw_key).collect();
    legacy_events.sort();
    c2_events.sort();
    assert_eq!(
        legacy_events.len(),
        c2_events.len(),
        "{label}: raw GPU event count legacy={} c2={}",
        legacy_events.len(),
        c2_events.len()
    );
    for (index, (a, b)) in legacy_events.iter().zip(c2_events.iter()).enumerate() {
        assert_eq!(a, b, "{label}: raw GPU event {index} differs");
    }

    let lc = &legacy.candidates;
    let cc = &c2.candidates;
    assert_eq!(lc.len(), cc.len(), "{label}: candidate count");
    assert_eq!(lc.detector_index, cc.detector_index, "{label}: detector_index");
    assert_eq!(lc.sequence_index, cc.sequence_index, "{label}: sequence_index");
    assert_eq!(lc.time_index, cc.time_index, "{label}: time_index");
    assert_eq!(lc.severity, cc.severity, "{label}: severity");
    assert_eq!(lc.rule_qualified, cc.rule_qualified, "{label}: rule_qualified");
    assert_eq!(lc.standard_flags, cc.standard_flags, "{label}: standard_flags");
    assert_eq!(lc.fill_ratio, cc.fill_ratio, "{label}: fill_ratio");
    assert_eq!(lc.accept_limit_deg, cc.accept_limit_deg, "{label}: accept_limit_deg");
    assert_eq!(lc.geom, cc.geom, "{label}: geom");
    assert_eq!(lc.s2_evidence, cc.s2_evidence, "{label}: s2_evidence");
    assert_eq!(lc.s2_evidence_available, cc.s2_evidence_available, "{label}: s2_available");
    compare_f32_bits(&lc.angle_error_degrees, &cc.angle_error_degrees, &format!("{label}: angle_error"));
    compare_f32_bits(&lc.luminance, &cc.luminance, &format!("{label}: luminance"));
    compare_f32_bits(&lc.theta, &cc.theta, &format!("{label}: theta"));
    compare_f32_bits(&lc.receiver_cosine, &cc.receiver_cosine, &format!("{label}: receiver_cosine"));

    let le = &legacy.store.events;
    let ce = &c2.store.events;
    assert_eq!(le.detector_index, ce.detector_index, "{label}: store detector_index");
    assert_eq!(le.sequence_index, ce.sequence_index, "{label}: store sequence_index");
    assert_eq!(le.time_index, ce.time_index, "{label}: store time_index");
    assert_eq!(le.severity, ce.severity, "{label}: store severity");
    assert_eq!(le.rule_qualified, ce.rule_qualified, "{label}: store rule_qualified");
    assert_eq!(le.standard_flags, ce.standard_flags, "{label}: store standard_flags");
    assert_eq!(le.fill_ratio_u16, ce.fill_ratio_u16, "{label}: store fill_ratio");
    assert_eq!(le.geom, ce.geom, "{label}: store geom");
    assert_eq!(le.s2_evidence, ce.s2_evidence, "{label}: store s2_evidence");
    compare_f32_bits(&le.luminance, &ce.luminance, &format!("{label}: store luminance"));
    compare_f32_bits(&le.theta, &ce.theta, &format!("{label}: store theta"));
    assert_eq!(legacy.face_severity, c2.face_severity, "{label}: face_severity");
    assert_eq!(legacy.face_mode, c2.face_mode, "{label}: face_mode");
    assert_eq!(legacy.counters.candidates, c2.counters.candidates, "{label}: counters.candidates");
    assert_eq!(legacy.counters.accepted, c2.counters.accepted, "{label}: counters.accepted");
    assert_eq!(legacy.counters.chunks, c2.counters.chunks, "{label}: counters.chunks");
    assert_eq!(
        format!("{:?}", legacy.summary),
        format!("{:?}", c2.summary),
        "{label}: summary store differs"
    );
}

#[test]
fn c2_gpu_matches_legacy_gpu_bit_exactly() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = board();
    let detectors = detectors();
    let catalog = catalog();
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    let c2 = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    println!(
        "legacy: events={} candidates={} items={} times={} blocks_tested={} chain={:.4}s\n\
         c2    : events={} candidates={} items={} times={} blocks_tested={} trace_cand={} rays={} chain={:.4}s",
        legacy.store.events.len(),
        legacy.candidates.len(),
        legacy.gpu_cull.worklist_items,
        legacy.gpu_cull.worklist_times,
        legacy.gpu_cull.c2_blocks_tested,
        legacy.gpu_cull.chain_seconds,
        c2.store.events.len(),
        c2.candidates.len(),
        c2.gpu_cull.worklist_items,
        c2.gpu_cull.worklist_times,
        c2.gpu_cull.c2_blocks_tested,
        c2.gpu_cull.trace_candidates,
        c2.gpu_cull.ray_queries,
        c2.gpu_cull.chain_seconds,
    );
    compare_outputs(&legacy, &c2, "full");

    let legacy_summary = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", true, 1, false, None,
    );
    let c2_summary = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", true, 1, false, None,
    );
    compare_outputs(&legacy_summary, &c2_summary, "summary-only");

    // Disk integration, fine_mode=2 and off face map use the same strict
    // comparator; the aggregate face map needs the cell-limit env override.
    for (label, fine_mode, disk, face_count) in [
        ("disk", 1_u8, true, None),
        ("fine2", 2_u8, false, None),
        ("off-face-map", 1_u8, false, Some(0_usize)),
    ] {
        let legacy = solve_with(
            &backend, scene.clone(), &detectors, &catalog, "legacy", false,
            fine_mode, disk, face_count,
        );
        let c2 = solve_with(
            &backend, scene.clone(), &detectors, &catalog, "c2", false,
            fine_mode, disk, face_count,
        );
        compare_outputs(&legacy, &c2, label);
    }
    std::env::set_var("FLARE_FACE_MAP_LIMIT", "100");
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    let c2 = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    std::env::remove_var("FLARE_FACE_MAP_LIMIT");
    assert_eq!(c2.face_mode, 2, "aggregate face mode was not exercised");
    compare_outputs(&legacy, &c2, "aggregate-face-map");

    // fine_mode == 0 must stay on the legacy GPU path even when C2 is
    // requested; no duplicate-emission semantics may change.
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 0, false, None,
    );
    let requested = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 0, false, None,
    );
    assert!(!requested.gpu_cull.c2_active, "fine_mode=0 must not use C2");
    let legacy_events = legacy.gpu_cull.raw_events.as_ref().unwrap();
    let requested_events = requested.gpu_cull.raw_events.as_ref().unwrap();
    assert_eq!(legacy_events.len(), requested_events.len());
    let mut left: Vec<_> = legacy_events.iter().map(raw_key).collect();
    let mut right: Vec<_> = requested_events.iter().map(raw_key).collect();
    left.sort();
    right.sort();
    assert_eq!(left, right, "fine_mode=0 fallback changed raw events");

    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

fn append_quad(
    vertices: &mut Vec<Vec3>,
    triangles: &mut Vec<[u32; 3]>,
    triangle_faces: &mut Vec<u32>,
    source_faces: &mut Vec<[u32; 2]>,
    quad: [Vec3; 4],
) {
    let base = vertices.len() as u32;
    let face = triangle_faces.len() as u32;
    vertices.extend_from_slice(&quad);
    triangles.extend_from_slice(&[[base, base + 1, base + 2], [base, base + 2, base + 3]]);
    triangle_faces.extend_from_slice(&[face, face + 1]);
    source_faces.extend_from_slice(&[[0, face], [0, face + 1]]);
}

fn scene_from_parts(
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    triangle_faces: Vec<u32>,
    source_faces: Vec<[u32; 2]>,
) -> SceneData {
    let count = triangles.len() as u32;
    SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; count as usize],
        triangle_faces,
        source_faces,
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material { kind: 0, value: 1.0, padding: [0; 2] }],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

fn vertical_wall_scene() -> SceneData {
    // Two stacked 8 m x 4 m coplanar quads at x=10: the horizontal edge at
    // z=4.5 aligns exactly with detector heights, exercising the P0-1
    // horizontal-edge sky-coverage regression on both GPU paths.
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(10.0, -30.0, -10.0),
            Vec3::new(10.0, 30.0, -10.0),
            Vec3::new(10.0, 30.0, 4.5),
            Vec3::new(10.0, -30.0, 4.5),
        ],
    );
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(10.0, -30.0, 4.5),
            Vec3::new(10.0, 30.0, 4.5),
            Vec3::new(10.0, 30.0, 25.0),
            Vec3::new(10.0, -30.0, 25.0),
        ],
    );
    scene_from_parts(vertices, triangles, triangle_faces, source_faces)
}

fn aligned_wall_detectors() -> Vec<([f64; 3], [f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    let heights = [4.5, 4.5 - 1.0e-7, 4.5 + 1.0e-7, 4.49, 4.51];
    for row in 0..8 {
        for column in 0..4 {
            let y = -3.5 + row as f64 * 1.0;
            let z = heights[(row + column) % heights.len()];
            out.push(([0.0 + column as f64 * 0.2, y, z], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        }
    }
    out
}

fn separated_panels_scene() -> SceneData {
    // Two physically separated coplanar 4 m x 8 m quads in one plane group;
    // the group AABB spans the 8 m gap and must stay conservative while the
    // real first-hit triangle/Moller check keeps events exact.
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    for x0 in [-8.0_f32, 4.0_f32] {
        append_quad(
            &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
            [
                Vec3::new(x0, -4.0, 0.0),
                Vec3::new(x0 + 4.0, -4.0, 0.0),
                Vec3::new(x0 + 4.0, 4.0, 0.0),
                Vec3::new(x0, 4.0, 0.0),
            ],
        );
    }
    scene_from_parts(vertices, triangles, triangle_faces, source_faces)
}

fn separated_detectors() -> Vec<([f64; 3], [f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..8 {
        for column in 0..10 {
            // Footprints stay in the empty gap between the panels; oblique
            // suns still hit the right-hand panel.
            let x = 3.55 - column as f64 * 0.08;
            let y = -3.5 + row as f64 * 1.0;
            out.push(([x, y, 2.0], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

#[test]
fn c2_gpu_matches_legacy_on_aligned_edges_and_separated_panels() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    for (label, scene, detectors) in [
        ("aligned-wall", vertical_wall_scene(), aligned_wall_detectors()),
        ("separated-panels", separated_panels_scene(), separated_detectors()),
    ] {
        let legacy = solve_with(
            &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
        );
        let c2 = solve_with(
            &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
        );
        println!(
            "{label}: legacy events={} items={} times={} | c2 events={} items={} times={} blocks={}",
            legacy.store.events.len(),
            legacy.gpu_cull.worklist_items,
            legacy.gpu_cull.worklist_times,
            c2.store.events.len(),
            c2.gpu_cull.worklist_items,
            c2.gpu_cull.worklist_times,
            c2.gpu_cull.c2_blocks_tested,
        );
        compare_outputs(&legacy, &c2, label);
    }
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

/// P0-2 regression: a tiny time-slot cap must raise the shader overflow flag,
/// halve the detector chunk and still return exactly the reference events.
#[test]
fn times_cap_overflow_halves_without_truncation() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    std::env::remove_var("FLARE_GPU_WL_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = board();
    let detectors = detectors();
    let catalog = catalog();
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    std::env::set_var("FLARE_GPU_TIMES_CAP", "300");
    let capped = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    std::env::remove_var("FLARE_GPU_TIMES_CAP");
    println!(
        "times cap: retries={} items={} item_attempts={} times={} time_attempts={}",
        capped.gpu_cull.overflow_retries,
        capped.gpu_cull.worklist_items,
        capped.gpu_cull.worklist_item_attempts,
        capped.gpu_cull.worklist_times,
        capped.gpu_cull.worklist_time_attempts,
    );
    assert!(
        capped.gpu_cull.overflow_retries > 0,
        "the tiny times cap did not force a retry"
    );
    assert!(
        capped.gpu_cull.worklist_time_attempts > capped.gpu_cull.worklist_times,
        "attempt and successful time counts should differ after retries"
    );
    compare_outputs(&legacy, &capped, "times-cap-overflow");
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

/// Historical-consistency guard: when the zenith-reflected ray can hit a
/// first-group triangle, legacy Stage 1 can miss the interior maximum; C2
/// must fall back so its output stays identical to the legacy event set.
#[test]
fn zenith_interior_scene_falls_back_to_legacy() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = board();
    let detectors = central_detectors();
    let catalog = catalog();
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    let requested = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    assert!(
        !requested.gpu_cull.c2_active,
        "zenith-risk scene must stay on legacy: {}",
        requested.gpu_cull.reason
    );
    let legacy_events: Vec<_> = legacy
        .gpu_cull.raw_events
        .as_ref()
        .unwrap()
        .iter()
        .map(raw_key)
        .collect();
    let requested_events: Vec<_> = requested
        .gpu_cull
        .raw_events
        .as_ref()
        .unwrap()
        .iter()
        .map(raw_key)
        .collect();
    assert_eq!(legacy_events.len(), requested_events.len());
    let mut left = legacy_events;
    let mut right = requested_events;
    left.sort();
    right.sort();
    assert_eq!(left, right, "zenith fallback changed raw events");
    assert_eq!(legacy.candidates.len(), requested.candidates.len());
    assert_eq!(legacy.store.events.len(), requested.store.events.len());
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

fn near_plane_scene_and_detectors() -> (SceneData, Vec<([f64; 3], [f64; 3], [f64; 3])>) {
    // Vertical mirror wall in the plane y=0 (normal -y), spanning x[-20,20],
    // z[-10,25], split into two quads with a horizontal edge at z=4.5.
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(-20.0, 0.0, -10.0),
            Vec3::new(20.0, 0.0, -10.0),
            Vec3::new(20.0, 0.0, 4.5),
            Vec3::new(-20.0, 0.0, 4.5),
        ],
    );
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(-20.0, 0.0, 4.5),
            Vec3::new(20.0, 0.0, 4.5),
            Vec3::new(20.0, 0.0, 25.0),
            Vec3::new(-20.0, 0.0, 25.0),
        ],
    );
    let scene = scene_from_parts(vertices, triangles, triangle_faces, source_faces);
    // Distances include exact zero, f32 residual scale, the default skip
    // threshold and its adjacent f32 values, and millimetre scale.
    let threshold = 2.0e-6_f32 * 1.0e-7_f32;
    let below = f32::from_bits(threshold.to_bits() - 1) as f64;
    let above = f32::from_bits(threshold.to_bits() + 1) as f64;
    let offsets = [
        -1.0e-3_f64, -1.0e-10, -1.0e-17, -above, -below, 0.0, below, above,
        1.0e-17, 1.0e-10, 1.0e-3,
    ];
    let mut detectors = Vec::new();
    for (index, offset) in offsets.iter().enumerate() {
        let y = *offset;
        let axis = if y < 0.0 { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] };
        detectors.push(([f64::from(index as u32) * 0.25 - 0.75, y, 6.0], axis, axis));
    }
    (scene, detectors)
}

/// Near-coplanar geometry: default threshold skips the impossible near-plane
/// pairs, while millimetre-scale detectors still run and match C2 exactly.
#[test]
fn near_coplanar_distances_match_legacy_and_c2() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    std::env::remove_var("FLARE_GPU_PAIR_TIMES_BUDGET");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let (scene, detectors) = near_plane_scene_and_detectors();
    let legacy = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    let c2 = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    println!(
        "near-plane: legacy events={} candidates={} items={} times={} | c2 events={} candidates={} items={} times={}",
        legacy.store.events.len(),
        legacy.candidates.len(),
        legacy.gpu_cull.worklist_items,
        legacy.gpu_cull.worklist_times,
        c2.store.events.len(),
        c2.candidates.len(),
        c2.gpu_cull.worklist_items,
        c2.gpu_cull.worklist_times,
    );
    compare_outputs(&legacy, &c2, "near-plane-default");
    assert!(
        legacy.candidates.len() > 0,
        "millimetre near-plane detector should still produce candidates/events"
    );

    // Strict denominator mode: the tiny residuals are no longer skipped, but
    // a four-triangle test scene must stay bounded and produce the same set.
    std::env::set_var("FLARE_GPU_STRICT_DENOM", "1");
    let legacy_strict = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    );
    let c2_strict = solve_with(
        &backend, scene.clone(), &detectors, &catalog, "c2", false, 1, false, None,
    );
    std::env::remove_var("FLARE_GPU_STRICT_DENOM");
    compare_outputs(&legacy_strict, &c2_strict, "near-plane-strict");
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

/// Review §7.2 / §9.1 #3: a per-invocation workload budget overflow must be
/// resolved by splitting the first-group triangle/time range, not by raising
/// the user's limit or dropping candidates. The split result is lossless.
#[test]
fn pair_time_budget_overflow_splits_losslessly() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = board();
    let detectors = detectors();
    let catalog = catalog();
    let reference = solve_with_result(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    )
    .expect("reference legacy solve");
    std::env::set_var("FLARE_GPU_PAIR_TIMES_BUDGET", "64");
    let split = solve_with_result(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    )
    .expect("splittable pair-budget overflow must succeed");
    std::env::remove_var("FLARE_GPU_PAIR_TIMES_BUDGET");
    println!(
        "pair budget split: retries={} events={} candidates={}",
        split.gpu_cull.overflow_retries,
        split.store.events.len(),
        split.candidates.len(),
    );
    assert!(split.gpu_cull.overflow_retries > 0, "the low budget did not force a split");
    let mut left: Vec<_> = reference.gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    let mut right: Vec<_> = split.gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    left.sort();
    right.sort();
    assert_eq!(left, right, "split changed raw GPU events");
    assert_eq!(split.candidates.len(), reference.candidates.len());
    assert_eq!(split.store.events.len(), reference.store.events.len());
    assert_eq!(split.face_severity, reference.face_severity);
    assert_eq!(format!("{:?}", split.summary), format!("{:?}", reference.summary));
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}


/// Review Appendix A / §9.1 #1 and #4: the far, tiny horizon fine-facet
/// triangle whose mapped spherical triangle is below the horizon must still
/// reach Stage 2/3 for London samples 46007, 46008 and 209918 under both the
/// default conservative rectangle and the reviewed reduced rectangle switch.
#[test]
fn appendix_a_fine_facet_horizon_candidates_on_gpu() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    std::env::remove_var("FLARE_GPU_TIMES_CAP");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = generate(&SolarOptions {
        year: 2001,
        latitude: 51.5113,
        longitude: -0.0836,
        timezone: 0.0,
        min_altitude: 0.0,
        time_step_minutes: Some(1.0),
        ..Default::default()
    })
    .expect("London catalog");
    assert_eq!(catalog.samples.len(), 264_353);
    let scene = scene_from_parts(
        vec![
            Vec3::new(1000.0, 0.25, -1.25),
            Vec3::new(1000.0, 2.25, -1.25),
            Vec3::new(1000.0, 1.25, -1.2492_f32),
        ],
        vec![[0, 1, 2]],
        vec![0],
        vec![[0, 0]],
    );
    let detectors = [([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0])];
    let expected = [46007_u32, 46008, 209918];
    let mut outputs = Vec::new();
    for mode in ["0", "1"] {
        std::env::set_var("FLARE_GPU_RECT_MODE", mode);
        let output = solve_with_result(
            &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
        )
        .expect("Appendix A solve");
        let raw = output.gpu_cull.raw_events.as_ref().expect("raw capture");
        let times: std::collections::BTreeSet<u32> =
            raw.iter().map(|event| event.event.header[1]).collect();
        println!(
            "appendix A rect_mode={mode} active={} events={} times={:?} retries={}",
            output.gpu_cull.active,
            raw.len(),
            times,
            output.gpu_cull.overflow_retries,
        );
        assert!(output.gpu_cull.active, "GPU cull inactive: {}", output.gpu_cull.reason);
        for time in expected {
            assert!(times.contains(&time), "rect_mode={mode} missed sample {time}: {times:?}");
        }
        outputs.push(output);
    }
    std::env::remove_var("FLARE_GPU_RECT_MODE");
    // Both rectangle modes must yield the same downstream solution for this
    // fixture (the conservative mode may keep extra candidates, never lose one).
    let mut left: Vec<_> = outputs[0].gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    let mut right: Vec<_> = outputs[1].gpu_cull.raw_events.as_ref().unwrap().iter().map(raw_key).collect();
    left.sort();
    right.sort();
    assert_eq!(left, right, "rect_mode changed Appendix A raw events");
    assert_eq!(outputs[0].candidates.len(), outputs[1].candidates.len());
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

/// Review §7.2 / §9.1 #3: force sequence, first-group triangle and time-range
/// splitting at every capacity level on a legacy GPU scene; every run must be
/// lossless and report retries.
#[test]
fn low_capacity_forced_splits_are_lossless_across_levels() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = board();
    let small_detectors: Vec<_> = detectors().into_iter().take(2).collect();
    let catalog = catalog();
    let reference = solve_with_result(
        &backend, scene.clone(), &small_detectors, &catalog, "legacy", false, 1, false, None,
    )
    .expect("reference solve");
    assert!(!reference.gpu_cull.raw_events.as_ref().unwrap().is_empty());
    let cases = [
        ("FLARE_GPU_TIMES_CAP", "2"),
        ("FLARE_GPU_WL_CAP", "1"),
        ("FLARE_GPU_OUT_CAP", "1"),
        ("FLARE_GPU_PAIR_TIMES_BUDGET", "1"),
    ];
    for (name, value) in cases {
        std::env::set_var(name, value);
        let split = solve_with_result(
            &backend, scene.clone(), &small_detectors, &catalog, "legacy", false, 1, false, None,
        )
        .unwrap_or_else(|error| panic!("{name}={value} failed: {error}"));
        std::env::remove_var(name);
        println!(
            "{name}={value}: retries={} items={} item_attempts={} times={} time_attempts={}",
            split.gpu_cull.overflow_retries,
            split.gpu_cull.worklist_items,
            split.gpu_cull.worklist_item_attempts,
            split.gpu_cull.worklist_times,
            split.gpu_cull.worklist_time_attempts,
        );
        assert_same_solution(&reference, &split, &format!("{name}={value}"));
    }
    // C2 has no first-group triangle loop: on overflow it must split the
    // time range directly and stay bit-identical to the high-cap C2 reference.
    let one: Vec<_> = detectors().into_iter().take(1).collect();
    let c2_reference = solve_with_result(
        &backend, scene.clone(), &one, &catalog, "c2", false, 1, false, None,
    )
    .expect("C2 reference solve");
    assert!(c2_reference.gpu_cull.c2_active, "C2 did not engage");
    for (name, value) in [
        ("FLARE_GPU_TIMES_CAP", "2"),
        ("FLARE_GPU_OUT_CAP", "1"),
    ] {
        std::env::set_var(name, value);
        let split = solve_with_result(
            &backend, scene.clone(), &one, &catalog, "c2", false, 1, false, None,
        )
        .unwrap_or_else(|error| panic!("C2 {name}={value} failed: {error}"));
        std::env::remove_var(name);
        assert!(split.gpu_cull.c2_active, "C2 fell back during split");
        assert_same_solution(&c2_reference, &split, &format!("C2 {name}={value}"));
    }
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}


/// Two non-coplanar reflective panels yield two singleton reflection
/// sequences; a low times cap must split the global sequence range before
/// touching triangles/time and remain lossless.
#[test]
fn sequence_range_split_is_lossless_on_two_groups() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    std::env::remove_var("FLARE_GPU_OUT_CAP");
    std::env::remove_var("FLARE_GPU_TIMES_CAP");
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    // Horizontal floor, normal +z.
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(-20.0, -20.0, 0.0),
            Vec3::new(20.0, -20.0, 0.0),
            Vec3::new(20.0, 20.0, 0.0),
            Vec3::new(-20.0, 20.0, 0.0),
        ],
    );
    // Vertical wall at x=10, normal -x (non-coplanar).
    append_quad(
        &mut vertices, &mut triangles, &mut triangle_faces, &mut source_faces,
        [
            Vec3::new(10.0, -20.0, 0.0),
            Vec3::new(10.0, -20.0, 20.0),
            Vec3::new(10.0, 20.0, 20.0),
            Vec3::new(10.0, 20.0, 0.0),
        ],
    );
    let scene = scene_from_parts(vertices, triangles, triangle_faces, source_faces);
    let detectors = [([0.0, 0.0, 2.0], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0])];
    let catalog = catalog();
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let reference = solve_with_result(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    )
    .expect("two-group reference");
    assert!(reference.gpu_cull.active);
    assert!(!reference.gpu_cull.raw_events.as_ref().unwrap().is_empty());
    std::env::set_var("FLARE_GPU_TIMES_CAP", "1");
    let split = solve_with_result(
        &backend, scene.clone(), &detectors, &catalog, "legacy", false, 1, false, None,
    )
    .unwrap_or_else(|error| panic!("sequence split failed: {error}"));
    std::env::remove_var("FLARE_GPU_TIMES_CAP");
    println!(
        "sequence split: retries={} items={} times={}",
        split.gpu_cull.overflow_retries,
        split.gpu_cull.worklist_items,
        split.gpu_cull.worklist_times,
    );
    assert_same_solution(&reference, &split, "sequence-range");
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
}

// Exercise the actual f32 shader rectangle, before any ray query. The
// first-facet geometry uses exactly representable f32 coordinates.
#[test]
fn rectangle_matrix_covers_brute_force_candidates() {
    use flare_core::{CullInput, CullOptions, cull_targets, cull_targets_skygrid};
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut samples = Vec::new();
    for alt in [0.0_f64, 0.00001, 0.2, 1.0, 15.0, 60.0, 79.99, 80.01, 89.99, 90.0] {
        for az in [0.0_f64,0.0001,0.2,45.0,89.9,90.0,135.0,179.9,180.0,180.1,270.0,315.0,359.99] {
            let (z,h) = alt.to_radians().sin_cos();
            let (y,x) = az.to_radians().sin_cos();
            samples.push(SolarSample {
                year: 2026, month: 6, day: 21, hour: 10, minute: 0.0,
                direction: unit([x*h,y*h,z]), altitude_degrees: alt, azimuth_degrees: az,
                illuminance: DNI_LUX, dni_w_m2: DNI_W2, hoy: samples.len() as f64,
            });
        }
    }
    let grid = SkyGrid::build(&samples);
    let suns: Vec<_> = samples.iter().map(|s| s.direction).collect();
    let detectors = [CullDetector {position:[0.0;3],axis:[1.0,0.0,0.0]}];
    let mut groups = vec![];
    let mut triangles = vec![];
    let mut members = vec![];
    let mut sequences = vec![];
    let f = |x:f64| x as f32 as f64;
    for distance in [1.0e-5_f64, 0.02, 1.0, 500.0, 4096.0] {
        for ratio in [1.0e-7, 1.0e-5, 0.002, 0.5, 2.0, 1.0e6] {
            for aspect in [1.0_f64,0.0001] {
                for alt in [0.0_f64, 15.0, 80.01, 89.99] {
                    let x = f(distance);
                    let w = f((x*ratio).min(1e5));
                    let h = w*aspect;
                    let z = x*alt.to_radians().tan();
                    let a = [x,-w,f(z-h)];
                    let b = [x,w,f(z-h)];
                    let c = [x,0.0,f(z+2.0*h)];
                    if a[2] == c[2] { continue; }
                    let face = triangles.len() as u32;
                    let first = groups.len() as u32;
                    triangles.push(CullTriangle{a,b,c});
                    for normal in [[1.0,0.0,0.0],[-1.0,1.0e-10,0.0],
                                   unit([1.0,-1.0,0.0]),[0.0,1.0,0.0]] {
                        groups.push(CullGroup{point:a,normal});
                        members.push(vec![face]);
                        sequences.push((first..groups.len() as u32).collect::<Vec<_>>());
                    }
                }
            }
        }
    }
    let input = CullInput {
        detectors:&detectors, groups:&groups, group_triangles:&members,
        group_bounds:&[], triangles:&triangles, sequences:&sequences,
        suns:&suns, options:CullOptions::default(),
    };
    let exact = cull_targets(&input);
    let sky = cull_targets_skygrid(&input,&grid);
    let key = |c:&flare_core::CullCandidate| (c.sequence_index,c.time_index,c.triangle_index);
    let covered: std::collections::HashSet<_> = sky.iter().map(key).collect();
    let missing: Vec<_> = exact.iter().map(key).filter(|k| !covered.contains(k)).collect();
    assert!(missing.is_empty(), "CPU missing {} first={:?}", missing.len(), missing.first());
    assert!((1..=4).all(|n| exact.iter().any(|c| sequences[c.sequence_index as usize].len()==n)));
    println!("matrix sequences={} samples={} brute={} cpu={}",sequences.len(),suns.len(),exact.len(),sky.len());
    if !enabled() { return; }
    let backend = VulkanBackend::new().unwrap();
    let handle = backend.commit_scene(board()).unwrap();
    std::env::set_var("FLARE_GPU_CULL_ALGO","legacy");
    std::env::set_var("FLARE_GPU_PLAN","1");
    std::env::set_var("FLARE_GPU_PLAN_RECTS","1");
    let mut slots = Vec::new();
    for mode in ["0","1"] {
        std::env::set_var("FLARE_GPU_RECT_MODE",mode);
        backend.prepare_gpu_cull(&flare_vulkan::GpuCullStatic {
            suns:&suns,illuminances:&vec![DNI_LUX;suns.len()],groups:&groups,
            sequences:&sequences,group_triangles:&members,triangles:&triangles,
            grid:&grid,bary_epsilon:1e-5,vram_budget_mb:256,triangle_faces_identity:true,
            c2_zenith_safe:false,
            mixed_cull:false,
        }).unwrap();
        let plan = backend.gpu_load_plan(&handle,&detectors,0.266,0,1.0).unwrap().unwrap();
        let mut selected = std::collections::BTreeSet::new();
        let prefix = flare_core::SkyGridPrefix::build(&grid).unwrap();
        assert_eq!(plan.rectangles.len(),sequences.len());
        for (s, &[r0,r1,c0,c1,c2,c3,n,_]) in plan.rectangles.iter().enumerate() {
            let mut sums = (0u64,0u64);
            for (lo,hi) in [(c0,c1),(c2,c3)].into_iter().take(n as usize) {
                let count = prefix.query(r0,r1,lo,hi);
                sums.0 += count.0;
                sums.1 += count.1;
                for (i,sample) in samples.iter().enumerate() {
                    let az = sample.direction[1].atan2(sample.direction[0]).to_degrees();
                    let cell = grid.cell(az,sample.direction[2].asin().to_degrees());
                    if (r0..=r1).contains(&(cell/grid.azimuth_cells))
                        && (lo..=hi).contains(&(cell%grid.azimuth_cells)) {
                        selected.insert((s as u32,i as u32));
                    }
                }
            }
            assert_eq!(sums,(plan.pairs[s][0] as u64,plan.pairs[s][1] as u64));
        }
        let misses: Vec<_> = exact.iter().filter(|c| !selected.contains(&(c.sequence_index,c.time_index))).collect();
        println!("GPU mode={mode} selected={} missing={} reasons={:?}",selected.len(),misses.len(),plan.reasons);
        assert!(misses.is_empty(),"mode={mode} first missing={:?}",misses.first());
        slots.push(selected);
    }
    println!("old_only={} new_only={}",slots[0].difference(&slots[1]).count(),slots[1].difference(&slots[0]).count());
    for key in ["FLARE_GPU_CULL_ALGO","FLARE_GPU_RECT_MODE","FLARE_GPU_PLAN","FLARE_GPU_PLAN_RECTS"] {
        std::env::remove_var(key);
    }
    backend.release_scene(&handle);
}

#[test]
fn mixed_paged_singletons_and_legacy_match_raw() {
    if !enabled() { return; }
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let backend = VulkanBackend::new().unwrap();
    let mut scene = board();
    let b = scene.vertices.len() as u32;
    let t = scene.triangles.len() as u32;
    scene.vertices.extend([Vec3::new(-7.0,-1.0,0.5), Vec3::new(-7.0,1.0,0.5),
        Vec3::new(-6.0,0.0,0.5)]);
    scene.triangles.push([b,b+1,b+2]);
    scene.triangle_faces.push(t);
    scene.source_faces.push([0,t]);
    scene.triangle_materials.push(0);
    scene.mesh_ranges[0].triangle_count += 1;
    let mut eyes = detectors();
    eyes.extend(central_detectors());
    let cat = catalog();
    for summary in [false,true] {
        let solve = |algo| solve_with(&backend,scene.clone(),&eyes,&cat,algo,summary,1,false,None);
        let legacy = solve("legacy");
        assert!(legacy.counters.accepted > 0);
        for limit in ["1","7","1000"] {
            std::env::set_var("FLARE_GPU_MIXED_PAGE_LIMIT",limit);
            let mixed = solve("mixed");
            assert!(mixed.gpu_cull.mixed_pairs.iter().all(|&n| n>0));
            compare_outputs(&legacy,&mixed,"mixed+singleton");
        }
        std::env::remove_var("FLARE_GPU_MIXED_PAGE_LIMIT");
        std::env::set_var("FLARE_GPU_PLAN","1");
        std::env::set_var("FLARE_GPU_PAIR_TIMES_BUDGET","16");
        let planned = solve("legacy");
        assert!(planned.gpu_cull.plan_seconds > 0.0);
        assert_same_solution(&legacy,&planned,"planned");
        assert_eq!(legacy.gpu_cull.worklist_times,planned.gpu_cull.worklist_times);
        std::env::remove_var("FLARE_GPU_PLAN");
        std::env::remove_var("FLARE_GPU_PAIR_TIMES_BUDGET");
    }
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
}

#[test]
fn two_bounce_beta_is_measured_from_detector() {
    if !enabled() { return; }
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // +X from the detector to the tiny first mirror, -X to a second
    // mirror at x=-50, then +Z to the sky. Fix the sequence explicitly.
    let scene = scene_from_parts(vec![
        Vec3::new(10.0,-0.02,-0.01),Vec3::new(10.0,0.02,-0.01),Vec3::new(10.0,0.0,0.02),
        Vec3::new(-60.0,-10.0,10.0),Vec3::new(-40.0,-10.0,-10.0),Vec3::new(-50.0,20.0,0.0)],
        vec![[0,1,2],[3,4,5]],vec![0,1],vec![[0,0],[0,1]]);
    let angles = [0.0_f64,0.30,0.40,0.50,0.60];
    let samples: Vec<_> = angles.iter().enumerate().map(|(i,&angle)| {
        let (x,z) = angle.to_radians().sin_cos();
        SolarSample {year:2026,month:6,day:21,hour:12,minute:i as f64,
            direction:[x,0.0,z],altitude_degrees:90.0-angle,azimuth_degrees:0.0,
            illuminance:DNI_LUX,dni_w_m2:DNI_W2,hoy:12.0+i as f64/60.0}
    }).collect();
    let cat = SolarCatalog {grid:SkyGrid::build(&samples),samples};
    let expected = |p| {
        let beta = flare_core::triangle_angular_radius(p,[10.0,-0.02,-0.01],
            [10.0,0.02,-0.01],[10.0,0.0,0.02]).to_degrees();
        let limit = 0.266+2.0*beta + 1e-4_f64.to_degrees();
        let kept: Vec<_> = angles.iter().enumerate().filter_map(|(i,&a)|
            (a <= limit).then_some(i as u32)).collect();
        println!("beta={beta:.8} limit={limit:.8} kept={kept:?} rejected={}",angles.len()-kept.len());
        kept
    };
    let old = expected([-50.0,0.0,0.0]);
    let new = expected([0.0;3]);
    assert_eq!(old,vec![0,1]);
    assert_eq!(new,vec![0,1,2,3]);
    let backend = VulkanBackend::new().unwrap();
    let out = solve_with_sequence(&backend,scene,&[([0.0;3],[1.0,0.0,0.0],[1.0,0.0,0.0])],
        &cat,"legacy",false,1,false,None,Some(&[0,1])).unwrap();
    let mut actual: Vec<_> = out.gpu_cull.raw_events.unwrap().iter().map(|e| {
        assert_eq!(e.event.header[3],2);
        e.event.header[1]
    }).collect();
    actual.sort();
    println!("two-bounce raw={actual:?} stage3={}",out.counters.accepted);
    assert_eq!(actual,new);
    std::env::remove_var("FLARE_GPU_CULL_ALGO");
    std::env::remove_var("FLARE_GPU_CAPTURE_EVENTS");
}
