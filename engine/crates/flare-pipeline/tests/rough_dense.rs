//! Dense rough-track regression: more detectors than one GGX reduce chunk with
//! the sparse filter disabled must still append every row inside its own
//! detector range.
//!
//! Reproduces the G15-07 finding: a mixed mirror + rough scene with 100
//! detectors and `FLARE_ROUGH_MIN_LV=0` / `FLARE_ROUGH_MIN_IRRAD=0` failed with
//! `rough_moment.range: ... rows outside the 64..100 detector range`, i.e. the
//! second `trace_rough` call replayed rows of the first chunk.
//!
//! Set `FLARE_VULKAN_TEST=1` to run it.

use flare_core::{
    Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange, RoughMaterial,
    SceneData, SolarCatalog, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{prepare_scene, solve_glare, SolveInput, SolveOptions, SolveRough};
use flare_vulkan::{build_rough_geometry, VulkanBackend};

const DNI_LUX: f64 = 100_000.0;
const DNI_W2: f64 = 100_000.0 / 94.0;

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

/// One horizontal 4 m pane (2 triangles, one face) as a rough GGX surface.
fn pane() -> (SceneData, Vec<Option<RoughMaterial>>) {
    let half = 2.0_f32;
    let vertices = vec![
        Vec3::new(-half, -half, 0.0),
        Vec3::new(half, -half, 0.0),
        Vec3::new(half, half, 0.0),
        Vec3::new(-half, half, 0.0),
    ];
    let scene = SceneData {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        triangle_materials: vec![1, 1],
        triangle_faces: vec![0, 1],
        source_faces: vec![[0, 0], [0, 0]],
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![
            Material::constant(0.5).expect("mirror"),
            Material::constant(0.0).expect("blocker"),
        ],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    };
    let rough = RoughMaterial::isotropic(0.9, 0.2, 0.1).expect("rough material");
    (scene, vec![None, Some(rough)])
}

/// 10 x 10 detectors at z = 2 m looking straight down at the pane.
fn detectors() -> Vec<([f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..10 {
        for column in 0..10 {
            let x = -1.5 + f64::from(column) * (3.0 / 9.0);
            let y = -1.5 + f64::from(row) * (3.0 / 9.0);
            out.push(([x, y, 2.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

fn catalog(sun: [f64; 3]) -> SolarCatalog {
    let samples = vec![SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: 40.0,
        azimuth_degrees: 0.0,
        direction: sun,
        illuminance: DNI_LUX,
        dni_w_m2: DNI_W2,
        hoy: 0.5,
    }];
    let grid = flare_core::SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

#[test]
fn dense_rough_rows_stay_inside_their_detector_chunk() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    // Keep every rough row: this reproduces the dense Pass C output that the
    // default (Lv >= 15) filter normally hides.
    std::env::set_var("FLARE_ROUGH_MIN_LV", "0");
    std::env::set_var("FLARE_ROUGH_MIN_IRRAD", "0");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let sun = {
        let elevation = 40.0_f64.to_radians();
        [elevation.cos(), 0.0, elevation.sin()]
    };
    let (scene, slots) = pane();
    let detectors = detectors();
    assert!(detectors.len() > 64, "the test needs two GGX detector chunks");
    let catalog = catalog(unit(sun));
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        &backend,
        &handle,
        &scene,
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
    let triangles: Vec<CullTriangle> = scene
        .triangles
        .iter()
        .map(|triangle| {
            let point = |slot: u32| {
                let value = scene.vertices[slot as usize];
                [f64::from(value.x), f64::from(value.y), f64::from(value.z)]
            };
            CullTriangle { a: point(triangle[0]), b: point(triangle[1]), c: point(triangle[2]) }
        })
        .collect();
    let patch_areas = vec![8.0_f64; triangles.len()];
    let (rough_tris, rough_mats, face_count, rough_faces) = build_rough_geometry(&scene, &slots);
    let solve_rough = SolveRough {
        triangles: &rough_tris,
        materials: &rough_mats,
        face_count,
        rough_face_count: rough_faces,
    };
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis)| CullDetector { position: *position, axis: *axis })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis)| *axis).collect();
    let target_types = vec![0_u8; detectors.len()];
    let triangle_faces: Vec<u32> = (0..triangles.len() as u32).collect();
    let input = SolveInput {
        detectors: &cull_detectors,
        groups: &groups,
        sequences: &prepared.sequences,
        group_triangles: &prepared.group_triangles,
        group_bounds: &[],
        triangles: &triangles,
        triangle_groups: &prepared.group_of_triangle,
        suns: &[unit(sun)],
        illuminances: &[DNI_LUX],
        dni_w_m2: &[DNI_W2],
        grid: &catalog.grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &triangle_faces,
        face_count: 0,
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: Some(&solve_rough),
        catalog: Some(&catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 8,
        trace: TraceOptions::default(),
        enable_ggx: true,
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output = solve_glare(&backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("dense rough solve");
    backend.release_scene(&handle);
    std::env::remove_var("FLARE_ROUGH_MIN_LV");
    std::env::remove_var("FLARE_ROUGH_MIN_IRRAD");
    let store = output.rough.expect("rough store");
    let mut populated = 0_usize;
    for detector in 0..detectors.len() as u32 {
        let (start, end) = store.range(detector);
        if start < end {
            populated += 1;
        }
    }
    println!(
        "dense rough: detectors={} rough_faces={} rows={} populated={}",
        detectors.len(),
        rough_faces,
        store.len(),
        populated
    );
    assert!(store.len() > 0, "the dense rough track produced no rows");
    assert_eq!(populated, detectors.len(), "some detectors lost their rows");
}
