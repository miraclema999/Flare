//! 1.12.1 correctness regressions for the Summary-only streaming path.
//!
//! The scene mirrors `sampling_recall`'s two-mirror chain so the reflected
//! ray has a positive elevation and produces a Shanghai S2 luminance
//! violation. Only detector 67 receives that event; detectors 0..64 are active
//! but see nothing, and detector 66 faces away and is skipped by the active
//! list. With a 64-detector chunk, detector 67 is a non-contiguous local slot
//! in the second chunk.
//!
//! Set `FLARE_VULKAN_TEST=1` to run it.

use flare_core::{
    annual_analysis_standard_strided, disability_scan_with_rough, Backend, CullDetector,
    CullGroup, CullTriangle, DisabilityParams, Instance, Material, MeshRange, SceneData, SkyGrid,
    SolarCatalog, SolarSample, TraceOptions, Vec3, DISABILITY_MODEL_CIE146, DISABILITY_PRESETS,
    WINDOW_TYPE,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions,
};
use flare_vulkan::VulkanBackend;

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

fn plane_scene() -> SceneData {
    let mirrors = [
        (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
        ),
        (
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 1.0, -1.0),
            Vec3::new(0.0, 1.0, 1.0),
        ),
    ];
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    for (plane, (center, normal, tangent)) in mirrors.into_iter().enumerate() {
        let normal = normal.normalized().expect("mirror normal");
        let tangent = tangent.normalized().expect("mirror tangent");
        let bitangent = normal.cross(tangent).normalized().expect("mirror bitangent");
        let corner = |u: f32, v: f32| {
            center.add(tangent.scale(6.0 * u)).add(bitangent.scale(6.0 * v))
        };
        let corners = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        let base = vertices.len() as u32;
        vertices.extend_from_slice(&corners);
        triangles.extend_from_slice(&[[base, base + 1, base + 2], [base, base + 2, base + 3]]);
        triangle_faces.extend_from_slice(&[(2 * plane) as u32, (2 * plane + 1) as u32]);
    }
    let triangle_count = triangles.len() as u32;
    SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; triangle_count as usize],
        triangle_faces,
        source_faces: (0..triangle_count).map(|face| [0, face]).collect(),
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(1.0).expect("mirror")],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

fn catalog() -> SolarCatalog {
    let samples = vec![SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: 90.0,
        azimuth_degrees: 0.0,
        direction: [0.0, 0.0, 1.0],
        illuminance: 100_000.0,
        dni_w_m2: 100_000.0 / 94.0,
        hoy: 0.0,
    }];
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

#[test]
fn summary_s2_worst_maps_global_detector_and_keeps_no_event_rows() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = plane_scene();
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let detectors: Vec<([f64; 3], [f64; 3])> = (0..68)
        .map(|index| {
            if index == 67 {
                ([-10.0, 0.0, 0.0], [1.0, 0.0, 0.0])
            } else if index == 66 {
                // Faces away from every mirror: excluded from the active list.
                ([-10.0, 0.0, 0.0], [-1.0, 0.0, 0.0])
            } else {
                // Active in the hemisphere prefilter, but these rays miss both
                // mirrors and therefore produce no events.
                ([-10.0, 1000.0 + index as f64 * 0.1, 0.0], [1.0, 0.0, 0.0])
            }
        })
        .collect();
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        &backend, &handle, &scene, &prepare_detectors, 64, 0,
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
    let target_types = vec![WINDOW_TYPE; detectors.len()];
    let solar = catalog();
    let suns: Vec<[f64; 3]> = solar.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = solar.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = solar.samples.iter().map(|sample| sample.dni_w_m2).collect();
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
        grid: &solar.grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &triangle_faces,
        face_count: triangles.len(),
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: None,
        catalog: Some(&solar),
    };
    let options = |summary_only: bool| SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 64,
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let full = solve_glare(
        &backend, &handle, &input, &options(false), &|| false, &|_, _| {},
    )
    .expect("full solve");
    let summary = solve_glare(
        &backend, &handle, &input, &options(true), &|| false, &|_, _| {},
    )
    .expect("summary solve");
    assert!(full.store.events.len() > 0, "scene produced no events");
    assert!(full.store.s2_evidence.available);
    let groups: Vec<u32> = (0..detectors.len() as u32).collect();
    let types = vec![WINDOW_TYPE; detectors.len()];
    let (_, extras) = annual_analysis_standard_strided(
        &full.store,
        &solar,
        &groups,
        &types,
        flare_core::STANDARD_CN_SHANGHAI,
        false,
        1,
    )
    .expect("S2 extras");
    let summary = summary.summary.expect("summary store");
    assert!(summary.receiver_projection_available);
    assert!(!full.store.events.receiver_cosine.is_empty());
    for detector in 0..detectors.len() {
        let row = summary.s2_rows[detector];
        assert_eq!(row.time_fail, extras.s2_time_fail[detector],
            "detector {detector} time_fail");
        assert_eq!(row.luminance_fail, extras.s2_luminance_fail[detector],
            "detector {detector} luminance_fail");
        assert_eq!(row.pass, extras.s2_pass[detector],
            "detector {detector} pass");
        assert_eq!(row.evidence_available, extras.s2_evidence_available,
            "detector {detector} evidence availability");
        assert_eq!(row.worst_luminance, extras.s2_worst_luminance[detector],
            "detector {detector} worst event");
    }
    let worst = summary.s2_rows[67].worst_luminance.expect("detector 67 worst event");
    assert_eq!(worst.detector, 67);
    assert_eq!(summary.s2_rows[66].pass, 1,
        "skipped detectors must keep the no-event S2 pass");
    assert_eq!(summary.s2_rows[66].evidence_available, true);
    assert!(summary.s2_rows[0].worst_luminance.is_none());
    assert!(summary.s2_rows[66].worst_luminance.is_none());

    // Scheme A: empty receiver_normals_ materializes each detector's axis.
    // Compare against explicit axes (same input) and a tilted normal.
    let default_params = DisabilityParams::default();
    let full_scan = disability_scan_with_rough(
        &full.store, &solar, &default_params, None, false,
    )
    .expect("default disability scan");
    let preset = DISABILITY_PRESETS
        .iter()
        .position(|preset| preset.matches(DISABILITY_MODEL_CIE146, &default_params))
        .expect("default preset");
    let summary_projection = summary.disability_by_preset[preset][67]
        .peak_projected_irradiance;
    let full_projection = full_scan.detectors[67].peak_projected_irradiance;
    assert!(full_projection > 0.0, "expected a projected signal on detector 67");
    assert!((full_projection - summary_projection).abs() <= 1.0e-6,
        "Full {full_projection} vs Summary {summary_projection} projection");
    let axes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis)| *axis).collect();
    let explicit_input = SolveInput { receiver_normals: &axes, ..input };
    let explicit = solve_glare(
        &backend, &handle, &explicit_input, &options(false), &|| false, &|_, _| {},
    )
    .expect("explicit axes solve");
    assert_eq!(explicit.store.events.receiver_cosine, full.store.events.receiver_cosine,
        "explicit same-axis normals must match the axis fallback");
    let tilted: Vec<[f64; 3]> = vec![[0.0, 1.0, 0.0]; detectors.len()];
    let tilted_input = SolveInput { receiver_normals: &tilted, ..input };
    let tilted_solve = solve_glare(
        &backend, &handle, &tilted_input, &options(false), &|| false, &|_, _| {},
    )
    .expect("tilted normals solve");
    assert_ne!(tilted_solve.store.events.receiver_cosine, full.store.events.receiver_cosine);
    let tilted_scan = disability_scan_with_rough(
        &tilted_solve.store, &solar, &default_params, None, false,
    )
    .expect("tilted disability scan");
    assert_ne!(tilted_scan.detectors[67].peak_projected_irradiance, full_projection);
    assert_eq!(full_scan.detectors[67].peak_irradiance,
        tilted_scan.detectors[67].peak_irradiance,
        "receiver normal must not change directional irradiance");
    backend.release_scene(&handle);
}
