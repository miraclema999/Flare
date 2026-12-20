//! 1.7.3 G173-01/G173-02 end-to-end gates: the solve must fill the geometry
//! side table for full stores, a 2-bounce path must be reported exactly, a
//! downward-looking detector must produce negative elevations, and stride 1
//! readers must match the legacy readers.
//!
//! Set `FLARE_VULKAN_TEST=1` to run.

use flare_core::{
    annual_analysis_standard, annual_analysis_standard_strided, disability_scan_model,
    disability_scan_model_strided, detector_geometry_metrics, generate, Backend,
    CullDetector, CullGroup, CullTriangle, DisabilityParams, EventStore, Instance, Material,
    MeshRange, SceneData, SkyGrid, SolarCatalog, SolarOptions, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions,
};
use flare_vulkan::VulkanBackend;

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = (value[0] * value[0] + value[1] * value[1]
        + value[2] * value[2]).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

fn catalog(direction: [f64; 3]) -> SolarCatalog {
    // A few well-separated suns populate the sky grid; only `direction` can
    // align with the detector's mirror ray, so it is the only event source.
    let directions = [
        direction,
        unit([0.0, 0.0, 1.0]),
        unit([0.5, 0.0, 0.866]),
        unit([-0.5, 0.0, 0.866]),
    ];
    let samples: Vec<SolarSample> = directions
        .iter()
        .enumerate()
        .map(|(index, direction)| SolarSample {
            year: 2026,
            month: 6,
            day: 21,
            hour: 12,
            minute: 0.0,
            altitude_degrees: direction[2].clamp(-1.0, 1.0).asin().to_degrees(),
            azimuth_degrees: direction[0]
                .atan2(-direction[1])
                .to_degrees()
                .rem_euclid(360.0),
            direction: *direction,
            illuminance: 100_000.0,
            dni_w_m2: 100_000.0 / 94.0,
            hoy: 0.5 + index as f64 * 0.01,
        })
        .collect();
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

fn quad_floor() -> Vec<Vec3> {
    vec![
        Vec3::new(-10.0, -10.0, 0.0),
        Vec3::new(10.0, -10.0, 0.0),
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(-10.0, 10.0, 0.0),
    ]
}

fn quad_wall_x0() -> Vec<Vec3> {
    vec![
        Vec3::new(0.0, -10.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, 10.0, 10.0),
        Vec3::new(0.0, -10.0, 10.0),
    ]
}

struct Solved {
    store: EventStore,
    floor_group: u32,
}

fn solve(
    backend: &VulkanBackend,
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    detector: ([f64; 3], [f64; 3]),
    catalog: &SolarCatalog,
    max_bounces: u32,
) -> Solved {
    let triangle_count = triangles.len();
    let scene = SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; triangle_count],
        triangle_faces: (0..triangle_count as u32).collect(),
        source_faces: (0..triangle_count as u32).map(|face| [0, face]).collect(),
        mesh_ranges: vec![MeshRange {
            first_triangle: 0,
            triangle_count: triangle_count as u32,
        }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(0.9).expect("mirror")],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    };
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let prepared = prepare_scene(
        backend, &handle, &scene, &[(detector.0, detector.1, 0)], 16, 0,
        TraceOptions::default(), &|| false,
    )
    .expect("prepare");
    let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
        .map(|index| CullGroup {
            normal: prepared.group_normals[index],
            point: prepared.group_points[index],
        })
        .collect();
    let cull_triangles: Vec<CullTriangle> = scene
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
    let patch_areas = compute_coplanar_patch_areas(
        &cull_triangles, &prepared.group_of_triangle);
    let suns: Vec<[f64; 3]> =
        catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> =
        catalog.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> =
        catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
    let detectors = vec![CullDetector { position: detector.0, axis: detector.1 }];
    let eyes = vec![detector.1];
    let target_types = vec![0_u8];
    let triangle_faces: Vec<u32> = (0..triangle_count as u32).collect();
    let input = SolveInput {
        detectors: &detectors,
        groups: &groups,
        sequences: &prepared.sequences,
        group_triangles: &prepared.group_triangles,
        group_bounds: &[],
        triangles: &cull_triangles,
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
        retain_candidates: 0,
        chunk_detectors: 8,
        trace: TraceOptions { max_bounces, min_throughput: 0.0, batch_rays: 500_000 },
        enable_ggx: false,
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    let floor_group = prepared.group_of_triangle[0];
    backend.release_scene(&handle);
    Solved { store: output.store, floor_group }
}

#[test]
fn solve_fills_geometry_and_reports_the_two_bounce_path() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("vulkan");
    // Detector -> floor -> +X wall -> sun: exactly two bounces.
    let sun = unit([0.4, -0.3, 0.5]);
    let view = unit([-0.4, -0.3, -0.5]);
    let mut vertices = quad_floor();
    vertices.extend(quad_wall_x0());
    let triangles = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
    let solved = solve(
        &backend, vertices, triangles, ([2.0, 0.0, 2.0], view),
        &catalog(sun), 3);
    let events = &solved.store.events;
    assert!(!events.is_empty(), "the two-bounce path must be accepted");
    assert_eq!(events.geom.len(), events.len(), "geometry coverage must be 100%");
    let two_bounce: Vec<_> = events
        .geom
        .iter()
        .filter(|meta| meta.bounce_count() >= 2)
        .collect();
    assert!(!two_bounce.is_empty(), "expected a 2-bounce event");
    for meta in &two_bounce {
        assert_eq!(meta.bounce_count(), 2);
        assert_eq!(meta.patch_group_id(), solved.floor_group);
        // Detector at z=2 looking down 45 deg -> 2 / (1/sqrt 2) m.
        assert!((meta.first_hit_dist_m - 2.0 * 2.0_f32.sqrt()).abs() < 1.0e-3,
            "first hit distance {}", meta.first_hit_dist_m);
        assert!((meta.theta_elev_deg + 45.0).abs() < 0.2,
            "elevation {}", meta.theta_elev_deg);
    }
    let metrics = detector_geometry_metrics(
        &solved.store, &catalog(sun), &[0], 1).expect("metrics");
    assert_eq!(metrics[0].event_count, events.len() as u64);
    assert!(metrics[0].two_bounce_event_count > 0);
    assert!(metrics[0].max_n_panels >= 1);
}

#[test]
fn downward_view_reports_negative_elevation() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("vulkan");
    let sun = unit([0.0, -0.866, 0.5]);
    let view = unit([0.0, -0.866, -0.5]);
    let solved = solve(
        &backend,
        quad_floor(),
        vec![[0, 1, 2], [0, 2, 3]],
        ([2.0, 0.0, 2.0], view),
        &catalog(sun),
        1,
    );
    let events = &solved.store.events;
    assert!(!events.is_empty(), "the downward reflection must be accepted");
    assert!(events.geom.iter().all(|meta| meta.bounce_count() == 1));
    assert!(events.geom.iter().all(|meta| meta.theta_elev_deg < 0.0));
    let metrics = detector_geometry_metrics(
        &solved.store, &catalog(sun), &[0], 1).expect("metrics");
    assert_eq!(metrics[0].event_count, events.len() as u64);
    assert!(metrics[0].neg_elev_event_count > 0);
    assert!(metrics[0].min_theta_elev_deg < 0.0);
    assert!((metrics[0].min_theta_view_deg - 0.0).abs() < 1.0e-4);
}

#[test]
fn one_minute_catalog_with_stride_5_matches_a_five_minute_solve() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("vulkan");
    let catalog_for = |step: f64| {
        generate(&SolarOptions {
            year: 2026,
            latitude: 32.0,
            longitude: 113.0,
            timezone: 8.0,
            months: vec![6],
            days: vec![21],
            hours: (10..=14).collect(),
            min_altitude: 10.0,
            time_step_minutes: Some(step),
            ..SolarOptions::default()
        })
        .expect("catalog")
    };
    let one_catalog = catalog_for(1.0);
    let five_catalog = catalog_for(5.0);
    let detectors: Vec<([f64; 3], [f64; 3])> = vec![
        ([-1.0, -1.0, 2.0], [0.0, 0.0, -1.0]),
        ([-1.0, 1.0, 2.0], [0.0, 0.0, -1.0]),
        ([1.0, -1.0, 2.0], [0.0, 0.0, -1.0]),
        ([1.0, 1.0, 2.0], [0.0, 0.0, -1.0]),
    ];
    let vertices = vec![
        Vec3::new(-8.0, -8.0, 0.0),
        Vec3::new(8.0, -8.0, 0.0),
        Vec3::new(8.0, 8.0, 0.0),
        Vec3::new(-8.0, 8.0, 0.0),
    ];
    let triangles = vec![[0, 1, 2], [0, 2, 3]];
    // One solve per catalog; both use the same board and detectors.
    let solve_with = |catalog: &SolarCatalog| {
        let backend = &backend;
        let mut vertices = vertices.clone();
        let mut triangles = triangles.clone();
        let scene = SceneData {
            vertices: std::mem::take(&mut vertices),
            triangles: std::mem::take(&mut triangles),
            triangle_materials: vec![0; 2],
            triangle_faces: vec![0, 1],
            source_faces: vec![[0, 0], [0, 0]],
            mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
            face_offsets: vec![0],
            instances: vec![Instance::identity(0)],
            materials: vec![Material::constant(0.5).expect("mirror")],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        };
        let handle = backend.commit_scene(scene.clone()).expect("scene");
        let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
            .iter()
            .enumerate()
            .map(|(index, (position, axis))| (*position, *axis, index as u32))
            .collect();
        let prepared = prepare_scene(
            backend, &handle, &scene, &prepare_detectors, 16, 0,
            TraceOptions::default(), &|| false,
        )
        .expect("prepare");
        let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
            .map(|index| CullGroup {
                normal: prepared.group_normals[index],
                point: prepared.group_points[index],
            })
            .collect();
        let cull_triangles: Vec<CullTriangle> = scene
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
        let patch_areas = compute_coplanar_patch_areas(
            &cull_triangles, &prepared.group_of_triangle);
        let suns: Vec<[f64; 3]> =
            catalog.samples.iter().map(|sample| sample.direction).collect();
        let illuminances: Vec<f64> =
            catalog.samples.iter().map(|sample| sample.illuminance).collect();
        let dni: Vec<f64> =
            catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
        let cull_detectors: Vec<CullDetector> = detectors
            .iter()
            .map(|(position, axis)| CullDetector { position: *position, axis: *axis })
            .collect();
        let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis)| *axis).collect();
        let target_types = vec![0_u8; detectors.len()];
        let triangle_faces: Vec<u32> = (0..2).collect();
        let input = SolveInput {
            detectors: &cull_detectors,
            groups: &groups,
            sequences: &prepared.sequences,
            group_triangles: &prepared.group_triangles,
            group_bounds: &[],
            triangles: &cull_triangles,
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
        let step_minutes = (catalog.samples[1].hoy
            - catalog.samples[0].hoy) * 60.0;
        let options = SolveOptions {
            solar_disk_degrees: 0.266,
            time_step_minutes: step_minutes,
            max_distance: 0.0,
            retain_candidates: 0,
            chunk_detectors: 32,
            trace: TraceOptions::default(),
            enable_ggx: false,
            cull_backend: 1,
            vram_budget_mb: 0,
            summary_only: false,
            disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
        };
        let output = solve_glare(
            backend, &handle, &input, &options, &|| false, &|_, _| {})
            .expect("solve");
        backend.release_scene(&handle);
        output.store
    };
    let one_store = solve_with(&one_catalog);
    let five_store = solve_with(&five_catalog);
    let groups: Vec<u32> = (0..detectors.len() as u32).collect();
    let types = vec![0_u8; detectors.len()];
    for standard in [0_u8, 1, 2, 3] {
        let (five, five_extras) = annual_analysis_standard(
            &five_store, &five_catalog, &groups, &types, standard, true)
            .expect("5-min annual");
        let (one, one_extras) = annual_analysis_standard_strided(
            &one_store, &one_catalog, &groups, &types, standard, true, 5)
            .expect("1-min+stride annual");
        for detector in 0..detectors.len() {
            assert!((five.detectors[detector].total_minutes
                - one.detectors[detector].total_minutes).abs() < 1.0e-6);
            assert!((five.detectors[detector].slight_minutes
                - one.detectors[detector].slight_minutes).abs() < 1.0e-6);
            assert!((five.detectors[detector].strong_minutes
                - one.detectors[detector].strong_minutes).abs() < 1.0e-6);
            assert!((five.detectors[detector].rule_qualified_minutes
                - one.detectors[detector].rule_qualified_minutes).abs() < 1.0e-6);
        }
        for group in 0..groups.len() {
            assert!((five_extras.max_daily_minutes[group]
                - one_extras.max_daily_minutes[group]).abs() < 1.0e-6);
            assert!((five_extras.annual_hours[group]
                - one_extras.annual_hours[group]).abs() < 1.0e-6);
        }
    }
    let params = DisabilityParams::default();
    for model in [0_u32, 1] {
        let five = disability_scan_model(
            &five_store, &five_catalog, &params, model, false).expect("5-min scan");
        let one = disability_scan_model_strided(
            &one_store, &one_catalog, &params, model, false, 5)
            .expect("1-min+stride scan");
        for detector in 0..detectors.len() {
            assert!((five.detectors[detector].max_lv
                - one.detectors[detector].max_lv).abs() < 1.0e-6);
            assert!((five.detectors[detector].exceeded_minutes
                - one.detectors[detector].exceeded_minutes).abs() < 1.0e-6);
            assert!((five.detectors[detector].max_daily_exceeded_minutes
                - one.detectors[detector].max_daily_exceeded_minutes).abs() < 1.0e-6);
        }
    }
}

#[test]
fn stride_one_matches_the_legacy_readers_bit_for_bit() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("vulkan");
    let sun = unit([0.4, -0.3, 0.5]);
    let view = unit([-0.4, -0.3, -0.5]);
    let mut vertices = quad_floor();
    vertices.extend(quad_wall_x0());
    let triangles = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
    let solved = solve(
        &backend, vertices, triangles, ([2.0, 0.0, 2.0], view),
        &catalog(sun), 3);
    let catalog = catalog(sun);
    let groups = [0_u32];
    let types = [0_u8];
    for standard in [0_u8, 1, 2, 3] {
        let (legacy, legacy_extras) = annual_analysis_standard(
            &solved.store, &catalog, &groups, &types, standard, true)
            .expect("legacy annual");
        let (strided, strided_extras) = annual_analysis_standard_strided(
            &solved.store, &catalog, &groups, &types, standard, true, 1)
            .expect("strided annual");
        assert_eq!(legacy.detectors[0].total_minutes,
            strided.detectors[0].total_minutes);
        assert_eq!(legacy.detectors[0].max_b, strided.detectors[0].max_b);
        assert_eq!(legacy.detectors[0].slight_minutes,
            strided.detectors[0].slight_minutes);
        assert_eq!(legacy.detectors[0].strong_minutes,
            strided.detectors[0].strong_minutes);
        assert_eq!(legacy.targets[0].over30_count, strided.targets[0].over30_count);
        assert_eq!(legacy.targets[0].max_continuous_minutes,
            strided.targets[0].max_continuous_minutes);
        assert_eq!(legacy_extras.max_daily_minutes[0],
            strided_extras.max_daily_minutes[0]);
        assert_eq!(legacy_extras.annual_hours[0], strided_extras.annual_hours[0]);
        assert_eq!(legacy.event_count, strided.event_count);
    }
    let params = DisabilityParams::default();
    for model in [0_u32, 1] {
        let legacy = disability_scan_model(
            &solved.store, &catalog, &params, model, false)
            .expect("legacy scan");
        let strided = disability_scan_model_strided(
            &solved.store, &catalog, &params, model, false, 1)
            .expect("strided scan");
        assert_eq!(legacy.detectors[0].max_lv.to_bits(),
            strided.detectors[0].max_lv.to_bits());
        assert_eq!(legacy.detectors[0].max_ti.to_bits(),
            strided.detectors[0].max_ti.to_bits());
        assert_eq!(legacy.detectors[0].exceeded_minutes.to_bits(),
            strided.detectors[0].exceeded_minutes.to_bits());
        assert_eq!(legacy.detectors[0].max_daily_exceeded_minutes.to_bits(),
            strided.detectors[0].max_daily_exceeded_minutes.to_bits());
    }
}
