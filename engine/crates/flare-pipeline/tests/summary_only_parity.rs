//! 1.6.0 G16-02/G16-03 (engine level): `summary_only` must reproduce the full
//! store readers row by row.
//!
//! One horizontal mirror board (plus an optional rough pane for the GGX case),
//! 80 detectors looking down and 24 suns. The same scene is solved twice:
//! `summary_only = false` (EventStore + the ordinary Annual / Disability
//! readers) and `summary_only = true` (O(D) streaming). Every per-detector
//! Annual and Disability figure must match exactly.
//!
//! Set `FLARE_VULKAN_TEST=1` to run it.

use flare_core::{
    annual_analysis_grouped, annual_analysis_standard_strided, apply_exemptions,
    detector_geometry_metrics, disability_scan_with_rough,
    disability_scan_with_rough_model_strided, shadow_candidates_model, Backend, CullDetector,
    CullGroup, CullTriangle, DetectorDisability, DetectorGeomMetrics, DisabilityParams, Instance,
    Material, MeshRange, RoughMaterial, SceneData, SkyGrid, SolarCatalog, SolarSample,
    S2WorstEvent, SummaryAnnualRow, TraceOptions, Vec3, DISABILITY_PRESETS,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, sun_visibility, SolveInput,
    SolveOptions, SolveRough,
};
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

fn board() -> (SceneData, Vec<Option<RoughMaterial>>) {
    let half = 8.0_f32;
    let vertices = vec![
        Vec3::new(-half, -half, 0.0),
        Vec3::new(half, -half, 0.0),
        Vec3::new(half, half, 0.0),
        Vec3::new(-half, half, 0.0),
    ];
    let scene = SceneData {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        triangle_materials: vec![0, 0],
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
    (scene, vec![None])
}

/// The same board with face 1 as a rough pane.
fn rough_board() -> (SceneData, Vec<Option<RoughMaterial>>) {
    let (mut scene, _) = board();
    scene.triangle_materials = vec![0, 1];
    let material = RoughMaterial::isotropic(0.9, 0.2, 0.1).expect("rough");
    (scene, vec![None, Some(material)])
}

fn detectors() -> Vec<([f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for row in 0..8 {
        for column in 0..10 {
            let x = -3.15 + f64::from(column) * 0.7;
            let y = -2.45 + f64::from(row) * 0.7;
            out.push(([x, y, 2.0], [0.0, 0.0, -1.0]));
        }
    }
    out
}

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

#[derive(Default)]
struct Rows {
    total_minutes: Vec<f64>,
    max_b: Vec<f32>,
    over30: Vec<u32>,
    max_lv: Vec<f64>,
    max_ti: Vec<f64>,
    peak_irradiance: Vec<f64>,
    exceeded_minutes: Vec<f64>,
    summary_events: u64,
    geometry_rows: usize,
    geom: Vec<DetectorGeomMetrics>,
    annual_by_std: Vec<Vec<SummaryAnnualRow>>,
    disability: Vec<Vec<DetectorDisability>>,
    wall_seconds: f64,
    face_severity: Vec<u8>,
    face_count: usize,
    face_mode: u8,
    face_skipped: bool,
    rough_rows: u64,
    rough_face_count: usize,
    rough_triangles: usize,
    fine_fill: u64,
    fine_fill_sum: f64,
    s2_time_fail: Vec<u8>,
    s2_luminance_fail: Vec<u8>,
    s2_pass: Vec<u8>,
    s2_peak_applicable: Vec<f32>,
    s2_peak_violation: Vec<f32>,
    s2_worst_luminance: Vec<Option<S2WorstEvent>>,
    s2_evidence_available: Vec<bool>,
}

#[allow(clippy::too_many_arguments)]
fn solve(
    backend: &VulkanBackend,
    scene: SceneData,
    slots: &[Option<RoughMaterial>],
    detectors: &[([f64; 3], [f64; 3])],
    target_types: &[u8],
    catalog: &SolarCatalog,
    enable_ggx: bool,
    summary_only: bool,
) -> Rows {
    solve_with_face_count(
        backend, scene, slots, detectors, target_types, catalog, enable_ggx, summary_only, 0,
    )
}

#[allow(clippy::too_many_arguments)]
fn solve_with_face_count(
    backend: &VulkanBackend,
    scene: SceneData,
    slots: &[Option<RoughMaterial>],
    detectors: &[([f64; 3], [f64; 3])],
    target_types: &[u8],
    catalog: &SolarCatalog,
    enable_ggx: bool,
    summary_only: bool,
    face_count: usize,
) -> Rows {
    solve_with_face_count_fine(
        backend, scene, slots, detectors, target_types, catalog, enable_ggx, summary_only,
        face_count, 0,
    )
}

#[allow(clippy::too_many_arguments)]
fn solve_with_face_count_fine(
    backend: &VulkanBackend,
    scene: SceneData,
    slots: &[Option<RoughMaterial>],
    detectors: &[([f64; 3], [f64; 3])],
    target_types: &[u8],
    catalog: &SolarCatalog,
    enable_ggx: bool,
    summary_only: bool,
    face_count: usize,
    fine_facet_mode: u8,
) -> Rows {
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        backend,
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
                let vertex = scene.vertices[slot as usize];
                [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
            };
            CullTriangle { a: point(triangle[0]), b: point(triangle[1]), c: point(triangle[2]) }
        })
        .collect();
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let (rough_tris, rough_mats, rough_face_count, rough_faces) =
        build_rough_geometry(&scene, slots);
    let solve_rough = SolveRough {
        triangles: &rough_tris,
        materials: &rough_mats,
        face_count: rough_face_count,
        rough_face_count: rough_faces,
    };
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis)| CullDetector { position: *position, axis: *axis })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis)| *axis).collect();
    let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> = catalog.samples.iter().map(|sample| sample.illuminance).collect();
    let dni: Vec<f64> = catalog.samples.iter().map(|sample| sample.dni_w_m2).collect();
    let triangle_faces: Vec<u32> = if face_count == 0 {
        (0..triangles.len() as u32).collect()
    } else {
        (0..triangles.len()).map(|index| {
            scene.source_faces.get(index).map(|[mesh, face]| {
                scene.face_offsets.get(*mesh as usize).copied().unwrap_or(0) + *face
            }).unwrap_or(index as u32)
        }).collect()
    };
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
        face_count,
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: if rough_tris.is_empty() { None } else { Some(&solve_rough) },
        catalog: Some(catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 32,
        trace: TraceOptions::default(),
        enable_ggx,
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only,
        disk_integration: false,
        fine_facet_mode,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let started = std::time::Instant::now();
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    let wall_seconds = started.elapsed().as_secs_f64();
    let params = DisabilityParams::default();
    let positions: Vec<[f64; 3]> = detectors.iter().map(|(position, _)| *position).collect();
    let mut rows = if let Some(summary) = output.summary.as_ref() {
        Rows {
            total_minutes: summary.annual_total_minutes.clone(),
            max_b: summary.annual_max_b.clone(),
            over30: summary.annual_over30_days.clone(),
            max_lv: summary.dg_max_lv.clone(),
            max_ti: summary.dg_max_ti.clone(),
            peak_irradiance: summary.dg_peak_irradiance.clone(),
            exceeded_minutes: summary.dg_exceeded_minutes.clone(),
            summary_events: summary.total_specular_events,
            geometry_rows: summary.geom_rows.len(),
            geom: summary.geom_rows.clone(),
            annual_by_std: summary.annual_by_std.clone(),
            disability: summary.disability_by_preset.clone(),
            wall_seconds,
            s2_time_fail: summary.s2_rows.iter().map(|row| row.time_fail).collect(),
            s2_luminance_fail: summary.s2_rows.iter()
                .map(|row| row.luminance_fail).collect(),
            s2_pass: summary.s2_rows.iter().map(|row| row.pass).collect(),
            s2_peak_applicable: summary.s2_rows.iter()
                .map(|row| row.peak_b_applicable).collect(),
            s2_peak_violation: summary.s2_rows.iter()
                .map(|row| row.peak_b_violation).collect(),
            s2_worst_luminance: summary.s2_rows.iter()
                .map(|row| row.worst_luminance).collect(),
            s2_evidence_available: summary.s2_rows.iter()
                .map(|row| row.evidence_available).collect(),
            ..Rows::default()
        }
    } else {
        let groups: Vec<u32> = (0..detectors.len() as u32).collect();
        let types = target_types.to_vec();
        let analysis = annual_analysis_grouped(
            &output.store, catalog, &groups, &types, false).expect("annual");
        let scan = disability_scan_with_rough(
            &output.store, catalog, &params, output.rough.as_ref(), false).expect("scan");
        let geom = detector_geometry_metrics(&output.store, catalog, &types, 1)
            .expect("geometry");
        let mut annual_by_std = Vec::new();
        let mut s2_time_fail = Vec::new();
        let mut s2_luminance_fail = Vec::new();
        let mut s2_pass = Vec::new();
        let mut s2_peak_applicable = Vec::new();
        let mut s2_peak_violation = Vec::new();
        let mut s2_worst_luminance = Vec::new();
        let mut s2_evidence_available = Vec::new();
        for standard in 0..4u8 {
            let (analysis, extras) = annual_analysis_standard_strided(
                &output.store, catalog, &groups, &types, standard, false, 1)
                .expect("standard annual");
            if standard == 2 {
                s2_time_fail = extras.s2_time_fail.clone();
                s2_luminance_fail = extras.s2_luminance_fail.clone();
                s2_pass = extras.s2_pass.clone();
                s2_peak_applicable = extras.s2_peak_b_applicable.clone();
                s2_peak_violation = extras.s2_peak_b_violation.clone();
                s2_worst_luminance = extras.s2_worst_luminance.clone();
                s2_evidence_available = vec![extras.s2_evidence_available; detectors.len()];
            }
            annual_by_std.push(
                (0..detectors.len())
                    .map(|local| {
                        let detector = &analysis.detectors[local];
                        let target = analysis.targets.get(local);
                        SummaryAnnualRow {
                            event_count: geom[local].event_count,
                            total_minutes: detector.total_minutes,
                            slight_minutes: detector.slight_minutes,
                            strong_minutes: detector.strong_minutes,
                            rule_qualified_minutes: detector.rule_qualified_minutes,
                            max_b: detector.max_b,
                            over30_days: target.map_or(0, |row| row.over30_count),
                            max_continuous_minutes: target
                                .map_or(0.0, |row| row.max_continuous_minutes),
                            prohibited: target.map_or(0, |row| u8::from(row.prohibited)),
                            max_daily_minutes: extras
                                .max_daily_minutes
                                .get(local)
                                .copied()
                                .unwrap_or(0.0),
                            annual_hours: extras
                                .annual_hours
                                .get(local)
                                .copied()
                                .unwrap_or(0.0),
                        }
                    })
                    .collect(),
            );
        }
        let mut disability = Vec::new();
        for preset in DISABILITY_PRESETS {
            let params = preset.params();
            let mut scan = disability_scan_with_rough_model_strided(
                &output.store,
                catalog,
                &params,
                output.rough.as_ref(),
                preset.model,
                true,
                1,
            )
            .expect("preset scan");
            if preset.exempt_direct_sun {
                let candidates = shadow_candidates_model(
                    &scan, catalog, &eyes, &params, preset.model);
                if !candidates.is_empty() {
                    let visible = sun_visibility(
                        backend,
                        &handle,
                        catalog,
                        &positions,
                        &candidates,
                        options.trace,
                    )
                    .expect("sun visibility");
                    let catalog_minutes = scan.catalog_minutes;
                    apply_exemptions(
                        &mut scan,
                        &candidates,
                        &visible,
                        output.store.time_step_minutes,
                        catalog_minutes,
                    );
                }
            }
            disability.push(scan.detectors.clone());
        }
        Rows {
            total_minutes: analysis.detectors.iter().map(|row| row.total_minutes).collect(),
            max_b: analysis.detectors.iter().map(|row| row.max_b).collect(),
            over30: analysis.targets.iter().map(|row| row.over30_count).collect(),
            max_lv: scan.detectors.iter().map(|row| row.max_lv).collect(),
            max_ti: scan.detectors.iter().map(|row| row.max_ti).collect(),
            peak_irradiance: scan.detectors.iter().map(|row| row.peak_irradiance).collect(),
            exceeded_minutes: scan.detectors.iter().map(|row| row.exceeded_minutes).collect(),
            summary_events: output.store.events.len() as u64,
            geometry_rows: output.store.events.geom.len(),
            geom,
            annual_by_std,
            disability,
            wall_seconds,
            s2_time_fail,
            s2_luminance_fail,
            s2_pass,
            s2_peak_applicable,
            s2_peak_violation,
            s2_worst_luminance,
            s2_evidence_available,
            ..Rows::default()
        }
    };
    rows.rough_rows = output.summary.as_ref().map_or_else(
        || output.rough.as_ref().map_or(0, |store| store.len() as u64),
        |summary| summary.total_rough_rows,
    );
    rows.face_severity = output.face_severity;
    rows.face_count = output.face_count;
    rows.face_mode = output.face_mode;
    rows.face_skipped = output.face_severity_skipped;
    rows.rough_face_count = output.rough_face_count;
    rows.rough_triangles = output.rough_triangles;
    rows.fine_fill = output.counters.fine_fill;
    rows.fine_fill_sum = output.counters.fine_fill_sum;
    backend.release_scene(&handle);
    rows
}

fn same_f64(first: f64, second: f64) -> bool {
    (first.is_nan() && second.is_nan())
        || (first - second).abs() <= 1.0e-6
}

fn same_f32(first: f32, second: f32) -> bool {
    (first.is_nan() && second.is_nan())
        || (first - second).abs() <= 1.0e-6
}

fn compare(full: &Rows, summary: &Rows, label: &str) {
    // Full stores carry one geometry row per event; the streaming summary
    // carries one aggregate row per detector.
    assert_eq!(full.geometry_rows, full.summary_events as usize,
        "{label}: geometry coverage");
    assert_eq!(summary.geometry_rows, summary.total_minutes.len(),
        "{label}: summary geometry rows");
    assert_eq!(full.total_minutes.len(), summary.total_minutes.len(), "{label}: length");
    for index in 0..full.total_minutes.len() {
        assert!(same_f64(full.total_minutes[index], summary.total_minutes[index]),
            "{label}: detector {index} total minutes");
        assert!(same_f32(full.max_b[index], summary.max_b[index]),
            "{label}: detector {index} max B");
        assert_eq!(full.over30[index], summary.over30[index],
            "{label}: detector {index} over30");
        assert!(same_f64(full.max_lv[index], summary.max_lv[index]),
            "{label}: detector {index} max Lv");
        assert!(same_f64(full.max_ti[index], summary.max_ti[index]),
            "{label}: detector {index} max TI");
        assert!(same_f64(full.peak_irradiance[index], summary.peak_irradiance[index]),
            "{label}: detector {index} peak irradiance");
        assert!(same_f64(full.exceeded_minutes[index], summary.exceeded_minutes[index]),
            "{label}: detector {index} exceeded minutes");
    }

    // 1.8.0: geometry aggregate, all four Annual standards and all six
    // Disability presets must match the full-store readers.
    assert_eq!(full.geom.len(), summary.geom.len(), "{label}: geom length");
    for (index, (first, second)) in full.geom.iter().zip(summary.geom.iter()).enumerate() {
        assert_eq!(first.event_count, second.event_count, "{label}: geom {index} count");
        assert_eq!(first.two_bounce_event_count, second.two_bounce_event_count,
            "{label}: geom {index} two bounce");
        assert_eq!(first.neg_elev_event_count, second.neg_elev_event_count,
            "{label}: geom {index} neg elev");
        assert_eq!(first.max_n_panels, second.max_n_panels,
            "{label}: geom {index} panels");
        assert_eq!(first.s3_road_fail, second.s3_road_fail,
            "{label}: geom {index} road fail");
        if first.event_count == 0 && second.event_count == 0 {
            // Both representations have no event; Full keeps NaN and Summary
            // keeps 0 for the continuous geometry means. Do not force a fake
            // numeric equality on an inactive detector.
            continue;
        }
        for (name, first, second) in [
            ("dist", first.min_dist_m, second.min_dist_m),
            ("fill", first.mean_f_fill, second.mean_f_fill),
            ("omega", first.mean_log10_omega_ratio, second.mean_log10_omega_ratio),
            ("view", first.min_theta_view_deg, second.min_theta_view_deg),
            ("mean elev", first.mean_theta_elev_deg, second.mean_theta_elev_deg),
            ("min elev", first.min_theta_elev_deg, second.min_theta_elev_deg),
            ("sun", first.min_theta_sun_deg, second.min_theta_sun_deg),
            ("lspec", first.s3_max_lspec_cdm2, second.s3_max_lspec_cdm2),
            ("noexempt daily", first.s3_noexempt_max_daily_min,
                second.s3_noexempt_max_daily_min),
            ("noexempt annual", first.s3_noexempt_annual_hr,
                second.s3_noexempt_annual_hr),
        ] {
            assert!(same_f64(first, second),
                "{label}: geom {index} {name}: {first} vs {second}");
        }
    }

    assert_eq!(full.annual_by_std.len(), summary.annual_by_std.len(),
        "{label}: standard count");
    for (standard, (full_rows, summary_rows)) in full
        .annual_by_std
        .iter()
        .zip(summary.annual_by_std.iter())
        .enumerate()
    {
        assert_eq!(full_rows.len(), summary_rows.len(),
            "{label}: standard {standard} rows");
        for (index, (first, second)) in full_rows.iter().zip(summary_rows.iter()).enumerate() {
            assert_eq!(first.event_count, second.event_count,
                "{label}: standard {standard} detector {index} events");
            assert_eq!(first.over30_days, second.over30_days,
                "{label}: standard {standard} detector {index} over30");
            assert_eq!(first.prohibited, second.prohibited,
                "{label}: standard {standard} detector {index} prohibited");
            for (name, first, second) in [
                ("total", first.total_minutes, second.total_minutes),
                ("slight", first.slight_minutes, second.slight_minutes),
                ("strong", first.strong_minutes, second.strong_minutes),
                ("qualified", first.rule_qualified_minutes,
                    second.rule_qualified_minutes),
                ("continuous", first.max_continuous_minutes,
                    second.max_continuous_minutes),
                ("daily", first.max_daily_minutes, second.max_daily_minutes),
                ("hours", first.annual_hours, second.annual_hours),
            ] {
                assert!(same_f64(first, second),
                    "{label}: standard {standard} detector {index} {name}");
            }
            assert!(same_f32(first.max_b, second.max_b),
                "{label}: standard {standard} detector {index} max B");
        }
    }

    assert_eq!(full.disability.len(), DISABILITY_PRESETS.len(),
        "{label}: full preset count");
    assert_eq!(full.disability.len(), summary.disability.len(),
        "{label}: disability preset count");
    for (preset, (full_rows, summary_rows)) in full
        .disability
        .iter()
        .zip(summary.disability.iter())
        .enumerate()
    {
        assert_eq!(full_rows.len(), summary_rows.len(),
            "{label}: disability preset {preset} rows");
        for (index, (first, second)) in full_rows.iter().zip(summary_rows.iter()).enumerate() {
            for (name, first, second) in [
                ("max lv", first.max_lv, second.max_lv),
                ("max ti", first.max_ti, second.max_ti),
                ("irradiance", first.peak_irradiance, second.peak_irradiance),
                ("projected", first.peak_projected_irradiance,
                    second.peak_projected_irradiance),
                ("exceeded", first.exceeded_minutes, second.exceeded_minutes),
                ("percent", first.exceeded_pct, second.exceeded_pct),
                ("exempted", first.exempted_minutes, second.exempted_minutes),
                ("raw", first.raw_exceeded_minutes, second.raw_exceeded_minutes),
                ("daily", first.max_daily_exceeded_minutes,
                    second.max_daily_exceeded_minutes),
                ("daily raw", first.max_daily_raw_exceeded_minutes,
                    second.max_daily_raw_exceeded_minutes),
                ("daily exempt", first.max_daily_exempted_minutes,
                    second.max_daily_exempted_minutes),
            ] {
                assert!(same_f64(first, second),
                    "{label}: disability preset {preset} detector {index} {name}: \
                     {first} vs {second}");
            }
        }
    }

    assert_eq!(full.s2_pass.len(), summary.s2_pass.len(),
        "{label}: S2 row count");
    assert_eq!(full.s2_worst_luminance.len(), summary.s2_worst_luminance.len(),
        "{label}: S2 worst row count");
    assert_eq!(full.s2_evidence_available.len(), summary.s2_evidence_available.len(),
        "{label}: S2 evidence row count");
    for index in 0..full.s2_pass.len() {
        assert_eq!(full.s2_time_fail[index], summary.s2_time_fail[index],
            "{label}: S2 detector {index} time fail");
        assert_eq!(full.s2_luminance_fail[index], summary.s2_luminance_fail[index],
            "{label}: S2 detector {index} luminance fail");
        assert_eq!(full.s2_pass[index], summary.s2_pass[index],
            "{label}: S2 detector {index} pass");
        assert!(same_f32(full.s2_peak_applicable[index],
            summary.s2_peak_applicable[index]),
            "{label}: S2 detector {index} applicable peak");
        assert!(same_f32(full.s2_peak_violation[index],
            summary.s2_peak_violation[index]),
            "{label}: S2 detector {index} violation peak");
        assert_eq!(full.s2_evidence_available[index],
            summary.s2_evidence_available[index],
            "{label}: S2 detector {index} evidence availability");
        assert_eq!(full.s2_worst_luminance[index], summary.s2_worst_luminance[index],
            "{label}: S2 detector {index} worst luminance event");
    }

    println!(
        "{label}: {} detectors row-identical (geom, 4 standards, {} presets); \
         full {:.3} s vs summary {:.3} s",
        full.total_minutes.len(), full.disability.len(),
        full.wall_seconds, summary.wall_seconds);
}

#[test]
fn summary_only_matches_the_full_store_for_specular_events() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let (scene, slots) = board();
    let types = vec![0_u8; detectors.len()];
    let full = solve(&backend, scene.clone(), &slots, &detectors, &types, &catalog, false, false);
    let summary = solve(&backend, scene, &slots, &detectors, &types, &catalog, false, true);
    assert!(full.max_b.iter().any(|value| *value > 0.0),
        "the reference scene produced no annual peak luminance");
    assert_eq!(full.summary_events, summary.summary_events,
        "summary counted a different number of specular events");
    compare(&full, &summary, "specular");
}

#[test]
fn summary_only_matches_the_full_store_for_a_driver_mix() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let (scene, slots) = board();
    let types: Vec<u8> = (0..detectors.len())
        .map(|index| u8::from(index % 4 == 0))
        .collect();
    let full = solve(&backend, scene.clone(), &slots, &detectors, &types, &catalog, false, false);
    let summary = solve(&backend, scene, &slots, &detectors, &types, &catalog, false, true);
    assert!(full.max_b.iter().any(|value| *value > 0.0),
        "the reference scene produced no annual peak luminance");
    compare(&full, &summary, "driver-mix");
}

#[test]
fn summary_only_matches_the_full_store_for_the_ggx_track() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let (scene, slots) = rough_board();
    let types = vec![0_u8; detectors.len()];
    let full = solve(&backend, scene.clone(), &slots, &detectors, &types, &catalog, true, false);
    let summary = solve(&backend, scene, &slots, &detectors, &types, &catalog, true, true);
    assert!(full.peak_irradiance.iter().any(|value| *value > 0.0)
            || full.max_lv.iter().any(|value| *value > 0.0),
        "the reference GGX scene produced no rough contribution");
    compare(&full, &summary, "ggx");
}

fn r3_catalog() -> SolarCatalog {
    let samples = vec![SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: 90.0,
        azimuth_degrees: 0.0,
        direction: [0.0, 0.0, 1.0],
        illuminance: DNI_LUX,
        dni_w_m2: DNI_W2,
        hoy: 0.0,
    }];
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

/// Adjacent horizontal quads. `split_faces` gives every triangle its own source
/// face; otherwise each quad is one original face with two triangles.
fn r3_scene(
    original_faces: usize,
    split_faces: bool,
    rough: bool,
) -> (SceneData, Vec<Option<RoughMaterial>>, usize) {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_materials = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    let mut slots = vec![None];
    let material = if rough {
        slots.push(Some(RoughMaterial::isotropic(0.9, 0.2, 0.1).expect("rough")));
        1
    } else {
        0
    };
    for face in 0..original_faces {
        let center_x = (face as f32 - (original_faces - 1) as f32 * 0.5) * 5.0;
        let base = vertices.len() as u32;
        for (x, y) in [(-2.0, -2.0), (2.0, -2.0), (2.0, 2.0), (-2.0, 2.0)] {
            vertices.push(Vec3::new(center_x + x, y, 0.0));
        }
        for triangle in [[base, base + 1, base + 2], [base, base + 2, base + 3]] {
            let triangle_index = triangles.len() as u32;
            let source = if split_faces { triangle_index } else { face as u32 };
            triangles.push(triangle);
            triangle_materials.push(material);
            triangle_faces.push(source);
            source_faces.push([0, source]);
        }
    }
    let triangle_count = triangles.len() as u32;
    let flat_faces = if split_faces { 2 * original_faces } else { original_faces };
    (SceneData {
        vertices,
        triangles,
        triangle_materials,
        triangle_faces,
        source_faces,
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![
            Material::constant(0.5).expect("mirror"),
            Material::constant(0.0).expect("rough blocker"),
        ],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }, slots, flat_faces)
}

struct FaceMapLimitGuard(Option<std::ffi::OsString>);

impl FaceMapLimitGuard {
    fn new() -> Self {
        Self(std::env::var_os("FLARE_FACE_MAP_LIMIT"))
    }

    fn set(cells: usize) {
        std::env::set_var("FLARE_FACE_MAP_LIMIT", cells.to_string());
    }
}

impl Drop for FaceMapLimitGuard {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            std::env::set_var("FLARE_FACE_MAP_LIMIT", value);
        } else {
            std::env::remove_var("FLARE_FACE_MAP_LIMIT");
        }
    }
}

struct EnvVarGuard {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set(name: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(value) = self.previous.take() {
            std::env::set_var(self.name, value);
        } else {
            std::env::remove_var(self.name);
        }
    }
}

#[test]
fn r3_t01_rough_zero_and_nonzero_original_and_triangle_faces() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    let _limit = FaceMapLimitGuard::new();
    FaceMapLimitGuard::set(1024);
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend for R3 T01");
    println!("R3 T01/T02 device: {}", backend.capabilities().name);
    let catalog = r3_catalog();
    for split_faces in [false, true] {
        let (scene, slots, face_count) = r3_scene(2, split_faces, true);
        for nonzero in [false, true] {
            let eye = if nonzero { -1.0 } else { 1.0 };
            let detectors = [([0.0, 0.0, 2.0], [0.0, 0.0, eye])];
            let types = [0_u8];
            let full = solve_with_face_count(
                &backend, scene.clone(), &slots, &detectors, &types, &catalog,
                true, false, face_count,
            );
            let summary = solve_with_face_count(
                &backend, scene.clone(), &slots, &detectors, &types, &catalog,
                true, true, face_count,
            );
            for (label, rows) in [("full", &full), ("summary", &summary)] {
                assert_eq!(rows.face_count, face_count, "T01 {label}");
                assert_eq!(rows.face_mode, 1, "T01 {label}: expected PerDetector");
                assert_eq!(rows.face_severity.len(), face_count, "T01 {label}: D=1");
                assert!(!rows.face_skipped, "T01 {label}: incomplete map");
                if nonzero {
                    assert!(rows.rough_rows > 0, "T01 {label}: no rough rows");
                    assert!(rows.face_severity.iter().any(|code| *code > 0),
                        "T01 {label}: zero face map for a nonzero contribution");
                } else {
                    assert_eq!(rows.rough_rows, 0, "T01 {label}: unexpected rough rows");
                    assert_eq!(rows.face_severity, vec![0; face_count],
                        "T01 {label}: zero contribution changed the map");
                }
            }
            assert_eq!(full.rough_triangles, 4, "T01 full: two quads");
            assert_eq!(full.rough_face_count, face_count, "T01 full: face identity");
            assert_eq!(full.face_severity, summary.face_severity,
                "T01 full/summary mismatch: split={split_faces} nonzero={nonzero}");
            println!(
                "R3 T01 split={split_faces} nonzero={nonzero}: faces={face_count}, \
                 triangles={}, full_rows={}, summary_rows={}, map={:?}",
                full.rough_triangles, full.rough_rows, summary.rough_rows, full.face_severity,
            );
        }
    }
}

/// R3 T18: the 63/64 active-point and 5000/5001 total-point boundaries must
/// keep the same per-detector physics in Full and Summary, report the actual
/// backend, and must not silently disable fine facets.
#[test]
fn r3_t18_summary_boundaries_keep_fine_and_origin_results() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    let _unmerged = EnvVarGuard::set("FLARE_DISABLE_COPLANAR_MERGE", "1");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend for R3 T18");
    println!(
        "R3 T18 device: {} (cull_backend=1 forced CPU for the fixed reference)",
        backend.capabilities().name);
    let catalog = r3_catalog();
    let (scene, slots, face_count) = r3_scene(1, false, false);
    let make_detectors = |count: usize| -> Vec<([f64; 3], [f64; 3])> {
        (0..count)
            .map(|index| {
                let column = index % 71;
                let row = index / 71;
                let position = [
                    (column as f64 - 35.0) * 0.05,
                    (row as f64 - 35.0) * 0.05,
                    500.0,
                ];
                // The 64th point looks away: 63 active, one silent.
                let axis = if count == 64 && index == 63 {
                    [0.0, 0.0, 1.0]
                } else {
                    [0.0, 0.0, -1.0]
                };
                (position, axis)
            })
            .collect()
    };
    for count in [64_usize, 5001] {
        let detectors = make_detectors(count);
        let types = vec![0_u8; count];
        let full = solve_with_face_count_fine(
            &backend, scene.clone(), &slots, &detectors, &types, &catalog,
            false, false, face_count, 1,
        );
        let summary = solve_with_face_count_fine(
            &backend, scene.clone(), &slots, &detectors, &types, &catalog,
            false, true, face_count, 1,
        );
        assert_eq!(full.max_lv.len(), count);
        assert_eq!(summary.max_lv.len(), count);
        assert!(full.fine_fill > 0 && summary.fine_fill > 0,
            "fine facets were silently disabled: full={} summary={}",
            full.fine_fill, summary.fine_fill);
        assert!(full.fine_fill_sum > 0.0 && summary.fine_fill_sum > 0.0);
        assert!(full.max_lv[0] > 0.0, "the origin detector saw nothing");
        for (label, full_value, summary_value) in [
            ("Lv", full.max_lv[0], summary.max_lv[0]),
            ("TI", full.max_ti[0], summary.max_ti[0]),
            ("irradiance", full.peak_irradiance[0], summary.peak_irradiance[0]),
            ("minutes", full.total_minutes[0], summary.total_minutes[0]),
        ] {
            assert!(same_f64(full_value, summary_value),
                "T18 D={count} origin {label}: full={full_value} summary={summary_value}");
        }
        if count == 64 {
            assert_eq!(full.max_lv[63], 0.0, "the inactive 64th point must stay dark");
            assert_eq!(summary.max_lv[63], 0.0);
            assert_eq!(full.fine_fill, summary.fine_fill);
        }
        compare(&full, &summary, &format!("T18 Summary+fine D={count}"));
        println!(
            "R3 T18 D={count}: origin Lv={:.6} (summary {:.6}), fine_fill={} (summary {}), \
             full_events={}, summary_rows={}",
            full.max_lv[0], summary.max_lv[0], full.fine_fill, summary.fine_fill,
            full.summary_events, summary.summary_events);
    }
}

#[test]
fn r3_t02_full_and_summary_aggregate_equal_the_per_face_max() {    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    let _limit = FaceMapLimitGuard::new();
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend for R3 T02");
    let catalog = r3_catalog();
    let (scene, slots, face_count) = r3_scene(3, false, false);
    assert_eq!(face_count, 3);
    // Detector 0 looks away from every pane. Detector 1 looks straight into
    // the central mirror and receives a strong specular contribution.
    let detectors = [
        ([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]),
    ];
    let types = [0_u8, 0];
    let mut runs = Vec::new();
    for summary_only in [false, true] {
        FaceMapLimitGuard::set(6); // D * F: exact PerDetector budget.
        let per_detector = solve_with_face_count(
            &backend, scene.clone(), &slots, &detectors, &types, &catalog,
            false, summary_only, face_count,
        );
        FaceMapLimitGuard::set(3); // F <= limit < D * F: Aggregate.
        let aggregate = solve_with_face_count(
            &backend, scene.clone(), &slots, &detectors, &types, &catalog,
            false, summary_only, face_count,
        );
        assert_eq!(per_detector.face_mode, 1, "T02 summary={summary_only}");
        assert_eq!(aggregate.face_mode, 2, "T02 summary={summary_only}");
        assert!(!per_detector.face_skipped && !aggregate.face_skipped);
        assert_eq!(per_detector.face_severity.len(), 6);
        assert_eq!(aggregate.face_severity.len(), 3);
        assert_eq!(&per_detector.face_severity[..3], &[0, 0, 0],
            "T02 detector 0 contributed: summary={summary_only}");
        assert!(per_detector.face_severity[3..].iter().any(|code| *code == 3),
            "T02 detector 1 has no strong contribution: summary={summary_only}");
        let expected: Vec<u8> = (0..face_count).map(|face| {
            per_detector.face_severity[face].max(per_detector.face_severity[face_count + face])
        }).collect();
        assert_eq!(aggregate.face_severity, expected,
            "T02 Aggregate is not per-face max: summary={summary_only}");
        assert!(expected.contains(&3), "T02 aggregate lost the strong contribution");
        println!(
            "R3 T02 summary={summary_only}: per_detector={:?}, aggregate={:?}",
            per_detector.face_severity, aggregate.face_severity,
        );
        runs.push((per_detector, aggregate));
    }
    assert_eq!(runs[0].0.face_severity, runs[1].0.face_severity,
        "T02 Full/Summary PerDetector mismatch");
    assert_eq!(runs[0].1.face_severity, runs[1].1.face_severity,
        "T02 Full/Summary Aggregate mismatch");
}

/// G16-05: the summary path honours the cancel callback between chunks.
#[test]
fn summary_only_cancels_between_chunks() {
    if !enabled() {
        return;
    }
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let catalog = catalog();
    let detectors = detectors();
    let (scene, slots) = board();
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detectors
        .iter()
        .enumerate()
        .map(|(index, (position, axis))| (*position, *axis, index as u32))
        .collect();
    let prepared = prepare_scene(
        &backend, &handle, &scene, &prepare_detectors, 16, 0,
        TraceOptions::default(), &|| false,
    ).expect("prepare");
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
        catalog: Some(&catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 16,
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only: true,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let cancel = || {
        // False for the first two checks (chunk 0 runs), then cancels.
        polls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2
    };
    let outcome = solve_glare(&backend, &handle, &input, &options, &cancel, &|_, _| {});
    backend.release_scene(&handle);
    assert!(
        matches!(outcome, Err(flare_core::Error::Cancelled)),
        "a cancelled summary solve must return Error::Cancelled, got {:?}",
        outcome.map(|_| "ok")
    );
}
