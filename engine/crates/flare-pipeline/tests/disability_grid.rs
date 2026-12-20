//! 0.9.0 acceptance gates V-02, V-03 and V-04 on a real Vulkan device.
//!
//! These run the production pipeline end to end: commit a scene, discover the
//! plane registry, cull, trace, translate (with coplanar patch fill ratios),
//! build the event store and query the CIE 146 reader. Set `FLARE_VULKAN_TEST=1`
//! to run them; without a device they fail instead of silently passing.
//!
//! - V-02: a 4 m x 4 m board as 2 triangles versus 200 triangles must give the
//!   same patch area, fill ratio, max Lv and peak irradiance (< 1%) at 50 m
//!   (full solar disk) and 500 m (cropped disk).
//! - V-03: two reflecting groups at theta = 5 and 15 degrees must add their
//!   veiling luminance per path (`Lv(E1, 5) + Lv(E2, 15)`) and their
//!   irradiances.
//! - V-04: the direct-sun exemption clears the exceeded minutes when the sun
//!   is visible and stops doing so once an occluder blocks it.

use std::sync::atomic::AtomicBool;

use flare_core::{
    apply_exemptions, dequantize_fill_ratio, disability_scan, shadow_candidates, Backend,
    solar_disk_solid_angle, veil_luminance, CullDetector, CullGroup, CullTriangle,
    DisabilityParams, EventStore, Instance, Material, MeshRange, SceneData, SkyGrid,
    SolarCatalog, SolarOptions, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, sun_visibility, SolveInput,
    SolveOptions,
};
use flare_vulkan::VulkanBackend;

const DNI_LUX: f64 = 100_000.0;
const DNI_W2: f64 = 100_000.0 / 94.0;
const SUN_ELEVATION_DEG: f64 = 40.0;

fn enabled() -> bool {
    if std::env::var_os("FLARE_VULKAN_TEST").is_some() {
        return true;
    }
    println!("FLARE_VULKAN_TEST is not set: GPU acceptance test skipped");
    false
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(value: [f64; 3]) -> [f64; 3] {
    let length = dot(value, value).sqrt();
    [value[0] / length, value[1] / length, value[2] / length]
}

fn sun_direction() -> [f64; 3] {
    let elevation = SUN_ELEVATION_DEG.to_radians();
    [elevation.cos(), 0.0, elevation.sin()]
}

/// Unit direction at `theta` degrees from +X inside the XZ plane.
fn direction_at(theta_degrees: f64) -> [f64; 3] {
    let theta = theta_degrees.to_radians();
    [theta.cos(), 0.0, theta.sin()]
}

/// A square patch of `size` metres centred on `center`, normal `normal`.
fn patch(center: [f64; 3], normal: [f64; 3], size: f64) -> Vec<[f64; 3]> {
    let normal = unit(normal);
    let helper = if normal[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let tangent = unit([
        helper[1] * normal[2] - helper[2] * normal[1],
        helper[2] * normal[0] - helper[0] * normal[2],
        helper[0] * normal[1] - helper[1] * normal[0],
    ]);
    let bitangent = [
        normal[1] * tangent[2] - normal[2] * tangent[1],
        normal[2] * tangent[0] - normal[0] * tangent[2],
        normal[0] * tangent[1] - normal[1] * tangent[0],
    ];
    let half = size * 0.5;
    let mut corners = Vec::with_capacity(4);
    for (tx, ty) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let x = tx * half;
        let y = ty * half;
        corners.push([
            center[0] + tangent[0] * x + bitangent[0] * y,
            center[1] + tangent[1] * x + bitangent[1] * y,
            center[2] + tangent[2] * x + bitangent[2] * y,
        ]);
    }
    corners
}

/// The same square split into `divisions x divisions` quads (2 triangles each).
fn patch_grid(center: [f64; 3], normal: [f64; 3], size: f64, divisions: u32)
    -> Vec<Vec<[f64; 3]>>
{
    let normal = unit(normal);
    let helper = if normal[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let tangent = unit([
        helper[1] * normal[2] - helper[2] * normal[1],
        helper[2] * normal[0] - helper[0] * normal[2],
        helper[0] * normal[1] - helper[1] * normal[0],
    ]);
    let bitangent = [
        normal[1] * tangent[2] - normal[2] * tangent[1],
        normal[2] * tangent[0] - normal[0] * tangent[2],
        normal[0] * tangent[1] - normal[1] * tangent[0],
    ];
    let mut quads = Vec::new();
    let step = size / f64::from(divisions);
    let half = size * 0.5;
    for column in 0..divisions {
        for row in 0..divisions {
            let x0 = -half + f64::from(column) * step;
            let y0 = -half + f64::from(row) * step;
            let point = |x: f64, y: f64| [
                center[0] + tangent[0] * x + bitangent[0] * y,
                center[1] + tangent[1] * x + bitangent[1] * y,
                center[2] + tangent[2] * x + bitangent[2] * y,
            ];
            quads.push(vec![
                point(x0, y0),
                point(x0 + step, y0),
                point(x0 + step, y0 + step),
                point(x0, y0 + step),
            ]);
        }
    }
    quads
}

struct SceneBuilder {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    triangle_materials: Vec<u32>,
    triangle_faces: Vec<u32>,
    source_faces: Vec<[u32; 2]>,
    mesh_ranges: Vec<MeshRange>,
    face_offsets: Vec<u32>,
    instances: Vec<Instance>,
    materials: Vec<Material>,
}

impl SceneBuilder {
    fn new(materials: Vec<Material>) -> Self {
        Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
            triangle_materials: Vec::new(),
            triangle_faces: Vec::new(),
            source_faces: Vec::new(),
            mesh_ranges: Vec::new(),
            face_offsets: Vec::new(),
            instances: Vec::new(),
            materials,
        }
    }

    fn add_quad(&mut self, corners: &[[f64; 3]], material: u32) {
        let base = self.vertices.len() as u32;
        for corner in corners {
            self.vertices.push(Vec3::new(
                corner[0] as f32, corner[1] as f32, corner[2] as f32));
        }
        let mesh = self.mesh_ranges.len() as u32;
        let first = self.triangles.len() as u32;
        for triangle in [[base, base + 1, base + 2], [base, base + 2, base + 3]] {
            self.triangles.push(triangle);
            self.triangle_materials.push(material);
        }
        let triangle_count = self.triangles.len() as u32 - first;
        for _ in 0..triangle_count {
            self.triangle_faces.push(self.triangle_faces.len() as u32);
            self.source_faces.push([mesh, 0]);
        }
        self.mesh_ranges.push(MeshRange {
            first_triangle: first,
            triangle_count,
        });
        self.face_offsets.push(0);
        self.instances.push(Instance::identity(mesh));
    }

    fn build(mut self) -> SceneData {
        // face ids stay the identity: a hit reports its triangle index.
        for (index, face) in self.triangle_faces.iter_mut().enumerate() {
            *face = index as u32;
        }
        self.materials.truncate(self.materials.len().max(1));
        SceneData {
            vertices: self.vertices,
            triangles: self.triangles,
            triangle_materials: self.triangle_materials,
            triangle_faces: self.triangle_faces,
            source_faces: self.source_faces,
            mesh_ranges: self.mesh_ranges,
            face_offsets: self.face_offsets,
            instances: self.instances,
            materials: self.materials,
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        }
    }
}

struct Solved {
    store: EventStore,
    patch_areas: Vec<f64>,
    catalog: SolarCatalog,
}

fn catalog_for(sun: [f64; 3]) -> SolarCatalog {
    let samples = vec![SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: SUN_ELEVATION_DEG,
        azimuth_degrees: 90.0,
        direction: sun,
        illuminance: DNI_LUX,
        dni_w_m2: DNI_W2,
        hoy: 0.0,
    }];
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

fn solve(
    backend: &VulkanBackend,
    scene_data: SceneData,
    detectors: &[([f64; 3], [f64; 3], [f64; 3])],
    sun: [f64; 3],
) -> Solved {
    let catalog = catalog_for(sun);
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
    let patch_areas =
        compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis, _)| CullDetector {
            position: *position,
            axis: *axis,
        })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, _, eye)| *eye).collect();
    let target_types = vec![0_u8; detectors.len()];
    let suns = vec![sun];
    let illuminances = vec![DNI_LUX];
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
        grid: &catalog.grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &triangle_faces,
        face_count: 0,
        patch_areas: &patch_areas,
        dni_w_m2: &[DNI_W2],
        receiver_normals: &[],
        rough: None,
        catalog: Some(&catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 1,
        chunk_detectors: 16,
        trace: TraceOptions::default(),
        enable_ggx: false,
        // Golden rows come from the 1.4.3 CPU track: force it.
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output = solve_glare(
        backend,
        &handle,
        &input,
        &options,
        &|| false,
        &|_, _| {},
    )
    .expect("solve");
    backend.release_scene(&handle);
    Solved {
        store: output.store,
        patch_areas,
        catalog,
    }
}

fn relative(left: f64, right: f64) -> f64 {
    if left == right {
        return 0.0;
    }
    (left - right).abs() / left.abs().max(right.abs()).max(1.0e-12)
}

/// V-02: grid independence of the solar-disk fill and of the CIE metrics.
#[test]
fn v02_board_is_grid_independent() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan device required for V-02");
    let sun = sun_direction();
    let board_normal = [0.0, 0.0, 1.0];
    let coarse: Vec<Vec<[f64; 3]>> = vec![
        patch([0.0, 0.0, 0.0], board_normal, 4.0),
    ];
    let fine = patch_grid([0.0, 0.0, 0.0], board_normal, 4.0, 10);
    assert_eq!(fine.len(), 100, "10 x 10 quads = 200 triangles");

    let mut results = Vec::new();
    let cases: [(&str, &Vec<Vec<[f64; 3]>>); 2] = [("coarse", &coarse), ("fine", &fine)];
    for (label, quads) in cases {
        let mut builder = SceneBuilder::new(vec![Material::constant(1.0).expect("material")]);
        for quad in quads {
            builder.add_quad(quad, 0);
        }
        let scene_data = builder.build();
        assert_eq!(scene_data.triangles.len(), if label == "coarse" { 2 } else { 200 });
        for distance in [50.0_f64, 500.0] {
            // The detector sits on the specular ray: direction towards the
            // board is the mirror of the sun about +Z.
            let to_board = [sun[0], sun[1], -sun[2]];
            let position = [
                -to_board[0] * distance,
                -to_board[1] * distance,
                -to_board[2] * distance,
            ];
            let solved = solve(
                &backend,
                scene_data.clone(),
                &[(position, to_board, to_board)],
                sun,
            );
            assert_eq!(solved.store.events.len(), 1, "{label} at {distance} m");
            let fill = dequantize_fill_ratio(solved.store.events.fill_ratio_u16[0]);
            let omega_sun = solar_disk_solid_angle(0.266);
            let expected_area = 16.0;
            for area in &solved.patch_areas {
                assert!(
                    (area - expected_area).abs() / expected_area < 1.0e-3,
                    "{label} patch area {area}"
                );
            }
            let params = DisabilityParams::default();
            let scan = disability_scan(&solved.store, &solved.catalog, &params, false)
                .expect("scan");
            results.push((
                label, distance, fill, scan.detectors[0].max_lv,
                scan.detectors[0].peak_irradiance, omega_sun,
            ));
        }
    }
    let find = |label: &str, distance: f64| {
        *results
            .iter()
            .find(|(name, d, _, _, _, _)| *name == label && *d == distance)
            .expect("case")
    };
    for distance in [50.0_f64, 500.0] {
        let coarse = find("coarse", distance);
        let fine = find("fine", distance);
        assert!(
            relative(coarse.2, fine.2) < 1.0e-2,
            "fill {distance} m: {} vs {}", coarse.2, fine.2
        );
        assert!(
            relative(coarse.3, fine.3) < 1.0e-2,
            "Lv {distance} m: {} vs {}", coarse.3, fine.3
        );
        assert!(
            relative(coarse.4, fine.4) < 1.0e-2,
            "irradiance {distance} m: {} vs {}", coarse.4, fine.4
        );
        assert!(coarse.3 > 0.0 && fine.3 > 0.0);
        // 50 m: the board overfills the solar disk (f = 1); 500 m: cropped.
        let omega = 16.0 * sun[2] / (distance * distance);
        let expected_fill = (omega / coarse.5).min(1.0);
        assert!(
            (coarse.2 - expected_fill).abs() < 5.0e-3,
            "analytic fill {distance} m: {} vs {}", coarse.2, expected_fill
        );
    }
    let near = find("coarse", 50.0);
    let far = find("coarse", 500.0);
    assert_eq!(near.2, 1.0, "a 50 m board shows the full solar disk");
    assert!(far.2 < 0.99, "a 500 m board crops the disk: {}", far.2);
    println!(
        "V-02 coarse/fine: f(50m)={:.6} f(500m)={:.6} Lv(50m)={:.3} Lv(500m)={:.3}",
        near.2, far.2, near.3, far.3
    );
}

/// V-03: two groups at theta 5 and 15 degrees add per-path veiling luminance.
#[test]
fn v03_two_groups_add_their_own_veiling_luminance() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan device required for V-03");
    let sun = sun_direction();
    let eye = [1.0, 0.0, 0.0];
    let reflectance = 0.5_f32;
    let mut builder = SceneBuilder::new(vec![
        Material::constant(reflectance).expect("material"),
    ]);
    let mut thetas = Vec::new();
    for theta in [5.0_f64, 15.0] {
        let direction = direction_at(theta);
        // A mirror whose normal bisects the sun and the wanted direction.
        let normal = unit([
            sun[0] - direction[0],
            sun[1] - direction[1],
            sun[2] - direction[2],
        ]);
        let center = [
            direction[0] * 50.0,
            direction[1] * 50.0,
            direction[2] * 50.0,
        ];
        builder.add_quad(&patch(center, normal, 4.0), 0);
        thetas.push(theta);
    }
    let scene_data = builder.build();
    let solved = solve(&backend, scene_data, &[([0.0, 0.0, 0.0], eye, eye)], sun);
    assert_eq!(solved.store.events.len(), 2, "one path per group");
    for fill in &solved.store.events.fill_ratio_u16 {
        assert_eq!(dequantize_fill_ratio(*fill), 1.0, "both patches overfill");
    }
    let params = DisabilityParams::default();
    let scan = disability_scan(&solved.store, &solved.catalog, &params, false)
        .expect("scan");
    let row = scan.detectors[0];
    let expected_irradiance = DNI_W2 * f64::from(reflectance) * 2.0;
    assert!(
        relative(row.peak_irradiance, expected_irradiance) < 1.0e-3,
        "irradiance {} vs {}",
        row.peak_irradiance,
        expected_irradiance
    );
    let mut expected_lv = 0.0;
    for theta in [5.0_f64, 15.0] {
        let corneal = DNI_LUX * f64::from(reflectance) * theta.to_radians().cos();
        expected_lv += veil_luminance(corneal, theta, params.age, params.pigmentation_p);
    }
    assert!(
        relative(row.max_lv, expected_lv) < 1.0e-3,
        "Lv {} vs {} (a mean-angle shortcut would give {})",
        row.max_lv,
        expected_lv,
        veil_luminance(DNI_LUX * f64::from(reflectance) * 2.0, 10.0,
                       params.age, params.pigmentation_p)
    );
    // The naive "average angle" result is far away, so the test is not degenerate.
    assert!(relative(row.max_lv,
        veil_luminance(DNI_LUX * f64::from(reflectance) * 2.0, 10.0,
                       params.age, params.pigmentation_p)) > 0.1);
    println!(
        "V-03: Lv {:.1} cd/m2 (expected {:.1}), irradiance {:.1} W/m2",
        row.max_lv, expected_lv, row.peak_irradiance
    );
}

/// V-04: direct-sun exemption with and without an occluder.
#[test]
fn v04_direct_sun_exemption_follows_the_shadow_ray() {
    if !enabled() {
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan device required for V-04");
    let sun = sun_direction();
    // The detector looks straight at the sun; one mirror reflects into the
    // eye from 20 degrees off axis.
    let eye = sun;
    let theta = 20.0_f64;
    let direction = {
        // Rotate the sun direction 20 degrees towards +X in the XZ plane.
        let base = sun;
        let rotation = theta.to_radians();
        [
            base[0] * rotation.cos() - base[2] * rotation.sin(),
            base[1],
            base[0] * rotation.sin() + base[2] * rotation.cos(),
        ]
    };
    let normal = unit([
        sun[0] - direction[0],
        sun[1] - direction[1],
        sun[2] - direction[2],
    ]);
    let center = [
        direction[0] * 50.0,
        direction[1] * 50.0,
        direction[2] * 50.0,
    ];
    let params = DisabilityParams {
        age: 60.0,
        pigmentation_p: 0.5,
        lv_threshold: 500.0,
        adaptation_lb: 1000.0,
        exempt_direct_sun: true,
    };
    let mut thresholds = Vec::new();
    for occluder in [false, true] {
        let mut builder = SceneBuilder::new(vec![
            Material::constant(1.0).expect("mirror"),
            Material::constant(0.0).expect("occluder"),
        ]);
        builder.add_quad(&patch(center, normal, 4.0), 0);
        if occluder {
            // A reflectance-0 panel straight between the detector and the sun.
            let blocker = [
                sun[0] * 30.0,
                sun[1] * 30.0,
                sun[2] * 30.0,
            ];
            builder.add_quad(&patch(blocker, [-sun[0], -sun[1], -sun[2]], 6.0), 1);
        }
        let scene_data = builder.build();
        let solved = solve(
            &backend,
            scene_data.clone(),
            &[([0.0, 0.0, 0.0], eye, eye)],
            sun,
        );
        let mut scan = disability_scan(&solved.store, &solved.catalog, &params, true)
            .expect("scan");
        assert_eq!(scan.exceedances.len(), 1, "one exceeding minute (occluder {occluder})");
        let eyes = [eye];
        let positions = [[0.0, 0.0, 0.0]];
        let candidates = shadow_candidates(&scan, &solved.catalog, &eyes, &params);
        assert_eq!(candidates.len(), 1, "the sun out-glares the reflection");
        // Re-commit for the shadow trace (solve released its scene).
        let handle = backend.commit_scene(scene_data).expect("shadow scene");
        let visible = sun_visibility(
            &backend,
            &handle,
            &solved.catalog,
            &positions,
            &candidates,
            TraceOptions::default(),
        )
        .expect("shadow trace");
        backend.release_scene(&handle);
        let minutes = scan.catalog_minutes;
        apply_exemptions(
            &mut scan,
            &candidates,
            &visible,
            solved.store.time_step_minutes,
            minutes,
        );
        thresholds.push((occluder, scan.detectors[0].exceeded_minutes,
                         scan.detectors[0].exempted_minutes, visible[0]));
        // Exemptions off: identical in both cases.
        let off = DisabilityParams {
            exempt_direct_sun: false,
            ..params
        };
        let plain = disability_scan(&solved.store, &solved.catalog, &off, false)
            .expect("plain scan");
        assert_eq!(plain.detectors[0].exceeded_minutes, 1.0);
        assert_eq!(plain.detectors[0].exempted_minutes, 0.0);
    }
    let open = thresholds[0];
    let blocked = thresholds[1];
    assert!(!open.0 && open.3, "the sun is visible without an occluder");
    assert_eq!(open.1, 0.0, "exempted minute leaves exceeded");
    assert_eq!(open.2, 1.0, "one exempted minute");
    assert!(blocked.0 && !blocked.3, "the occluder blocks the sun");
    assert_eq!(blocked.1, 1.0, "blocked sun keeps the minute exceeded");
    assert_eq!(blocked.2, 0.0, "nothing exempted");
    println!(
        "V-04: visible {} -> exceeded {} / exempted {}; blocked -> exceeded {} / exempted {}",
        open.3, open.1, open.2, blocked.1, blocked.2
    );
}

/// Keep the unused-import warnings honest when the GPU tests are off.
#[test]
fn catalog_helper_is_consistent() {
    let sun = sun_direction();
    let catalog = catalog_for(sun);
    assert_eq!(catalog.samples.len(), 1);
    assert_eq!(catalog.grid.cell_times.len(), 1);
    let _ = SolarOptions::default();
    let _ = AtomicBool::new(false);
}
