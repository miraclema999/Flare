//! Opt-in synthetic performance profile for Flare 1.12.1.
//! Run with FLARE_PERF_BENCH=1 FLARE_VULKAN_TEST=1 FLARE_SOLVE_PROFILE=1
//! and optional FLARE_PERF_SUNS / FLARE_PERF_DETECTORS / FLARE_FINE_MODE.

use flare_core::{
    Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange, SceneData,
    SkyGrid, SolarCatalog, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions,
};

fn enabled() -> bool {
    std::env::var_os("FLARE_PERF_BENCH").is_some()
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

fn board_scene() -> SceneData {
    // 53 quads (106 triangles) over a 40 x 40 m mirror board.
    let columns = 8_u32;
    let rows = 7_u32;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    let cell = 5.0_f32;
    for row in 0..rows {
        for column in 0..columns {
            let face = row * columns + column;
            if face >= 53 {
                continue;
            }
            let x0 = (column as f32) * cell - 20.0;
            let y0 = (row as f32) * cell - 17.5;
            let base = vertices.len() as u32;
            vertices.extend_from_slice(&[
                Vec3::new(x0, y0, 0.0),
                Vec3::new(x0 + cell, y0, 0.0),
                Vec3::new(x0 + cell, y0 + cell, 0.0),
                Vec3::new(x0, y0 + cell, 0.0),
            ]);
            triangles.extend_from_slice(&[
                [base, base + 1, base + 2],
                [base, base + 2, base + 3],
            ]);
            triangle_faces.extend_from_slice(&[face, face]);
            source_faces.extend_from_slice(&[[0, face], [0, face]]);
        }
    }
    let triangle_count = triangles.len() as u32;
    SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; triangle_count as usize],
        triangle_faces,
        source_faces,
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(0.5).expect("mirror")],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

fn detectors(count: usize) -> Vec<([f64; 3], [f64; 3])> {
    (0..count)
        .map(|index| {
            let column = (index % 34) as f64;
            let row = (index / 34) as f64;
            let x = -16.5 + column * 1.0;
            let y = -14.5 + row * 1.0;
            ([x, y, 2.0 + (row % 3.0) * 0.2], [0.0, 0.0, -1.0])
        })
        .collect()
}

fn catalog(count: usize) -> SolarCatalog {
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        let altitude = 8.0 + ((index * 7) % 50) as f64 * 0.9;
        let azimuth = ((index * 37) % 360) as f64;
        let altitude_radians = altitude.to_radians();
        let azimuth_radians = azimuth.to_radians();
        let direction = unit([
            azimuth_radians.sin() * altitude_radians.cos(),
            -azimuth_radians.cos() * altitude_radians.cos(),
            altitude_radians.sin(),
        ]);
        let day = 1 + (index / 1440) as u32;
        let minute = (index % 1440) as f64;
        samples.push(SolarSample {
            year: 2026,
            month: 6,
            day: day.min(30),
            hour: (minute / 60.0).floor() as u32,
            minute: minute % 60.0,
            altitude_degrees: altitude,
            azimuth_degrees: azimuth,
            direction,
            illuminance: 100_000.0,
            dni_w_m2: 100_000.0 / 94.0,
            hoy: index as f64 / 60.0,
        });
    }
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

#[test]
fn synthetic_stage_profile() {
    if !enabled() {
        return;
    }
    let detector_count = env_usize("FLARE_PERF_DETECTORS", 1020);
    let sun_count = env_usize("FLARE_PERF_SUNS", 2000);
    let chunk = env_usize("FLARE_PERF_CHUNK", 64);
    let fine_mode = env_usize("FLARE_FINE_MODE", 1) as u8;
    let summary_only = std::env::var_os("FLARE_PERF_SUMMARY").is_some();
    let backend = flare_vulkan::VulkanBackend::new().expect("Vulkan backend");
    let scene = board_scene();
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let detectors = detectors(detector_count);
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        &backend, &handle, &scene, &prepare_detectors, 16, 0,
        TraceOptions::default(), &|| false,
    )
    .expect("prepare");
    let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
        .map(|index| CullGroup {
            normal: prepared.group_normals[index],
            point: prepared.group_points[index],
        })
        .collect();
    let triangles: Vec<CullTriangle> = scene
        .triangles
        .iter()
        .map(|triangle| {
            let point = |slot: u32| {
                let vertex = scene.vertices[slot as usize];
                [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
            };
            CullTriangle { a: point(triangle[0]), b: point(triangle[1]), c: point(triangle[2]) }
        })
        .collect();
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis)| CullDetector { position: *position, axis: *axis })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis)| *axis).collect();
    let target_types = vec![0_u8; detectors.len()];
    let solar = catalog(sun_count);
    let suns: Vec<[f64; 3]> = solar.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = solar.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = solar.samples.iter().map(|sample| sample.dni_w_m2).collect();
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
        grid: &solar.grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &scene.triangle_faces,
        face_count: 53,
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: None,
        catalog: Some(&solar),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: chunk,
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend: 2,
        vram_budget_mb: 0,
        summary_only,
        disk_integration: false,
        fine_facet_mode: fine_mode,
        fine_facet_omega_ratio: 2.0,
        mixed_cull: false,
    };
    let started = std::time::Instant::now();
    let output = solve_glare(&backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    let elapsed = started.elapsed().as_secs_f64();
    let events = output.store.events.len();
    println!(
        "perf: detectors={} suns={} chunk={} fine={} summary={} elapsed={:.3}s \
         events={} candidates={} ingest={:.3} accept={:.3} cull={:.3} readback={:.3} \
         face_map={:?}",
        detector_count, sun_count, chunk, fine_mode, summary_only, elapsed,
        events, output.counters.candidates,
        output.timings.ingest_seconds, output.timings.accept_seconds,
        output.timings.cull_seconds, output.timings.readback_seconds,
        output.face_mode,
    );
    assert!(events > 0 || summary_only, "benchmark produced no events");
    backend.release_scene(&handle);
}
