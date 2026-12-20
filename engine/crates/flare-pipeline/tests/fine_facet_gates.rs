//! 1.9.0 G190-02a/G190-02b: plane-mirror energy conservation.
//!
//! G190-02a keeps production coplanar merging on: a 50 x 50 m mirror split into
//! 2 / 200 / 20,000 triangles must stay inside `rho * DNI +- 0.5%`.
//!
//! G190-02b sets the test-only `FLARE_DISABLE_COPLANAR_MERGE=1` switch so every
//! triangle is its own plane group, and uses 800 / 5,000 / 20,000 fine facets
//! (`Omega <= 4 Omega_sun`). The sum of the per-event fill ratios must stay
//! inside `rho * DNI +- 1.5%`.
//!
//! Set `FLARE_VULKAN_TEST=1` to run it (the solve uses the Vulkan backend).

use flare_core::{
    Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange, SceneData,
    SkyGrid, SolarCatalog, SolarSample, TraceOptions, Vec3,
};
use flare_pipeline::{compute_coplanar_patch_areas, prepare_scene, solve_glare, SolveInput, SolveOptions};
use flare_vulkan::{build_rough_geometry, VulkanBackend};

const DNI_W2: f64 = 1000.0;
const RHO: f64 = 0.27;

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

/// A 50 x 50 m horizontal mirror split into `divisions^2 * 2` triangles.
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
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(RHO as f32).expect("mirror")],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

/// Sun direction pointing to the sun: 0.6 / 0.8 split (about 53 deg altitude).
const SUN: [f64; 3] = [0.0, 0.6, 0.8];
/// Specular view direction from the detector to the mirror origin:
/// `reflect(SUN, +z) = (0, 0.6, -0.8)`.
const VIEW: [f64; 3] = [0.0, 0.6, -0.8];

fn catalog_for(sun: [f64; 3], illuminance: f64) -> SolarCatalog {
    let sample = SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: sun[2].asin().to_degrees(),
        azimuth_degrees: 90.0,
        direction: sun,
        illuminance,
        dni_w_m2: DNI_W2,
        hoy: 0.0,
    };
    let samples = vec![sample];
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

fn catalog() -> SolarCatalog {
    catalog_for(SUN, DNI_W2 * 94.0)
}

struct PlaneRun {
    events: usize,
    fill_sum: f64,
    irradiance: f64,
    candidates: u64,
    accepted: u64,
    worklist_items: u64,
    worklist_times: u64,
    traced_events: u64,
    sequences: usize,
}

fn solve_plane_output(
    backend: &VulkanBackend,
    divisions: u32,
    distance: f64,
    fine_mode: u8,
    cull_backend: u8,
    sun_direction: [f64; 3],
    view_direction: [f64; 3],
    illuminance_lux: f64,
    detector_origin: Option<[f64; 3]>,
    vertical_wall: bool,
) -> (flare_pipeline::SolveOutput, usize) {
    let mut scene = plane_scene(divisions);
    if vertical_wall {
        for vertex in &mut scene.vertices {
            *vertex = Vec3::new(0.0, vertex.x, 100.0 + vertex.y);
        }
    }
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let detector_position = detector_origin.unwrap_or([
        -view_direction[0] * distance,
        -view_direction[1] * distance,
        -view_direction[2] * distance,
    ]);
    let detectors = [(detector_position, view_direction, 0_u32)];
    let prepared = prepare_scene(
        backend,
        &handle,
        &scene,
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
    let (rough_tris, rough_mats, face_count, rough_faces) = build_rough_geometry(&scene, &[None]);
    let solve_rough = flare_pipeline::SolveRough {
        triangles: &rough_tris,
        materials: &rough_mats,
        face_count,
        rough_face_count: rough_faces,
    };
    let cull_detectors = vec![CullDetector {
        position: detectors[0].0,
        axis: detectors[0].1,
    }];
    let eyes = vec![detectors[0].1];
    let catalog = catalog_for(sun_direction, illuminance_lux);
    let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|sample| sample.direction).collect();
    let illuminances: Vec<f64> =
        catalog.samples.iter().map(|sample| sample.illuminance).collect();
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
        target_types: &[0],
        triangle_faces: &triangle_faces,
        face_count: 0,
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: if rough_tris.is_empty() { None } else { Some(&solve_rough) },
        catalog: Some(&catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 1,
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: fine_mode,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    (output, prepared.sequences.len())
}

fn solve_plane(
    backend: &VulkanBackend,
    divisions: u32,
    distance: f64,
    fine_mode: u8,
    cull_backend: u8,
) -> PlaneRun {
    let (output, sequences) = solve_plane_output(
        backend, divisions, distance, fine_mode, cull_backend,
        SUN, VIEW, DNI_W2 * 94.0, None, false,
    );
    let events = &output.store.events;
    let fill_sum: f64 = events
        .fill_ratio_u16
        .iter()
        .map(|value| f64::from(*value) / f64::from(u16::MAX))
        .sum();
    PlaneRun {
        events: events.len(),
        fill_sum,
        irradiance: RHO * DNI_W2 * fill_sum,
        candidates: output.counters.candidates,
        accepted: output.counters.accepted,
        worklist_items: output.gpu_cull.worklist_items,
        worklist_times: output.gpu_cull.worklist_times,
        traced_events: output.gpu_cull.traced_events,
        sequences,
    }
}

#[test]
fn g190_02_plane_mirror_energy_conservation() {
    if !enabled() {
        eprintln!("set FLARE_VULKAN_TEST=1 to run the 1.9.0 fine-facet gates");
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan backend");

    // G190-02a: production coplanar merging, detector 2 m above the mirror.
    // Both cull tracks must conserve: 1 = CPU sky-grid, 2 = GPU fused.
    for cull_backend in [1_u8, 2] {
        for divisions in [1_u32, 10, 100] {
            let run = solve_plane(&backend, divisions, 2.0, 1, cull_backend);
            let relative = (run.irradiance - RHO * DNI_W2).abs() / (RHO * DNI_W2);
            println!(
                "G190-02a backend={} triangles={} events={} fill_sum={:.9} I={:.6} W/m2 rel={:.2e}",
                cull_backend,
                2 * divisions * divisions,
                run.events,
                run.fill_sum,
                run.irradiance,
                relative
            );
            assert!(
                relative <= 5.0e-3,
                "G190-02a backend={cull_backend} triangles={} relative error {relative:.4e} exceeds 0.5%",
                2 * divisions * divisions
            );
        }
    }

    // G190-02b: merging disabled, fine facets at 150 * edge distance.
    std::env::set_var("FLARE_DISABLE_COPLANAR_MERGE", "1");
    for cull_backend in [1_u8, 2] {
        for divisions in [20_u32, 50, 100] {
            let edge = 50.0 / f64::from(divisions);
            let distance = 150.0 * edge;
            let run = solve_plane(&backend, divisions, distance, 1, cull_backend);
            let relative = (run.irradiance - RHO * DNI_W2).abs() / (RHO * DNI_W2);
            println!(
                "G190-02b backend={} triangles={} d={:.2} m events={} fill_sum={:.9} I={:.6} W/m2 rel={:.2e} seq={} wl={} wt={} traced={} cand={} acc={}",
                cull_backend,
                2 * divisions * divisions,
                distance,
                run.events,
                run.fill_sum,
                run.irradiance,
                relative,
                run.sequences,
                run.worklist_items,
                run.worklist_times,
                run.traced_events,
                run.candidates,
                run.accepted
            );
            assert!(
                relative <= 1.5e-2,
                "G190-02b backend={cull_backend} triangles={} relative error {relative:.4e} exceeds 1.5%",
                2 * divisions * divisions
            );
        }
    }
    std::env::remove_var("FLARE_DISABLE_COPLANAR_MERGE");
}

type T05Key = (u32, u32, u32);
type T05Value = (u32, u32, u32, u16, u8, u8, u8, u32);

fn t05_rows(output: &flare_pipeline::SolveOutput) -> std::collections::BTreeMap<T05Key, T05Value> {
    let events = &output.store.events;
    assert!(events.s2_evidence_available);
    assert_eq!(events.geom.len(), events.len());
    (0..events.len()).map(|index| {
        let key = (
            events.detector_index[index],
            events.time_index[index],
            events.sequence_index[index],
        );
        let value = (
            events.luminance[index].to_bits(),
            events.theta[index].to_bits(),
            events.geom[index].theta_elev_deg.to_bits(),
            events.fill_ratio_u16[index],
            events.standard_flags[index],
            events.rule_qualified[index],
            events.severity[index],
            events.s2_evidence[index].first_face,
        );
        (key, value)
    }).collect()
}

#[test]
#[ignore = "explicit R3 T05 CPU/GPU fine-facet boundary gate"]
fn t05_fine_cpu_gpu_flags_geometry_and_fill_match() {
    assert!(enabled(), "set FLARE_VULKAN_TEST=1 for T05");
    std::env::set_var("FLARE_DISABLE_COPLANAR_MERGE", "1");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    for elevation in [14.99_f64, 15.01] {
        let radians = elevation.to_radians();
        let sun = [-radians.cos(), 0.0, radians.sin()];
        let view = [radians.cos(), 0.0, radians.sin()];
        let illuminance = 2500.0 * std::f64::consts::PI / RHO;
        let mut scene = plane_scene(20);
        for vertex in &mut scene.vertices {
            *vertex = Vec3::new(0.0, vertex.x, 100.0 + vertex.y);
        }
        let triangle = scene.triangles[0];
        let mut centroid = [0.0_f64; 3];
        for slot in triangle {
            let vertex = scene.vertices[slot as usize];
            centroid[0] += f64::from(vertex.x) / 3.0;
            centroid[1] += f64::from(vertex.y) / 3.0;
            centroid[2] += f64::from(vertex.z) / 3.0;
        }
        let origin = [
            centroid[0] - view[0] * 375.0,
            centroid[1] - view[1] * 375.0,
            centroid[2] - view[2] * 375.0,
        ];
        let cpu = solve_plane_output(
            &backend, 20, 375.0, 1, 1, sun, view, illuminance, Some(origin), true,
        ).0;
        let gpu = solve_plane_output(
            &backend, 20, 375.0, 1, 2, sun, view, illuminance, Some(origin), true,
        ).0;
        println!(
            "T05_COUNT target={} cpu_candidates={} cpu_accepted={} gpu_candidates={} gpu_accepted={}",
            elevation,
            cpu.counters.candidates,
            cpu.counters.accepted,
            gpu.counters.candidates,
            gpu.counters.accepted,
        );
        let cpu_rows = t05_rows(&cpu);
        let gpu_rows = t05_rows(&gpu);
        assert!(!cpu_rows.is_empty());
        assert_eq!(cpu_rows, gpu_rows, "T05 elevation {elevation}");
        let events = &cpu.store.events;
        println!(
            "T05_TRACE target={} origin={:?} elevations={:?}",
            elevation,
            origin,
            events.geom.iter().map(|row| row.theta_elev_deg).collect::<Vec<_>>(),
        );
        let mut central = None;
        for index in 0..events.len() {
            let actual = events.geom[index].theta_elev_deg;
            if (f64::from(actual) - elevation).abs() < 0.01 {
                central = Some(index);
                break;
            }
        }
        let central = central.expect("central 14.99/15.01 event");
        assert!((f64::from(events.luminance[central]) - 2500.0).abs() < 1.0e-3);
        let violation = events.standard_flags[central]
            & flare_core::STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED != 0;
        assert_eq!(violation, elevation < 15.0, "S2 tier boundary at {elevation}");
        println!(
            "T05 elevation={} events={} central_flags={} theta={} phi={} fill={} face={}",
            elevation,
            cpu_rows.len(),
            events.standard_flags[central],
            events.theta[central],
            events.geom[central].theta_elev_deg,
            events.fill_ratio_u16[central],
            events.s2_evidence[central].first_face,
        );
    }
    std::env::remove_var("FLARE_DISABLE_COPLANAR_MERGE");
}
