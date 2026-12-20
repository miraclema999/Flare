//! R3 PR7: analytic two/three-mirror sequence coverage and stage timing.
//!
//! The reference is an f64 host trace of every ordered, non-repeating plane
//! sequence, not a high-sample GPU run. Run with FLARE_VULKAN_TEST=1,
//! --nocapture and --test-threads=1. No annual research scene is used.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use flare_core::{
    candidate_fields, Backend, CullDetector, CullGroup, CullTriangle, Instance, Material,
    MeshRange, SceneData, SolarCatalog, SolarSample, TraceOptions, Vec3, WINDOW_TYPE,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, prepare_scene_adaptive, solve_glare,
    trace_detector_time_paths, AdaptiveSamplingOptions, AdaptiveSamplingReport,
    SolveInput, SolveOptions, SolveOutput,
};
use flare_vulkan::{build_rough_geometry, VulkanBackend};

const DETECTOR_POSITION: [f64; 3] = [-10.0, 0.0, 0.0];
const DETECTOR_AXIS: [f64; 3] = [1.0, 0.0, 0.0];
const SOLAR_DISK_DEGREES: f64 = 0.266;

fn enabled() -> bool {
    std::env::var_os("FLARE_VULKAN_TEST").is_some()
}

fn plane_scene(plane_count: usize) -> SceneData {
    // detector -> M0 -> M1 -> M2 follows +X, +Y, +Z, +X. The three
    // non-coplanar finite patches cannot occlude an earlier leg of that chain.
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
        (
            Vec3::new(0.0, 10.0, 10.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
        ),
    ];
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_faces = Vec::new();
    for (plane, (center, normal, tangent)) in mirrors.into_iter().enumerate().take(plane_count) {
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
        // `triangle_faces` contains flattened source-face indices, not plane
        // group ids. Each triangle therefore has a distinct index even though
        // both triangles of a quad belong to one reflection group.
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

fn catalog(plane_count: usize) -> SolarCatalog {
    let direction = if plane_count == 2 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let samples = vec![SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: 0.0,
        altitude_degrees: 90.0,
        azimuth_degrees: 0.0,
        direction,
        illuminance: 100_000.0,
        dni_w_m2: 1000.0,
        hoy: 0.0,
    }];
    let grid = flare_core::SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

fn groups_of(prepared: &flare_pipeline::PreparedScene) -> Vec<CullGroup> {
    (0..prepared.group_normals.len())
        .map(|index| CullGroup {
            normal: prepared.group_normals[index],
            point: prepared.group_points[index],
        })
        .collect()
}

fn triangles_of(scene: &SceneData) -> Vec<CullTriangle> {
    scene.triangles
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
        .collect()
}

struct SolveRun {
    sequences: Vec<Vec<u32>>,
    output: SolveOutput,
    prepare_seconds: f64,
    adaptive: AdaptiveSamplingReport,
}

fn solve_recall(
    backend: &VulkanBackend,
    plane_count: usize,
    samples: u32,
    seed: u64,
    cull_backend: u8,
    add_unrelated_detector: bool,
    adaptive_rounds: u32,
) -> SolveRun {
    let scene = plane_scene(plane_count);
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let mut detectors = vec![(DETECTOR_POSITION, DETECTOR_AXIS, 0_u32)];
    if add_unrelated_detector {
        // Detector 0 keeps its id and therefore exactly the same coarse rays.
        // Detector 1 is not part of the scored origin set, but its rays may
        // discover a sequence shared with detector 0.
        detectors.push(([-2.0, 0.0, 0.0], DETECTOR_AXIS, 1_u32));
    }
    let prepare_started = Instant::now();
    let prepared = if adaptive_rounds == 0 {
        prepare_scene(
            backend, &handle, &scene, &detectors, samples, seed,
            TraceOptions::default(), &|| false,
        ).expect("prepare")
    } else {
        prepare_scene_adaptive(
            backend, &handle, &scene, &detectors, samples, seed,
            TraceOptions::default(),
            AdaptiveSamplingOptions {
                max_rounds: adaptive_rounds,
                ..AdaptiveSamplingOptions::default()
            },
            &|| false,
        ).expect("adaptive prepare")
    };
    let prepare_seconds = prepare_started.elapsed().as_secs_f64();
    let groups = groups_of(&prepared);
    let triangles = triangles_of(&scene);
    let patch_areas = compute_coplanar_patch_areas(&triangles, &prepared.group_of_triangle);
    let (rough_tris, rough_mats, face_count, rough_faces) = build_rough_geometry(&scene, &[None]);
    let solve_rough = flare_pipeline::SolveRough {
        triangles: &rough_tris,
        materials: &rough_mats,
        face_count,
        rough_face_count: rough_faces,
    };
    let cull_detectors: Vec<CullDetector> = detectors
        .iter()
        .map(|(position, axis, _)| CullDetector { position: *position, axis: *axis })
        .collect();
    let eyes: Vec<[f64; 3]> = detectors.iter().map(|(_, axis, _)| *axis).collect();
    let target_types = vec![0_u8; detectors.len()];
    let catalog = catalog(plane_count);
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
        face_count: triangles.len(),
        patch_areas: &patch_areas,
        receiver_normals: &[],
        rough: if rough_tris.is_empty() { None } else { Some(&solve_rough) },
        catalog: Some(&catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: SOLAR_DISK_DEGREES,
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
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    let output = solve_glare(backend, &handle, &input, &options, &|| false, &|_, _| {})
        .expect("solve");
    SolveRun {
        sequences: prepared.sequences,
        output,
        prepare_seconds,
        adaptive: prepared.adaptive,
    }
}

fn ordered_sequences(plane_count: usize) -> Vec<Vec<u32>> {
    fn visit(prefix: &mut Vec<u32>, remaining: &mut Vec<u32>, output: &mut Vec<Vec<u32>>) {
        if !prefix.is_empty() {
            output.push(prefix.clone());
        }
        for index in 0..remaining.len() {
            let group = remaining.remove(index);
            prefix.push(group);
            visit(prefix, remaining, output);
            prefix.pop();
            remaining.insert(index, group);
        }
    }
    let mut output = Vec::new();
    visit(&mut Vec::new(), &mut (0..plane_count as u32).collect(), &mut output);
    output.sort_by(|first, second| first.len().cmp(&second.len()).then_with(|| first.cmp(second)));
    output
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ClassifiedEvent {
    luminance: f64,
    severity: u8,
    rule_qualified: bool,
    standard_flags: u8,
}

type EventMap = BTreeMap<Vec<u32>, ClassifiedEvent>;

fn analytic_reference(
    backend: &VulkanBackend,
    plane_count: usize,
) -> EventMap {
    let scene = plane_scene(plane_count);
    let handle = backend.commit_scene(scene.clone()).expect("reference scene");
    // Empty detectors bypass coarse tracing and return only the plane registry.
    let prepared = prepare_scene(
        backend,
        &handle,
        &scene,
        &[],
        0,
        0,
        TraceOptions::default(),
        &|| false,
    )
    .expect("reference registry");
    let groups = groups_of(&prepared);
    let sequences = ordered_sequences(plane_count);
    let catalog = catalog(plane_count);
    let traced = trace_detector_time_paths(
        backend,
        &handle,
        &scene,
        DETECTOR_POSITION,
        DETECTOR_AXIS,
        &groups,
        &sequences,
        &prepared.group_of_triangle,
        catalog.samples[0].direction,
        TraceOptions::default(),
        SOLAR_DISK_DEGREES,
        true,
    )
    .expect("f64 reference trace");
    let mut reference = EventMap::new();
    for path in traced.paths {
        let (luminance, _, severity, rule_qualified, standard_flags) = candidate_fields(
            path.direction,
            DETECTOR_AXIS,
            catalog.samples[0].illuminance,
            path.throughput,
            path.distance,
            WINDOW_TYPE,
            catalog.samples[0].direction,
        )
        .expect("reference candidate fields");
        let sequence = sequences[path.sequence_index as usize].clone();
        let actual_groups: Vec<u32> = path
            .hit_triangles
            .iter()
            .map(|triangle| prepared.group_of_triangle[*triangle as usize])
            .collect();
        assert_eq!(actual_groups, sequence, "host path must match its analytic sequence");
        assert!(reference
            .insert(
                sequence,
                ClassifiedEvent { luminance, severity, rule_qualified, standard_flags },
            )
            .is_none());
    }
    backend.release_scene(&handle);
    reference
}

fn observed_events(run: &SolveRun) -> EventMap {
    let events = &run.output.store.events;
    let mut observed = EventMap::new();
    for index in 0..events.len() {
        if events.detector_index[index] != 0 || events.time_index[index] != 0 {
            continue;
        }
        let sequence = run.sequences[events.sequence_index[index] as usize].clone();
        let value = ClassifiedEvent {
            luminance: f64::from(events.luminance[index]),
            severity: events.severity[index],
            rule_qualified: events.rule_qualified[index] != 0,
            standard_flags: events.standard_flags[index],
        };
        assert!(observed.insert(sequence, value).is_none(), "duplicate structural event");
    }
    observed
}

#[derive(Debug)]
struct Metrics {
    sequence_hits: usize,
    sequence_total: usize,
    event_hits: usize,
    event_total: usize,
    extra_events: usize,
    reference_peak: f64,
    observed_peak: f64,
    peak_absolute_error: f64,
    peak_relative_error: f64,
    classification_flips: usize,
}

fn metrics(reference: &EventMap, run: &SolveRun) -> Metrics {
    let observed = observed_events(run);
    let discovered: BTreeSet<&Vec<u32>> = run.sequences.iter().collect();
    let true_sequences: BTreeSet<&Vec<u32>> = reference.keys().filter(|key| key.len() > 1).collect();
    let sequence_hits = true_sequences.intersection(&discovered).count();
    let event_hits = reference.keys().filter(|key| observed.contains_key(*key)).count();
    let extra_events = observed.keys().filter(|key| !reference.contains_key(*key)).count();
    let reference_peak = reference.values().fold(0.0_f64, |peak, event| peak.max(event.luminance));
    let observed_peak = observed.values().fold(0.0_f64, |peak, event| peak.max(event.luminance));
    let peak_absolute_error = (observed_peak - reference_peak).abs();
    let peak_relative_error = if reference_peak > 0.0 {
        peak_absolute_error / reference_peak
    } else {
        peak_absolute_error
    };
    let keys: BTreeSet<&Vec<u32>> = reference.keys().chain(observed.keys()).collect();
    let classification_flips = keys
        .into_iter()
        .filter(|key| {
            let expected = reference.get(*key);
            let actual = observed.get(*key);
            expected.map(|event| (event.severity, event.rule_qualified, event.standard_flags))
                != actual.map(|event| (event.severity, event.rule_qualified, event.standard_flags))
        })
        .count();
    Metrics {
        sequence_hits,
        sequence_total: true_sequences.len(),
        event_hits,
        event_total: reference.len(),
        extra_events,
        reference_peak,
        observed_peak,
        peak_absolute_error,
        peak_relative_error,
        classification_flips,
    }
}

fn print_metrics(
    plane_count: usize,
    samples: u32,
    seed: u64,
    cull_backend: u8,
    run: &SolveRun,
    result: &Metrics,
) {
    let timing = &run.output.timings;
    println!(
        "PR7 mirrors={} samples={} seed={} cull_backend={} sequence={}/{} events={}/{} extra={} peak_ref={:.6} peak={:.6} peak_abs={:.6} peak_rel={:.9} flips={} prepare={:.6}s total={:.6}s gpu_prepare={:.6}s cull={:.6}s trace={:.6}s readback={:.6}s ingest={:.6}s accept={:.6}s verify={:.6}s duplicates={} vram_budget_mb={} worklist_cap={} out_cap={} path={}",
        plane_count,
        samples,
        seed,
        cull_backend,
        result.sequence_hits,
        result.sequence_total,
        result.event_hits,
        result.event_total,
        result.extra_events,
        result.reference_peak,
        result.observed_peak,
        result.peak_absolute_error,
        result.peak_relative_error,
        result.classification_flips,
        run.prepare_seconds,
        timing.total_seconds,
        run.output.gpu_cull.prepare_seconds,
        timing.cull_seconds,
        timing.tracing_seconds,
        timing.readback_seconds,
        timing.ingest_seconds,
        timing.accept_seconds,
        run.output.gpu_cull.verify_seconds,
        run.output.gpu_cull.duplicates,
        run.output.gpu_cull.vram_budget_mb,
        run.output.gpu_cull.worklist_cap,
        run.output.gpu_cull.out_cap,
        run.output.gpu_cull.reason,
    );
}

fn compare_origin_events(before: &SolveRun, after: &SolveRun) -> (usize, usize, usize, usize, usize) {
    let before = observed_events(before);
    let after = observed_events(after);
    let added = after.keys().filter(|key| !before.contains_key(*key)).count();
    let removed = before.keys().filter(|key| !after.contains_key(*key)).count();
    let changed = before
        .iter()
        .filter(|(key, value)| after.get(*key).is_some_and(|other| other != *value))
        .count();
    (before.len(), after.len(), added, removed, changed)
}

#[test]
fn analytic_sequence_coverage_and_stage_timing() {
    if !enabled() {
        eprintln!("set FLARE_VULKAN_TEST=1 to run the sampling coverage matrix");
        return;
    }
    let backend = VulkanBackend::new().expect("Vulkan backend");
    println!("PR7_DEVICE {:?}", backend.device());
    for plane_count in [2_usize, 3] {
        let reference = analytic_reference(&backend, plane_count);
        let expected: Vec<u32> = (0..plane_count as u32).collect();
        assert!(reference.contains_key(&expected), "analytic target chain must be physical");
        assert!(reference.keys().any(|sequence| sequence.len() > 1));
        for cull_backend in [1_u8, 2] {
            for samples in [16_u32, 64, 256, 1024] {
                for seed in [0_u64, 1, 42] {
                    let run = solve_recall(&backend, plane_count, samples, seed, cull_backend, false, 0);
                    let result = metrics(&reference, &run);
                    assert!(run.output.store.s2_evidence.available);
                    if result.event_hits > 0 {
                        let evidence = run.output.store.s2_evidence.rows[0];
                        assert!(evidence.peak_b_0_15 > 30_000.0);
                        let worst = evidence.worst_luminance.expect("solve-time S2 evidence");
                        assert!(worst.first_face < 2, "first-hit face must belong to mirror 0");
                        assert_eq!(worst.detector, 0);
                        assert_eq!(worst.time_index, 0);
                    }
                    print_metrics(plane_count, samples, seed, cull_backend, &run, &result);
                    if samples == 1024 {
                        assert_eq!(result.sequence_hits, result.sequence_total, "1024-sample sequence recall");
                        assert_eq!(result.event_hits, result.event_total, "1024-sample event recall");
                        assert_eq!(result.extra_events, 0, "1024-sample false positives");
                        assert_eq!(result.classification_flips, 0, "1024-sample classification flips");
                        assert!(result.peak_relative_error <= 2.0e-6, "1024-sample peak error");
                    }
                }
            }
            // Shared sequence discovery is a real dependency, not an assumed
            // invariance: adding an unrelated output point may recover a sequence
            // that detector 0's own coarse rays missed.
            for samples in [16_u32, 64] {
                for seed in [0_u64, 1, 42] {
                    let before = solve_recall(&backend, plane_count, samples, seed, cull_backend, false, 0);
                    let after = solve_recall(&backend, plane_count, samples, seed, cull_backend, true, 0);
                    let (before_count, after_count, added, removed, changed) =
                        compare_origin_events(&before, &after);
                    let before_sequences: BTreeSet<&Vec<u32>> = before.sequences.iter().collect();
                    let shared_added = after.sequences.iter()
                        .filter(|sequence| !before_sequences.contains(*sequence))
                        .count();
                    println!(
                        "PR7_EXTRA mirrors={} samples={} seed={} cull_backend={} origin_before={} origin_after={} origin_added={} origin_removed={} origin_changed={} shared_sequences_added={}",
                        plane_count,
                        samples,
                        seed,
                        cull_backend,
                        before_count,
                        after_count,
                        added,
                        removed,
                        changed,
                        shared_added,
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "explicit diagnostic sampling gate; run with Vulkan and one thread"]
fn diagnostic_sampling_exposes_real_counters_and_json() {
    assert!(enabled(), "set FLARE_VULKAN_TEST=1 for the diagnostic gate");
    std::env::set_var("FLARE_TRACE_SAMPLE_MODULUS", "1");
    std::env::set_var("FLARE_TRACE_SAMPLE_CAP", "64");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    for cull_backend in [1_u8, 2] {
        let run = solve_recall(&backend, 2, 16, 0, cull_backend, false, 0);
        let diagnostics = &run.output.diagnostics;
        assert!(diagnostics.counters.generated.unwrap_or(0) > 0);
        assert!(diagnostics.counters.sequence_matched.unwrap_or(0) > 0);
        assert!(diagnostics.counters.valid_fields >= diagnostics.counters.unique);
        assert_eq!(diagnostics.counters.disk_accepted,
            Some(run.output.store.events.len() as u64));
        assert_eq!(diagnostics.counters.stored,
            Some(run.output.store.events.len() as u64));
        assert_eq!(diagnostics.counters.summarized, Some(0));
        if cull_backend == 1 {
            assert!(diagnostics.counters.traced.is_some());
        } else {
            assert!(diagnostics.counters.traced.is_none());
        }
        assert!(!diagnostics.samples.is_empty());
        assert!(diagnostics.samples.iter().any(|sample| sample.accepted));
        assert!(diagnostics.samples[0].to_json().contains("\"hit_triangles\""));
        println!(
            "DIAG backend={} samples={} dropped={} generated={:?} traced={:?} matched={:?} valid={:?} unique={:?} accepted={:?}",
            cull_backend,
            diagnostics.samples.len(),
            diagnostics.dropped_samples,
            diagnostics.counters.generated,
            diagnostics.counters.traced,
            diagnostics.counters.sequence_matched,
            diagnostics.counters.valid_fields,
            diagnostics.counters.unique,
            diagnostics.counters.disk_accepted,
        );
    }
    std::env::remove_var("FLARE_TRACE_SAMPLE_MODULUS");
    std::env::remove_var("FLARE_TRACE_SAMPLE_CAP");
}

#[test]
#[ignore = "explicit adaptive sampling gate; run with Vulkan and one thread"]
fn adaptive_sampling_preserves_baseline_and_recovers_missed_sequences() {
    assert!(enabled(), "set FLARE_VULKAN_TEST=1 for the adaptive gate");
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let scene = plane_scene(2);
    let handle = backend.commit_scene(scene.clone()).expect("scene");
    let detectors = [(DETECTOR_POSITION, DETECTOR_AXIS, 0_u32)];
    let baseline = prepare_scene(
        &backend, &handle, &scene, &detectors, 16, 1, TraceOptions::default(), &|| false,
    ).expect("baseline prepare");
    let disabled = prepare_scene_adaptive(
        &backend, &handle, &scene, &detectors, 16, 1, TraceOptions::default(),
        AdaptiveSamplingOptions::default(), &|| false,
    ).expect("disabled adaptive prepare");
    assert_eq!(baseline.sequences, disabled.sequences);
    assert!(!disabled.adaptive.enabled);
    let budget_error = prepare_scene_adaptive(
        &backend, &handle, &scene, &detectors, 16, 1, TraceOptions::default(),
        AdaptiveSamplingOptions {
            max_rounds: 1,
            max_supplemental_rays: 1,
            max_sequences: 100,
            ..AdaptiveSamplingOptions::default()
        },
        &|| false,
    ).expect_err("supplemental budget must fail before tracing");
    assert!(budget_error.to_string().contains("budget"));
    backend.release_scene(&handle);

    for plane_count in [2_usize, 3] {
        let reference = analytic_reference(&backend, plane_count);
        let expected: Vec<u32> = (0..plane_count as u32).collect();
        for cull_backend in [1_u8, 2] {
            for seed in [0_u64, 1, 42] {
                let baseline = solve_recall(&backend, plane_count, 16, seed, cull_backend, false, 0);
                let adaptive = solve_recall(&backend, plane_count, 16, seed, cull_backend, false, 4);
                assert!(adaptive.adaptive.enabled);
                assert!(adaptive.adaptive.supplemental_rays > 0);
                assert!(adaptive.sequences.starts_with(&baseline.sequences));
                let before = observed_events(&baseline);
                let after = observed_events(&adaptive);
                for (sequence, value) in &before {
                    assert_eq!(after.get(sequence), Some(value), "baseline event changed");
                }
                assert!(adaptive.sequences.contains(&expected), "target sequence was not recovered");
                let result = metrics(&reference, &adaptive);
                assert_eq!(result.event_hits, result.event_total);
                assert_eq!(result.extra_events, 0);
                assert_eq!(result.classification_flips, 0);
                let repeat = solve_recall(&backend, plane_count, 16, seed, cull_backend, false, 4);
                assert_eq!(adaptive.sequences, repeat.sequences);
                assert_eq!(observed_events(&adaptive), observed_events(&repeat));
                println!(
                    "ADAPT mirrors={} backend={} seed={} rounds={} rays={} stable={} incomplete={}",
                    plane_count,
                    cull_backend,
                    seed,
                    adaptive.adaptive.rounds.len(),
                    adaptive.adaptive.supplemental_rays,
                    adaptive.adaptive.stable,
                    adaptive.adaptive.incomplete,
                );
            }
        }
    }
}
