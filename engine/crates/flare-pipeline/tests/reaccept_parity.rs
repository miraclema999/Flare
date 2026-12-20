//! R3 T06: retained-candidate reacceptance versus an independent fresh solve.
//! Run with FLARE_VULKAN_TEST=1 and --nocapture. No annual research scene is used.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use flare_core::{
    accept_candidates, annual_analysis_standard_strided, disability_scan_with_rough, Backend,
    CullDetector, CullGroup, CullTriangle, DisabilityParams, EventColumns, EventStore, Instance,
    Material, MeshRange, RoughMaterial, RoughMomentStore, SceneData, SkyGrid, SolarCatalog,
    SolarSample, TraceOptions, Vec3, STANDARD_FLAG_CN_NATIONAL, STANDARD_FLAG_CN_SHANGHAI,
    STANDARD_FLAG_DE_LAI,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions, SolveOutput,
};
use flare_vulkan::{build_rough_geometry, VulkanBackend};

const DNI_W2: f64 = 1000.0;
const RHO: f64 = 0.27;
const SUN: [f64; 3] = [0.0, 0.6, 0.8];
const VIEW: [f64; 3] = [0.0, 0.6, -0.8];
const S2_VIEW: [f64; 3] = [0.0, 0.8, 0.6];
const RADII: [(f64, f64); 4] = [(0.20, 0.40), (0.40, 0.20), (0.266, 0.30), (0.266, 0.266)];

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = dot(value, value).sqrt();
    assert!(length > 0.0, "fixture direction must be non-degenerate");
    [value[0] / length, value[1] / length, value[2] / length]
}

fn plane_scene(divisions: u32) -> SceneData {
    let half = 25.0_f32;
    let step = (2.0 * half) / divisions as f32;
    let side = divisions + 1;
    let mut vertices = Vec::with_capacity((side * side) as usize);
    for row in 0..side {
        for column in 0..side {
            vertices.push(Vec3::new(
                -half + column as f32 * step,
                -half + row as f32 * step,
                0.0,
            ));
        }
    }
    let mut triangles = Vec::with_capacity((2 * divisions * divisions) as usize);
    let mut triangle_faces = Vec::with_capacity(triangles.capacity());
    for row in 0..divisions {
        for column in 0..divisions {
            let a = row * side + column;
            let b = a + 1;
            let c = a + side;
            let d = c + 1;
            triangles.push([a, b, d]);
            triangles.push([a, d, c]);
            triangle_faces.push(triangles.len() as u32 - 2);
            triangle_faces.push(triangles.len() as u32 - 1);
        }
    }
    let triangle_count = triangles.len() as u32;
    SceneData {
        vertices,
        triangles,
        triangle_materials: vec![0; triangle_count as usize],
        triangle_faces,
        source_faces: (0..triangle_count).map(|face| [0, face]).collect(),
        mesh_ranges: vec![MeshRange {
            first_triangle: 0,
            triangle_count,
        }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(RHO as f32).expect("mirror")],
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
        altitude_degrees: 53.130_102_36,
        azimuth_degrees: 90.0,
        direction: SUN,
        illuminance: DNI_W2 * 94.0,
        dni_w_m2: DNI_W2,
        hoy: 0.0,
    }];
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

/// Four samples, with a three-minute run followed by a one-minute gap.
fn multi_catalog() -> SolarCatalog {
    let first = catalog().samples[0];
    let samples: Vec<SolarSample> = [0.0, 1.0, 2.0, 4.0]
        .into_iter()
        .map(|minute| SolarSample {
            minute,
            hoy: minute / 60.0,
            ..first
        })
        .collect();
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

/// Tilt the same plane so the detector -> mirror ray has +36.87 degree
/// elevation. This makes the S2 duration and luminance evidence non-vacuous.
fn s2_plane_scene() -> SceneData {
    let normal = unit([
        SUN[0] - S2_VIEW[0],
        SUN[1] - S2_VIEW[1],
        SUN[2] - S2_VIEW[2],
    ]);
    assert!(normal[0].abs() < 1.0e-12);
    let tangent = [1.0, 0.0, 0.0];
    let bitangent = cross(normal, tangent);
    let mut scene = plane_scene(1);
    for vertex in &mut scene.vertices {
        let x = f64::from(vertex.x);
        let y = f64::from(vertex.y);
        *vertex = Vec3::new(
            (tangent[0] * x + bitangent[0] * y) as f32,
            (tangent[1] * x + bitangent[1] * y) as f32,
            (tangent[2] * x + bitangent[2] * y) as f32,
        );
    }
    scene
}

/// A 10 x 20 mm patch with the specular hit 1 mm inside its left edge. At two
/// metres the edge cuts through the solar footprint and the projected solid
/// angle straddles the tested disks, giving a non-degenerate half-occlusion case.
fn edge_scene() -> SceneData {
    let mut scene = plane_scene(1);
    scene.vertices = vec![
        Vec3::new(-0.001, -0.01, 0.0),
        Vec3::new(0.009, -0.01, 0.0),
        Vec3::new(0.009, 0.01, 0.0),
        Vec3::new(-0.001, 0.01, 0.0),
    ];
    scene
}

/// The original specular plane plus a small adjacent rough pane. The rough
/// pane is oriented for a strong GGX lobe without blocking the central mirror
/// ray, so candidate reacceptance and rough optical metrics are both exercised.
fn ggx_mixed_scene() -> (SceneData, Vec<Option<RoughMaterial>>) {
    let mut scene = plane_scene(1);
    let detector = [-VIEW[0] * 2.0, -VIEW[1] * 2.0, -VIEW[2] * 2.0];
    let center = [0.5, 0.0, 0.05];
    let towards_pane = unit([
        center[0] - detector[0],
        center[1] - detector[1],
        center[2] - detector[2],
    ]);
    let normal = unit([
        SUN[0] - towards_pane[0],
        SUN[1] - towards_pane[1],
        SUN[2] - towards_pane[2],
    ]);
    let tangent = unit(cross([0.0, 0.0, 1.0], normal));
    let bitangent = cross(normal, tangent);
    let base = scene.vertices.len() as u32;
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let half = 0.1;
        let corner = [
            center[0] + half * (tangent[0] * x + bitangent[0] * y),
            center[1] + half * (tangent[1] * x + bitangent[1] * y),
            center[2] + half * (tangent[2] * x + bitangent[2] * y),
        ];
        scene.vertices.push(Vec3::new(
            corner[0] as f32,
            corner[1] as f32,
            corner[2] as f32,
        ));
    }
    for triangle in [[base, base + 1, base + 2], [base, base + 2, base + 3]] {
        scene.triangles.push(triangle);
        scene.triangle_materials.push(1);
        scene.triangle_faces.push(scene.triangle_faces.len() as u32);
        scene
            .source_faces
            .push([1, scene.source_faces.len() as u32 - 2]);
    }
    scene.mesh_ranges.push(MeshRange {
        first_triangle: 2,
        triangle_count: 2,
    });
    scene.face_offsets.push(2);
    scene.instances.push(Instance::identity(1));
    scene
        .materials
        .push(Material::constant(0.0).expect("rough specular blocker"));
    let rough = RoughMaterial::isotropic(0.60, 0.22, 0.05).expect("rough material");
    (scene, vec![None, Some(rough)])
}

struct Fixture {
    scene: SceneData,
    catalog: SolarCatalog,
    view: [f64; 3],
    rough_materials: Vec<Option<RoughMaterial>>,
    enable_ggx: bool,
    require_s2: bool,
    expect_partial_fill: bool,
}

impl Fixture {
    fn specular(scene: SceneData, catalog: SolarCatalog) -> Self {
        Self {
            scene,
            catalog,
            view: VIEW,
            rough_materials: vec![None],
            enable_ggx: false,
            require_s2: false,
            expect_partial_fill: false,
        }
    }
}

fn solve_plane(
    backend: &VulkanBackend,
    fixture: &Fixture,
    distance: f64,
    fine_mode: u8,
    cull_backend: u8,
    solar_disk: f64,
    retain_candidates: u8,
) -> SolveOutput {
    let scene = &fixture.scene;
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let detector_position = [
        -fixture.view[0] * distance,
        -fixture.view[1] * distance,
        -fixture.view[2] * distance,
    ];
    let detectors = [(detector_position, fixture.view, 0_u32)];
    let prepared = prepare_scene(
        backend,
        &handle,
        scene,
        &detectors,
        8,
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
                [
                    f64::from(vertex.x),
                    f64::from(vertex.y),
                    f64::from(vertex.z),
                ]
            };
            CullTriangle {
                a: point(triangle[0]),
                b: point(triangle[1]),
                c: point(triangle[2]),
            }
        })
        .collect();
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let (rough_tris, rough_mats, face_count, rough_faces) =
        build_rough_geometry(scene, &fixture.rough_materials);
    let solve_rough = flare_pipeline::SolveRough {
        triangles: &rough_tris,
        materials: &rough_mats,
        face_count,
        rough_face_count: rough_faces,
    };
    let cull_detectors = vec![CullDetector {
        position: detector_position,
        axis: fixture.view,
    }];
    let eyes = vec![fixture.view];
    let suns: Vec<[f64; 3]> = fixture
        .catalog
        .samples
        .iter()
        .map(|sample| sample.direction)
        .collect();
    let illuminances: Vec<f64> = fixture
        .catalog
        .samples
        .iter()
        .map(|sample| sample.illuminance)
        .collect();
    let dni: Vec<f64> = fixture
        .catalog
        .samples
        .iter()
        .map(|sample| sample.dni_w_m2)
        .collect();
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
        grid: &fixture.catalog.grid,
        eyes: &eyes,
        target_types: &[0],
        triangle_faces: &triangle_faces,
        face_count: triangles.len(),
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: if rough_tris.is_empty() {
            None
        } else {
            Some(&solve_rough)
        },
        catalog: Some(&fixture.catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: solar_disk,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates,
        chunk_detectors: 1,
        trace: TraceOptions::default(),
        enable_ggx: fixture.enable_ggx,
        cull_backend,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: fine_mode,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let result = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {});
    backend.release_scene(&handle);
    result.expect("solve")
}

type EventKey = (u32, u32, u32);
type EventValue = (u32, u8, u8, u8, u16, u32);

fn rows(events: &EventColumns) -> BTreeMap<EventKey, EventValue> {
    let mut result = BTreeMap::new();
    for slot in 0..events.len() {
        let key = (
            events.detector_index[slot],
            events.time_index[slot],
            events.sequence_index[slot],
        );
        let value = (
            events.luminance[slot].to_bits(),
            events.severity[slot],
            events.rule_qualified[slot],
            events.standard_flags[slot],
            events.fill_ratio_u16[slot],
            events.theta[slot].to_bits(),
        );
        assert!(
            result.insert(key, value).is_none(),
            "duplicate physical event key {key:?}"
        );
    }
    result
}

#[derive(Clone, Debug)]
struct ErrorSample {
    metric: &'static str,
    context: String,
    absolute: f64,
    relative: Option<f64>,
    reaccepted: f64,
    fresh: f64,
}

#[derive(Debug, Default)]
struct ErrorStats {
    max_absolute: Option<ErrorSample>,
    max_relative: Option<ErrorSample>,
    relative_na_nonzero: usize,
}

impl ErrorStats {
    fn observe(&mut self, metric: &'static str, context: String, reaccepted: f64, fresh: f64) {
        assert!(
            reaccepted.is_finite() && fresh.is_finite(),
            "{metric} at {context}: non-finite Reaccept/Fresh values {reaccepted} / {fresh}"
        );
        let absolute = (reaccepted - fresh).abs();
        let relative = (fresh != 0.0).then(|| absolute / fresh.abs());
        if fresh == 0.0 && absolute != 0.0 {
            self.relative_na_nonzero += 1;
        }
        let sample = ErrorSample {
            metric,
            context,
            absolute,
            relative,
            reaccepted,
            fresh,
        };
        if self
            .max_absolute
            .as_ref()
            .is_none_or(|old| absolute > old.absolute)
        {
            self.max_absolute = Some(sample.clone());
        }
        if let Some(relative) = relative {
            if self
                .max_relative
                .as_ref()
                .is_none_or(|old| relative > old.relative.unwrap_or(0.0))
            {
                self.max_relative = Some(sample);
            }
        }
    }

    fn merge(&mut self, other: &Self, case: &str) {
        for (sample, is_relative) in [
            (other.max_absolute.as_ref(), false),
            (other.max_relative.as_ref(), true),
        ] {
            if let Some(sample) = sample {
                let mut sample = sample.clone();
                sample.context = format!("{case} {}", sample.context);
                if is_relative {
                    if self.max_relative.as_ref().is_none_or(|old| {
                        sample.relative.unwrap_or(0.0) > old.relative.unwrap_or(0.0)
                    }) {
                        self.max_relative = Some(sample);
                    }
                } else if self
                    .max_absolute
                    .as_ref()
                    .is_none_or(|old| sample.absolute > old.absolute)
                {
                    self.max_absolute = Some(sample);
                }
            }
        }
        self.relative_na_nonzero += other.relative_na_nonzero;
    }

    fn is_zero(&self) -> bool {
        self.max_absolute
            .as_ref()
            .is_none_or(|sample| sample.absolute == 0.0)
    }
}

fn format_absolute(sample: Option<&ErrorSample>) -> String {
    sample.map_or_else(
        || "N/A".to_string(),
        |sample| {
            format!(
                "{}={:.9e} at {} (Reaccept={:.9e}, Fresh={:.9e})",
                sample.metric, sample.absolute, sample.context, sample.reaccepted, sample.fresh
            )
        },
    )
}

fn format_relative(sample: Option<&ErrorSample>) -> String {
    sample.map_or_else(
        || "N/A (no nonzero Fresh baseline)".to_string(),
        |sample| {
            format!(
                "{}={:.9e} at {} (Reaccept={:.9e}, Fresh={:.9e})",
                sample.metric,
                sample.relative.unwrap_or(f64::NAN),
                sample.context,
                sample.reaccepted,
                sample.fresh
            )
        },
    )
}

#[derive(Debug, Default)]
struct Comparison {
    added: usize,
    removed: usize,
    changed: usize,
    classification_changed: usize,
    flags_changed: usize,
    event_standard_flips: [usize; 4],
    annual_standard_flips: [usize; 4],
    s2_flips: usize,
    disability_flips: usize,
    max_fill_delta: f64,
    equal: bool,
    errors: ErrorStats,
}

impl Comparison {
    fn decisions_equal(&self) -> bool {
        self.added == 0
            && self.removed == 0
            && self.classification_changed == 0
            && self.event_standard_flips.iter().all(|count| *count == 0)
            && self.annual_standard_flips.iter().all(|count| *count == 0)
            && self.s2_flips == 0
            && self.disability_flips == 0
    }

    fn exactly_equal(&self) -> bool {
        self.equal && self.decisions_equal() && self.errors.is_zero()
    }
}

fn compare(reaccepted: &EventColumns, fresh: &EventColumns) -> Comparison {
    let old = rows(reaccepted);
    let new = rows(fresh);
    let mut result = Comparison {
        added: new.keys().filter(|key| !old.contains_key(*key)).count(),
        removed: old.keys().filter(|key| !new.contains_key(*key)).count(),
        ..Comparison::default()
    };
    for (key, old_value) in &old {
        if let Some(new_value) = new.get(key) {
            if old_value != new_value {
                result.changed += 1;
            }
            if (old_value.1, old_value.2, old_value.3) != (new_value.1, new_value.2, new_value.3) {
                result.classification_changed += 1;
            }
            if old_value.3 != new_value.3 {
                result.flags_changed += 1;
            }
            let old_bits = [
                old_value.2 != 0,
                old_value.3 & STANDARD_FLAG_CN_NATIONAL != 0,
                old_value.3 & STANDARD_FLAG_CN_SHANGHAI != 0,
                old_value.3 & STANDARD_FLAG_DE_LAI != 0,
            ];
            let new_bits = [
                new_value.2 != 0,
                new_value.3 & STANDARD_FLAG_CN_NATIONAL != 0,
                new_value.3 & STANDARD_FLAG_CN_SHANGHAI != 0,
                new_value.3 & STANDARD_FLAG_DE_LAI != 0,
            ];
            for standard in 0..4 {
                result.event_standard_flips[standard] +=
                    usize::from(old_bits[standard] != new_bits[standard]);
            }
            let context = format!(
                "event(detector={},time={},sequence={})",
                key.0, key.1, key.2
            );
            result.errors.observe(
                "B",
                context.clone(),
                f64::from(u32_to_f32(old_value.0)),
                f64::from(u32_to_f32(new_value.0)),
            );
            result.errors.observe(
                "theta_deg",
                context.clone(),
                f64::from(u32_to_f32(old_value.5)),
                f64::from(u32_to_f32(new_value.5)),
            );
            let old_fill = f64::from(old_value.4) / f64::from(u16::MAX);
            let new_fill = f64::from(new_value.4) / f64::from(u16::MAX);
            result.max_fill_delta = result.max_fill_delta.max((old_fill - new_fill).abs());
            result.errors.observe("fill", context, old_fill, new_fill);
        }
    }
    result.equal = result.added == 0 && result.removed == 0 && result.changed == 0;
    result
}

fn u32_to_f32(bits: u32) -> f32 {
    f32::from_bits(bits)
}

fn compare_readers(
    comparison: &mut Comparison,
    reaccepted: &EventStore,
    reaccepted_rough: Option<&RoughMomentStore>,
    fresh: &EventStore,
    fresh_rough: Option<&RoughMomentStore>,
    catalog: &SolarCatalog,
    require_s2: bool,
) {
    for standard in 0..4_u8 {
        let (old_annual, old_extras) =
            annual_analysis_standard_strided(reaccepted, catalog, &[0], &[0], standard, false, 1)
                .expect("Reaccept Annual");
        let (new_annual, new_extras) =
            annual_analysis_standard_strided(fresh, catalog, &[0], &[0], standard, false, 1)
                .expect("Fresh Annual");
        assert_eq!(old_annual.detectors.len(), 1);
        assert_eq!(new_annual.detectors.len(), 1);
        let old_detector = &old_annual.detectors[0];
        let new_detector = &new_annual.detectors[0];
        for (metric, old, new) in [
            (
                "annual_total_min",
                old_detector.total_minutes,
                new_detector.total_minutes,
            ),
            (
                "annual_qualified_min",
                old_detector.rule_qualified_minutes,
                new_detector.rule_qualified_minutes,
            ),
            (
                "annual_continuous_min",
                old_annual.targets[0].max_continuous_minutes,
                new_annual.targets[0].max_continuous_minutes,
            ),
            (
                "annual_daily_min",
                old_extras.max_daily_minutes[0],
                new_extras.max_daily_minutes[0],
            ),
            (
                "annual_hours",
                old_extras.annual_hours[0],
                new_extras.annual_hours[0],
            ),
        ] {
            comparison.errors.observe(
                metric,
                format!("Annual standard={standard},target=0"),
                old,
                new,
            );
        }
        comparison.errors.observe(
            "annual_max_B",
            format!("Annual standard={standard},detector=0"),
            f64::from(old_detector.max_b),
            f64::from(new_detector.max_b),
        );
        let old_decision =
            old_annual.targets[0].prohibited || old_annual.targets[0].over30_count != 0;
        let new_decision =
            new_annual.targets[0].prohibited || new_annual.targets[0].over30_count != 0;
        comparison.annual_standard_flips[standard as usize] +=
            usize::from(old_decision != new_decision);

        if standard == 2 {
            if !fresh.events.is_empty() || require_s2 {
                assert!(
                    new_extras.s2_evidence_available,
                    "Fresh has events but no S2 evidence; zeros are not valid parity evidence"
                );
                assert!(
                    old_extras.s2_evidence_available,
                    "Reaccept lost S2 evidence"
                );
            }
            if new_extras.s2_evidence_available {
                comparison.errors.observe(
                    "s2_continuous_min",
                    "S2 target=0".to_string(),
                    old_extras.s2_time_max_cont_min[0],
                    new_extras.s2_time_max_cont_min[0],
                );
                for (metric, old, new) in [
                    (
                        "s2_peak_B_applicable",
                        old_extras.s2_peak_b_applicable[0],
                        new_extras.s2_peak_b_applicable[0],
                    ),
                    (
                        "s2_peak_B_violation",
                        old_extras.s2_peak_b_violation[0],
                        new_extras.s2_peak_b_violation[0],
                    ),
                ] {
                    comparison.errors.observe(
                        metric,
                        "S2 target=0".to_string(),
                        f64::from(old),
                        f64::from(new),
                    );
                }
                for (old, new) in [
                    (old_extras.s2_time_fail[0], new_extras.s2_time_fail[0]),
                    (
                        old_extras.s2_luminance_fail[0],
                        new_extras.s2_luminance_fail[0],
                    ),
                    (old_extras.s2_pass[0], new_extras.s2_pass[0]),
                ] {
                    comparison.s2_flips += usize::from(old != new);
                }
                if require_s2 {
                    assert!(
                        new_extras.s2_time_max_cont_min[0] > 0.0,
                        "the positive-elevation multi-time fixture did not exercise S2 duration"
                    );
                }
            } else {
                assert!(!require_s2, "S2 evidence is required by this fixture");
                println!("T06 S2=N/A (reader evidence unavailable; not compared as numeric zero)");
            }
        }
    }

    let params = DisabilityParams::default();
    let old = disability_scan_with_rough(reaccepted, catalog, &params, reaccepted_rough, false)
        .expect("Reaccept Disability");
    let new = disability_scan_with_rough(fresh, catalog, &params, fresh_rough, false)
        .expect("Fresh Disability");
    let old = old.detectors[0];
    let new = new.detectors[0];
    for (metric, old, new) in [
        ("disability_Lv", old.max_lv, new.max_lv),
        ("disability_TI", old.max_ti, new.max_ti),
        (
            "disability_irradiance",
            old.peak_irradiance,
            new.peak_irradiance,
        ),
        (
            "disability_projected_irradiance",
            old.peak_projected_irradiance,
            new.peak_projected_irradiance,
        ),
        (
            "disability_exceeded_min",
            old.exceeded_minutes,
            new.exceeded_minutes,
        ),
    ] {
        comparison
            .errors
            .observe(metric, "Disability detector=0".to_string(), old, new);
    }
    comparison.disability_flips +=
        usize::from((old.exceeded_minutes > 0.0) != (new.exceeded_minutes > 0.0));
}

#[derive(Clone, Copy)]
enum PairPolicy {
    /// The ordinary fixture and every same-radius control are bit-exact.
    Exact,
    /// No missing events or decision flips; report floating-point differences
    /// for the project owner instead of inventing an unstated tolerance.
    Decisions,
    /// Fine-mode radius changes are intentionally measured, not accepted as
    /// Reaccept parity (the production caller selects Fresh for this case).
    Observe,
}

fn assert_actual_cull(output: &SolveOutput, requested: u8, branch: &str) {
    match requested {
        1 => {
            assert!(!output.gpu_cull.active, "{branch}: forced CPU became GPU");
            assert_eq!(
                output.gpu_cull.reason, "cpu (forced)",
                "{branch}: actual cull reason"
            );
        }
        2 => {
            assert!(
                output.gpu_cull.active,
                "{branch}: forced GPU fell back: {}",
                output.gpu_cull.reason
            );
            assert_eq!(
                output.gpu_cull.reason, "gpu fused (forced)",
                "{branch}: actual cull reason"
            );
        }
        other => panic!("unsupported T06 cull backend {other}"),
    }
}

fn rough_is_nonzero(rough: Option<&RoughMomentStore>) -> bool {
    rough.is_some_and(|rough| {
        rough.m0.iter().any(|value| *value != 0.0)
            || rough.peak_irradiance.iter().any(|value| *value != 0.0)
    })
}

#[allow(clippy::too_many_arguments)]
fn run_pair(
    backend: &VulkanBackend,
    fixture: &Fixture,
    label: &str,
    distance: f64,
    fine_mode: u8,
    cull_backend: u8,
    old_radius: f64,
    new_radius: f64,
    require_candidates: bool,
    policy: PairPolicy,
    suite_errors: &mut ErrorStats,
) -> bool {
    let case = format!(
        "{label} backend={cull_backend} fine={fine_mode} radius={old_radius:.3}->{new_radius:.3}"
    );
    let old = solve_plane(
        backend,
        fixture,
        distance,
        fine_mode,
        cull_backend,
        old_radius,
        1,
    );
    assert_actual_cull(&old, cull_backend, "old retained solve");
    if require_candidates {
        assert!(
            old.retained && !old.candidates.is_empty(),
            "{case}: empty reference candidates"
        );
    }

    let fresh_started = Instant::now();
    let fresh = solve_plane(
        backend,
        fixture,
        distance,
        fine_mode,
        cull_backend,
        new_radius,
        0,
    );
    let fresh_seconds = fresh_started.elapsed().as_secs_f64();
    let fresh_repeat = solve_plane(
        backend,
        fixture,
        distance,
        fine_mode,
        cull_backend,
        new_radius,
        0,
    );
    assert_actual_cull(&fresh, cull_backend, "Fresh");
    assert_actual_cull(&fresh_repeat, cull_backend, "Fresh repeat");
    assert!(
        !fresh.retained && fresh.candidates.is_empty(),
        "{case}: Fresh retained candidates"
    );
    assert!(
        !fresh_repeat.retained,
        "{case}: Fresh repeat retained candidates"
    );
    assert_eq!(
        fresh.store.time_count as usize,
        fixture.catalog.samples.len()
    );
    if require_candidates {
        assert!(
            !fresh.store.events.is_empty(),
            "{case}: Fresh produced no events"
        );
        let times: BTreeSet<u32> = rows(&fresh.store.events).keys().map(|key| key.1).collect();
        assert_eq!(
            times.len(),
            fixture.catalog.samples.len(),
            "{case}: incomplete time coverage"
        );
    }
    if fixture.enable_ggx {
        assert!(
            rough_is_nonzero(old.rough.as_ref()),
            "{case}: old GGX track is empty"
        );
        assert!(
            rough_is_nonzero(fresh.rough.as_ref()),
            "{case}: Fresh GGX track is empty"
        );
        assert_eq!(
            fresh.rough, fresh_repeat.rough,
            "{case}: Fresh GGX is non-deterministic"
        );
    }

    let mut repeat = compare(&fresh_repeat.store.events, &fresh.store.events);
    compare_readers(
        &mut repeat,
        &fresh_repeat.store,
        fresh_repeat.rough.as_ref(),
        &fresh.store,
        fresh.rough.as_ref(),
        &fixture.catalog,
        fixture.require_s2,
    );
    assert!(
        repeat.exactly_equal(),
        "{case}: Fresh repeat differs: {repeat:?}"
    );

    if !old.retained || old.candidates.is_empty() {
        println!(
            "T06 N/A {case}: retained candidates unavailable (old_retained={}, old_candidates={}, fresh_events={}, old_cull={:?}, fresh_cull={:?})",
            old.retained,
            old.candidates.len(),
            fresh.store.events.len(),
            old.gpu_cull.reason,
            fresh.gpu_cull.reason,
        );
        return false;
    }

    let reaccept_started = Instant::now();
    let reaccepted = accept_candidates(&old.candidates, new_radius).expect("reaccept");
    let reaccepted_store = EventStore::new(
        reaccepted,
        old.store.detector_count,
        old.store.time_count,
        old.store.time_step_minutes,
    )
    .expect("Reaccept EventStore");
    let reaccept_seconds = reaccept_started.elapsed().as_secs_f64();
    let mut comparison = compare(&reaccepted_store.events, &fresh.store.events);
    compare_readers(
        &mut comparison,
        &reaccepted_store,
        old.rough.as_ref(),
        &fresh.store,
        fresh.rough.as_ref(),
        &fixture.catalog,
        fixture.require_s2,
    );
    if fixture.expect_partial_fill {
        let old_partial = old
            .candidates
            .fill_ratio
            .iter()
            .any(|fill| *fill > 0.01 && *fill < 0.99);
        let fresh_partial = fresh.store.events.fill_ratio_u16.iter().any(|fill| {
            let fill = f64::from(*fill) / f64::from(u16::MAX);
            fill > 0.01 && fill < 0.99
        });
        assert!(
            old_partial || fresh_partial,
            "{case}: edge fixture did not produce partial fill"
        );
    }

    assert!(fresh_seconds > 0.0);
    let ratio = reaccept_seconds / fresh_seconds;
    println!(
        "T06 {case} reaccept={} fresh={} added={} removed={} changed={} class={} flags={} event_std={:?} annual_std={:?} s2_flips={} disability_flips={} fill={:.9} equal={} decisions={} reaccept_s={:.6e} fresh_s={:.6e} ratio={:.6e} old_cull={:?} fresh_cull={:?}",
        reaccepted_store.events.len(),
        fresh.store.events.len(),
        comparison.added,
        comparison.removed,
        comparison.changed,
        comparison.classification_changed,
        comparison.flags_changed,
        comparison.event_standard_flips,
        comparison.annual_standard_flips,
        comparison.s2_flips,
        comparison.disability_flips,
        comparison.max_fill_delta,
        comparison.equal,
        comparison.decisions_equal(),
        reaccept_seconds,
        fresh_seconds,
        ratio,
        old.gpu_cull.reason,
        fresh.gpu_cull.reason,
    );
    println!(
        "T06 errors {case}: max_abs={}; max_rel={}; zero_baseline_nonzero={}",
        format_absolute(comparison.errors.max_absolute.as_ref()),
        format_relative(comparison.errors.max_relative.as_ref()),
        comparison.errors.relative_na_nonzero,
    );
    suite_errors.merge(&comparison.errors, &case);

    match policy {
        PairPolicy::Exact => assert!(
            comparison.exactly_equal(),
            "{case}: Reaccept/Fresh must be identical: {comparison:?}"
        ),
        PairPolicy::Decisions => assert!(
            comparison.decisions_equal(),
            "{case}: Reaccept/Fresh lost events or flipped a decision: {comparison:?}"
        ),
        PairPolicy::Observe => {}
    }
    true
}

#[test]
fn t06_reaccept_vs_fresh_matrix() {
    if !enabled() {
        eprintln!("set FLARE_VULKAN_TEST=1 to run T06");
        return;
    }
    let previous_gpu_override = std::env::var_os("FLARE_GPU_CULL");
    let previous_merge_override = std::env::var_os("FLARE_DISABLE_COPLANAR_MERGE");
    std::env::remove_var("FLARE_GPU_CULL");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let mut suite_errors = ErrorStats::default();
    let mut pairs = 0_usize;
    let mut applicable = 0_usize;

    for (cull_backend, fine_mode) in [(1_u8, 0_u8), (2, 0), (1, 1), (2, 1)] {
        let divisions = if fine_mode == 1 { 20 } else { 1 };
        let distance = if fine_mode == 1 { 375.0 } else { 2.0 };
        if fine_mode == 1 {
            std::env::set_var("FLARE_DISABLE_COPLANAR_MERGE", "1");
        } else {
            std::env::remove_var("FLARE_DISABLE_COPLANAR_MERGE");
        }
        let fixture = Fixture::specular(plane_scene(divisions), catalog());
        for (old_radius, new_radius) in RADII {
            let policy = if fine_mode == 0 || old_radius == new_radius {
                PairPolicy::Exact
            } else {
                PairPolicy::Observe
            };
            pairs += 1;
            applicable += usize::from(run_pair(
                &backend,
                &fixture,
                "ordinary",
                distance,
                fine_mode,
                cull_backend,
                old_radius,
                new_radius,
                true,
                policy,
                &mut suite_errors,
            ));
        }
    }

    // Multi-time, positive-elevation windows make Annual/S2 durations and all
    // four standard decisions observable without running an annual research case.
    std::env::remove_var("FLARE_DISABLE_COPLANAR_MERGE");
    let mut s2_fixture = Fixture::specular(s2_plane_scene(), multi_catalog());
    s2_fixture.view = S2_VIEW;
    s2_fixture.require_s2 = true;
    for cull_backend in [1_u8, 2] {
        for (old_radius, new_radius) in RADII {
            pairs += 1;
            applicable += usize::from(run_pair(
                &backend,
                &s2_fixture,
                "multi-time Annual/S2",
                2.0,
                0,
                cull_backend,
                old_radius,
                new_radius,
                true,
                PairPolicy::Exact,
                &mut suite_errors,
            ));
        }
    }

    let mut edge_fixture = Fixture::specular(edge_scene(), catalog());
    edge_fixture.expect_partial_fill = true;
    for cull_backend in [1_u8, 2] {
        for (old_radius, new_radius) in RADII {
            let policy = if old_radius == new_radius {
                PairPolicy::Exact
            } else {
                PairPolicy::Decisions
            };
            pairs += 1;
            applicable += usize::from(run_pair(
                &backend,
                &edge_fixture,
                "edge half-occlusion",
                2.0,
                0,
                cull_backend,
                old_radius,
                new_radius,
                false,
                policy,
                &mut suite_errors,
            ));
        }
    }

    let (mixed_scene, rough_materials) = ggx_mixed_scene();
    let mut mixed_fixture = Fixture::specular(mixed_scene, catalog());
    mixed_fixture.rough_materials = rough_materials;
    mixed_fixture.enable_ggx = true;
    for cull_backend in [1_u8, 2] {
        for (old_radius, new_radius) in RADII {
            let policy = if old_radius == new_radius {
                PairPolicy::Exact
            } else {
                PairPolicy::Decisions
            };
            pairs += 1;
            applicable += usize::from(run_pair(
                &backend,
                &mixed_fixture,
                "GGX mixed",
                2.0,
                0,
                cull_backend,
                old_radius,
                new_radius,
                false,
                policy,
                &mut suite_errors,
            ));
        }
    }

    match previous_merge_override {
        Some(value) => std::env::set_var("FLARE_DISABLE_COPLANAR_MERGE", value),
        None => std::env::remove_var("FLARE_DISABLE_COPLANAR_MERGE"),
    }
    match previous_gpu_override {
        Some(value) => std::env::set_var("FLARE_GPU_CULL", value),
        None => std::env::remove_var("FLARE_GPU_CULL"),
    }
    let not_applicable = pairs - applicable;
    println!(
        "T06 summary: pairs={pairs}, applicable={applicable}, N/A={not_applicable}; face_severity=N/A (the candidate Reaccept API rebuilds EventColumns, not a face map)"
    );
    println!(
        "T06 suite worst: max_abs={}; max_rel={}; zero_baseline_nonzero={}",
        format_absolute(suite_errors.max_absolute.as_ref()),
        format_relative(suite_errors.max_relative.as_ref()),
        suite_errors.relative_na_nonzero,
    );
    assert!(
        applicable >= 24,
        "ordinary and multi-time reference cases must run"
    );
}
