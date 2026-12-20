//! Review §9.1 London 4B validation harness (opt-in).
//!
//! Reads the read-only scene exported by `.tmp/export_london_binary.py`
//! (`FLARE_LONDON_BIN`, default `D:\Flare\.tmp\london_4b_review.bin`),
//! prepares the full 57,046-detector scene ONCE, and then solves selected
//! detectors against that fixed global sequence table. Modes:
//!   FLARE_LONDON_REVIEW=prepare   just prepare and report counts
//!   FLARE_LONDON_REVIEW=hotspots  five review hotspots + four neighbours
//!   FLARE_LONDON_REVIEW=first64   full-city table, first 64 detectors
//!   FLARE_LONDON_REVIEW=slice16   independent first-16 prepare (historical)
//!   FLARE_LONDON_REVIEW=slice64   independent first-64 prepare (historical)
//!   FLARE_LONDON_REVIEW=staged    fixed-table Summary batches [START,END)
//!   FLARE_LONDON_REVIEW=profile   citywide legacy rectangle loads only
//! Results are written to `D:\Flare\.tmp\london_review_<mode>.json`.

use std::io::{Read, Write};

use flare_core::{
    generate, Backend, CullDetector, CullGroup, CullTriangle, Instance, Material, MeshRange,
    SceneData, SolarCatalog, SolarOptions, TraceOptions, Vec3,
};
use flare_pipeline::{
    compute_coplanar_patch_areas, prepare_scene, solve_glare, PreparedScene, SolveInput,
    SolveOptions, SolveOutput,
};
use flare_vulkan::VulkanBackend;

const BIN_PATH: &str = r"D:\Flare\.tmp\london_4b_review.bin";
const SCENE_EPSILON: f32 = 0.02;

struct Reader {
    data: Vec<u8>,
    offset: usize,
}

impl Reader {
    fn new(path: &str) -> Self {
        let mut data = Vec::new();
        std::fs::File::open(path)
            .unwrap_or_else(|error| panic!("cannot open {path}: {error}"))
            .read_to_end(&mut data)
            .expect("read London binary");
        Self { data, offset: 0 }
    }
    fn take(&mut self, count: usize) -> &[u8] {
        let end = self.offset + count;
        assert!(end <= self.data.len(), "London binary truncated");
        let slice = &self.data[self.offset..end];
        self.offset = end;
        slice
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
}

struct DetectorData {
    position: [f64; 3],
    axis: [f64; 3],
    eye: [f64; 3],
    target_type: u8,
    id: String,
}

struct LondonData {
    scene: SceneData,
    detectors: Vec<DetectorData>,
    face_count: usize,
}

fn load_london() -> LondonData {
    let path = std::env::var("FLARE_LONDON_BIN").unwrap_or_else(|_| BIN_PATH.into());
    let mut reader = Reader::new(&path);
    assert_eq!(reader.take(4), b"FL4B");
    assert_eq!(reader.u32(), 1);
    let vertex_count = reader.u32() as usize;
    let mut vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        vertices.push(Vec3::new(reader.f32(), reader.f32(), reader.f32()));
    }
    let triangle_count = reader.u32() as usize;
    let mut triangles = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangles.push([reader.u32(), reader.u32(), reader.u32()]);
    }
    let mut triangle_materials = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangle_materials.push(reader.u32());
    }
    let mut triangle_faces = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        triangle_faces.push(reader.u32());
    }
    let mesh_count = reader.u32() as usize;
    let mut mesh_ranges = Vec::with_capacity(mesh_count);
    for _ in 0..mesh_count {
        mesh_ranges.push(MeshRange {
            first_triangle: reader.u32(),
            triangle_count: reader.u32(),
        });
    }
    let mut face_offsets = Vec::with_capacity(mesh_count);
    for _ in 0..mesh_count {
        face_offsets.push(reader.u32());
    }
    let mut source_faces = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        source_faces.push([reader.u32(), reader.u32()]);
    }
    let detector_count = reader.u32() as usize;
    let mut detectors = Vec::with_capacity(detector_count);
    for _ in 0..detector_count {
        let position = [reader.f64(), reader.f64(), reader.f64()];
        let axis = [reader.f64(), reader.f64(), reader.f64()];
        let eye = [reader.f64(), reader.f64(), reader.f64()];
        let target_type = reader.u32() as u8;
        let id_len = reader.u32() as usize;
        let id = String::from_utf8(reader.take(id_len).to_vec()).expect("detector id");
        detectors.push(DetectorData {
            position,
            axis,
            eye,
            target_type,
            id,
        });
    }
    let face_count = triangle_faces
        .iter()
        .copied()
        .max()
        .map(|value| value as usize + 1)
        .unwrap_or(0);
    let scene = SceneData {
        vertices,
        triangles,
        triangle_materials,
        triangle_faces: (0..triangle_count as u32).collect(),
        source_faces,
        mesh_ranges,
        face_offsets,
        instances: (0..mesh_count as u32).map(Instance::identity).collect(),
        materials: vec![
            Material::schlick(0.16).expect("glass Schlick F0=0.16"),
            Material {
                kind: 0,
                value: 0.0,
                padding: [0; 2],
            },
        ],
        tolerance: SCENE_EPSILON / 2.0,
        epsilon: SCENE_EPSILON,
    };
    LondonData {
        scene,
        detectors,
        face_count,
    }
}

fn london_catalog() -> SolarCatalog {
    generate(&SolarOptions {
        year: 2001,
        latitude: 51.5113,
        longitude: -0.0836,
        timezone: 0.0,
        min_altitude: 0.0,
        time_step_minutes: Some(1.0),
        ..Default::default()
    })
    .expect("London 2001 catalog")
}

struct Snapshot {
    groups: Vec<CullGroup>,
    triangles: Vec<CullTriangle>,
    triangle_groups: Vec<u32>,
    group_triangles: Vec<Vec<u32>>,
    patch_areas: Vec<f64>,
}

fn snapshot(scene: &SceneData, prepared: &PreparedScene) -> Snapshot {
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
    Snapshot {
        groups,
        triangles,
        triangle_groups: prepared.group_of_triangle.clone(),
        group_triangles: prepared.group_triangles.clone(),
        patch_areas,
    }
}

fn prepare_full(
    backend: &VulkanBackend,
    handle: &flare_core::SceneHandle,
    data: &LondonData,
) -> PreparedScene {
    let detectors: Vec<([f64; 3], [f64; 3], u32)> = data
        .detectors
        .iter()
        .enumerate()
        .map(|(index, detector)| (detector.position, detector.axis, index as u32))
        .collect();
    prepare_scene(
        backend,
        handle,
        &data.scene,
        &detectors,
        64,
        0,
        TraceOptions::default(),
        &|| false,
    )
    .expect("full London prepare")
}

#[allow(clippy::too_many_arguments)]
fn solve_subset(
    backend: &VulkanBackend,
    handle: &flare_core::SceneHandle,
    data: &LondonData,
    snap: &Snapshot,
    sequences: &[Vec<u32>],
    catalog: &SolarCatalog,
    indices: &[usize],
    summary_only: bool,
) -> Result<SolveOutput, String> {
    let detectors: Vec<CullDetector> = indices
        .iter()
        .map(|&index| CullDetector {
            position: data.detectors[index].position,
            axis: data.detectors[index].axis,
        })
        .collect();
    let eyes: Vec<[f64; 3]> = indices
        .iter()
        .map(|&index| data.detectors[index].eye)
        .collect();
    let target_types: Vec<u8> = indices
        .iter()
        .map(|&index| data.detectors[index].target_type)
        .collect();
    let receiver_normals: Vec<[f64; 3]> = indices
        .iter()
        .map(|&index| data.detectors[index].axis)
        .collect();
    let suns: Vec<[f64; 3]> = catalog
        .samples
        .iter()
        .map(|sample| sample.direction)
        .collect();
    let illuminances: Vec<f64> = catalog
        .samples
        .iter()
        .map(|sample| sample.illuminance)
        .collect();
    let dni: Vec<f64> = catalog
        .samples
        .iter()
        .map(|sample| sample.dni_w_m2)
        .collect();
    let triangle_faces: Vec<u32> = (0..data.scene.triangles.len() as u32).collect();
    let input = SolveInput {
        detectors: &detectors,
        groups: &snap.groups,
        sequences,
        group_triangles: &snap.group_triangles,
        group_bounds: &[],
        triangles: &snap.triangles,
        triangle_groups: &snap.triangle_groups,
        suns: &suns,
        illuminances: &illuminances,
        dni_w_m2: &dni,
        grid: &catalog.grid,
        eyes: &eyes,
        receiver_normals: &receiver_normals,
        target_types: &target_types,
        triangle_faces: &triangle_faces,
        face_count: data.face_count,
        patch_areas: &snap.patch_areas,
        rough: None,
        catalog: Some(catalog),
    };
    let options = SolveOptions {
        solar_disk_degrees: 0.266,
        time_step_minutes: 1.0,
        max_distance: 0.0,
        retain_candidates: 0,
        chunk_detectors: 64,
        trace: TraceOptions::default(),
        enable_ggx: false,
        cull_backend: 2,
        vram_budget_mb: 0,
        summary_only,
        disk_integration: false,
        fine_facet_mode: 1,
        fine_facet_omega_ratio: 1.0,
        mixed_cull: false,
    };
    solve_glare(backend, handle, &input, &options, &|| false, &|_, _| {})
        .map_err(|error| error.to_string())
}

fn result_path(mode: &str, ext: &str) -> String {
    let tag = std::env::var("FLARE_LONDON_TAG").unwrap_or_default();
    assert!(tag
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'));
    format!(r"D:\Flare\.tmp\london_review_{mode}{tag}.{ext}")
}

fn write_json(mode: &str, body: &str) {
    let path = result_path(mode, "json");
    std::fs::write(&path, body).expect("write London result");
    println!("wrote {path}");
}

fn solve_fingerprint(output: &SolveOutput) -> (u64, usize) {
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    let events = &output.store.events;
    feed(format!("{:?}", output.face_severity).as_bytes());
    for values in [
        &events.detector_index,
        &events.sequence_index,
        &events.time_index,
    ] {
        for value in values.iter() {
            feed(&value.to_le_bytes());
        }
    }
    for value in &events.luminance {
        feed(&value.to_bits().to_le_bytes());
    }
    for value in &events.theta {
        feed(&value.to_bits().to_le_bytes());
    }
    for value in &events.severity {
        feed(&[*value]);
    }
    for value in &events.standard_flags {
        feed(&[*value]);
    }
    (hash, events.len())
}

// Keep the historical fingerprint for continuity and separately cover the
// remaining event columns. Compare float bit patterns, including NaNs.
fn detail_fingerprint(output: &SolveOutput) -> u64 {
    let e = &output.store.events;
    let mut h = 0xcbf29ce484222325u64;
    let mut push = |bits: u32| {
        h = (h ^ u64::from(bits)).wrapping_mul(0x100000001b3);
    };
    for &value in &e.rule_qualified {
        push(value.into());
    }
    for &value in &e.fill_ratio_u16 {
        push(value.into());
    }
    for &value in &e.receiver_cosine {
        push(value.to_bits());
    }
    for row in &e.geom {
        for x in [
            row.first_hit_dist_m,
            row.theta_elev_deg,
            row.theta_sun_deg,
            row.omega_patch_sr,
            row.fill_ratio,
            row.horizontal_deg,
        ] {
            push(x.to_bits());
        }
        push(row.group_and_bounce);
    }
    push(e.s2_evidence_available as u32);
    h
}

// Keys added between the archived supplements 3 and 4 (zero-based).
// Re-evaluate the single-bounce facet independently of the GPU candidate list.
fn audit_slice64(
    data: &LondonData,
    snap: &Snapshot,
    prepared: &PreparedScene,
    catalog: &SolarCatalog,
    output: &SolveOutput,
) {
    let seq = &prepared.sequences[185];
    assert_eq!(seq.len(), 1);
    let group = seq[0] as usize;
    let faces = &snap.group_triangles[group];
    assert_eq!(faces.len(), 1, "expected unmerged group {group}: {faces:?}");
    let face = faces[0] as usize;
    let t = &snap.triangles[face];
    let events = &output.store.events;
    println!(
        "slice64 group={group} face={face} vertices={:?}",
        [t.a, t.b, t.c]
    );
    for (d, times) in [
        (57, [108641, 143890, 144860]),
        (60, [110580, 141946, 142919]),
        (63, [112525, 139996, 140972]),
    ] {
        let p = data.detectors[d].position;
        let n = snap.groups[group].normal;
        let altitudes = [t.a, t.b, t.c].map(|v| {
            let delta = [v[0] - p[0], v[1] - p[1], v[2] - p[2]];
            let dot = delta[0] * n[0] + delta[1] * n[1] + delta[2] * n[2];
            let norm = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
            ((delta[2] - 2.0 * dot * n[2]) / norm).asin().to_degrees()
        });
        println!("slice64 detector={d} mapped_vertex_alt_deg={altitudes:?} normal={n:?}");
        let fine = flare_core::prepare_fine_facet(
            p,
            t.a,
            t.b,
            t.c,
            0.266,
            1.0,
            flare_core::FineFacetMode::Auto,
        );
        for time in times {
            let sun = &catalog.samples[time];
            let i = (0..events.len())
                .find(|&i| {
                    events.detector_index[i] == d as u32
                        && events.sequence_index[i] == 185
                        && events.time_index[i] == time as u32
                })
                .expect("supplement 4 event");
            let decision = fine.evaluate(p, sun.direction, t.a, t.b, t.c);
            println!("slice64 d={d} p={p:?} time={time} date={:02}-{:02}T{:02}:{:02.0} alt={:.8} az={:.8} theta={} luminance={} fill_u16={} limit={:?} decision={decision:?}",
                     sun.month, sun.day, sun.hour, sun.minute, sun.altitude_degrees, sun.azimuth_degrees,
                     events.theta[i],events.luminance[i],events.fill_ratio_u16[i],fine.accept_limit_deg());
            assert!(
                matches!(decision, flare_core::FineFacetDecision::Fill(c) if c.coverage > 0.0 && c.fill > 0.0)
            );
        }
    }
}

#[test]
fn london_review_harness() {
    let Ok(mode) = std::env::var("FLARE_LONDON_REVIEW") else {
        println!("FLARE_LONDON_REVIEW is not set: London review harness skipped");
        return;
    };
    let backend = VulkanBackend::new().expect("Vulkan backend");
    let data = load_london();
    let catalog = london_catalog();
    assert_eq!(catalog.samples.len(), 264_353);
    let handle = backend
        .commit_scene(data.scene.clone())
        .expect("scene commit");
    let independent_slice = matches!(mode.as_str(), "slice16" | "slice64" | "fourway");
    let prepare_indices: Vec<usize> = if independent_slice {
        let count = if matches!(mode.as_str(), "slice16" | "fourway") {
            16
        } else {
            64
        };
        (0..count).collect()
    } else {
        (0..data.detectors.len()).collect()
    };
    let full_prepare_started = std::time::Instant::now();
    let prepared = if independent_slice {
        let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = prepare_indices
            .iter()
            .enumerate()
            .map(|(local, &index)| {
                (
                    data.detectors[index].position,
                    data.detectors[index].axis,
                    local as u32,
                )
            })
            .collect();
        prepare_scene(
            &backend,
            &handle,
            &data.scene,
            &prepare_detectors,
            64,
            0,
            TraceOptions::default(),
            &|| false,
        )
        .expect("independent slice prepare")
    } else {
        prepare_full(&backend, &handle, &data)
    };
    let prepare_seconds = full_prepare_started.elapsed().as_secs_f64();
    let mut seq_lengths = [0_usize; 4];
    for sequence in &prepared.sequences {
        seq_lengths[sequence.len().min(3)] += 1;
    }
    let header = format!(
        "{{\"mode\":\"{mode}\",\"prepare_seconds\":{prepare_seconds:.3},\"groups\":{},\"sequences\":{},\"seq_len1\":{},\"seq_len2\":{},\"seq_len3\":{},\"detectors\":{},\"triangles\":{},\"epsilon\":{SCENE_EPSILON}}}",
        prepared.group_normals.len(),
        prepared.sequences.len(),
        seq_lengths[1],
        seq_lengths[2],
        seq_lengths[3],
        data.detectors.len(),
        data.scene.triangles.len(),
    );
    println!("{header}");
    if mode == "prepare" {
        write_json(&mode, &format!("{{\"prepare\":{header}}}"));
        backend.release_scene(&handle);
        return;
    }
    let snap = snapshot(&data.scene, &prepared);
    if mode == "profile" {
        std::env::set_var("FLARE_GPU_CULL_ALGO", "legacy");
        std::env::set_var("FLARE_GPU_LOAD_DIAG", "1");
        let started = std::time::Instant::now();
        let suns: Vec<_> = catalog.samples.iter().map(|s| s.direction).collect();
        let lux: Vec<_> = catalog.samples.iter().map(|s| s.illuminance).collect();
        backend
            .prepare_gpu_cull(&flare_vulkan::GpuCullStatic {
                suns: &suns,
                illuminances: &lux,
                groups: &snap.groups,
                sequences: &prepared.sequences,
                group_triangles: &snap.group_triangles,
                triangles: &snap.triangles,
                grid: &catalog.grid,
                bary_epsilon: flare_core::CullOptions::default().bary_epsilon as f32,
                vram_budget_mb: 0,
                triangle_faces_identity: true,
                c2_zenith_safe: false,
                mixed_cull: false,
            })
            .expect("profile static buffers");
        let mut totals = [[0u64; 2]; 3];
        let mut per_group = vec![[0u64; 2]; snap.groups.len()];
        let mut per_seq = vec![[0u64; 2]; prepared.sequences.len()];
        let mut reasons = [0u64; 16];
        let mut peak_pair = [(0u32, 0, 0); 2];
        let mut peak_detector = [(0u64, 0); 2];
        let mut log = std::fs::File::create(result_path(&mode, "tsv")).unwrap();
        writeln!(
            log,
            "detector\ttimes1\titems1\ttimes2\titems2\ttimes3\titems3"
        )
        .unwrap();
        let mut d = 0usize;
        for chunk in data.detectors.chunks(64) {
            let eyes: Vec<_> = chunk
                .iter()
                .map(|p| CullDetector {
                    position: p.position,
                    axis: p.axis,
                })
                .collect();
            let plan = backend
                .gpu_load_plan(&handle, &eyes, 0.266, 1, 1.0)
                .unwrap()
                .expect("profile");
            for (sum, value) in reasons.iter_mut().zip(plan.reasons) {
                *sum += u64::from(value);
            }
            for row in plan.pairs.chunks_exact(prepared.sequences.len()) {
                let mut orders = [[0u64; 2]; 3];
                for (s, pair) in row.iter().enumerate() {
                    let seq = &prepared.sequences[s];
                    let g = seq[0] as usize;
                    let k = seq.len() - 1;
                    for j in 0..2 {
                        assert_ne!(pair[j], u32::MAX, "saturated pair {d},{s}");
                        let cost = u64::from(pair[j]);
                        orders[k][j] += cost;
                        totals[k][j] += cost;
                        per_group[g][j] += cost;
                        per_seq[s][j] += cost;
                        peak_pair[j] = peak_pair[j].max((pair[j], d, s));
                    }
                }
                for j in 0..2 {
                    peak_detector[j] = peak_detector[j].max((orders.iter().map(|o| o[j]).sum(), d));
                }
                writeln!(
                    log,
                    "{d}\t{}\t{}\t{}\t{}\t{}\t{}",
                    orders[0][0],
                    orders[0][1],
                    orders[1][0],
                    orders[1][1],
                    orders[2][0],
                    orders[2][1]
                )
                .unwrap();
                d += 1;
            }
            if d % 4096 == 0 {
                println!("profile {d}");
            }
        }
        assert_eq!(d, data.detectors.len());
        let peaks = |rows: &[[u64; 2]]| {
            [0, 1].map(|j| {
                rows.iter()
                    .enumerate()
                    .map(|(i, r)| [r[j], i as u64])
                    .max()
                    .unwrap()
            })
        };
        let pairs = peak_pair.map(|(n, i, s)| [u64::from(n), i as u64, s as u64]);
        let det = peak_detector.map(|(n, i)| [n, i as u64]);
        write_json(&mode,&format!("{{\"prepare\":{header},\"totals\":{totals:?},\"peak_pairs\":{pairs:?},\"peak_detectors\":{det:?},\"peak_groups\":{:?},\"peak_sequences\":{:?},\"reasons\":{reasons:?},\"seconds\":{:.4}}}\n",peaks(&per_group),peaks(&per_seq),started.elapsed().as_secs_f64()));
        backend.release_scene(&handle);
        return;
    }
    if mode == "staged" {
        assert_eq!(seq_lengths, [0, 8678, 7143, 5658]);
        assert_eq!(
            (data.detectors.len(), prepared.group_normals.len()),
            (57046, 8678)
        );
        let limit = |name, default| {
            std::env::var(name).map_or(default, |s| s.parse::<usize>().expect("index"))
        };
        let start = limit("FLARE_LONDON_START", 0);
        let stop = limit("FLARE_LONDON_END", data.detectors.len());
        assert!(start < stop && stop <= data.detectors.len());
        let hash = |bytes: &[u8]| {
            bytes.iter().fold(0xcbf29ce484222325_u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
            })
        };
        let table = hash(format!("{:?}", prepared.sequences).as_bytes());
        let mut log = std::fs::File::create(result_path(&mode, "tsv")).unwrap();
        writeln!(log, "start\tend\tfirst_id\tlast_id\tdetectors\tskipped\tchunks\titems\ttimes\tattempt_items\tattempt_times\tretries\ttraced\tevents\tsummary_rows\tfaces\tpainted\tface_hash\tmetrics_hash\tmixed\tblocks\tbudget_mb\tprep_s\tstage1_s\tstage2_s\tverify_s\telapsed_s").unwrap();
        let mut total = 0u64;
        let mut covered = 0;
        let mut leaf = 0usize;
        for first in (start..stop).step_by(64) {
            let end = (first + 64).min(stop);
            let ids: Vec<_> = (first..end).collect();
            let n = ids.len();
            let timer = std::time::Instant::now();
            let result = solve_subset(
                &backend,
                &handle,
                &data,
                &snap,
                &prepared.sequences,
                &catalog,
                &ids,
                true,
            )
            .unwrap_or_else(|error| panic!("staged [{first},{end}) {error}"));
            let elapsed = timer.elapsed().as_secs_f64();
            let stats = &result.gpu_cull;
            let summary = result.summary.as_ref().expect("streamed summary");
            let events = summary.total_specular_events;
            assert!(stats.active || result.counters.detectors_skipped == n);
            assert_eq!(result.counters.detectors, n);
            assert_eq!(result.store.events.len(), 0);
            assert_eq!(summary.num_detectors as usize, n);
            assert_eq!(result.diagnostics.counters.summarized, Some(events));
            assert_eq!(result.counters.accepted, events);
            assert_eq!(summary.geom_rows.len(), n);
            assert_eq!(
                summary.geom_rows.iter().map(|r| r.event_count).sum::<u64>(),
                events
            );
            assert_eq!(summary.annual_total_minutes.len(), n);
            assert_eq!(summary.annual_by_std.len(), 4);
            assert!(summary.annual_by_std.iter().all(|r| r.len() == n));
            assert_eq!(summary.s2_rows.len(), n);
            assert!(!summary.disability_by_preset.is_empty());
            assert!(summary.disability_by_preset.iter().all(|r| r.len() == n));
            assert_eq!(result.face_mode, 1);
            assert!(!result.face_severity_skipped);
            assert_eq!(result.face_severity.len(), data.face_count * n);
            assert!(result.face_severity.iter().all(|&v| v <= 3));
            let painted = result.face_severity.iter().filter(|&&v| v > 0).count();
            let metrics = hash(
                format!(
                    "{:?}{:?}{:?}{:?}",
                    summary.geom_rows,
                    summary.s2_rows,
                    summary.annual_by_std,
                    summary.disability_by_preset
                )
                .as_bytes(),
            );
            let row = [
                first.to_string(),
                end.to_string(),
                data.detectors[first].id.clone(),
                data.detectors[end - 1].id.clone(),
                n.to_string(),
                result.counters.detectors_skipped.to_string(),
                result.counters.chunks.to_string(),
                stats.worklist_items.to_string(),
                stats.worklist_times.to_string(),
                stats.worklist_item_attempts.to_string(),
                stats.worklist_time_attempts.to_string(),
                stats.overflow_retries.to_string(),
                stats.traced_events.to_string(),
                events.to_string(),
                summary.geom_rows.len().to_string(),
                result.face_count.to_string(),
                painted.to_string(),
                hash(&result.face_severity).to_string(),
                metrics.to_string(),
                stats.c2_active.to_string(),
                stats.c2_blocks_tested.to_string(),
                stats.vram_budget_mb.to_string(),
                stats.prepare_seconds.to_string(),
                stats.stage1_gpu_seconds.to_string(),
                stats.stage2_gpu_seconds.to_string(),
                stats.verify_seconds.to_string(),
                elapsed.to_string(),
            ];
            writeln!(log, "{}", row.join("\t")).unwrap();
            log.flush().unwrap();
            total += events;
            covered += n;
            leaf += 1;
            println!("[{first},{end}) validated {events} events in {elapsed:.3}s");
        }
        assert_eq!(covered, stop - start);
        write_json(&mode, &format!(
            "{{\"prepare\":{header},\"table\":{table},\"start\":{start},\"end\":{stop},\"covered\":{covered},\"leaves\":{leaf},\"events\":{total}}}\n"));
        backend.release_scene(&handle);
        return;
    }
    if mode == "fourway" {
        let indices: Vec<usize> = (0..16).collect();
        let cases = [
            ("old-rect-high-cap", "0", None),
            ("new-rect-high-cap", "1", None),
            (
                "old-rect-low-cap",
                "0",
                Some(("FLARE_GPU_TIMES_CAP", "100000000")),
            ),
            (
                "new-rect-low-cap",
                "1",
                Some(("FLARE_GPU_TIMES_CAP", "100000000")),
            ),
        ];
        let mut rows = Vec::new();
        let mut fingerprints = Vec::new();
        for (label, rect_mode, cap) in cases {
            std::env::set_var("FLARE_GPU_RECT_MODE", rect_mode);
            if let Some((name, value)) = cap {
                std::env::set_var(name, value);
            }
            let result = solve_subset(
                &backend,
                &handle,
                &data,
                &snap,
                &prepared.sequences,
                &catalog,
                &indices,
                false,
            );
            if let Some((name, _)) = cap {
                std::env::remove_var(name);
            }
            let output = result.unwrap_or_else(|error| panic!("{label} failed: {error}"));
            let fp = solve_fingerprint(&output);
            fingerprints.push((label, fp));
            let row = format!(
                "{{\"label\":\"{label}\",\"rect_mode\":\"{rect_mode}\",\"items\":{},\"times\":{},\"retries\":{},\"events\":{},\"fingerprint\":{}}}",
                output.gpu_cull.worklist_items,
                output.gpu_cull.worklist_times,
                output.gpu_cull.overflow_retries,
                fp.1,
                fp.0,
            );
            println!("{row}");
            rows.push(row);
        }
        std::env::remove_var("FLARE_GPU_RECT_MODE");
        for (label, fp) in &fingerprints {
            assert_eq!(
                *fp, fingerprints[0].1,
                "fourway mismatch for {label}: {:?} vs {:?}",
                fp, fingerprints[0]
            );
        }
        write_json(
            &mode,
            &format!(
                "{{\"prepare\":{header},\"runs\":[{}]}}
",
                rows.join(",")
            ),
        );
        backend.release_scene(&handle);
        return;
    }
    if mode == "caps" {
        let reference = solve_subset(
            &backend,
            &handle,
            &data,
            &snap,
            &prepared.sequences,
            &catalog,
            &[55816],
            false,
        )
        .expect("55816 reference");
        let reference_fp = solve_fingerprint(&reference);
        let mut rows = Vec::new();
        let cases = [
            ("FLARE_GPU_WL_CAP", "16777216"),
            ("FLARE_GPU_TIMES_CAP", "1000000000"),
            ("FLARE_GPU_OUT_CAP", "100000"),
            ("FLARE_GPU_PAIR_TIMES_BUDGET", "500000"),
        ];
        for (name, value) in cases {
            std::env::set_var("FLARE_GPU_RECT_MODE", "0");
            std::env::set_var(name, value);
            let started = std::time::Instant::now();
            let result = solve_subset(
                &backend,
                &handle,
                &data,
                &snap,
                &prepared.sequences,
                &catalog,
                &[55816],
                false,
            );
            let seconds = started.elapsed().as_secs_f64();
            std::env::remove_var(name);
            match result {
                Ok(output) => {
                    let fp = solve_fingerprint(&output);
                    assert_eq!(fp, reference_fp, "{name}={value} changed result");
                    let row = format!(
                        "{{\"cap\":\"{name}\",\"value\":\"{value}\",\"seconds\":{seconds:.3},\"items\":{},\"times\":{},\"retries\":{},\"events\":{},\"fingerprint\":{}}}",
                        output.gpu_cull.worklist_items,
                        output.gpu_cull.worklist_times,
                        output.gpu_cull.overflow_retries,
                        fp.1,
                        fp.0,
                    );
                    println!("{row}");
                    rows.push(row);
                }
                Err(error) => panic!("{name}={value} failed: {error}"),
            }
        }
        std::env::remove_var("FLARE_GPU_RECT_MODE");
        write_json(
            &mode,
            &format!("{{\"prepare\":{header},\"reference_fingerprint\":{},\"reference_events\":{},\"runs\":[{}]}}
", reference_fp.0, reference_fp.1, rows.join(",")),
        );
        backend.release_scene(&handle);
        return;
    }
    let indices: Vec<usize> = match mode.as_str() {
        "hotspots" => vec![37, 47, 54928, 54929, 55816, 468, 21022, 49178, 55817],
        "first64" => (0..64).collect(),
        "slice16" => (0..16).collect(),
        "slice64" => (0..64).collect(),
        other => panic!("unknown FLARE_LONDON_REVIEW mode {other}"),
    };
    let slices: Vec<std::ops::Range<usize>> = match mode.as_str() {
        "hotspots" => (0..indices.len()).map(|index| index..index + 1).collect(),
        "first64" | "slice64" | "slice16" => vec![0..indices.len()],
        _ => unreachable!(),
    };
    let mut rows = Vec::new();
    for range in slices {
        let subset = &indices[range.clone()];
        let mut modes = Vec::new();
        let modes_to_run = match mode.as_str() {
            "hotspots" | "first64" | "slice16" | "slice64" => vec!["0", "1"],
            _ => vec!["0"],
        };
        let mut reference = None;
        for rect_mode in modes_to_run {
            std::env::set_var("FLARE_GPU_RECT_MODE", rect_mode);
            let started = std::time::Instant::now();
            let result = solve_subset(
                &backend,
                &handle,
                &data,
                &snap,
                &prepared.sequences,
                &catalog,
                subset,
                false,
            );
            let seconds = started.elapsed().as_secs_f64();
            match result {
                Ok(output) => {
                    let actual = (solve_fingerprint(&output), detail_fingerprint(&output));
                    println!("mixed_pairs={:?}", output.gpu_cull.mixed_pairs);
                    if mode == "slice64" && rect_mode == "0" {
                        audit_slice64(&data, &snap, &prepared, &catalog, &output);
                    }
                    println!(
                        "plan_seconds={:.6} stage1_seconds={:.6} stage2_seconds={:.6}",
                        output.gpu_cull.plan_seconds,
                        output.gpu_cull.stage1_gpu_seconds,
                        output.gpu_cull.stage2_gpu_seconds
                    );
                    assert_eq!(
                        actual,
                        *reference.get_or_insert(actual),
                        "{subset:?} rect mode mismatch"
                    );
                    let row = format!(
                        "{{\"indices\":{:?},\"rect_mode\":\"{rect_mode}\",\"seconds\":{seconds:.3},\"active\":{},\"items\":{},\"times\":{},\"attempt_items\":{},\"attempt_times\":{},\"retries\":{},\"c2\":{},\"events\":{},\"fingerprint\":{},\"details\":{},\"plan_seconds\":{:.6},\"mixed_pairs\":{:?},\"reason\":{:?}}}",
                        subset,
                        output.gpu_cull.active,
                        output.gpu_cull.worklist_items,
                        output.gpu_cull.worklist_times,
                        output.gpu_cull.worklist_item_attempts,
                        output.gpu_cull.worklist_time_attempts,
                        output.gpu_cull.overflow_retries,
                        output.gpu_cull.c2_active,
                        output.store.events.len(),
                        actual.0.0,
                        actual.1,
                        output.gpu_cull.plan_seconds,
                        output.gpu_cull.mixed_pairs,
                        output.gpu_cull.reason,
                    );
                    println!("{row}");
                    modes.push(row);
                }
                Err(error) => panic!("{subset:?} rect={rect_mode}: {error}"),
            }
        }
        std::env::remove_var("FLARE_GPU_RECT_MODE");
        rows.push(format!("[{}]", modes.join(",")));
    }
    write_json(
        &mode,
        &format!(
            "{{\"prepare\":{header},\"runs\":[\n{}\n]}}\n",
            rows.join(",\n")
        ),
    );
    backend.release_scene(&handle);
}
