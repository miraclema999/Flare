//! Shared native solve orchestration (cull -> GPU trace -> candidates -> events).
//!
//! Both the PyO3 extension and the C ABI call this crate, so the Python and C#
//! front-ends cannot drift apart. A caller supplies decoded culling tables and
//! a committed Vulkan scene; cancellation and progress are plain callbacks.

mod diagnostics;
mod gpu_plan;
pub use diagnostics::*;

use flare_core::{
    accept_candidates_range_prevalidated, annual_analysis_standard_strided, apply_exemptions,
    candidate_fields_with_context, cull_targets_skygrid, detector_geometry_metrics,
    disability_scan_with_rough_model_strided, event_geom_angles,
    event_geom_meta_with_angles, fine_facet_accept_limit_deg, fine_facet_decision,
    prepare_fine_facet, quantize_fill_ratio, shadow_candidates_model, CullDetector,
    CullGroup, CullInput, CullOptions, CullTriangle, DetectorViewFrame, DisabilityScan,
    Error, EventColumns, EventStore, CandidateColumns, FineFacetDecision, FineFacetMode,
    FineFacetPrepared, Result, SkyGrid, SummaryAnnualRow, SummaryStore, TargetRay,
    TraceOptions, Vec3, DISABILITY_PRESETS, SummaryS2Row, S2EventEvidence,
};
use flare_vulkan::{GpuCullEvent, GpuCullOutput, GpuCullRange, GpuCullStatic, VulkanBackend, GPU_CHUNK_DETECTORS};

fn dot3(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn unit3(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot3(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

fn accept_thread_count(len: usize) -> usize {
    let configured = std::env::var("FLARE_ACCEPT_THREADS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|value| value.get())
                .unwrap_or(1)
                .max(1)
                .min(8)
        });
    configured.max(1).min(len.max(1))
}

fn validate_solar_disk_degrees(solar_disk_degrees: f64) -> Result<()> {
    if !solar_disk_degrees.is_finite()
        || !(0.0..=1.0).contains(&solar_disk_degrees)
    {
        return Err(Error::invalid(
            "solar_disk_degrees",
            "must be within (0, 1]",
        ));
    }
    Ok(())
}

/// 1.4.3: parallel solar-disk acceptance. Ranges are concatenated in row
/// order, so the event columns are exactly the sequential result.
fn accept_parallel_prevalidated(
    candidates: &CandidateColumns,
    solar_disk_degrees: f64,
) -> Result<EventColumns> {
    validate_solar_disk_degrees(solar_disk_degrees)?;
    let len = candidates.len();
    if len == 0 {
        return accept_candidates_range_prevalidated(
            candidates, 0, 0, solar_disk_degrees);
    }
    let threads = accept_thread_count(len);
    let shard = len.div_ceil(threads);
    let mut parts: Vec<EventColumns> = Vec::with_capacity(threads);
    let mut failure: Option<Error> = None;
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        let mut start = 0;
        while start < len {
            let end = (start + shard).min(len);
            handles.push(scope.spawn(move || {
                accept_candidates_range_prevalidated(
                    candidates, start, end, solar_disk_degrees)
            }));
            start = end;
        }
        for handle in handles {
            match handle.join().expect("accept shard") {
                Ok(part) => parts.push(part),
                Err(error) => failure = Some(error),
            }
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let mut events = EventColumns::default();
    for mut part in parts {
        events.append(&mut part);
    }
    Ok(events)
}

fn accept_parallel(
    candidates: &CandidateColumns,
    solar_disk_degrees: f64,
) -> Result<EventColumns> {
    validate_solar_disk_degrees(solar_disk_degrees)?;
    candidates.validate()?;
    accept_parallel_prevalidated(candidates, solar_disk_degrees)
}

/// 1.12.1: accept an owned candidate table. When no candidate retention or
/// re-accept is requested and every row passes the exact disk predicate, the
/// normalized columns move directly into `EventColumns` with no per-column
/// copy. Mixed/rejected chunks fall back to the parallel range path.
fn accept_parallel_owned(
    candidates: CandidateColumns,
    solar_disk_degrees: f64,
    validated: bool,
) -> Result<EventColumns> {
    validate_solar_disk_degrees(solar_disk_degrees)?;
    if !validated {
        candidates.validate()?;
    } else {
        // Even when callers assert validation, the solar-disk predicate still
        // needs the optional columns to have known default equivalents.
        // Production stage3 always materializes all three.
    }
    let count = candidates.len();
    let normalized = candidates.standard_flags.len() == count
        && candidates.fill_ratio.len() == count
        && candidates.accept_limit_deg.len() == count
        && (candidates.geom.is_empty() || candidates.geom.len() == count)
        && (candidates.receiver_cosine.is_empty()
            || candidates.receiver_cosine.len() == count)
        && if candidates.s2_evidence_available {
            count == 0 || candidates.s2_evidence.len() == count
        } else {
            candidates.s2_evidence.is_empty()
        };
    let default_limit = solar_disk_degrees + 1.0e-5;
    let all_pass = normalized && (0..count).all(|index| {
        let raw = candidates.accept_limit_deg[index];
        let limit = if raw >= 0.0 { f64::from(raw) } else { default_limit };
        f64::from(candidates.angle_error_degrees[index]) <= limit
    });
    if all_pass {
        let fill_ratio_u16 = candidates
            .fill_ratio
            .iter()
            .map(|value| quantize_fill_ratio(f64::from(*value)))
            .collect();
        return Ok(EventColumns {
            detector_index: candidates.detector_index,
            sequence_index: candidates.sequence_index,
            time_index: candidates.time_index,
            severity: candidates.severity,
            rule_qualified: candidates.rule_qualified,
            standard_flags: candidates.standard_flags,
            luminance: candidates.luminance,
            theta: candidates.theta,
            fill_ratio_u16,
            geom: candidates.geom,
            receiver_cosine: candidates.receiver_cosine,
            s2_evidence: candidates.s2_evidence,
            s2_evidence_available: candidates.s2_evidence_available,
        });
    }
    accept_parallel_prevalidated(&candidates, solar_disk_degrees)
}

/// Scene AABB over every culling triangle, or `None` for an empty scene.
fn scene_bounds(triangles: &[CullTriangle]) -> Option<([f64; 3], [f64; 3])> {
    let first = triangles.first()?;
    let mut min = first.a;
    let mut max = first.a;
    for triangle in triangles {
        for point in [triangle.a, triangle.b, triangle.c] {
            for axis in 0..3 {
                if point[axis] < min[axis] {
                    min[axis] = point[axis];
                }
                if point[axis] > max[axis] {
                    max[axis] = point[axis];
                }
            }
        }
    }
    Some((min, max))
}

fn aabb_nearest_distance(point: [f64; 3], min: [f64; 3], max: [f64; 3]) -> f64 {
    let mut squared = 0.0;
    for axis in 0..3 {
        let delta = if point[axis] < min[axis] {
            min[axis] - point[axis]
        } else if point[axis] > max[axis] {
            point[axis] - max[axis]
        } else {
            0.0
        };
        squared += delta * delta;
    }
    squared.sqrt()
}

/// Exact early rejection of a detector that cannot produce any candidate.
///
/// - If every AABB corner is behind the detector's hemisphere axis, every
///   scene point is behind it (the dot product is linear over the box), and a
///   ray that passes `dot(direction, axis) >= 0` cannot reach any triangle.
/// - If the nearest AABB distance exceeds `max_distance`, every triangle is
///   farther than the cutoff, so the existing point-triangle filter would
///   reject the detector anyway.
///
/// Both tests only reject; survivors go through the unchanged exact filters.
fn detector_may_be_active(
    detector: &CullDetector,
    bounds: Option<([f64; 3], [f64; 3])>,
    max_distance: f64,
    triangles: &[CullTriangle],
) -> bool {
    if let Some((min, max)) = bounds {
        // A zero axis is invalid input; keep the legacy behaviour instead of
        // rejecting every detector.
        if dot3(detector.axis, detector.axis) > 1.0e-30 {
            let mut any_in_front = false;
            for bits in 0..8 {
                let corner = [
                    if bits & 1 == 0 { min[0] } else { max[0] },
                    if bits & 2 == 0 { min[1] } else { max[1] },
                    if bits & 4 == 0 { min[2] } else { max[2] },
                ];
                let relative = [
                    corner[0] - detector.position[0],
                    corner[1] - detector.position[1],
                    corner[2] - detector.position[2],
                ];
                if dot3(relative, detector.axis) >= 0.0 {
                    any_in_front = true;
                    break;
                }
            }
            if !any_in_front {
                return false;
            }
        }
        if max_distance > 0.0
            && aabb_nearest_distance(detector.position, min, max) > max_distance
        {
            return false;
        }
    }
    if max_distance > 0.0 {
        triangles.iter().any(|triangle| {
            flare_core::point_triangle_distance(
                detector.position, triangle.a, triangle.b, triangle.c,
            ) <= max_distance
        })
    } else {
        true
    }
}

/// One specular reflection about a unit normal (culling convention).
fn reflect3(direction: [f64; 3], normal: [f64; 3]) -> [f64; 3] {
    let projection = 2.0 * dot3(direction, normal);
    [
        direction[0] - projection * normal[0],
        direction[1] - projection * normal[1],
        direction[2] - projection * normal[2],
    ]
}

#[derive(Clone, Copy)]
pub struct SolveInput<'a> {
    pub detectors: &'a [CullDetector],
    pub groups: &'a [CullGroup],
    pub sequences: &'a [Vec<u32>],
    pub group_triangles: &'a [Vec<u32>],
    /// `[min_x, min_y, min_z, max_x, max_y, max_z]` per plane group. The cull
    /// uses it for an exact hemisphere pre-rejection; empty disables the test.
    pub group_bounds: &'a [[f64; 6]],
    pub triangles: &'a [CullTriangle],
    pub triangle_groups: &'a [u32],
    pub suns: &'a [[f64; 3]],
    pub illuminances: &'a [f64],
    /// Direct normal irradiance per instant (W/m^2), needed by the GGX track.
    pub dni_w_m2: &'a [f64],
    pub grid: &'a SkyGrid,
    pub eyes: &'a [[f64; 3]],
    /// Optional receiver-plane normals; empty means each detector's `axis`.
    pub receiver_normals: &'a [[f64; 3]],
    pub target_types: &'a [u8],
    /// Flat original-face id per triangle (mesh face offsets applied). The C
    /// battery accumulates max severity per (detector, face) from it.
    pub triangle_faces: &'a [u32],
    pub face_count: usize,
    /// Connected coplanar patch area per triangle (`compute_coplanar_patch_areas`).
    /// Empty keeps the ideal-mirror fill ratio of 1.
    pub patch_areas: &'a [f64],
    /// 1.0.0 rough-surface track; `None` (or empty triangles) skips it.
    pub rough: Option<&'a SolveRough<'a>>,
    /// 1.6.0: the solar catalog. Required when `summary_only` is on (the
    /// streaming aggregator needs the sample timestamps for the Annual
    /// windows); the full-store path never reads it.
    pub catalog: Option<&'a flare_core::SolarCatalog>,
}

/// GPU-ready rough geometry (built by `flare_vulkan::build_rough_geometry`).
pub struct SolveRough<'a> {
    pub triangles: &'a [flare_vulkan::RoughTri],
    pub materials: &'a [flare_vulkan::RoughMat],
    pub face_count: usize,
    pub rough_face_count: usize,
}

/// Whether `eye` has any rough triangle in front of the detector.
///
/// Pass C accumulates CIE moments only for triangles with
/// `dot(eye, centroid - position) > 0`; when no triangle passes that gate the
/// whole `(detector, time)` cell is a guaranteed zero and can be skipped.
fn eye_reaches_any_triangle(
    position: [f64; 3],
    eye: [f64; 3],
    triangles: &[flare_vulkan::RoughTri],
) -> bool {
    let length = (eye[0] * eye[0] + eye[1] * eye[1] + eye[2] * eye[2]).sqrt();
    if !(length > 1.0e-12) {
        // A missing eye direction keeps the old behaviour (no filter).
        return true;
    }
    let eye = [eye[0] / length, eye[1] / length, eye[2] / length];
    for triangle in triangles {
        let delta = [
            f64::from(triangle.centroid_area[0]) - position[0],
            f64::from(triangle.centroid_area[1]) - position[1],
            f64::from(triangle.centroid_area[2]) - position[2],
        ];
        let distance = (delta[0] * delta[0] + delta[1] * delta[1]
            + delta[2] * delta[2]).sqrt();
        if distance <= 1.0e-9 {
            continue;
        }
        if (eye[0] * delta[0] + eye[1] * delta[1] + eye[2] * delta[2]) / distance
            > 0.0
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug)]
pub struct SolveOptions {
    pub solar_disk_degrees: f64,
    pub time_step_minutes: f64,
    /// 0 = disabled; skip detectors farther than this from every triangle.
    pub max_distance: f64,
    /// 0 = stream, 1 = retain every candidate, 2 = retain up to 10M rows.
    pub retain_candidates: u8,
    pub chunk_detectors: usize,
    pub trace: TraceOptions,
    /// 1.0.0: run the GPU GGX track for the rough triangles (no-op when the
    /// scene has none, so the flag costs 0 ms on glass-only scenes).
    pub enable_ggx: bool,
    /// 1.5.0 cull track override: 0 = auto (`FLARE_GPU_CULL`), 1 = force CPU,
    /// 2 = force GPU. A non-empty `FLARE_GPU_CULL` still wins, so the C# report
    /// and the A/B harness agree with the environment.
    pub cull_backend: u8,
    /// 1.6.0 ABI 4: GPU fused-cull VRAM budget in MB (0 = auto tier by device).
    pub vram_budget_mb: u32,
    /// 1.6.0 ABI 4: stream every detector chunk through the O(D) summary
    /// aggregator and never build the global EventStore/RoughMomentStore.
    pub summary_only: bool,
    /// 1.7.0: paint the whole solar-disk image of every event on the first
    /// reflecting plane (the C face map) instead of only the hit triangle's
    /// face. Off by default: the point map is cheaper.
    pub disk_integration: bool,
    /// 1.9.0: 0 = legacy 1.8 centroid path, 1 = auto, 2 = always unmerged.
    pub fine_facet_mode: u8,
    /// 1.9.0: automatic branch cutoff `Omega_k <= ratio * Omega_sun`.
    pub fine_facet_omega_ratio: f64,
    /// Per-solve GPU mixed-cull request (Settings toggle). Explicit
    /// `FLARE_GPU_CULL_ALGO` values remain the highest-priority override.
    pub mixed_cull: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StageTimings {
    pub cull_seconds: f64,
    /// Target-ray construction plus CPU ingest and acceptance (legacy total).
    pub build_seconds: f64,
    /// Target-ray construction only (`TargetRay`/`expected_*` arrays).
    pub target_build_seconds: f64,
    /// CPU ingest of GPU records into candidate columns.
    pub ingest_seconds: f64,
    /// `accept_candidates` filtering and event append.
    pub accept_seconds: f64,
    pub upload_seconds: f64,
    pub acceleration_seconds: f64,
    pub tracing_seconds: f64,
    pub readback_seconds: f64,
    pub assemble_seconds: f64,
    pub total_seconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct SolveCounters {
    pub candidates: u64,
    pub accepted: u64,
    pub sequence_rejected: u64,
    pub status_counts: [u64; 4],
    pub chunks: u32,
    pub detectors: usize,
    pub detectors_skipped: usize,
    pub max_angle_error: f64,
    /// 1.9.0 diagnostics: fine-facet decisions and their fill sum.
    pub fine_fill: u64,
    pub fine_reject: u64,
    pub fine_legacy: u64,
    pub fine_fill_sum: f64,
}

pub struct SolveOutput {
    pub candidates: CandidateColumns,
    pub retained: bool,
    pub store: EventStore,
    pub counters: SolveCounters,
    pub diagnostics: SolveDiagnostics,
    pub timings: StageTimings,
    /// `detector_count * face_count` bytes: 0 = no event, 1..=3 = the worst
    /// severity (1 acceptable, 2 slight, 3 strong) seen on that original face.
    pub face_severity: Vec<u8>,
    pub face_count: usize,
    /// 1.6.2: how `face_severity` is indexed (0 off, 1 per-detector, 2 face-only).
    pub face_mode: u8,
    pub face_severity_skipped: bool,
    /// 1.0.0 rough-surface moments (empty when the track is off or absent).
    pub rough: Option<flare_core::RoughMomentStore>,
    pub rough_face_count: usize,
    pub rough_triangles: usize,
    pub rough_timings: flare_vulkan::RoughTimings,
    /// 1.5.0: which cull track ran and its stage timings/counters.
    pub gpu_cull: GpuCullStats,
    /// 1.6.0: O(D) per-detector aggregates when `summary_only` was on.
    pub summary: Option<flare_core::SummaryStore>,
}

/// How the per-face severity map is stored (1.6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceMode {
    /// No map (no faces, or the triangles carry no face ids).
    Off = 0,
    /// One byte per (detector, face): `D x F` cells.
    PerDetector = 1,
    /// One byte per face, worst over every detector (`F` cells). Used when
    /// `D x F` exceeds the memory budget; the all-detector view still works.
    Aggregate = 2,
}

impl FaceMode {
    pub fn cells(self, detector_count: usize, face_count: usize) -> usize {
        match self {
            FaceMode::Off => 0,
            FaceMode::PerDetector => detector_count.saturating_mul(face_count),
            FaceMode::Aggregate => face_count,
        }
    }

    fn checked_cells(self, detector_count: usize, face_count: usize) -> Result<usize> {
        match self {
            FaceMode::Off => Ok(0),
            FaceMode::Aggregate => Ok(face_count),
            FaceMode::PerDetector => detector_count
                .checked_mul(face_count)
                .ok_or_else(|| Error::shape("face_severity", "detector_count * face_count overflows usize")),
        }
    }

    /// Slot of one (detector, face) pair inside the dense map.
    pub fn slot(self, detector: usize, face: usize, face_count: usize) -> usize {
        match self {
            FaceMode::Aggregate => face,
            _ => detector * face_count + face,
        }
    }
}

/// Merge one chunk-local rough face map into the requested global layout.
/// Invalid shapes are errors: an Aggregate bounds guard must never silently
/// discard every detector after the first one.
fn merge_face_severity<T>(
    mode: FaceMode,
    detector_count: usize,
    face_count: usize,
    active_ids: &[usize],
    source: &[T],
    destination: &mut [u8],
) -> Result<()>
where
    T: Copy + Into<u32>,
{
    if mode == FaceMode::Off {
        return Ok(());
    }
    let expected_source = active_ids
        .len()
        .checked_mul(face_count)
        .ok_or_else(|| Error::shape("face_severity", "active detector rows * face_count overflows usize"))?;
    if source.len() != expected_source {
        return Err(Error::shape(
            "face_severity",
            format!("source has {} cells, expected {expected_source}", source.len()),
        ));
    }
    let expected_destination = mode.checked_cells(detector_count, face_count)?;
    if destination.len() != expected_destination {
        return Err(Error::shape(
            "face_severity",
            format!(
                "destination has {} cells, expected {expected_destination} for {mode:?}",
                destination.len()
            ),
        ));
    }
    for (local, &global) in active_ids.iter().enumerate() {
        if global >= detector_count {
            return Err(Error::invalid(
                "face_severity",
                format!("detector {global} is outside {detector_count} detectors"),
            ));
        }
        for face in 0..face_count {
            let slot = mode.slot(global, face, face_count);
            let code = source[local * face_count + face].into().min(3) as u8;
            destination[slot] = destination[slot].max(code);
        }
    }
    Ok(())
}

/// One dense face map shared by every Stage 3 shard (1.6.1): the old code
/// gave each thread its own `D x F` copy, which at 84 M cells meant 8 x 84 MB.
struct SharedFaceMap {
    cells: Vec<std::sync::atomic::AtomicU8>,
}

impl SharedFaceMap {
    fn new(len: usize) -> Self {
        let mut cells = Vec::with_capacity(len);
        cells.resize_with(len, || std::sync::atomic::AtomicU8::new(0));
        Self { cells }
    }

    fn len(&self) -> usize {
        self.cells.len()
    }

    fn raise(&self, slot: usize, code: u8) {
        if slot < self.cells.len() {
            self.cells[slot].fetch_max(code, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn into_vec(self) -> Vec<u8> {
        self.cells
            .into_iter()
            .map(|cell| cell.into_inner())
            .collect()
    }

    /// Merge a chunk-local face map into the global `face_severity` map.
    ///
    /// Per-detector maps are sized to the chunk (`chunk_ids.len() * face_count`)
    /// so a 64-detector streaming chunk never allocates or clears a global
    /// D x F map. Each local row is written to its global detector row here.
    /// Aggregate maps are detector-independent and merge face-by-face.
    fn merge_into(
        self,
        mode: FaceMode,
        face_count: usize,
        chunk_ids: &[usize],
        destination: &mut [u8],
    ) -> Result<()> {
        match mode {
            FaceMode::Off => Ok(()),
            FaceMode::Aggregate => {
                if self.cells.len() != face_count {
                    return Err(Error::shape(
                        "face_severity",
                        format!(
                            "aggregate chunk map has {} cells, expected {face_count}",
                            self.cells.len()
                        ),
                    ));
                }
                if destination.len() < face_count {
                    return Err(Error::shape(
                        "face_severity",
                        format!(
                            "destination has {} cells, expected {face_count}",
                            destination.len()
                        ),
                    ));
                }
                for (face, cell) in self.cells.into_iter().enumerate() {
                    let value = cell.into_inner();
                    if value > destination[face] {
                        destination[face] = value;
                    }
                }
                Ok(())
            }
            FaceMode::PerDetector => {
                let expected = chunk_ids
                    .len()
                    .checked_mul(face_count)
                    .ok_or_else(|| Error::shape("face_severity", "chunk map size overflows usize"))?;
                if self.cells.len() != expected {
                    return Err(Error::shape(
                        "face_severity",
                        format!(
                            "per-detector chunk map has {} cells, expected {expected}",
                            self.cells.len()
                        ),
                    ));
                }
                for (local, &global) in chunk_ids.iter().enumerate() {
                    let destination_base = global.checked_mul(face_count).ok_or_else(|| {
                        Error::shape("face_severity", "detector row offset overflows usize")
                    })?;
                    let source_base = local * face_count;
                    if destination_base + face_count > destination.len() {
                        return Err(Error::shape(
                            "face_severity",
                            format!(
                                "detector {global} row exceeds {} destination cells",
                                destination.len()
                            ),
                        ));
                    }
                    for face in 0..face_count {
                        let value = self.cells[source_base + face]
                            .load(std::sync::atomic::Ordering::Relaxed);
                        if value > destination[destination_base + face] {
                            destination[destination_base + face] = value;
                        }
                    }
                }
                Ok(())
            }
        }
    }
}

/// 1.7.0: the solar-disk image of one event on its first reflecting plane.
///
/// A mirror event is a point sample: the ray hits one triangle and only that
/// face used to be painted, so the annual face map was a sparse lattice of
/// points that left whole panels grey. The true specular image of the sun is
/// the intersection of a cone (half-angle = solar disk radius, apex at the
/// detector) with the plane: an ellipse with semi-minor `d*tan(disk)` and
/// semi-major `d*tan(disk)/|cos(incidence)|`. This index paints every source
/// face whose triangle overlaps that ellipse.
///
/// The triangles are bucketed by centroid in a world-space grid, so an event
/// only tests the few triangles near its footprint. The index is read-only and
/// shared by all Stage 3 shards and CPU chunks.
struct DiskFootprint {
    cell_size: f64,
    cells: std::collections::HashMap<(i32, i32, i32), Vec<u32>>,
    centroids: Vec<[f64; 3]>,
    radii: Vec<f64>,
    faces: Vec<u32>,
}

impl DiskFootprint {
    fn new(triangles: &[CullTriangle], triangle_faces: &[u32], face_count: usize) -> Self {
        let cell_size = 8.0_f64;
        let mut cells: std::collections::HashMap<(i32, i32, i32), Vec<u32>> =
            std::collections::HashMap::new();
        let mut centroids = Vec::with_capacity(triangles.len());
        let mut radii = Vec::with_capacity(triangles.len());
        let mut faces = Vec::with_capacity(triangles.len());
        for (index, triangle) in triangles.iter().enumerate() {
            let centroid = [
                (triangle.a[0] + triangle.b[0] + triangle.c[0]) / 3.0,
                (triangle.a[1] + triangle.b[1] + triangle.c[1]) / 3.0,
                (triangle.a[2] + triangle.b[2] + triangle.c[2]) / 3.0,
            ];
            let mut radius: f64 = 0.0;
            for vertex in [triangle.a, triangle.b, triangle.c] {
                let delta = [
                    vertex[0] - centroid[0],
                    vertex[1] - centroid[1],
                    vertex[2] - centroid[2],
                ];
                radius = radius.max(dot3(delta, delta).sqrt());
            }
            let face = triangle_faces.get(index).copied().unwrap_or(u32::MAX);
            centroids.push(centroid);
            radii.push(radius);
            faces.push(face);
            if face as usize >= face_count {
                // Occluders and any triangle without a source face stay out of
                // the map, but keep the index aligned with the triangle ids.
                continue;
            }
            let key = (
                (centroid[0] / cell_size).floor() as i32,
                (centroid[1] / cell_size).floor() as i32,
                (centroid[2] / cell_size).floor() as i32,
            );
            cells.entry(key).or_insert_with(Vec::new).push(index as u32);
        }
        Self { cell_size, cells, centroids, radii, faces }
    }

    /// Raise `code` on every source face touched by the solar-disk image of an
    /// event. `direction` points from the detector toward the first hit,
    /// `distance` is that first segment's length and `normal` is the first
    /// plane's unit normal.
    #[allow(clippy::too_many_arguments)]
    fn mark(
        &self,
        map: &SharedFaceMap,
        face_mode: FaceMode,
        face_count: usize,
        detector: usize,
        position: [f64; 3],
        direction: [f64; 3],
        distance: f64,
        normal: [f64; 3],
        disk_degrees: f64,
        code: u8,
    ) {
        if !(distance > 0.0) || !distance.is_finite() {
            return;
        }
        let Some(axis) = unit3(direction) else {
            return;
        };
        let Some(normal) = unit3(normal) else {
            return;
        };
        let cosine = dot3(axis, normal).abs();
        if cosine <= 1.0e-6 {
            return;
        }
        let center = [
            position[0] + axis[0] * distance,
            position[1] + axis[1] * distance,
            position[2] + axis[2] * distance,
        ];
        let minor_radius = distance * disk_degrees.to_radians().tan();
        if !(minor_radius > 0.0) || !minor_radius.is_finite() {
            return;
        }
        let major_radius = minor_radius / cosine;
        if !major_radius.is_finite() || major_radius <= 0.0 {
            return;
        }
        // `cosine` is |dot|; the in-plane projection needs the signed value.
        let signed = dot3(axis, normal);
        let projected = [
            axis[0] - normal[0] * signed,
            axis[1] - normal[1] * signed,
            axis[2] - normal[2] * signed,
        ];
        let major = match unit3(projected) {
            Some(value) => value,
            None => {
                // Normal incidence: the image is a circle, so any in-plane
                // direction can be the major axis.
                let fallback = if normal[0].abs() < 0.9 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let across = [
                    normal[1] * fallback[2] - normal[2] * fallback[1],
                    normal[2] * fallback[0] - normal[0] * fallback[2],
                    normal[0] * fallback[1] - normal[1] * fallback[0],
                ];
                unit3(across).unwrap_or([1.0, 0.0, 0.0])
            }
        };
        let minor = [
            normal[1] * major[2] - normal[2] * major[1],
            normal[2] * major[0] - normal[0] * major[2],
            normal[0] * major[1] - normal[1] * major[0],
        ];
        // World-space AABB of the ellipse.
        let mut extent = [0.0_f64; 3];
        for index in 0..3 {
            extent[index] = (major[index] * major_radius).abs()
                + (minor[index] * minor_radius).abs();
        }
        if !extent.iter().all(|value| value.is_finite()) {
            return;
        }
        let min = [
            center[0] - extent[0], center[1] - extent[1], center[2] - extent[2],
        ];
        let max = [
            center[0] + extent[0], center[1] + extent[1], center[2] + extent[2],
        ];
        if !min.iter().chain(max.iter()).all(|value| value.is_finite()) {
            return;
        }
        let cell = self.cell_size;
        // Keep the span guard in f64: grazing events can produce a huge
        // major_radius, and multiplying i32 spans overflowed (wrapping to a
        // small/negative value) before the 4096-cell safety check, turning a
        // skipped footprint into a multi-billion-cell loop.
        let bounds = [
            ((min[0] / cell).floor(), (max[0] / cell).floor()),
            ((min[1] / cell).floor(), (max[1] / cell).floor()),
            ((min[2] / cell).floor(), (max[2] / cell).floor()),
        ];
        if !bounds
            .iter()
            .all(|&(low, high)| low.is_finite() && high.is_finite() && low <= high)
        {
            return;
        }
        if bounds.iter().any(|&(low, high)| {
            low < f64::from(i32::MIN) || high > f64::from(i32::MAX)
        }) {
            return;
        }
        let spans = [
            bounds[0].1 - bounds[0].0 + 1.0,
            bounds[1].1 - bounds[1].0 + 1.0,
            bounds[2].1 - bounds[2].0 + 1.0,
        ];
        if !spans
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
        {
            return;
        }
        if spans[0] * spans[1] * spans[2] > 4096.0 {
            return;
        }
        let i0 = bounds[0].0 as i32;
        let i1 = bounds[0].1 as i32;
        let j0 = bounds[1].0 as i32;
        let j1 = bounds[1].1 as i32;
        let k0 = bounds[2].0 as i32;
        let k1 = bounds[2].1 as i32;
        for i in i0..=i1 {
            for j in j0..=j1 {
                for k in k0..=k1 {
                    let Some(bucket) = self.cells.get(&(i, j, k)) else {
                        continue;
                    };
                    for &triangle in bucket {
                        let slot = triangle as usize;
                        let delta = [
                            self.centroids[slot][0] - center[0],
                            self.centroids[slot][1] - center[1],
                            self.centroids[slot][2] - center[2],
                        ];
                        if dot3(delta, normal).abs() > 0.05 {
                            continue;
                        }
                        let u = dot3(delta, major) / major_radius;
                        let v = dot3(delta, minor) / minor_radius;
                        // Sphere (triangle centroid + radius) vs ellipse: the
                        // coordinates are scaled to the unit circle, so the
                        // radius becomes a band of width r / minor_radius. The
                        // old per-axis form (|u|+r)/major + (|v|+r)/minor was
                        // too strict near the major axis and left whole panels
                        // unpainted.
                        let distance = (u * u + v * v).sqrt();
                        if distance > 1.0 + self.radii[slot] / minor_radius {
                            continue;
                        }
                        let face = self.faces[slot] as usize;
                        if face < face_count {
                            map.raise(face_mode.slot(detector, face, face_count), code);
                        }
                    }
                }
            }
        }
    }
}

/// Append one per-chunk diagnostic row when `FLARE_CHUNK_TIMING=1`.
///
/// Step 0 of the 1.4.1 spec: the product report only carries per-stage totals,
/// so a single slow chunk cannot be attributed. This file is opt-in and never
/// touched by default.
#[allow(clippy::too_many_arguments)]
fn write_chunk_timing(
    chunk_index: u32,
    detector_start: usize,
    detector_end: usize,
    cull_seconds: f64,
    build_seconds: f64,
    trace_seconds: f64,
    readback_seconds: f64,
    ingest_seconds: f64,
    accept_seconds: f64,
    candidates: usize,
    accepted: u64,
) {
    use std::io::Write as _;
    let path = r"D:\Flare\.tmp\chunk_timing.csv";
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        if file.metadata().map(|meta| meta.len() == 0).unwrap_or(false) {
            let _ = writeln!(
                file,
                "chunk_index,det_start,det_end,cull_s,build_s,trace_s,\
                 readback_s,ingest_s,accept_s,candidates,accepted"
            );
        }
        let _ = writeln!(
            file,
            "{chunk_index},{detector_start},{detector_end},{cull_seconds:.6},\
             {build_seconds:.6},{trace_seconds:.6},{readback_seconds:.6},\
             {ingest_seconds:.6},{accept_seconds:.6},{candidates},{accepted}"
        );
    }
}

/// Which cull track a solve runs (1.5.0 `FLARE_GPU_CULL` matrix).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CullPath {
    Cpu,
    GpuFused,
}

/// One raw Stage 2 event with its global detector id, captured only when
/// `FLARE_GPU_CAPTURE_EVENTS=1` for strict old/new differential tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapturedGpuEvent {
    pub detector: u32,
    pub event: flare_vulkan::GpuCullEvent,
}

/// 1.5.0 observability for the GPU fused cull. `reason` is what the C# report
/// prints after `Cull path:`.
#[derive(Clone, Debug)]
pub struct GpuCullStats {
    pub active: bool,
    pub reason: String,
    /// Stage 1 worklist items and compacted instants over successful sub-chunks.
    pub worklist_items: u64,
    pub worklist_times: u64,
    /// All item/time emission attempts, including overflowed retry sub-chunks.
    pub worklist_item_attempts: u64,
    pub worklist_time_attempts: u64,
    /// Stage 2 lanes that passed the cheap filters and entered tracing.
    pub trace_candidates: u64,
    /// Ray-query initializations actually issued by Stage 2 (all bounces).
    pub ray_queries: u64,
    /// Scheme C2 group-level Stage 1 ran for at least one successful chunk.
    pub c2_active: bool,
    /// C2 (detector, sequence, block) tests dispatched over all chunks.
    pub c2_blocks_tested: u64,
    /// Successful mixed work only, [C2, Legacy] after common early rejects.
    pub mixed_pairs: [u64; 2],
    /// Events that survived the wide-in Stage 2 filter.
    pub traced_events: u64,
    /// Events dropped by the Stage 3 (det, seq, time) dedupe.
    pub duplicates: u64,
    pub overflow_retries: u32,
    /// Legacy prefix dispatch and host partitioning, only when requested.
    pub plan_seconds: f64,
    /// 1.6.0: the resolved VRAM budget and the two stream pools.
    pub vram_budget_mb: u32,
    pub worklist_cap: u32,
    pub out_cap: u32,
    /// Static upload, pool allocation and descriptor preparation before Stage 1.
    pub prepare_seconds: f64,
    /// Stage 1 + prep + Stage 2 submission (fence included).
    pub chain_seconds: f64,
    /// Per-stage GPU timestamp durations (0 when unsupported), summed over all
    /// submitted chunks including overflow retries.
    pub stage1_gpu_seconds: f64,
    pub prep_gpu_seconds: f64,
    pub stage2_gpu_seconds: f64,
    pub readback_seconds: f64,
    /// Stage 3 f64 verification and column rebuild.
    pub verify_seconds: f64,
    /// Raw Stage 2 events (global detector, raw event) when
    /// `FLARE_GPU_CAPTURE_EVENTS=1`; None otherwise.
    pub raw_events: Option<Vec<CapturedGpuEvent>>,
}

impl Default for GpuCullStats {
    fn default() -> Self {
        Self {
            active: false,
            reason: "cpu".into(),
            worklist_items: 0,
            worklist_times: 0,
            worklist_item_attempts: 0,
            worklist_time_attempts: 0,
            trace_candidates: 0,
            ray_queries: 0,
            c2_active: false,
            c2_blocks_tested: 0,
            mixed_pairs: [0; 2],
            traced_events: 0,
            duplicates: 0,
            overflow_retries: 0,
            plan_seconds: 0.0,
            vram_budget_mb: 0,
            worklist_cap: 0,
            out_cap: 0,
            prepare_seconds: 0.0,
            chain_seconds: 0.0,
            stage1_gpu_seconds: 0.0,
            prep_gpu_seconds: 0.0,
            stage2_gpu_seconds: 0.0,
            readback_seconds: 0.0,
            verify_seconds: 0.0,
            raw_events: None,
        }
    }
}

/// Conservative legacy-compatibility guard for Scheme C2.
///
/// Legacy Stage 1 maps each first-group triangle into the sky grid with
/// vertex/edge extrema only; when the mapped spherical triangle contains the
/// zenith (equivalent to the ray `reflect_chain(zenith)` from the detector
/// intersecting that triangle), the old rectangle can miss sun directions.
/// C2 drops that historical miss; to keep the event set exactly equal to the
/// legacy path, fall back to legacy whenever any detector/sequence can hit
/// the first group with the zenith-reflected ray.
fn c2_zenith_safe(input: &SolveInput<'_>, mixed_cull: bool) -> bool {
    // Only dense C2 needs a global proof. Mixed checks each pair on device.
    if mixed_cull || std::env::var("FLARE_GPU_CULL_ALGO").is_ok_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "legacy" | "old" | "0" | "false" | "off" | "mixed")
    }) {
        return false;
    }
    fn ray_aabb_hit(
        origin: [f64; 3],
        direction: [f64; 3],
        minimum: [f64; 3],
        maximum: [f64; 3],
    ) -> bool {
        for axis in 0..3 {
            if !minimum[axis].is_finite()
                || !maximum[axis].is_finite()
                || minimum[axis] > maximum[axis]
                || !direction[axis].is_finite()
            {
                return true;
            }
        }
        let mut t_min = 0.0_f64;
        let mut t_max = f64::INFINITY;
        for axis in 0..3 {
            if direction[axis].abs() <= 1.0e-15 {
                if origin[axis] < minimum[axis] || origin[axis] > maximum[axis] {
                    return false;
                }
                continue;
            }
            let first = (minimum[axis] - origin[axis]) / direction[axis];
            let second = (maximum[axis] - origin[axis]) / direction[axis];
            let (low, high) = if first <= second {
                (first, second)
            } else {
                (second, first)
            };
            t_min = t_min.max(low);
            t_max = t_max.min(high);
            if t_min > t_max {
                return false;
            }
        }
        t_max >= 0.0
    }

    // Dense C2 already rejects singleton groups in Vulkan. Resolve that
    // cheap predicate before walking the detector x sequence product.
    if input.sequences.iter().any(|seq| {
        seq.is_empty() || seq.len() > 4
            || input.group_triangles.get(seq[0] as usize).is_none_or(|ids| ids.len() < 2)
    }) {
        return false;
    }
    let mut boxes = vec![None; input.groups.len()];
    for sequence in input.sequences {
        let first = sequence[0] as usize;
        let ids = &input.group_triangles[first];
        let mut direction = [0.0_f64, 0.0, 1.0];
        for group_index in sequence.iter().rev() {
            let Some(plane) = input.groups.get(*group_index as usize) else {
                return false;
            };
            let dot = dot3(direction, plane.normal);
            direction = [
                direction[0] - 2.0 * dot * plane.normal[0],
                direction[1] - 2.0 * dot * plane.normal[1],
                direction[2] - 2.0 * dot * plane.normal[2],
            ];
        }
        let Some(direction) = unit3(direction) else { return false };
        let (minimum, maximum) = if let Some(bounds) = boxes[first] {
            bounds
        } else {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for &index in ids {
                let Some(triangle) = input.triangles.get(index as usize) else { return false };
                for point in [triangle.a, triangle.b, triangle.c] {
                    for axis in 0..3 {
                        lo[axis] = lo[axis].min(point[axis]);
                        hi[axis] = hi[axis].max(point[axis]);
                    }
                }
            }
            boxes[first] = Some((lo, hi));
            (lo, hi)
        };
        for detector in input.detectors {
            if !ray_aabb_hit(detector.position, direction, minimum, maximum) {
                continue;
            }
            let epsilon = flare_core::CullOptions::default().bary_epsilon;
            if ids
                .iter()
                .any(|&index| flare_core::intersects(
                    detector.position, direction, &input.triangles[index as usize], epsilon,
                ))
            {
                return false;
            }
        }
    }
    true
}

/// `FLARE_GPU_CULL` routing: unset/auto, `0`/cpu, `1`/force.
fn select_cull_backend(
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    input: &SolveInput<'_>,
    options: &SolveOptions,
    active_detectors: usize,
) -> (CullPath, String) {
    let setting = std::env::var("FLARE_GPU_CULL")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_else(|_| match options.cull_backend {
            1 => "cpu".into(),
            2 => "gpu".into(),
            _ => String::new(),
        });
    if matches!(setting.as_str(), "0" | "cpu" | "off" | "false" | "no") {
        return (CullPath::Cpu, "cpu (forced)".into());
    }
    let forced = matches!(setting.as_str(), "1" | "gpu" | "force" | "true" | "yes");
    // The fused Stage 2 record has four face slots regardless of force/auto.
    // Force selects a backend only when that backend can represent the path.
    if options.trace.max_bounces > 4 {
        return (
            CullPath::Cpu,
            if forced {
                "cpu (forced capability: max_bounces > 4)".into()
            } else {
                "cpu (fallback: max_bounces > 4)".into()
            },
        );
    }
    // Default auto always prefers the GPU fused path, including diagnostic
    // slices with 1..63 active detectors. CPU skygrid remains available via
    // FLARE_GPU_CULL=cpu, max_bounces > 4, or a GPU prepare failure. Set
    // FLARE_GPU_CULL_MIN_DETECTORS=N to restore the old small-scene cutoff.
    let min_detectors = std::env::var("FLARE_GPU_CULL_MIN_DETECTORS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if !forced && active_detectors == 0 {
        return (CullPath::Cpu, "cpu (fallback: no active detectors)".into());
    }
    if !forced && min_detectors > 0 && active_detectors < min_detectors {
        return (
            CullPath::Cpu,
            format!("cpu (fallback: fewer than {min_detectors} active detectors)"),
        );
    }
    let triangle_faces_identity = backend.scene_triangle_faces_identity(scene).unwrap_or(false);
    let mixed_cull = flare_vulkan::mixed_cull_active(options.mixed_cull);
    let static_input = GpuCullStatic {
        suns: input.suns,
        illuminances: input.illuminances,
        groups: input.groups,
        sequences: input.sequences,
        group_triangles: input.group_triangles,
        triangles: input.triangles,
        grid: input.grid,
        bary_epsilon: CullOptions::default().bary_epsilon as f32,
        vram_budget_mb: options.vram_budget_mb,
        triangle_faces_identity,
        c2_zenith_safe: triangle_faces_identity && options.fine_facet_mode != 0
            && !mixed_cull && c2_zenith_safe(input, mixed_cull),
        mixed_cull,
    };
    match backend.prepare_gpu_cull(&static_input) {
        Ok(()) => (
            CullPath::GpuFused,
            if forced { "gpu fused (forced)".into() } else { "gpu fused (auto)".into() },
        ),
        Err(error) => (
            CullPath::Cpu,
            format!("cpu (fallback: {error})"),
        ),
    }
}

/// 1.7.3: append the first-hit geometry row for one candidate.
///
/// Every candidate push must call this so the candidate and geometry vectors
/// stay aligned. 1.8.0 also populates the side table on `summary_only` runs:
/// the 64-detector chunk is aggregated (and then dropped) before the summary
/// store is updated, so the strict O(D) residency bound is unchanged.
#[allow(clippy::too_many_arguments)]
fn push_candidate_geom(
    columns: &mut CandidateColumns,
    direction: [f64; 3],
    distance: f64,
    hit_faces: &[u32],
    patch_areas: &[f64],
    triangle_groups: &[u32],
    group_normals: &[[f64; 3]],
    omega_sun: f64,
    angles: flare_core::GeomAngles,
    horizontal_deg: f64,
) {
    let first = hit_faces.first().copied().map(|triangle| triangle as usize);
    let group = first.and_then(|triangle| triangle_groups.get(triangle).copied());
    let patch = first.and_then(|triangle| {
        patch_areas.get(triangle).copied().zip(
            group.and_then(|group| group_normals.get(group as usize).copied()),
        )
    });
    columns.geom.push(event_geom_meta_with_angles(
        direction,
        distance,
        patch,
        group,
        hit_faces.len() as u8,
        omega_sun,
        angles,
        horizontal_deg,
    ));
}

/// Preserve exact solve-time S2 tier/luminance and the flat source face only
/// through acceptance. EventStore immediately reduces this temporary column
/// to one fixed-size evidence row per detector.
fn push_candidate_s2_evidence(
    columns: &mut CandidateColumns,
    luminance: f64,
    hit_faces: &[u32],
    triangle_faces: &[u32],
    elevation_deg: f64,
) {
    let first_face = hit_faces
        .first()
        .and_then(|triangle| triangle_faces.get(*triangle as usize))
        .copied()
        .unwrap_or(u32::MAX);
    columns.s2_evidence_available = true;
    columns.s2_evidence.push(S2EventEvidence::new_with_elevation(
        luminance,
        first_face,
        elevation_deg,
    ));
}

#[allow(clippy::too_many_arguments)]
fn push_diagnostic_sample(
    diagnostics: &DiagnosticSink,
    backend: &'static str,
    detector: u32,
    time: u32,
    sequence: u32,
    hit_faces: &[u32],
    direction: [f64; 3],
    rule_direction: [f64; 3],
    eye: [f64; 3],
    sun: [f64; 3],
    throughput: f64,
    distance: f64,
    fields: Option<(f64, f64, u8)>,
    fill: f64,
    limit: f64,
    accepted: bool,
    reason: &'static str,
) {
    if !diagnostics.sampled(detector, time, sequence) {
        return;
    }
    let (luminance, theta, flags) = fields
        .unwrap_or((f64::NAN, f64::NAN, 0));
    diagnostics.push(TraceSampleRecord {
        backend,
        detector,
        time,
        sequence,
        hit_triangles: hit_faces.to_vec(),
        direction,
        rule_direction,
        eye,
        sun,
        throughput,
        distance,
        luminance,
        theta,
        flags,
        fill,
        limit,
        accepted,
        reason,
    });
}

#[derive(Clone, Copy, Debug)]
enum FineFacetChoice {
    Legacy,
    Reject,
    Fill { fill: f64, limit_deg: f64 },
}

/// 1.9.0: decide one candidate's first-hit triangle. Merged patches and the
/// legacy mode stay on the 1.8 path; an unmerged triangle gets the exact
/// solid-angle coverage and the `2 beta` wide-in acceptance limit.
fn fine_facet_choice(
    input: &SolveInput<'_>,
    detector: usize,
    sun: [f64; 3],
    hit_faces: &[u32],
    options: &SolveOptions,
) -> FineFacetChoice {
    if options.fine_facet_mode == 0 {
        return FineFacetChoice::Legacy;
    }
    let Some(&first) = hit_faces.first() else {
        return FineFacetChoice::Legacy;
    };
    let triangle = first as usize;
    let Some(&group) = input.triangle_groups.get(triangle) else {
        return FineFacetChoice::Legacy;
    };
    let Some(group_triangles) = input.group_triangles.get(group as usize) else {
        return FineFacetChoice::Legacy;
    };
    if group_triangles.len() != 1 {
        return FineFacetChoice::Legacy;
    }
    let Some(vertices) = input.triangles.get(triangle) else {
        return FineFacetChoice::Legacy;
    };
    let limit_deg = fine_facet_accept_limit_deg(
        input.detectors[detector].position,
        vertices.a,
        vertices.b,
        vertices.c,
        options.solar_disk_degrees,
    );
    let mode = FineFacetMode::from_code(u32::from(options.fine_facet_mode));
    match fine_facet_decision(
        input.detectors[detector].position,
        sun,
        vertices.a,
        vertices.b,
        vertices.c,
        options.solar_disk_degrees,
        options.fine_facet_omega_ratio,
        mode,
    ) {
        FineFacetDecision::Legacy => FineFacetChoice::Legacy,
        FineFacetDecision::Reject => FineFacetChoice::Reject,
        FineFacetDecision::Fill(row) => FineFacetChoice::Fill {
            fill: row.fill,
            limit_deg,
        },
    }
}

fn triangle_centroid_direction(
    detector_position: [f64; 3],
    triangle: CullTriangle,
) -> Option<[f64; 3]> {
    let centroid = [
        (triangle.a[0] + triangle.b[0] + triangle.c[0]) / 3.0,
        (triangle.a[1] + triangle.b[1] + triangle.c[1]) / 3.0,
        (triangle.a[2] + triangle.b[2] + triangle.c[2]) / 3.0,
    ];
    unit3([
        centroid[0] - detector_position[0],
        centroid[1] - detector_position[1],
        centroid[2] - detector_position[2],
    ])
}

fn receiver_cosine(
    input: &SolveInput<'_>,
    detector: usize,
    direction: [f64; 3],
) -> f32 {
    let normal = input.receiver_normals.get(detector)
        .copied()
        .unwrap_or(input.detectors[detector].axis);
    let Some(normal) = unit3(normal) else {
        return 0.0;
    };
    dot3(normal, direction).max(0.0) as f32
}

/// Fine singleton facets use the physical hit-centroid direction for rule
/// fields; the theoretical mirror direction remains available for disk work.
fn fine_rule_direction(
    input: &SolveInput<'_>,
    detector: usize,
    theoretical: [f64; 3],
    hit_faces: &[u32],
    options: &SolveOptions,
) -> Option<[f64; 3]> {
    if options.fine_facet_mode == 0 {
        return Some(theoretical);
    }
    let triangle = *hit_faces.first()? as usize;
    let group = *input.triangle_groups.get(triangle)? as usize;
    if input.group_triangles.get(group)?.len() != 1 {
        return Some(theoretical);
    }
    triangle_centroid_direction(
        input.detectors[detector].position,
        *input.triangles.get(triangle)?,
    )
}

/// 1.8.0 coplanar-patch fill for merged or legacy candidates.
fn legacy_patch_fill(
    input: &SolveInput<'_>,
    direction: [f64; 3],
    hit_faces: &[u32],
    distance: f64,
    omega_sun: f64,
) -> f64 {
    let Some(&first) = hit_faces.first() else {
        return 1.0;
    };
    let triangle = first as usize;
    let Some(area) = input.patch_areas.get(triangle).copied() else {
        return 1.0;
    };
    let Some(&group) = input.triangle_groups.get(triangle) else {
        return 1.0;
    };
    let Some(normal) = input.groups.get(group as usize).map(|group| group.normal) else {
        return 1.0;
    };
    flare_core::patch_fill_ratio(area, normal, direction, distance, omega_sun)
}

#[derive(Clone, Copy, Debug)]
enum RuleDirectionCache {
    Theoretical,
    Skip,
    Centroid([f64; 3]),
}

#[derive(Clone, Copy, Debug)]
struct FineCacheEntry {
    prepared: FineFacetPrepared,
    rule: RuleDirectionCache,
}

fn build_fine_cache_entry(
    local_detector: usize,
    triangle: usize,
    input: &SolveInput<'_>,
    chunk_ids: &[usize],
    options: &SolveOptions,
) -> FineCacheEntry {
    let detector = chunk_ids[local_detector];
    let position = input.detectors[detector].position;
    let mut rule = RuleDirectionCache::Skip;
    let mut prepared = FineFacetPrepared::Legacy;
    if let Some(&group) = input.triangle_groups.get(triangle) {
        if let Some(group_triangles) = input.group_triangles.get(group as usize) {
            if group_triangles.len() != 1 {
                rule = RuleDirectionCache::Theoretical;
            } else if let Some(vertices) = input.triangles.get(triangle) {
                rule = match triangle_centroid_direction(position, *vertices) {
                    Some(direction) => RuleDirectionCache::Centroid(direction),
                    None => RuleDirectionCache::Skip,
                };
                prepared = prepare_fine_facet(
                    position,
                    vertices.a,
                    vertices.b,
                    vertices.c,
                    options.solar_disk_degrees,
                    options.fine_facet_omega_ratio,
                    FineFacetMode::from_code(u32::from(options.fine_facet_mode)),
                );
            }
        }
    }
    FineCacheEntry { prepared, rule }
}

#[allow(clippy::too_many_arguments)]
fn resolve_fine_choice(
    prepared: Option<FineFacetPrepared>,
    input: &SolveInput<'_>,
    detector: usize,
    sun: [f64; 3],
    hit_faces: &[u32],
    options: &SolveOptions,
) -> FineFacetChoice {
    let Some(prepared) = prepared else {
        return fine_facet_choice(input, detector, sun, hit_faces, options);
    };
    match prepared {
        FineFacetPrepared::Legacy => FineFacetChoice::Legacy,
        FineFacetPrepared::Reject => FineFacetChoice::Reject,
        FineFacetPrepared::Fill(fill_prepared) => {
            let Some(&first) = hit_faces.first() else {
                return FineFacetChoice::Legacy;
            };
            let Some(vertices) = input.triangles.get(first as usize) else {
                return FineFacetChoice::Legacy;
            };
            match fill_prepared.evaluate(
                input.detectors[detector].position,
                sun,
                vertices.a,
                vertices.b,
                vertices.c,
            ) {
                FineFacetDecision::Legacy => FineFacetChoice::Legacy,
                FineFacetDecision::Reject => FineFacetChoice::Reject,
                FineFacetDecision::Fill(row) => FineFacetChoice::Fill {
                    fill: row.fill,
                    limit_deg: fill_prepared.accept_limit_deg(),
                },
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct PendingFaceEvent {
    /// Index into the current chunk's `chunk_ids` (not the global detector id).
    local_detector: u32,
    hit_count: u8,
    detector_position: [f64; 3],
    direction: [f64; 3],
    first_plane_normal: [f64; 3],
    distance: f64,
    /// Inline fixed-size face list (GPU fused events carry at most 4 hits).
    hit_faces: [u32; 4],
}

/// Pending face-map rows after Stage 3 dedup. With disk integration off, only
/// the sorted original event index is needed (4 B/row); the sorted GPU event
/// slice still holds the local detector and hit faces while painting. Disk
/// integration keeps the full 104 B geometry record for the footprint image.
#[derive(Clone, Debug)]
enum FacePending {
    Indices(Vec<u32>),
    Full(Vec<PendingFaceEvent>),
}

impl FacePending {
    fn new(indices: bool, capacity: usize) -> Self {
        if indices {
            Self::Indices(Vec::with_capacity(capacity))
        } else {
            Self::Full(Vec::with_capacity(capacity))
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Indices(values) => values.len(),
            Self::Full(values) => values.len(),
        }
    }

    fn reserve_additional(&mut self, additional: usize) {
        if additional == 0 {
            return;
        }
        match self {
            Self::Indices(values) => values.reserve(additional),
            Self::Full(values) => values.reserve(additional),
        }
    }

    fn append(&mut self, other: &mut Self) {
        match (self, other) {
            (Self::Indices(first), Self::Indices(second)) => first.append(second),
            (Self::Full(first), Self::Full(second)) => first.append(second),
            _ => unreachable!("mixed pending representations within one chunk"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Stage3Key {
    detector: u32,
    time: u32,
    sequence: u32,
}

#[derive(Clone, Copy, Debug)]
struct Stage3Conflict {
    key: Stage3Key,
    kept: usize,
    dropped: usize,
}

fn stage3_rows_conflict(columns: &CandidateColumns, first: usize, second: usize) -> bool {
    columns.angle_error_degrees[first].to_bits() != columns.angle_error_degrees[second].to_bits()
        || columns.luminance[first].to_bits() != columns.luminance[second].to_bits()
        || columns.theta[first].to_bits() != columns.theta[second].to_bits()
        || columns.severity[first] != columns.severity[second]
        || columns.rule_qualified[first] != columns.rule_qualified[second]
        || columns.standard_flags.get(first) != columns.standard_flags.get(second)
        || columns.fill_ratio.get(first).map(|value| value.to_bits())
            != columns.fill_ratio.get(second).map(|value| value.to_bits())
        || columns.accept_limit_deg.get(first).map(|value| value.to_bits())
            != columns.accept_limit_deg.get(second).map(|value| value.to_bits())
        || columns.s2_evidence.get(first) != columns.s2_evidence.get(second)
}

fn stage3_key(columns: &CandidateColumns, index: usize) -> Stage3Key {
    Stage3Key {
        detector: columns.detector_index[index],
        time: columns.time_index[index],
        sequence: columns.sequence_index[index],
    }
}

fn push_stage3_row<P: Clone>(
    unique: &mut CandidateColumns,
    columns: &CandidateColumns,
    index: usize,
    pending: &[P],
    unique_pending: &mut Vec<P>,
) {
    let key = stage3_key(columns, index);
    unique.push(
        key.detector,
        key.sequence,
        key.time,
        f64::from(columns.angle_error_degrees[index]),
        f64::from(columns.luminance[index]),
        f64::from(columns.theta[index]),
        columns.severity[index],
        columns.rule_qualified[index] != 0,
        columns.standard_flags.get(index).copied().unwrap_or(0),
    );
    let target = unique.len() - 1;
    if let Some(value) = columns.fill_ratio.get(index) {
        unique.fill_ratio[target] = *value;
    }
    if let Some(value) = columns.accept_limit_deg.get(index) {
        unique.accept_limit_deg[target] = *value;
    }
    if !columns.geom.is_empty() {
        unique.geom.push(columns.geom[index]);
    }
    if !columns.receiver_cosine.is_empty() {
        unique.receiver_cosine.push(columns.receiver_cosine[index]);
    }
    if !columns.s2_evidence.is_empty() {
        unique.s2_evidence.push(columns.s2_evidence[index]);
    }
    if !pending.is_empty() {
        unique_pending.push(pending[index].clone());
    }
}

/// Deduplicate only after every shard has produced a valid candidate. Stage 3
/// sorts before sharding, so the production path is a linear run-length merge
/// with no per-row hash lookup. The unordered fallback keeps this private
/// helper safe for focused tests and any future caller that has not sorted.
/// The first row remains the stable physical representative.
///
/// 1.12.1 fast path: when the keys are strictly increasing, the candidate
/// columns are already normalized (the three defaultable columns materialized),
/// and every theta bit survives the f32->f64->f32 roundtrip, the original rows
/// and pending values are returned by ownership with no rebuild/copy.
fn dedup_stage3_rows<P: Clone>(
    columns: CandidateColumns,
    pending: Vec<P>,
) -> Result<(CandidateColumns, Vec<P>, u64, Vec<Stage3Conflict>)> {
    columns.validate()?;
    if !pending.is_empty() && pending.len() != columns.len() {
        return Err(Error::shape(
            "stage3_face_events",
            format!("{} pending rows for {} candidates", pending.len(), columns.len()),
        ));
    }
    let count = columns.len();
    let mut ordered = true;
    let mut strictly_increasing = true;
    let mut previous = if count == 0 { None } else { Some(stage3_key(&columns, 0)) };
    for index in 1..count {
        let key = stage3_key(&columns, index);
        let prior = previous.expect("previous key");
        if key < prior {
            ordered = false;
            strictly_increasing = false;
            break;
        }
        if key == prior {
            strictly_increasing = false;
        }
        previous = Some(key);
    }
    let normalized = columns.standard_flags.len() == count
        && columns.fill_ratio.len() == count
        && columns.accept_limit_deg.len() == count;
    let theta_identity = columns
        .theta
        .iter()
        .all(|value| (f64::from(*value) as f32).to_bits() == value.to_bits());
    if ordered && strictly_increasing && normalized && theta_identity {
        return Ok((columns, pending, 0, Vec::new()));
    }
    let mut seen = (!ordered).then(|| {
        std::collections::HashMap::<Stage3Key, usize>::with_capacity(count)
    });
    let mut previous_key = None;
    let mut representative = 0_usize;
    let mut unique = CandidateColumns::default();
    unique.s2_evidence_available = columns.s2_evidence_available;
    unique.reserve_production(
        count,
        !columns.geom.is_empty(),
        !columns.receiver_cosine.is_empty(),
        columns.s2_evidence_available,
    );
    let mut unique_pending = Vec::with_capacity(pending.len());
    let mut duplicates = 0_u64;
    let mut conflicts = Vec::new();
    for index in 0..count {
        let key = stage3_key(&columns, index);
        let duplicate = if let Some(seen) = seen.as_ref() {
            seen.get(&key).copied()
        } else if previous_key == Some(key) {
            Some(representative)
        } else {
            None
        };
        if let Some(first) = duplicate {
            duplicates += 1;
            if stage3_rows_conflict(&columns, first, index) {
                conflicts.push(Stage3Conflict { key, kept: first, dropped: index });
            }
            continue;
        }
        if let Some(seen) = seen.as_mut() {
            seen.insert(key, index);
        } else {
            previous_key = Some(key);
        }
        representative = index;
        push_stage3_row(&mut unique, &columns, index, &pending, &mut unique_pending);
    }
    write_stage3_conflicts(&conflicts, &columns);
    Ok((unique, unique_pending, duplicates, conflicts))
}

fn write_stage3_conflicts(conflicts: &[Stage3Conflict], columns: &CandidateColumns) {
    if conflicts.is_empty()
        || std::env::var("FLARE_EVENT_CONFLICT_LOG").map(|value| value == "0").unwrap_or(true)
    {
        return;
    }
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"D:\Flare\.tmp\stage3_conflicts.csv")
    {
        for conflict in conflicts {
            let _ = writeln!(
                file,
                "{},{},{},{},{},{},{},{}",
                conflict.key.detector,
                conflict.key.time,
                conflict.key.sequence,
                conflict.kept,
                conflict.dropped,
                columns.luminance[conflict.kept],
                columns.luminance[conflict.dropped],
                columns.angle_error_degrees[conflict.kept],
            );
        }
    }
}

fn stage3_thread_count() -> usize {
    std::env::var("FLARE_STAGE3_THREADS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|value| value.get())
                .unwrap_or(1)
                .min(8)
                .max(1)
        })
}

/// Per-solve detector-only math captured once instead of per event.
struct DetectorMathCache {
    eye_unit: Vec<Option<[f64; 3]>>,
    candidate_frame: Vec<Option<DetectorViewFrame>>,
    geom_frame: Vec<DetectorViewFrame>,
    receiver_normal: Vec<Option<[f64; 3]>>,
}

impl DetectorMathCache {
    fn new(input: &SolveInput<'_>) -> Self {
        let mut eye_unit = Vec::with_capacity(input.detectors.len());
        let mut candidate_frame = Vec::with_capacity(input.detectors.len());
        let mut geom_frame = Vec::with_capacity(input.detectors.len());
        let mut receiver_normal = Vec::with_capacity(input.detectors.len());
        for index in 0..input.detectors.len() {
            let eye = input.eyes[index];
            let unit = unit3(eye);
            let is_driver = input.target_types.get(index).copied().unwrap_or(0)
                == flare_core::DRIVER_TYPE;
            candidate_frame.push(if is_driver {
                unit.map(DetectorViewFrame::new)
            } else {
                None
            });
            eye_unit.push(unit);
            geom_frame.push(DetectorViewFrame::new(eye));
            let normal = input.receiver_normals.get(index).copied()
                .unwrap_or(input.detectors[index].axis);
            receiver_normal.push(unit3(normal));
        }
        Self { eye_unit, candidate_frame, geom_frame, receiver_normal }
    }
}

#[inline]
fn receiver_cosine_cached(normal: Option<[f64; 3]>, direction: [f64; 3]) -> f32 {
    let Some(normal) = normal else {
        return 0.0;
    };
    dot3(normal, direction).max(0.0) as f32
}

#[inline]
fn validate_gpu_event(
    event: &GpuCullEvent,
    chunk_ids: &[usize],
    input: &SolveInput<'_>,
) -> Result<()> {
    let Some(&detector) = chunk_ids.get(event.header[0] as usize) else {
        return Err(Error::invalid("gpu_cull_events", "local detector is outside the chunk"));
    };
    let time = event.header[1] as usize;
    if detector >= input.detectors.len()
        || time >= input.suns.len()
        || time >= input.illuminances.len()
        || time >= input.dni_w_m2.len()
    {
        return Err(Error::invalid("gpu_cull_events", "detector or time index is out of range"));
    }
    let Some(sequence) = input.sequences.get(event.header[2] as usize) else {
        return Err(Error::invalid("gpu_cull_events", "sequence index is out of range"));
    };
    if sequence.is_empty()
        || sequence.iter().any(|group| *group as usize >= input.groups.len())
    {
        return Err(Error::invalid("gpu_cull_events", "sequence contains an invalid plane group"));
    }
    let hit_count = event.header[3] as usize;
    if hit_count > event.faces.len() || hit_count > 4 {
        return Err(Error::invalid("gpu_cull_events", "hit count exceeds the fused face record"));
    }
    if !event.path.iter().all(|value| value.is_finite())
        || !event.escape.iter().all(|value| value.is_finite())
    {
        return Err(Error::invalid("gpu_cull_events", "path or escape contains a non-finite value"));
    }
    for face in &event.faces[..hit_count] {
        let triangle = *face as usize;
        if triangle >= input.triangles.len()
            || triangle >= input.triangle_groups.len()
            || triangle >= input.triangle_faces.len()
        {
            return Err(Error::invalid("gpu_cull_events", "hit triangle is out of range"));
        }
    }
    Ok(())
}

/// Parallel input validation that preserves the original row-order error:
/// each shard reports its lowest failing original index; the caller keeps the
/// minimum across shards.
fn validate_gpu_events(
    events: &[GpuCullEvent],
    chunk_ids: &[usize],
    input: &SolveInput<'_>,
    threads: usize,
) -> Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    if threads <= 1 || events.len() < 200_000 {
        for event in events {
            validate_gpu_event(event, chunk_ids, input)?;
        }
        return Ok(());
    }
    let shard = events.len().div_ceil(threads);
    let mut failure: Option<(usize, Error)> = None;
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut start = 0;
        while start < events.len() {
            let end = (start + shard).min(events.len());
            handles.push(scope.spawn(move || -> std::result::Result<(), (usize, Error)> {
                for (offset, event) in events[start..end].iter().enumerate() {
                    if let Err(error) = validate_gpu_event(event, chunk_ids, input) {
                        return Err((start + offset, error));
                    }
                }
                Ok(())
            }));
            start = end;
        }
        for handle in handles {
            if let Err((index, error)) = handle.join().expect("stage3 validation shard") {
                if failure.as_ref().is_none_or(|(first, _)| index < *first) {
                    failure = Some((index, error));
                }
            }
        }
    });
    match failure {
        Some((_, error)) => Err(error),
        None => Ok(()),
    }
}

#[inline]
fn compare_gpu_cull_events(
    first: &GpuCullEvent,
    second: &GpuCullEvent,
    chunk_ids: &[usize],
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let first_detector = chunk_ids[first.header[0] as usize];
    let second_detector = chunk_ids[second.header[0] as usize];
    match first_detector.cmp(&second_detector) {
        Ordering::Equal => {}
        order => return order,
    }
    match first.header[1].cmp(&second.header[1]) {
        Ordering::Equal => {}
        order => return order,
    }
    match first.header[2].cmp(&second.header[2]) {
        Ordering::Equal => {}
        order => return order,
    }
    match first.header[3].cmp(&second.header[3]) {
        Ordering::Equal => {}
        order => return order,
    }
    for index in 0..4 {
        let left = first.path[index].to_bits();
        let right = second.path[index].to_bits();
        if left != right {
            return left.cmp(&right);
        }
    }
    for index in 0..4 {
        let left = first.escape[index].to_bits();
        let right = second.escape[index].to_bits();
        if left != right {
            return left.cmp(&right);
        }
    }
    first.faces.cmp(&second.faces)
}

/// Compare two events after their detector buckets are equal/ignored.
#[inline]
fn compare_gpu_cull_fields(
    first: &GpuCullEvent,
    second: &GpuCullEvent,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match first.header[1].cmp(&second.header[1]) {
        Ordering::Equal => {}
        order => return order,
    }
    match first.header[2].cmp(&second.header[2]) {
        Ordering::Equal => {}
        order => return order,
    }
    match first.header[3].cmp(&second.header[3]) {
        Ordering::Equal => {}
        order => return order,
    }
    for index in 0..4 {
        let left = first.path[index].to_bits();
        let right = second.path[index].to_bits();
        if left != right {
            return left.cmp(&right);
        }
    }
    for index in 0..4 {
        let left = first.escape[index].to_bits();
        let right = second.escape[index].to_bits();
        if left != right {
            return left.cmp(&right);
        }
    }
    first.faces.cmp(&second.faces)
}

/// 1.12.1 bucket-parallel sort. Requires strictly increasing `chunk_ids`, so
/// local detector order equals global detector order. The partition preserves
/// the exact full comparator order; each detector bucket is then sorted by the
/// remaining lexicographic fields in parallel.
fn sort_gpu_cull_events_bucketed(
    events: &mut Vec<GpuCullEvent>,
    buckets: usize,
    threads: usize,
) {
    let count = events.len();
    if count < 2 {
        return;
    }
    let mut offsets = vec![0_usize; buckets + 1];
    for event in events.iter() {
        offsets[event.header[0] as usize + 1] += 1;
    }
    for bucket in 0..buckets {
        offsets[bucket + 1] += offsets[bucket];
    }
    let mut positions = offsets[..buckets].to_vec();
    let mut buffer: Vec<GpuCullEvent> = Vec::with_capacity(count);
    {
        let spare = buffer.spare_capacity_mut();
        for event in events.iter() {
            let bucket = event.header[0] as usize;
            let slot = positions[bucket];
            spare[slot].write(*event);
            positions[bucket] = slot + 1;
        }
    }
    // Every slot in 0..count was written exactly once by the partition loop.
    unsafe { buffer.set_len(count); }
    // Group contiguous buckets into at most `threads` tasks aligned to bucket
    // boundaries so no equal detector key is split across tasks.
    let target = count.div_ceil(threads.max(1));
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut bucket = 0_usize;
    while bucket < buckets {
        let start = bucket;
        let mut rows = 0_usize;
        while bucket < buckets {
            let rows_in_bucket = offsets[bucket + 1] - offsets[bucket];
            if bucket > start && rows + rows_in_bucket > target {
                break;
            }
            rows += rows_in_bucket;
            bucket += 1;
        }
        if bucket > start {
            groups.push((start, bucket));
        }
    }
    let offsets_ref = &offsets;
    std::thread::scope(|scope| {
        let mut rest = buffer.as_mut_slice();
        for (start_bucket, end_bucket) in groups {
            let row_start = offsets_ref[start_bucket];
            let row_end = offsets_ref[end_bucket];
            let (head, tail) = rest.split_at_mut(row_end - row_start);
            rest = tail;
            scope.spawn(move || {
                let mut local = head;
                for bucket in start_bucket..end_bucket {
                    let rows = offsets_ref[bucket + 1] - offsets_ref[bucket];
                    let (slice, tail) = local.split_at_mut(rows);
                    local = tail;
                    if rows > 1 {
                        slice.sort_unstable_by(compare_gpu_cull_fields);
                    }
                }
            });
        }
    });
    std::mem::swap(events, &mut buffer);
}

#[derive(Clone, Copy, Debug, Default)]
struct Stage3Profile {
    validate_seconds: f64,
    sort_seconds: f64,
    compute_seconds: f64,
    merge_seconds: f64,
    dedup_seconds: f64,
    face_seconds: f64,
}

#[derive(Debug)]
struct Stage3IngestOutput {
    columns: CandidateColumns,
    verify_seconds: f64,
    duplicates: u64,
    fine_fill: u64,
    fine_reject: u64,
    fine_legacy: u64,
    fine_fill_sum: f64,
    profile: Stage3Profile,
}

#[inline]
fn paint_compact_row(
    row: usize,
    events: &[GpuCullEvent],
    columns: &CandidateColumns,
    pending: &[u32],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    face_mode: FaceMode,
    map: &SharedFaceMap,
    default_limit: f64,
) {
    let angle = f64::from(columns.angle_error_degrees[row]);
    let raw_limit = f64::from(columns.accept_limit_deg[row]);
    let accepted_limit = if raw_limit >= 0.0 {
        raw_limit
    } else {
        default_limit
    };
    if angle > accepted_limit {
        return;
    }
    let event = &events[pending[row] as usize];
    let local_detector = event.header[0] as usize;
    let hit_count = (event.header[3] as usize).min(4);
    let code = columns.severity[row].saturating_add(1);
    for triangle in &event.faces[..hit_count] {
        let face = input.triangle_faces[*triangle as usize] as usize;
        let slot = face_mode.slot(local_detector, face, input.face_count);
        map.raise(slot, code);
    }
    let _ = options;
}

#[inline]
fn paint_full_row(
    row: usize,
    columns: &CandidateColumns,
    pending: &[PendingFaceEvent],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    face_mode: FaceMode,
    map: &SharedFaceMap,
    footprint: Option<&DiskFootprint>,
    default_limit: f64,
) {
    let angle = f64::from(columns.angle_error_degrees[row]);
    let raw_limit = f64::from(columns.accept_limit_deg[row]);
    let accepted_limit = if raw_limit >= 0.0 {
        raw_limit
    } else {
        default_limit
    };
    if angle > accepted_limit {
        return;
    }
    let event = &pending[row];
    let local_detector = event.local_detector as usize;
    let code = columns.severity[row].saturating_add(1);
    for triangle in &event.hit_faces[..event.hit_count as usize] {
        let face = input.triangle_faces[*triangle as usize] as usize;
        let slot = face_mode.slot(local_detector, face, input.face_count);
        map.raise(slot, code);
    }
    if let Some(footprint) = footprint {
        footprint.mark(
            map,
            face_mode,
            input.face_count,
            local_detector,
            event.detector_position,
            event.direction,
            event.distance,
            event.first_plane_normal,
            options.solar_disk_degrees,
            code,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_faces_compact(
    events: &[GpuCullEvent],
    columns: &CandidateColumns,
    pending: &[u32],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    face_mode: FaceMode,
    map: &SharedFaceMap,
    threads: usize,
) {
    let rows = pending.len();
    if rows == 0 {
        return;
    }
    let default_limit = options.solar_disk_degrees + 1.0e-5;
    if threads <= 1 || rows < 200_000 {
        for row in 0..rows {
            paint_compact_row(
                row, events, columns, pending, input, options, face_mode, map, default_limit,
            );
        }
        return;
    }
    let threads = threads.min(rows);
    let shard = rows.div_ceil(threads);
    std::thread::scope(|scope| {
        for shard_index in 0..threads {
            let start = shard_index * shard;
            if start >= rows {
                break;
            }
            let end = (start + shard).min(rows);
            scope.spawn(move || {
                for row in start..end {
                    paint_compact_row(
                        row, events, columns, pending, input, options, face_mode, map,
                        default_limit,
                    );
                }
            });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_faces_full(
    columns: &CandidateColumns,
    pending: &[PendingFaceEvent],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    face_mode: FaceMode,
    map: &SharedFaceMap,
    footprint: Option<&DiskFootprint>,
    threads: usize,
) {
    let rows = pending.len();
    if rows == 0 {
        return;
    }
    let default_limit = options.solar_disk_degrees + 1.0e-5;
    if threads <= 1 || rows < 200_000 {
        for row in 0..rows {
            paint_full_row(
                row, columns, pending, input, options, face_mode, map, footprint, default_limit,
            );
        }
        return;
    }
    let threads = threads.min(rows);
    let shard = rows.div_ceil(threads);
    std::thread::scope(|scope| {
        for shard_index in 0..threads {
            let start = shard_index * shard;
            if start >= rows {
                break;
            }
            let end = (start + shard).min(rows);
            scope.spawn(move || {
                for row in start..end {
                    paint_full_row(
                        row, columns, pending, input, options, face_mode, map, footprint,
                        default_limit,
                    );
                }
            });
        }
    });
}

/// 1.5.0 Stage 3: rebuild the exact f64 candidate columns from the GPU events.
///
/// The GPU only decided *which* paths escape through the right face sequence
/// within the widened solar disk; everything the event columns need is
/// recomputed here with the same f64 formulas as the CPU path: the reflection
/// chain (identical to `compute_cached`), the escape-to-sun angle, the
/// intensity/theta/severity fields and the coplanar patch fill ratio.
#[allow(clippy::too_many_arguments)]
fn stage3_ingest(
    events: &mut Vec<GpuCullEvent>,
    chunk_ids: &[usize],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    face_mode: FaceMode,
    footprint: Option<&DiskFootprint>,
    face_severity: &mut [u8],
    diagnostics: &DiagnosticSink,
    threads: usize,
) -> Result<Stage3IngestOutput> {
    let started = std::time::Instant::now();
    let threads = threads.max(1);
    let validate_started = std::time::Instant::now();
    validate_gpu_events(events, chunk_ids, input, threads)?;
    let validate_seconds = validate_started.elapsed().as_secs_f64();
    if events.len() > u32::MAX as usize {
        return Err(Error::shape(
            "gpu_cull_events",
            "a chunk cannot hold more than u32::MAX events for pending face indices",
        ));
    }
    let sort_started = std::time::Instant::now();
    let already_sorted = events.windows(2).all(|pair| {
        compare_gpu_cull_events(&pair[0], &pair[1], chunk_ids)
            != std::cmp::Ordering::Greater
    });
    if !already_sorted {
        let monotonic_chunk_ids = chunk_ids
            .windows(2)
            .all(|pair| pair[0] < pair[1]);
        if threads > 1 && monotonic_chunk_ids && events.len() >= 50_000 {
            sort_gpu_cull_events_bucketed(events, chunk_ids.len(), threads);
        } else {
            events.sort_unstable_by(|first, second| {
                compare_gpu_cull_events(first, second, chunk_ids)
            });
        }
    }
    let sort_seconds = sort_started.elapsed().as_secs_f64();
    let events = &*events;
    let detector_count = input.detectors.len();
    let denominator_epsilon = CullOptions::default().denominator_epsilon;
    let shard_size = events.len().div_ceil(threads);
    let omega_sun = flare_core::solar_disk_solid_angle(options.solar_disk_degrees);
    let disk_limit = options.solar_disk_degrees + 1.0e-5;
    let group_normals: Vec<[f64; 3]> =
        input.groups.iter().map(|group| group.normal).collect();
    let group_normals: &[[f64; 3]] = &group_normals;
    let math_cache = DetectorMathCache::new(input);
    let compact_pending = face_mode != FaceMode::Off && footprint.is_none();
    let collect_faces = face_mode != FaceMode::Off;
    let compute_started = std::time::Instant::now();
    let shards: Vec<(
        CandidateColumns,
        FacePending,
        u64,
        u64,
        u64,
        f64,
    )> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|shard| {
                let start = (shard * shard_size).min(events.len());
                let end = ((shard + 1) * shard_size).min(events.len());
                let group_normals = group_normals;
                let math_cache = &math_cache;
                let fine_cache_enabled = options.fine_facet_mode != 0
                    && chunk_ids.len().saturating_mul(input.triangles.len()) <= 65_536;
                scope.spawn(move || {
                    let input_len = end - start;
                    let mut fine_cache: Vec<Option<FineCacheEntry>> = if fine_cache_enabled {
                        vec![None; chunk_ids.len() * input.triangles.len()]
                    } else {
                        Vec::new()
                    };
                    let diagnostics_enabled = diagnostics.enabled();
                    let mut columns = CandidateColumns::default();
                    columns.reserve_production(input_len, true, true, true);
                    let mut pending = FacePending::new(
                        compact_pending,
                        if collect_faces { input_len } else { 0 },
                    );
                    let mut fine_fill = 0_u64;
                    let mut fine_reject = 0_u64;
                    let mut fine_legacy = 0_u64;
                    let mut fine_fill_sum = 0.0_f64;
                    for (local_offset, event) in events[start..end].iter().enumerate() {
                        let detector = chunk_ids[event.header[0] as usize];
                        let time_index = event.header[1];
                        let sequence_index = event.header[2];
                        let hit_count = (event.header[3] as usize).min(4);
                        let sun = input.suns[time_index as usize];
                        let sequence = &input.sequences[sequence_index as usize];
                        let mut direction = sun;
                        for group in sequence.iter().rev() {
                            direction = reflect3(
                                direction, input.groups[*group as usize].normal);
                        }
                        let Some(direction) = unit3(direction) else {
                            continue;
                        };
                        let hit_faces = &event.faces[..hit_count];
                        let local_detector = event.header[0] as usize;
                        let (rule_direction, prepared_fine) = if options.fine_facet_mode == 0 {
                            (Some(direction), Some(FineFacetPrepared::Legacy))
                        } else if fine_cache.is_empty() {
                            (fine_rule_direction(
                                input, detector, direction, hit_faces, options), None)
                        } else if let Some(&first_face) = hit_faces.first() {
                            let triangle = first_face as usize;
                            if local_detector >= chunk_ids.len()
                                || triangle >= input.triangles.len()
                            {
                                (fine_rule_direction(
                                    input, detector, direction, hit_faces, options), None)
                            } else {
                                let slot = local_detector * input.triangles.len() + triangle;
                                let entry = if let Some(entry) = fine_cache[slot] {
                                    entry
                                } else {
                                    let entry = build_fine_cache_entry(
                                        local_detector, triangle, input, chunk_ids, options,
                                    );
                                    fine_cache[slot] = Some(entry);
                                    entry
                                };
                                let rule = match entry.rule {
                                    RuleDirectionCache::Skip => None,
                                    RuleDirectionCache::Theoretical => Some(direction),
                                    RuleDirectionCache::Centroid(direction) => Some(direction),
                                };
                                (rule, Some(entry.prepared))
                            }
                        } else {
                            (None, Some(FineFacetPrepared::Legacy))
                        };
                        let Some(rule_direction) = rule_direction else {
                            continue;
                        };
                        // Stage 3 f64 strict-out: the same three first-plane
                        // guards flare-core applies, so a wide-in f32 candidate
                        // can never survive a boundary it would have failed.
                        let detector_data = &input.detectors[detector];
                        if dot3(rule_direction, detector_data.axis) < 0.0 {
                            continue;
                        }
                        let first_group = sequence[0] as usize;
                        let first_plane = &input.groups[first_group];
                        let denominator = dot3(rule_direction, first_plane.normal);
                        if denominator.abs() <= denominator_epsilon {
                            continue;
                        }
                        let signed_distance = dot3(
                            [
                                first_plane.point[0] - detector_data.position[0],
                                first_plane.point[1] - detector_data.position[1],
                                first_plane.point[2] - detector_data.position[2],
                            ],
                            first_plane.normal,
                        );
                        if signed_distance == 0.0 || signed_distance / denominator <= 0.0 {
                            continue;
                        }
                        let escape = [
                            f64::from(event.escape[0]),
                            f64::from(event.escape[1]),
                            f64::from(event.escape[2]),
                        ];
                        let cosine = (escape[0] * sun[0] + escape[1] * sun[1]
                            + escape[2] * sun[2])
                            .clamp(-1.0, 1.0);
                        let angle = cosine.acos().to_degrees();
                        let fields = candidate_fields_with_context(
                            rule_direction,
                            math_cache.eye_unit[detector],
                            math_cache.candidate_frame[detector].as_ref(),
                            input.illuminances[time_index as usize],
                            f64::from(event.path[1]),
                            f64::from(event.path[0]),
                            input.target_types[detector],
                            sun,
                        );
                        let Some((luminance, theta, severity, qualified, flags)) = fields
                        else {
                            if diagnostics_enabled {
                                push_diagnostic_sample(
                                diagnostics, "gpu", detector as u32, time_index, sequence_index,
                                hit_faces, direction, rule_direction, input.eyes[detector], sun,
                                f64::from(event.path[1]), f64::from(event.path[0]),
                                None, f64::NAN, f64::NAN, false, "invalid_fields",
                                );
                            }
                            continue;
                        };
                        let fine = resolve_fine_choice(
                            prepared_fine, input, detector, sun, hit_faces, options);
                        if matches!(fine, FineFacetChoice::Reject) {
                            fine_reject += 1;
                            if diagnostics_enabled {
                                push_diagnostic_sample(
                                diagnostics, "gpu", detector as u32, time_index, sequence_index,
                                hit_faces, direction, rule_direction, input.eyes[detector], sun,
                                f64::from(event.path[1]), f64::from(event.path[0]),
                                Some((luminance, theta, flags)), f64::NAN, f64::NAN,
                                false, "fine_facet",
                                );
                            }
                            continue;
                        }
                        let distance = f64::from(event.path[0]);
                        columns.push(
                            detector as u32,
                            sequence_index,
                            time_index,
                            angle,
                            luminance,
                            theta,
                            severity,
                            qualified,
                            flags,
                        );
                        let accepted_limit = match fine {
                            FineFacetChoice::Fill { fill, limit_deg } => {
                                fine_fill += 1;
                                fine_fill_sum += fill;
                                if let Some(slot) = columns.fill_ratio.last_mut() {
                                    *slot = fill as f32;
                                }
                                if let Some(slot) = columns.accept_limit_deg.last_mut() {
                                    *slot = limit_deg as f32;
                                }
                                limit_deg
                            }
                            FineFacetChoice::Legacy | FineFacetChoice::Reject => {
                                if options.fine_facet_mode != 0 {
                                    fine_legacy += 1;
                                }
                                let fill = legacy_patch_fill(
                                    input, rule_direction, hit_faces, distance, omega_sun);
                                if let Some(slot) = columns.fill_ratio.last_mut() {
                                    *slot = fill as f32;
                                }
                                disk_limit
                            }
                        };
                        let disk_accepted = angle <= accepted_limit;
                        if diagnostics_enabled {
                            push_diagnostic_sample(
                            diagnostics, "gpu", detector as u32, time_index, sequence_index,
                            hit_faces, direction, rule_direction, input.eyes[detector], sun,
                            f64::from(event.path[1]), f64::from(event.path[0]),
                            Some((luminance, theta, flags)),
                            f64::from(columns.fill_ratio.last().copied().unwrap_or(1.0)),
                            accepted_limit, disk_accepted,
                            if disk_accepted { "accepted" } else { "solar_disk" },
                            );
                        }
                        let angles = event_geom_angles(rule_direction, sun);
                        let horizontal_deg = math_cache.geom_frame[detector]
                            .horizontal_deg(rule_direction);
                        push_candidate_geom(
                            &mut columns,
                            rule_direction,
                            distance,
                            hit_faces,
                            input.patch_areas,
                            input.triangle_groups,
                            group_normals,
                            omega_sun,
                            angles,
                            horizontal_deg,
                        );
                        push_candidate_s2_evidence(
                            &mut columns,
                            luminance,
                            hit_faces,
                            input.triangle_faces,
                            angles.elevation_deg,
                        );
                        columns.receiver_cosine.push(receiver_cosine_cached(
                            math_cache.receiver_normal[detector], rule_direction));
                        if let Some(fill) = columns.fill_ratio.last().copied() {
                            if let Some(row) = columns.geom.last_mut() {
                                row.fill_ratio = fill;
                            }
                        }
                        if collect_faces {
                            let event_index = (start + local_offset) as u32;
                            match &mut pending {
                                FacePending::Indices(indices) => indices.push(event_index),
                                FacePending::Full(rows) => {
                                    let mut pending_faces = [0_u32; 4];
                                    pending_faces[..hit_faces.len()]
                                        .copy_from_slice(hit_faces);
                                    rows.push(PendingFaceEvent {
                                        local_detector: event.header[0],
                                        hit_count: hit_faces.len() as u8,
                                        detector_position: detector_data.position,
                                        direction,
                                        first_plane_normal: first_plane.normal,
                                        distance,
                                        hit_faces: pending_faces,
                                    });
                                }
                            }
                        }
                    }
                    (columns, pending, fine_fill, fine_reject, fine_legacy, fine_fill_sum)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("stage 3 shard"))
            .collect()
    });
    let compute_seconds = compute_started.elapsed().as_secs_f64();
    let merge_started = std::time::Instant::now();
    let total_columns: usize = shards.iter().map(|shard| shard.0.len()).sum();
    let total_pending: usize = shards.iter().map(|shard| shard.1.len()).sum();
    let mut shard_iter = shards.into_iter();
    let (mut columns, mut pending, mut fine_fill, mut fine_reject, mut fine_legacy,
         mut fine_fill_sum) = shard_iter.next().unwrap_or((
        CandidateColumns::default(),
        FacePending::new(compact_pending, 0),
        0,
        0,
        0,
        0.0,
    ));
    if total_columns > columns.len() {
        columns.reserve_production(total_columns - columns.len(), true, true, true);
    }
    pending.reserve_additional(total_pending.saturating_sub(pending.len()));
    for (mut shard_columns, mut shard_pending, shard_fill, shard_reject, shard_legacy,
         shard_fill_sum) in shard_iter {
        columns.append(&mut shard_columns);
        pending.append(&mut shard_pending);
        fine_fill += shard_fill;
        fine_reject += shard_reject;
        fine_legacy += shard_legacy;
        fine_fill_sum += shard_fill_sum;
    }
    let merge_seconds = merge_started.elapsed().as_secs_f64();
    let _ = detector_count;
    let dedup_started = std::time::Instant::now();
    let (columns, face_pending, duplicates) = match pending {
        FacePending::Indices(indices) => {
            let (columns, indices, duplicates, _conflicts) =
                dedup_stage3_rows(columns, indices)?;
            (columns, FacePending::Indices(indices), duplicates)
        }
        FacePending::Full(rows) => {
            let (columns, rows, duplicates, _conflicts) =
                dedup_stage3_rows(columns, rows)?;
            (columns, FacePending::Full(rows), duplicates)
        }
    };
    let dedup_seconds = dedup_started.elapsed().as_secs_f64();
    let face_started = std::time::Instant::now();
    let expected_global_cells = face_mode.checked_cells(input.detectors.len(), input.face_count)?;
    if face_mode != FaceMode::Off && face_severity.len() != expected_global_cells {
        return Err(Error::shape(
            "face_severity",
            format!("{} cells, expected {expected_global_cells}", face_severity.len()),
        ));
    }
    // 1.11.4: keep the working face map chunk-local. Allocating a global
    // D x F atomic map per 64-detector chunk made Summary/Full streaming scan
    // and clear multiple gigabytes hundreds of times per solve.
    let local_face_cells =
        face_mode.checked_cells(chunk_ids.len(), input.face_count)?;
    let shared_map = if face_mode == FaceMode::Off {
        None
    } else {
        Some(SharedFaceMap::new(local_face_cells))
    };
    if let (Some(map), FacePending::Indices(indices)) = (shared_map.as_ref(), &face_pending) {
        paint_faces_compact(
            events, &columns, indices, input, options, face_mode, map, threads,
        );
    } else if let (Some(map), FacePending::Full(rows)) =
        (shared_map.as_ref(), &face_pending)
    {
        paint_faces_full(
            &columns, rows, input, options, face_mode, map, footprint, threads,
        );
    }
    if let Some(map) = shared_map {
        map.merge_into(
            face_mode,
            input.face_count,
            chunk_ids,
            face_severity,
        )?;
    }
    let face_seconds = face_started.elapsed().as_secs_f64();
    let verify_seconds = started.elapsed().as_secs_f64();
    Ok(Stage3IngestOutput {
        columns,
        verify_seconds,
        duplicates,
        fine_fill,
        fine_reject,
        fine_legacy,
        fine_fill_sum,
        profile: Stage3Profile {
            validate_seconds,
            sort_seconds,
            compute_seconds,
            merge_seconds,
            dedup_seconds,
            face_seconds,
        },
    })
}

/// 1.12.1: full solves collect one EventColumns per chunk and merge once with
/// exact capacity (no repeated global Vec reallocs). Summary-only keeps one
/// contiguous stream because each chunk is split off and aggregated.
enum EventSink {
    Contiguous(EventColumns),
    Chunks(Vec<EventColumns>),
}

impl EventSink {
    fn new(summary_only: bool) -> Self {
        if summary_only {
            let mut events = EventColumns::default();
            events.s2_evidence_available = true;
            Self::Contiguous(events)
        } else {
            Self::Chunks(Vec::new())
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Contiguous(events) => events.len(),
            Self::Chunks(chunks) => chunks.iter().map(EventColumns::len).sum(),
        }
    }

    fn append(&mut self, mut part: EventColumns) {
        match self {
            Self::Contiguous(events) => events.append(&mut part),
            Self::Chunks(chunks) => {
                if !part.is_empty() || part.s2_evidence_available {
                    chunks.push(part);
                }
            }
        }
    }
}

fn concat_event_column<T: Copy + Send>(parts: &mut Vec<Vec<T>>) -> Vec<T> {
    let total: usize = parts.iter().map(Vec::len).sum();
    if total == 0 {
        return Vec::new();
    }
    let nonempty = parts.iter().filter(|part| !part.is_empty()).count();
    let threads = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .clamp(1, 8)
        .min(nonempty.max(1));
    if threads <= 1 || total < 50_000 {
        let mut merged = Vec::with_capacity(total);
        for part in parts.iter_mut() {
            let source = std::mem::take(part);
            merged.extend_from_slice(&source);
        }
        return merged;
    }
    let mut merged = Vec::with_capacity(total);
    {
        let mut rest = merged.spare_capacity_mut();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(nonempty);
            for part in parts.iter_mut() {
                if part.is_empty() {
                    continue;
                }
                let source = std::mem::take(part);
                let len = source.len();
                let (head, tail) = rest.split_at_mut(len);
                rest = tail;
                handles.push(scope.spawn(move || {
                    for (destination, value) in head.iter_mut().zip(source.iter()) {
                        destination.write(*value);
                    }
                }));
            }
            for handle in handles {
                handle.join().expect("event column merge shard");
            }
        });
    }
    // Every slot in 0..total was written exactly once by the disjoint shards.
    unsafe { merged.set_len(total); }
    merged
}

fn merge_event_chunks(mut chunks: Vec<EventColumns>) -> EventColumns {
    macro_rules! merge_column {
        ($field:ident) => {{
            let mut parts: Vec<Vec<_>> = Vec::with_capacity(chunks.len());
            for chunk in chunks.iter_mut() {
                parts.push(std::mem::take(&mut chunk.$field));
            }
            concat_event_column(&mut parts)
        }};
    }
    EventColumns {
        detector_index: merge_column!(detector_index),
        sequence_index: merge_column!(sequence_index),
        time_index: merge_column!(time_index),
        severity: merge_column!(severity),
        rule_qualified: merge_column!(rule_qualified),
        standard_flags: merge_column!(standard_flags),
        luminance: merge_column!(luminance),
        theta: merge_column!(theta),
        fill_ratio_u16: merge_column!(fill_ratio_u16),
        geom: merge_column!(geom),
        receiver_cosine: merge_column!(receiver_cosine),
        s2_evidence: merge_column!(s2_evidence),
        // The solve stream starts with S2 evidence enabled even for zero-event
        // solves (same contract as the previous global EventColumns).
        s2_evidence_available: true,
    }
}

#[derive(Clone, Debug, Default)]
struct SolveProfile {
    stage3_validate_seconds: f64,
    stage3_sort_seconds: f64,
    stage3_compute_seconds: f64,
    stage3_merge_seconds: f64,
    stage3_dedup_seconds: f64,
    stage3_face_seconds: f64,
    stage3_subchunk_append_seconds: f64,
    accept_seconds: f64,
    accept_passthrough_chunks: u64,
    accept_fallback_chunks: u64,
    accept_append_events_seconds: f64,
    event_merge_seconds: f64,
    store_new_seconds: f64,
    store_validate_seconds: f64,
    store_range_seconds: f64,
    store_s2_seconds: f64,
    store_index_seconds: f64,
}

/// Run one fused-cull chunk. A sub-chunk whose worklist or event buffers
/// overflow is halved and re-run; a single detector that still overflows is a
/// hard error (never silent truncation).
fn write_solve_profile(
    profile: &SolveProfile,
    timings: &StageTimings,
    counters: &SolveCounters,
    gpu: &GpuCullStats,
    summary_only: bool,
    detector_count: usize,
    time_count: usize,
    stored_events: usize,
) {
    if std::env::var_os("FLARE_SOLVE_PROFILE").is_none() {
        return;
    }
    use std::io::Write as _;
    let path = std::env::var("FLARE_SOLVE_PROFILE_PATH")
        .unwrap_or_else(|_| r"D:\Flare\.tmp\solve_profile.csv".into());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        if file.metadata().map(|meta| meta.len() == 0).unwrap_or(false) {
            let _ = writeln!(
                file,
                "solve_s,total_s,prepare_s,cull_s,build_s,ingest_s,readback_s,accept_s,stage3_validate_s,stage3_sort_s,stage3_compute_s,stage3_merge_s,stage3_dedup_s,stage3_face_s,stage3_subchunk_append_s,accept_passthrough_chunks,accept_fallback_chunks,accept_append_events_s,event_merge_s,store_new_s,store_validate_s,store_range_s,store_s2_s,store_index_s,chunks,detectors,samples,events,candidates,traced,duplicates,worklist_items,worklist_times,overflow_retries,summary_only,worklist_item_attempts,worklist_time_attempts,trace_candidates,ray_queries,stage1_gpu_s,prep_gpu_s,stage2_gpu_s"
            );
        }
        let _ = writeln!(
            file,
                        "{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.6},{:.6},{:.6}",
            timings.total_seconds,
            timings.total_seconds,
            gpu.prepare_seconds,
            timings.cull_seconds,
            timings.build_seconds,
            timings.ingest_seconds,
            timings.readback_seconds,
            timings.accept_seconds,
            profile.stage3_validate_seconds,
            profile.stage3_sort_seconds,
            profile.stage3_compute_seconds,
            profile.stage3_merge_seconds,
            profile.stage3_dedup_seconds,
            profile.stage3_face_seconds,
            profile.stage3_subchunk_append_seconds,
            profile.accept_passthrough_chunks,
            profile.accept_fallback_chunks,
            profile.accept_append_events_seconds,
            profile.event_merge_seconds,
            profile.store_new_seconds,
            profile.store_validate_seconds,
            profile.store_range_seconds,
            profile.store_s2_seconds,
            profile.store_index_seconds,
            counters.chunks,
            detector_count,
            time_count,
            stored_events,
            counters.candidates,
            gpu.traced_events,
            gpu.duplicates,
            gpu.worklist_items,
            gpu.worklist_times,
            gpu.overflow_retries,
            u8::from(summary_only),
            gpu.worklist_item_attempts,
            gpu.worklist_time_attempts,
            gpu.trace_candidates,
            gpu.ray_queries,
            gpu.stage1_gpu_seconds,
            gpu.prep_gpu_seconds,
            gpu.stage2_gpu_seconds,
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[derive(Clone, Copy, Debug)]
struct GpuWorkRange {
    det_start: usize,
    det_end: usize,
    seq_start: usize,
    seq_end: usize,
    tri_start: u32,
    tri_limit: u32,
    time_start: u32,
    time_end: u32,
}

fn split_detector_range(range: GpuWorkRange) -> Option<(GpuWorkRange, GpuWorkRange)> {
    let length = range.det_end - range.det_start;
    if length <= 1 {
        return None;
    }
    let half = length.div_ceil(2);
    let lower = GpuWorkRange {
        det_end: range.det_start + half,
        ..range
    };
    let upper = GpuWorkRange {
        det_start: range.det_start + half,
        ..range
    };
    Some((lower, upper))
}

fn split_sequence_range(range: GpuWorkRange) -> Option<(GpuWorkRange, GpuWorkRange)> {
    let length = range.seq_end - range.seq_start;
    if length <= 1 {
        return None;
    }
    let half = length.div_ceil(2);
    let lower = GpuWorkRange {
        seq_end: range.seq_start + half,
        tri_start: 0,
        tri_limit: u32::MAX,
        ..range
    };
    let upper = GpuWorkRange {
        seq_start: range.seq_start + half,
        tri_start: 0,
        tri_limit: u32::MAX,
        ..range
    };
    Some((lower, upper))
}

fn split_triangle_range(
    range: GpuWorkRange,
    input: &SolveInput<'_>,
) -> Option<(GpuWorkRange, GpuWorkRange)> {
    if range.seq_end != range.seq_start + 1 {
        return None;
    }
    let sequence = input.sequences.get(range.seq_start)?;
    let group = *sequence.first()? as usize;
    let total = input.group_triangles.get(group)?.len() as u32;
    if total == 0 {
        return None;
    }
    let start = if range.tri_limit == u32::MAX {
        0
    } else {
        range.tri_start.min(total)
    };
    let available = total.saturating_sub(start);
    let limit = if range.tri_limit == u32::MAX {
        available
    } else {
        range.tri_limit.min(available)
    };
    if limit <= 1 {
        return None;
    }
    let half = limit.div_ceil(2);
    let lower = GpuWorkRange {
        tri_start: start,
        tri_limit: half,
        ..range
    };
    let upper = GpuWorkRange {
        tri_start: start + half,
        tri_limit: limit - half,
        ..range
    };
    Some((lower, upper))
}

fn split_time_range(range: GpuWorkRange) -> Option<(GpuWorkRange, GpuWorkRange)> {
    if range.seq_end != range.seq_start + 1 {
        return None;
    }
    let span = range.time_end.saturating_sub(range.time_start);
    if span <= 1 {
        return None;
    }
    let half = span.div_ceil(2);
    let lower = GpuWorkRange {
        time_end: range.time_start + half,
        ..range
    };
    let upper = GpuWorkRange {
        time_start: range.time_start + half,
        ..range
    };
    Some((lower, upper))
}

/// Pre-submit bound check from review §5.1: worklist dispatch groups must fit
/// the device limit and the u32 times counter reserve (64 slots per active
/// thread) must fit below u32::MAX.
fn gpu_range_limits_exceeded_values(
    max_groups_x: u32,
    use_c2: bool,
    block_count: u32,
    detector_count: usize,
    sequence_count: usize,
) -> bool {
    let max_groups_x = u64::from(max_groups_x.max(1));
    let threads = match (detector_count as u64).checked_mul(sequence_count as u64) {
        Some(value) => value,
        None => return true,
    };
    if threads == 0 {
        return false;
    }
    if threads.div_ceil(64) > max_groups_x {
        return true;
    }
    let counter_threads = if use_c2 {
        let Some(value) = threads.checked_mul(u64::from(block_count)) else {
            return true;
        };
        value
    } else {
        threads
    };
    match counter_threads.checked_mul(64) {
        Some(value) => value >= u64::from(u32::MAX),
        None => true,
    }
}

fn gpu_range_limits_exceeded(
    backend: &VulkanBackend,
    fine_mode: u32,
    detector_count: usize,
    sequence_count: usize,
) -> bool {
    gpu_range_limits_exceeded_values(
        backend.max_workgroup_count()[0],
        backend.gpu_cull_uses_c2(detector_count, sequence_count, fine_mode),
        backend.gpu_cull_block_count(),
        detector_count,
        sequence_count,
    )
}

fn record_gpu_call_stats(
    stats: &mut GpuCullStats,
    output: &GpuCullOutput,
    chunk_cull: &mut f64,
    chunk_readback: &mut f64,
) {
    stats.worklist_item_attempts += output.item_attempts;
    stats.worklist_time_attempts += output.time_attempts;
    stats.chain_seconds += output.chain_seconds;
    stats.stage1_gpu_seconds += output.stage1_gpu_seconds;
    stats.prep_gpu_seconds += output.prep_gpu_seconds;
    stats.stage2_gpu_seconds += output.stage2_gpu_seconds;
    stats.readback_seconds += output.readback_seconds;
    if !output.overflow() {
        stats.c2_active |= output.c2_active;
        for (sum, count) in stats.mixed_pairs.iter_mut().zip(output.mixed_pairs) {
            *sum += u64::from(count);
        }
    }
    stats.c2_blocks_tested += output.c2_blocks_tested;
    *chunk_cull += output.chain_seconds;
    *chunk_readback += output.readback_seconds;
}

fn gpu_overflow_error(
    active: &[usize],
    range: GpuWorkRange,
    input: &SolveInput<'_>,
    output: &GpuCullOutput,
) -> Error {
    let detector = active.get(range.det_start).copied().unwrap_or(usize::MAX);
    let first_group = input
        .sequences
        .get(range.seq_start)
        .and_then(|sequence| sequence.first())
        .copied()
        .unwrap_or(u32::MAX);
    Error::invalid(
        "gpu_cull",
        format!(
            "a single detector overflows the fused cull buffers (detector {}; sequence {}..{}; time {}..{}; first_group {}; triangle_start {} triangle_limit {}; items {} attempts {} times {} attempts {} overflow item={} times={} pair_budget={} / events {} overflow {}; caps item={} times={} out={} pair_budget={})",
            detector,
            range.seq_start,
            range.seq_end,
            range.time_start,
            range.time_end,
            first_group,
            range.tri_start,
            range.tri_limit,
            output.item_count,
            output.item_attempts,
            output.times_count,
            output.time_attempts,
            output.item_overflow,
            output.times_overflow,
            output.pair_budget_overflow,
            output.out_count,
            output.out_overflow,
            output.item_cap,
            output.times_cap,
            output.out_cap,
            output.pair_times_budget
        ),
    )
}

/// Resolve one detector by splitting its global sequence range, then the
/// first-group triangle range when a single sequence still overflows. All raw
/// events are returned together so Stage 3 sorts/deduplicates them exactly as
/// a single full-range call would.
#[allow(clippy::too_many_arguments)]
fn run_gpu_single_detector(
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    input: &SolveInput<'_>,
    options: &SolveOptions,
    active: &[usize],
    initial: GpuWorkRange,
    plan: Option<(&flare_vulkan::GpuLoadPlan, usize)>,
    stats: &mut GpuCullStats,
    chunk_cull: &mut f64,
    chunk_readback: &mut f64,
    chunk_index: u32,
) -> Result<(Vec<GpuCullEvent>, u64, u64, u64, u64)> {
    let detector = input.detectors[active[initial.det_start]];
    let detectors = [detector];
    let mut stack = match plan {
        Some((p, base)) => gpu_plan::sequences(initial, p, base),
        None => vec![initial],
    };
    let mut events: Vec<GpuCullEvent> = Vec::new();
    let mut item_count = 0_u64;
    let mut times_count = 0_u64;
    let mut trace_candidates = 0_u64;
    let mut ray_queries = 0_u64;
    let mut iterations = 0_usize;
    while let Some(range) = stack.pop() {
        iterations += 1;
        if iterations > 1_000_000 {
            return Err(Error::invalid(
                "gpu_cull",
                "range splitting exceeded 1,000,000 sub-batches",
            ));
        }
        let sequence_count = range.seq_end - range.seq_start;
        if sequence_count == 0 {
            continue;
        }
        let fine_mode = u32::from(options.fine_facet_mode);
        if gpu_range_limits_exceeded(backend, fine_mode, 1, sequence_count) {
            if let Some((lower, upper)) = split_sequence_range(range) {
                stats.overflow_retries += 1;
                if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
                    use std::io::Write as _;
                    let _ = writeln!(
                        std::io::stderr(),
                        "[pipeline] gpu chunk #{chunk_index} limit split detector {} seq {}..{}",
                        active[range.det_start], range.seq_start, range.seq_end,
                    );
                    let _ = std::io::stderr().flush();
                }
                stack.push(upper);
                stack.push(lower);
                continue;
            }
            return Err(Error::invalid(
                "gpu_cull",
                format!(
                    "gpu cull range exceeds device/counter limits and cannot be split (detector {}; sequence {}..{}; time {}..{}; triangles {}..+{})",
                    active[range.det_start], range.seq_start, range.seq_end,
                    range.time_start, range.time_end,
                    range.tri_start, range.tri_limit
                ),
            ));
        }
        let local_range = GpuCullRange {
            sequence_start: range.seq_start as u32,
            sequence_count: sequence_count as u32,
            triangle_start: range.tri_start,
            triangle_limit: range.tri_limit,
            time_start: range.time_start,
            time_end: range.time_end,
        };
        if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "[pipeline] gpu chunk #{chunk_index} single detector {} seq {}..{} tri {}..+{}",
                active[range.det_start], range.seq_start, range.seq_end,
                range.tri_start, range.tri_limit,
            );
            let _ = std::io::stderr().flush();
        }
        let output = backend.gpu_cull_chunk(
            scene,
            input.triangle_groups,
            &detectors,
            options.trace,
            options.solar_disk_degrees,
            u32::from(options.fine_facet_mode),
            options.fine_facet_omega_ratio as f32,
            local_range,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        record_gpu_call_stats(stats, &output, chunk_cull, chunk_readback);
        if output.overflow() {
            if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr(),
                    "[pipeline] gpu chunk #{chunk_index} overflow detector {} seq {}..{} tri {}..+{} item={} times={} pair_budget={} out={}",
                    active[range.det_start], range.seq_start, range.seq_end,
                    range.tri_start, range.tri_limit,
                    output.item_overflow, output.times_overflow,
                    output.pair_budget_overflow, output.out_overflow,
                );
                let _ = std::io::stderr().flush();
            }
            let use_c2 = backend.gpu_cull_uses_c2(1, sequence_count, fine_mode);
            if let Some((lower, upper)) = split_sequence_range(range)
                .or_else(|| {
                    if use_c2 {
                        None
                    } else {
                        split_triangle_range(range, input)
                    }
                })
                .or_else(|| split_time_range(range))
            {
                stats.overflow_retries += 1;
                stack.push(upper);
                stack.push(lower);
                continue;
            }
            return Err(gpu_overflow_error(active, range, input, &output));
        }
        item_count += u64::from(output.item_count);
        times_count += u64::from(output.times_count);
        trace_candidates += output.trace_candidates;
        ray_queries += output.ray_queries;
        events.extend(output.events);
    }
    Ok((events, item_count, times_count, trace_candidates, ray_queries))
}

fn run_gpu_chunk(
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    input: &SolveInput<'_>,
    options: &SolveOptions,
    active: &[usize],
    chunk_start: usize,
    chunk_end: usize,
    chunk_index: u32,
    face_mode: FaceMode,
    footprint: Option<&DiskFootprint>,
    face_severity: &mut Vec<u8>,
    events: &mut EventSink,
    retained_columns: &mut CandidateColumns,
    retained: &mut bool,
    accept_seconds: &mut f64,
    timings: &mut StageTimings,
    counters: &mut SolveCounters,
    stats: &mut GpuCullStats,
    coverage: &mut SolveCoverageCounters,
    diagnostics: &DiagnosticSink,
    profile: &mut SolveProfile,
) -> Result<()> {
    if input.sequences.is_empty() {
        return Ok(());
    }
    let total_times = u32::try_from(input.grid.cell_times.len()).map_err(|_| {
        Error::invalid(
            "skygrid",
            "GPU cull sky_times CSR exceeds the u32 offset capacity",
        )
    })?;
    let initial = GpuWorkRange {
        det_start: chunk_start,
        det_end: chunk_end,
        seq_start: 0,
        seq_end: input.sequences.len(),
        tri_start: 0,
        tri_limit: u32::MAX,
        time_start: 0,
        time_end: total_times,
    };
    let mut ranges = vec![initial];
    let mut load_plan = None;
    let schedule = std::env::var("FLARE_GPU_PLAN").is_ok_and(|v| v.trim() == "1");
    let report = std::env::var("FLARE_GPU_LOAD_DIAG").is_ok_and(|v| v.trim() == "1");
    if schedule || report {
        let started = std::time::Instant::now();
        let ids = &active[chunk_start..chunk_end];
        let detectors: Vec<_> = ids.iter().map(|&i| input.detectors[i]).collect();
        if let Some(plan) = backend.gpu_load_plan(scene, &detectors, options.solar_disk_degrees,
                u32::from(options.fine_facet_mode), options.fine_facet_omega_ratio as f32)? {
            if report {
                gpu_plan::report(&plan, input, ids, started.elapsed().as_secs_f64());
            }
            if schedule {
                ranges = gpu_plan::detectors(initial, &plan);
                load_plan = Some(plan);
            }
        } else if report {
            eprintln!("[gpu_plan] skipped (C2/mixed, capacity or grid)");
        }
        stats.plan_seconds += started.elapsed().as_secs_f64();
    }
    let mut chunk_columns: Option<CandidateColumns> = None;
    let mut chunk_cull = 0.0_f64;
    let mut chunk_readback = 0.0_f64;
    let mut chunk_ingest = 0.0_f64;
    let mut chunk_accepted = 0_u64;
    let mut iterations = 0_usize;
    while let Some(range) = ranges.pop() {
        iterations += 1;
        if iterations > 1_000_000 {
            return Err(Error::invalid(
                "gpu_cull",
                "range splitting exceeded 1,000,000 sub-batches",
            ));
        }
        let detector_count = range.det_end - range.det_start;
        let sequence_count = range.seq_end - range.seq_start;
        if sequence_count == 0 || detector_count == 0 {
            continue;
        }
        let fine_mode = u32::from(options.fine_facet_mode);
        if detector_count > 1
            && gpu_range_limits_exceeded(backend, fine_mode, detector_count, sequence_count)
        {
            if let Some((lower, upper)) = split_detector_range(range) {
                stats.overflow_retries += 1;
                ranges.push(upper);
                ranges.push(lower);
                continue;
            }
            return Err(Error::invalid(
                "gpu_cull",
                format!(
                    "gpu cull range exceeds device/counter limits and cannot be split (detectors {}..{} seq {}..{})",
                    active[range.det_start], active[range.det_end - 1],
                    range.seq_start, range.seq_end,
                ),
            ));
        }
        let (mut range_events, item_count, times_count, trace_candidates, ray_queries) =
            if detector_count == 1 {
                run_gpu_single_detector(
                    backend, scene, input, options, active, range,
                    load_plan.as_ref().map(|p| (p,chunk_start)), stats,
                    &mut chunk_cull, &mut chunk_readback, chunk_index,
                )?
            } else {
                let detectors: Vec<CullDetector> = active[range.det_start..range.det_end]
                    .iter()
                    .map(|index| input.detectors[*index])
                    .collect();
                if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
                    use std::io::Write as _;
                    let _ = writeln!(
                        std::io::stderr(),
                        "[pipeline] gpu chunk #{chunk_index} active[{}..{}] detectors={} first={} last={}",
                        range.det_start,
                        range.det_end,
                        detectors.len(),
                        active[range.det_start],
                        active[range.det_end - 1],
                    );
                    let _ = std::io::stderr().flush();
                }
                let local_range = GpuCullRange {
                    sequence_start: range.seq_start as u32,
                    sequence_count: sequence_count as u32,
                    triangle_start: range.tri_start,
                    triangle_limit: range.tri_limit,
                    time_start: range.time_start,
                    time_end: range.time_end,
                };
                let mut output = backend.gpu_cull_chunk(
                    scene,
                    input.triangle_groups,
                    &detectors,
                    options.trace,
                    options.solar_disk_degrees,
                    u32::from(options.fine_facet_mode),
                    options.fine_facet_omega_ratio as f32,
                    local_range,
                    &std::sync::atomic::AtomicBool::new(false),
                )?;
                record_gpu_call_stats(stats, &output, &mut chunk_cull, &mut chunk_readback);
                if output.overflow() {
                    if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
                        use std::io::Write as _;
                        let _ = writeln!(
                            std::io::stderr(),
                            "[pipeline] gpu chunk #{chunk_index} overflow active[{}..{}] len={} item={} times={} pair_budget={} out={}",
                            range.det_start,
                            range.det_end,
                            detector_count,
                            output.item_overflow,
                            output.times_overflow,
                            output.pair_budget_overflow,
                            output.out_overflow,
                        );
                        let _ = std::io::stderr().flush();
                    }
                    if let Some((lower, upper)) = split_detector_range(range) {
                        stats.overflow_retries += 1;
                        ranges.push(upper);
                        ranges.push(lower);
                        continue;
                    }
                    return Err(gpu_overflow_error(active, range, input, &output));
                }
                (
                    std::mem::take(&mut output.events),
                    u64::from(output.item_count),
                    u64::from(output.times_count),
                    output.trace_candidates,
                    output.ray_queries,
                )
            };
        stats.worklist_items += item_count;
        stats.worklist_times += times_count;
        stats.trace_candidates += trace_candidates;
        stats.ray_queries += ray_queries;
        stats.traced_events += range_events.len() as u64;
        if let Some(capture) = stats.raw_events.as_mut() {
            capture.reserve(range_events.len());
            for event in &range_events {
                let local = event.header[0] as usize;
                if let Some(&global) = active.get(range.det_start + local) {
                    capture.push(CapturedGpuEvent {
                        detector: global as u32,
                        event: *event,
                    });
                }
            }
        }
        coverage.add_generated(item_count);
        coverage.add_sequence_matched(range_events.len() as u64);
        let stage3 = stage3_ingest(
            &mut range_events,
            &active[range.det_start..range.det_end],
            input,
            options,
            face_mode,
            footprint,
            face_severity,
            diagnostics,
            stage3_thread_count(),
        )?;
        let mut columns = stage3.columns;
        let verify_seconds = stage3.verify_seconds;
        let duplicates = stage3.duplicates;
        let fine_fill = stage3.fine_fill;
        let fine_reject = stage3.fine_reject;
        let fine_legacy = stage3.fine_legacy;
        let fine_fill_sum = stage3.fine_fill_sum;
        profile.stage3_validate_seconds += stage3.profile.validate_seconds;
        profile.stage3_sort_seconds += stage3.profile.sort_seconds;
        profile.stage3_compute_seconds += stage3.profile.compute_seconds;
        profile.stage3_merge_seconds += stage3.profile.merge_seconds;
        profile.stage3_dedup_seconds += stage3.profile.dedup_seconds;
        profile.stage3_face_seconds += stage3.profile.face_seconds;
        for value in &columns.angle_error_degrees {
            let angle = f64::from(*value);
            if angle > counters.max_angle_error {
                counters.max_angle_error = angle;
            }
        }
        chunk_ingest += verify_seconds;
        stats.verify_seconds += verify_seconds;
        stats.duplicates += duplicates;
        counters.fine_fill += fine_fill;
        counters.fine_reject += fine_reject;
        counters.fine_legacy += fine_legacy;
        counters.fine_fill_sum += fine_fill_sum;
        coverage.add_valid_fields(columns.len() as u64 + duplicates);
        coverage.add_unique(columns.len() as u64);
        match chunk_columns.as_mut() {
            Some(accumulator) => {
                let append_started = std::time::Instant::now();
                accumulator.append(&mut columns);
                profile.stage3_subchunk_append_seconds +=
                    append_started.elapsed().as_secs_f64();
            }
            None => chunk_columns = Some(columns),
        }
    }
    let mut chunk_columns = chunk_columns.unwrap_or_default();
    let chunk_candidates = chunk_columns.len();
    counters.candidates += chunk_candidates as u64;
    counters.accepted += chunk_candidates as u64;
    let accept_started = std::time::Instant::now();
    if *retained
        && options.retain_candidates == 2
        && retained_columns.len() + chunk_candidates > 10_000_000
    {
        let taken = std::mem::take(retained_columns);
        let mut flushed = accept_parallel_owned(
            taken, options.solar_disk_degrees, false)?;
        chunk_accepted += flushed.len() as u64;
        profile.accept_fallback_chunks += 1;
        events.append(flushed);
        *retained = false;
    }
    if *retained {
        retained_columns.append(&mut chunk_columns);
    } else {
        let candidates = chunk_columns.len();
        let mut chunk_events = accept_parallel_owned(
            chunk_columns, options.solar_disk_degrees, true)?;
        let accepted_this = chunk_events.len() as u64;
        chunk_accepted += accepted_this;
        if candidates > 0 && accepted_this == candidates as u64 {
            profile.accept_passthrough_chunks += 1;
        } else {
            profile.accept_fallback_chunks += 1;
        }
        let append_started = std::time::Instant::now();
        events.append(chunk_events);
        profile.accept_append_events_seconds += append_started.elapsed().as_secs_f64();
    }
    let chunk_accept = accept_started.elapsed().as_secs_f64();
    profile.accept_seconds += chunk_accept;
    *accept_seconds += chunk_accept;
    timings.cull_seconds += chunk_cull;
    timings.readback_seconds += chunk_readback;
    timings.ingest_seconds += chunk_ingest;
    if std::env::var_os("FLARE_CHUNK_TIMING").is_some() {
        write_chunk_timing(
            chunk_index,
            chunk_start,
            chunk_end,
            chunk_cull,
            0.0,
            0.0,
            chunk_readback,
            chunk_ingest,
            chunk_accept,
            chunk_candidates,
            chunk_accepted,
        );
    }
    Ok(())
}

/// 1.6.0 summary flush: aggregate one solved detector chunk through the
/// Annual / Disability cores, merge the GGX rows of the same chunk, and drop
/// every raw row. `events_before` is the length of the shared event stream
/// before this chunk appended its events.
#[allow(clippy::too_many_arguments)]
fn flush_summary_chunk(
    summary: &mut flare_core::SummaryStore,
    events: &mut flare_core::EventColumns,
    events_before: usize,
    chunk_ids: &[usize],
    face_mode: FaceMode,
    input: &SolveInput<'_>,
    options: &SolveOptions,
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    rough_prepared: Option<&flare_vulkan::RoughPrepared>,
    rough_suns: &[flare_vulkan::RoughSun],
    face_severity: &mut [u8],
) -> Result<()> {
    let mut chunk_events = events.split_off(events_before);
    let count = chunk_ids.len();
    if count == 0 {
        return Ok(());
    }
    // Chunk-local detector ids: the active list can skip detectors.
    let mut lookup = std::collections::HashMap::with_capacity(count);
    for (local, global) in chunk_ids.iter().enumerate() {
        lookup.insert(*global as u32, local as u32);
    }
    for slot in 0..chunk_events.len() {
        let global = chunk_events.detector_index[slot];
        match lookup.get(&global) {
            Some(local) => chunk_events.detector_index[slot] = *local,
            None => {
                return Err(Error::invalid(
                    "summary_only",
                    format!("event detector {global} is outside the chunk"),
                ))
            }
        }
    }
    let time_count = input.suns.len() as u32;
    // Match the Full solve's stream contract: S2 evidence is collected for
    // every solve even when this chunk has no surviving events, so an empty
    // chunk must not silently flip evidence_available to false.
    chunk_events.s2_evidence_available = true;
    let chunk_store = flare_core::EventStore::new(
        chunk_events,
        count as u32,
        time_count,
        options.time_step_minutes,
    )?;
    let mut rough_chunk: Option<flare_core::RoughMomentStore> = None;
    if let (Some(prepared), Some(rough)) = (rough_prepared, input.rough) {
        let detectors: Vec<flare_vulkan::RoughDetector> = chunk_ids
            .iter()
            .map(|global| {
                let eye = input.eyes[*global];
                flare_vulkan::RoughDetector {
                    position: [
                        input.detectors[*global].position[0] as f32,
                        input.detectors[*global].position[1] as f32,
                        input.detectors[*global].position[2] as f32,
                    ],
                    eye: [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                    axis: [
                        input.detectors[*global].axis[0] as f32,
                        input.detectors[*global].axis[1] as f32,
                        input.detectors[*global].axis[2] as f32,
                    ],
                    padding: u32::from(eye_reaches_any_triangle(
                        input.detectors[*global].position,
                        eye,
                        rough.triangles,
                    )),
                }
            })
            .collect();
        let output = backend.reduce_rough_chunk(
            scene,
            prepared,
            &detectors,
            rough.materials,
            rough.face_count,
            rough_suns,
            &flare_vulkan::RoughOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        if !face_severity.is_empty() && input.face_count > 0 {
            merge_face_severity(
                face_mode,
                input.detectors.len(),
                input.face_count,
                chunk_ids,
                &output.face_severity,
                face_severity,
            )?;
        }
        let mut store = flare_core::RoughMomentStore::new(
            count as u32,
            rough.rough_face_count as u32,
        );
        // Zero-copy: push the GPU readback straight into the CSR.
        let moments = &output.moments;
        store.append_detector_range_from(0, count as u32, moments.len(), |index| {
            let moment = &moments[index];
            flare_core::RoughMomentRecord {
                detector: moment.detector(),
                time: moment.time(),
                moments: moment.moments,
                irradiance: moment.irradiance,
                holladay: moment.holladay,
            }
        })?;
        store.peak_irradiance = output.peak_irradiance;
        rough_chunk = Some(store);
    }
    let catalog = input.catalog.ok_or_else(|| {
        Error::invalid("summary_only", "the solar catalog is required in summary mode")
    })?;
    aggregate_streaming_chunk(
        summary,
        &chunk_store,
        catalog,
        chunk_ids,
        input,
        options,
        backend,
        scene,
        rough_chunk.as_ref(),
    )?;
    Ok(())
}

/// 1.8.0: aggregate one 64-detector chunk into the full O(D) summary.
///
/// The chunk store still carries the per-event geometry side table; every
/// row is reduced by the same core functions the full-store readers use, then
/// the chunk (and its side table) is dropped by the caller. The only
/// pipeline-specific step is the direct-sun exemption: it needs the committed
/// scene and the chunk's shadow rays, so it lives here rather than in
/// `flare-core`.
#[allow(clippy::too_many_arguments)]
fn aggregate_streaming_chunk(
    summary: &mut SummaryStore,
    store: &EventStore,
    catalog: &flare_core::SolarCatalog,
    chunk_ids: &[usize],
    input: &SolveInput<'_>,
    options: &SolveOptions,
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    rough: Option<&flare_core::RoughMomentStore>,
) -> Result<()> {
    let count = store.detector_count as usize;
    if chunk_ids.len() != count {
        return Err(Error::invalid(
            "summary_only",
            format!("{} chunk ids for {count} chunk detectors", chunk_ids.len()),
        ));
    }
    let types: Vec<u8> = chunk_ids
        .iter()
        .map(|global| input.target_types[*global])
        .collect();
    summary.receiver_projection_available |= !input.receiver_normals.is_empty();

    // Geometry: identical to flare_read_detector_geometry_metrics(stride=1).
    let geom = detector_geometry_metrics(store, catalog, &types, 1)?;
    for local in 0..count {
        summary.set_geom_row(chunk_ids[local] as u32, geom[local]);
    }

    // Annual: one pass per standard, exactly the strided reader at stride 1.
    let groups: Vec<u32> = (0..count as u32).collect();
    for standard in 0..4u8 {
        let (analysis, extras) = annual_analysis_standard_strided(
            store, catalog, &groups, &types, standard, false, 1,
        )?;
        for local in 0..count {
            let detector = &analysis.detectors[local];
            let target = analysis.targets.get(local);
            let global = chunk_ids[local] as u32;
            let row = SummaryAnnualRow {
                event_count: geom[local].event_count,
                total_minutes: detector.total_minutes,
                slight_minutes: detector.slight_minutes,
                strong_minutes: detector.strong_minutes,
                rule_qualified_minutes: detector.rule_qualified_minutes,
                max_b: detector.max_b,
                over30_days: target.map_or(0, |value| value.over30_count),
                max_continuous_minutes: target
                    .map_or(0.0, |value| value.max_continuous_minutes),
                prohibited: target.map_or(0, |value| u8::from(value.prohibited)),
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
            };
            summary.set_annual_row(standard as usize, global, row);
            if standard == 2 {
                // Chunk aggregation renumbers detectors locally for the
                // per-chunk EventStore. Restore the global detector id inside
                // the worst-event evidence as well as on the outer row.
                let mut worst_luminance = extras
                    .s2_worst_luminance
                    .get(local)
                    .copied()
                    .flatten();
                if let Some(worst) = worst_luminance.as_mut() {
                    worst.detector = global;
                }
                summary.set_s2_row(global, SummaryS2Row {
                    time_fail: extras.s2_time_fail.get(local).copied().unwrap_or(0),
                    luminance_fail: extras.s2_luminance_fail.get(local).copied().unwrap_or(0),
                    pass: extras.s2_pass.get(local).copied().unwrap_or(0),
                    time_max_cont_min: extras
                        .s2_time_max_cont_min.get(local).copied().unwrap_or(0.0),
                    peak_b_applicable: extras
                        .s2_peak_b_applicable.get(local).copied().unwrap_or(0.0),
                    peak_b_violation: extras
                        .s2_peak_b_violation.get(local).copied().unwrap_or(0.0),
                    peak_b_0_15: extras
                        .s2_peak_b_0_15.get(local).copied().unwrap_or(0.0),
                    peak_b_15_30: extras
                        .s2_peak_b_15_30.get(local).copied().unwrap_or(0.0),
                    worst_luminance,
                    worst_segment: extras
                        .s2_worst_segment.get(local).copied().unwrap_or(None),
                    evidence_available: extras.s2_evidence_available,
                });
            }
            if standard == 0 {
                // Keep the 1.6/1.7 legacy columns in sync: flare_annual
                // (without a standard code) still reads these vectors.
                summary.annual_total_minutes[global as usize] = row.total_minutes;
                summary.annual_slight_minutes[global as usize] = row.slight_minutes;
                summary.annual_strong_minutes[global as usize] = row.strong_minutes;
                summary.annual_rule_qualified_minutes[global as usize] =
                    row.rule_qualified_minutes;
                summary.annual_max_b[global as usize] = row.max_b;
                summary.annual_over30_days[global as usize] = row.over30_days;
                summary.annual_max_continuous[global as usize] =
                    row.max_continuous_minutes;
                summary.annual_driver_prohibited[global as usize] = row.prohibited;
            }
        }
    }

    // Disability: the six canonical presets. Presets that share model, age
    // and adaptation luminance reuse one scan; the exempt copies are cloned
    // before `apply_exemptions` mutates them.
    let positions: Vec<[f64; 3]> = chunk_ids
        .iter()
        .map(|global| input.detectors[*global].position)
        .collect();
    let eyes: Vec<[f64; 3]> = chunk_ids.iter().map(|global| input.eyes[*global]).collect();
    let mut scan_cache: Vec<(u32, f64, f64, DisabilityScan)> = Vec::new();
    for (preset_index, preset) in DISABILITY_PRESETS.iter().enumerate() {
        let base = if let Some((_, _, _, scan)) = scan_cache.iter().find(|(model, age, lb, _)| {
            *model == preset.model
                && (*age - preset.age).abs() <= 1.0e-9
                && (*lb - preset.adaptation_lb).abs() <= 1.0e-9
        }) {
            scan.clone()
        } else {
            let scan = disability_scan_with_rough_model_strided(
                store,
                catalog,
                &preset.params(),
                rough,
                preset.model,
                true,
                1,
            )?;
            scan_cache.push((
                preset.model,
                preset.age,
                preset.adaptation_lb,
                scan.clone(),
            ));
            scan
        };
        let mut scan = base;
        if preset.exempt_direct_sun {
            let params = preset.params();
            let candidates =
                shadow_candidates_model(&scan, catalog, &eyes, &params, preset.model);
            if !candidates.is_empty() {
                let visible = crate::sun_visibility(
                    backend,
                    scene,
                    catalog,
                    &positions,
                    &candidates,
                    options.trace,
                )?;
                let catalog_minutes = scan.catalog_minutes;
                apply_exemptions(
                    &mut scan,
                    &candidates,
                    &visible,
                    store.time_step_minutes,
                    catalog_minutes,
                );
            }
        }
        for local in 0..count {
            let row = scan.detectors.get(local).copied().unwrap_or_default();
            summary.set_disability_row(preset_index, chunk_ids[local] as u32, row);
        }
    }

    // Keep the legacy dg_* columns (default age 60, Lb 1000, no exemption)
    // in sync with the 1.7.x flare_disability_glare reader.
    if let Some((_, _, _, scan)) = scan_cache.iter().find(|(model, age, lb, _)| {
        *model == flare_core::DISABILITY_MODEL_CIE146
            && (*age - 60.0).abs() <= 1.0e-9
            && (*lb - flare_core::ADAPTATION_URBAN_DAYTIME).abs() <= 1.0e-9
    }) {
        for local in 0..count {
            if let Some(row) = scan.detectors.get(local) {
                let global = chunk_ids[local] as usize;
                summary.dg_max_lv[global] = row.max_lv;
                summary.dg_max_ti[global] = row.max_ti;
                summary.dg_peak_irradiance[global] = row.peak_irradiance;
                summary.dg_exceeded_minutes[global] = row.exceeded_minutes;
                summary.dg_exceeded_pct[global] = row.exceeded_pct;
                summary.dg_max_daily_exceeded_minutes[global] =
                    row.max_daily_exceeded_minutes;
            }
        }
    }

    summary.total_specular_events += store.events.len() as u64;
    summary.total_rough_rows += rough.map_or(0, |rows| rows.len() as u64);
    Ok(())
}

pub fn solve_glare(
    backend: &VulkanBackend,
    scene: &flare_core::SceneHandle,
    input: &SolveInput<'_>,
    options: &SolveOptions,
    cancel: &dyn Fn() -> bool,
    progress: &dyn Fn(usize, usize),
) -> Result<SolveOutput> {
    if options.chunk_detectors == 0 {
        return Err(Error::invalid("chunk_detectors", "must be positive"));
    }
    if options.retain_candidates > 2 {
        return Err(Error::invalid(
            "retain_candidates",
            "must be 0 (off), 1 (on) or 2 (auto)",
        ));
    }
    if !options.solar_disk_degrees.is_finite()
        || !(0.0..=1.0).contains(&options.solar_disk_degrees)
    {
        return Err(Error::invalid("solar_disk_degrees", "must be within (0, 1]"));
    }
    if !options.max_distance.is_finite() || options.max_distance < 0.0 {
        return Err(Error::invalid(
            "max_distance",
            "must be a finite non-negative number",
        ));
    }
    if !options.time_step_minutes.is_finite() || options.time_step_minutes <= 0.0 {
        return Err(Error::invalid(
            "time_step_minutes",
            "must be a finite positive number",
        ));
    }
    options.trace.validate()?;
    let detector_count = input.detectors.len();
    if input.eyes.len() != detector_count {
        return Err(Error::shape(
            "eye_directions",
            format!("{} vectors for {detector_count} detectors", input.eyes.len()),
        ));
    }
    // 1.12.1 Scheme A: an empty receiver_normals_ input materializes the
    // documented per-detector fallback (each detector's axis). Projection is
    // therefore available for every solve, matching the solver cache key,
    // the Full reader and the Summary reader instead of only when the caller
    // supplied an explicit array.
    let fallback_receiver_normals: Vec<[f64; 3]>;
    let receiver_normals: &[[f64; 3]] = if input.receiver_normals.is_empty() {
        fallback_receiver_normals = input.detectors.iter().map(|detector| detector.axis).collect();
        &fallback_receiver_normals
    } else {
        if input.receiver_normals.len() != detector_count {
            return Err(Error::shape(
                "receiver_normals",
                format!("{} normals for {detector_count} detectors", input.receiver_normals.len()),
            ));
        }
        input.receiver_normals
    };
    for (index, normal) in receiver_normals.iter().enumerate() {
        if unit3(*normal).is_none() {
            return Err(Error::invalid(
                "receiver_normals",
                format!("normal {index} is zero or non-finite"),
            ));
        }
    }
    let effective_input = SolveInput { receiver_normals, ..*input };
    let input = &effective_input;
    if input.target_types.len() != detector_count {
        return Err(Error::shape(
            "target_types",
            format!("{} types for {detector_count} detectors", input.target_types.len()),
        ));
    }
    if input.illuminances.len() < input.suns.len()
        || input.dni_w_m2.len() < input.suns.len()
    {
        return Err(Error::shape(
            "solar_samples",
            "one illuminance and DNI value per sun direction is required",
        ));
    }
    if input.groups.len() > (1_usize << 30) {
        return Err(Error::invalid(
            "groups",
            "EventGeomMeta reserves 30 bits for plane-group ids and 2 bits for bounce count",
        ));
    }
    for (triangle, &group) in input.triangle_groups.iter().enumerate() {
        if group != u32::MAX && group as usize >= input.groups.len() {
            return Err(Error::invalid(
                "triangle_groups",
                format!("group {group} at triangle {triangle} is outside {} groups", input.groups.len()),
            ));
        }
    }
    for (sequence_index, sequence) in input.sequences.iter().enumerate() {
        if sequence.is_empty()
            || sequence.iter().any(|group| *group as usize >= input.groups.len())
        {
            return Err(Error::invalid(
                "sequences",
                format!("sequence {sequence_index} is empty or contains an invalid group"),
            ));
        }
    }
    if input.triangle_groups.len() != input.triangles.len() {
        return Err(Error::shape(
            "face_groups",
            format!(
                "{} groups for {} triangles",
                input.triangle_groups.len(),
                input.triangles.len()
            ),
        ));
    }
    let cull_options = CullOptions {
        fine_facet_mode: options.fine_facet_mode,
        solar_disk_degrees: options.solar_disk_degrees,
        fine_facet_omega_ratio: options.fine_facet_omega_ratio,
        ..CullOptions::default()
    };
    let started = std::time::Instant::now();
    let diagnostic_sink = DiagnosticSink::from_env();
    let mut coverage_counters = SolveCoverageCounters::default();
    let mut retained_columns = CandidateColumns::default();
    let mut events_sink = EventSink::new(options.summary_only);
    // 1.0.1 B1 diagnostics: time the CPU acceptance/ingest separately.
    let mut accept_seconds = 0.0_f64;
    // 1.6.0: summary mode never retains candidate rows (O(D) only).
    let mut retained = options.retain_candidates != 0 && !options.summary_only;
    let mut timings = StageTimings::default();
    let mut counters = SolveCounters {
        detectors: detector_count,
        ..SolveCounters::default()
    };
    // C battery: max severity per (detector, original face). Dense only up to
    // the cap so a huge mesh cannot allocate an unbounded map.
    // 1.6.2: per-detector while the dense map fits the budget, otherwise fall
    // back to a face-only aggregate. If even that aggregate exceeds the budget,
    // the reader reports an incomplete map instead of allocating it partially.
    let faces_valid = input.face_count > 0
        && input.triangle_faces.len() == input.triangles.len();
    let face_mode = face_mode_for(
        detector_count,
        input.face_count,
        faces_valid,
        face_severity_cell_limit(),
    );
    let collect_faces = face_mode != FaceMode::Off;
    let mut face_severity: Vec<u8> =
        vec![0_u8; face_mode.cells(detector_count, input.face_count)];
    // 1.7.0: opt-in solar-disk footprint painting (see DiskFootprint). Built
    // once and shared read-only by the GPU Stage 3 and the CPU face loop.
    let disk_footprint = if options.disk_integration && collect_faces {
        Some(DiskFootprint::new(
            input.triangles, input.triangle_faces, input.face_count))
    } else {
        None
    };
    // 1.6.0 streaming summary: every chunk is aggregated through the same
    // Annual / Disability cores and then dropped. The catalog is mandatory
    // because the Annual windows need the sample timestamps.
    let mut summary_store: Option<flare_core::SummaryStore> = if options.summary_only {
        let catalog = input.catalog.ok_or_else(|| {
            Error::invalid("summary_only", "the solar catalog is required in summary mode")
        })?;
        let _ = catalog;
        let mut store = flare_core::SummaryStore::new(
            detector_count as u32,
            input.rough.map_or(0, |rough| rough.rough_face_count as u32),
            // 1.6.1: the C battery reads the pipeline map through the event
            // handle; a second SummaryStore copy only doubled the memory.
            None,
            flare_core::DisabilityParams::default(),
        );
        store.total_sunlit_minutes = input.suns.len() as u32;
        Some(store)
    } else {
        None
    };
    let bounds = scene_bounds(input.triangles);
    let active: Vec<usize> = if options.max_distance > 0.0 {
        let threads = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .max(1)
            .min(detector_count.max(1));
        let chunk = detector_count.div_ceil(threads);
        let mut shards = Vec::with_capacity(threads);
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(threads);
            let mut start = 0;
            while start < detector_count {
                let end = (start + chunk).min(detector_count);
                let detectors = input.detectors;
                let triangles = input.triangles;
                let max_distance = options.max_distance;
                handles.push(scope.spawn(move || {
                    (start..end)
                        .filter(|index| detector_may_be_active(
                            &detectors[*index], bounds, max_distance, triangles))
                        .collect::<Vec<usize>>()
                }));
                start = end;
            }
            for handle in handles {
                shards.push(handle.join().expect("detector prefilter shard"));
            }
        });
        shards.into_iter().flatten().collect()
    } else {
        (0..detector_count)
            .filter(|index| detector_may_be_active(
                &input.detectors[*index], bounds, 0.0, input.triangles))
            .collect()
    };
    counters.detectors_skipped = detector_count - active.len();
    // 1.4.1 S1.4: keep the triangle→group map resident for the whole chunk
    // loop instead of re-uploading the full triangle count per chunk.
    if !input.triangle_groups.is_empty() {
        backend.prepare_face_groups(scene, input.triangle_groups)?;
    }
    // Route to the GPU fused track or the CPU track. Static GPU upload/pool
    // allocation is part of the solve but was previously absent from the stage
    // totals, which hid the fixed setup cost on small scenes.
    let cull_prepare_started = std::time::Instant::now();
    let (cull_path, cull_reason) =
        select_cull_backend(backend, scene, input, options, active.len());
    let cull_prepare_seconds = cull_prepare_started.elapsed().as_secs_f64();
    let mut gpu_stats = GpuCullStats {
        active: cull_path == CullPath::GpuFused,
        reason: cull_reason,
        prepare_seconds: cull_prepare_seconds,
        raw_events: if std::env::var("FLARE_GPU_CAPTURE_EVENTS")
            .map(|value| value.trim() != "0" && !value.trim().is_empty())
            .unwrap_or(false)
        {
            Some(Vec::new())
        } else {
            None
        },
        ..GpuCullStats::default()
    };
    if let Some(pool) = backend.gpu_cull_pool() {
        gpu_stats.vram_budget_mb = pool.budget_mb;
        gpu_stats.worklist_cap = pool.worklist_cap;
        gpu_stats.out_cap = pool.out_cap;
    }
    let chunk_size = if options.summary_only {
        // Summary mode aggregates in 64-detector windows so the mirror chunk and
        // the GGX reduce chunk share one detector range.
        options.chunk_detectors.min(GPU_CHUNK_DETECTORS)
    } else if gpu_stats.active {
        options.chunk_detectors.min(GPU_CHUNK_DETECTORS)
    } else {
        options.chunk_detectors
    };
    // 1.6.0: prepare the detector-independent GGX pass once; the per-chunk
    // reduce then reuses the sun bitsets instead of re-tracing them.
    let rough_suns: Vec<flare_vulkan::RoughSun> = input
        .suns
        .iter()
        .enumerate()
        .map(|(index, sun)| flare_vulkan::RoughSun {
            direction: [sun[0] as f32, sun[1] as f32, sun[2] as f32],
            dni_lux: input.illuminances.get(index).copied().unwrap_or(0.0) as f32,
            dni_w_m2: input.dni_w_m2.get(index).copied().unwrap_or(0.0) as f32,
            padding: [0.0; 3],
        })
        .collect();
    let summary_rough = options.summary_only && options.enable_ggx;
    let rough_prepared = if summary_rough {
        match input.rough {
            Some(rough) if !rough.triangles.is_empty() && !input.detectors.is_empty() => {
                Some(backend.prepare_rough(
                    scene,
                    &rough_suns,
                    rough.triangles,
                    rough.face_count,
                    &flare_vulkan::RoughOptions::default(),
                    &std::sync::atomic::AtomicBool::new(false),
                )?)
            }
            _ => None,
        }
    } else {
        None
    };
    let mut profile = SolveProfile::default();
    let cpu_math_cache = DetectorMathCache::new(input);
    for chunk_start in (0..active.len()).step_by(chunk_size) {
        if cancel() {
            return Err(Error::Cancelled);
        }
        let chunk_end = (chunk_start + chunk_size).min(active.len());
        let events_before = events_sink.len();
        if gpu_stats.active {
            run_gpu_chunk(
                backend,
                scene,
                input,
                options,
                &active,
                chunk_start,
                chunk_end,
                counters.chunks,
                face_mode,
                disk_footprint.as_ref(),
                &mut face_severity,
                &mut events_sink,
                &mut retained_columns,
                &mut retained,
                &mut accept_seconds,
                &mut timings,
                &mut counters,
                &mut gpu_stats,
                &mut coverage_counters,
                &diagnostic_sink,
                &mut profile,
            )?;
            if let Some(summary) = summary_store.as_mut() {
                let EventSink::Contiguous(events) = &mut events_sink else {
                    unreachable!("summary-only solves keep the contiguous event sink");
                };
                flush_summary_chunk(
                    summary,
                    events,
                    events_before,
                    &active[chunk_start..chunk_end],
                    face_mode,
                    input,
                    options,
                    backend,
                    scene,
                    rough_prepared.as_ref(),
                    &rough_suns,
                    &mut face_severity,
                )?;
            }
            counters.chunks += 1;
            progress(chunk_end, active.len());
            continue;
        }
        let chunk_ids = &active[chunk_start..chunk_end];
        let chunk: Vec<CullDetector> = chunk_ids
            .iter()
            .map(|index| input.detectors[*index])
            .collect();
        // Per-chunk diagnostics for FLARE_CHUNK_TIMING (Step 0 / O7).
        let chunk_index = counters.chunks;
        let chunk_detector_start = chunk_start;
        let chunk_detector_end = chunk_end;
        let mut chunk_trace = 0.0_f64;
        let mut chunk_readback = 0.0_f64;
        let mut chunk_ingest = 0.0_f64;
        let mut chunk_accept = 0.0_f64;
        let mut chunk_candidates = 0_usize;
        let mut chunk_accepted = 0_u64;
        let cull_started = std::time::Instant::now();
        let candidates = cull_targets_skygrid(
            &CullInput {
                detectors: &chunk,
                suns: input.suns,
                groups: input.groups,
                sequences: input.sequences,
                group_triangles: input.group_triangles,
                group_bounds: input.group_bounds,
                triangles: input.triangles,
                options: cull_options,
            },
            input.grid,
        );
        let chunk_cull = cull_started.elapsed().as_secs_f64();
        timings.cull_seconds += chunk_cull;
        coverage_counters.add_generated(candidates.len() as u64);

        let build_started = std::time::Instant::now();
        let mut targets = Vec::with_capacity(candidates.len());
        let mut infos = Vec::with_capacity(candidates.len());
        for (ray_id, candidate) in candidates.iter().enumerate() {
            let local = candidate.detector_index as usize;
            let detector = &chunk[local];
            targets.push(TargetRay {
                origin: Vec3::new(
                    detector.position[0] as f32,
                    detector.position[1] as f32,
                    detector.position[2] as f32,
                ),
                direction: Vec3::new(
                    candidate.direction[0] as f32,
                    candidate.direction[1] as f32,
                    candidate.direction[2] as f32,
                ),
                ray_id: ray_id as u32,
                detector_index: chunk_ids[local] as u32,
            });
            infos.push((candidate.time_index, candidate.direction, local));
        }
        let mut expected_meta = Vec::with_capacity(infos.len() * 2);
        let mut expected_flat = Vec::new();
        for (ray_id, _) in infos.iter().enumerate() {
            let sequence = &input.sequences[candidates[ray_id].sequence_index as usize];
            expected_meta.push(expected_flat.len() as u32);
            expected_meta.push(sequence.len() as u32);
            expected_flat.extend_from_slice(sequence);
        }
        let chunk_build = build_started.elapsed().as_secs_f64();
        timings.build_seconds += chunk_build;
        timings.target_build_seconds += chunk_build;

        if !targets.is_empty() {
            let output = backend.trace_targets(
                scene,
                &targets,
                &expected_meta,
                &expected_flat,
                input.triangle_groups,
                true,
                options.trace,
                &std::sync::atomic::AtomicBool::new(false),
                &|_| {},
                true,
            )?;
            timings.upload_seconds += output.timings.upload_seconds;
            timings.acceleration_seconds += output.timings.acceleration_seconds;
            timings.tracing_seconds += output.timings.tracing_seconds;
            timings.readback_seconds += output.timings.readback_seconds;
            timings.assemble_seconds += output.timings.assemble_seconds;
            chunk_trace = output.timings.tracing_seconds;
            chunk_readback = output.timings.readback_seconds;
            counters.accepted += output.acceptance.accepted;
            chunk_accepted = output.acceptance.accepted;
            counters.sequence_rejected += output.acceptance.sequence_rejected;
            coverage_counters.add_traced(output.status_counts.iter().sum());
            coverage_counters.add_sequence_matched(output.records.len() as u64);
            for (slot, count) in counters.status_counts.iter_mut().enumerate() {
                *count += output.status_counts[slot];
            }
            let translate_started = std::time::Instant::now();
            let ingest_started = std::time::Instant::now();
            let threads = std::thread::available_parallelism()
                .map(|value| value.get())
                .unwrap_or(1)
                .min(8);
            let shard_size = (output.records.len() + threads - 1) / threads.max(1);
            let records = &output.records;
            // 1.4.3: the solve trace keeps accepted faces in one flat block.
            let flat_stride = output.flat_stride as usize;
            let flat_counts = &output.flat_counts;
            let flat_faces = &output.flat_faces;
            let candidates_ref = &candidates;
            let infos_ref = &infos;
            let targets_ref = &targets;
            let suns_ref = input.suns;
            let eyes_ref = input.eyes;
            let illuminances_ref = input.illuminances;
            let target_types_ref = input.target_types;
            let patch_areas_ref = input.patch_areas;
            let triangle_groups_ref = input.triangle_groups;
            let group_normals: Vec<[f64; 3]> =
                input.groups.iter().map(|group| group.normal).collect();
            let group_normals: &[[f64; 3]] = &group_normals;
            let omega_sun =
                flare_core::solar_disk_solid_angle(options.solar_disk_degrees);
            let local_face_cells = face_mode.checked_cells(
                chunk_ids.len(), input.face_count)?;
            let shared_map = if face_mode == FaceMode::Off {
                None
            } else {
                Some(SharedFaceMap::new(local_face_cells))
            };
            let shared_map_ref = shared_map.as_ref();
            let footprint_ref = disk_footprint.as_ref();
            let diagnostics_ref = &diagnostic_sink;
            let solar_disk_degrees = options.solar_disk_degrees;
            let math_cache = &cpu_math_cache;
            let mut shards: Vec<(CandidateColumns, u64, u64, u64, f64)> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..threads)
                    .map(|shard| {
                        let start = (shard * shard_size).min(records.len());
                        let end = ((shard + 1) * shard_size).min(records.len());
                        let map = shared_map_ref;
                        let footprint = footprint_ref;
                        let faces = input.triangle_faces;
                        let face_count = input.face_count;
                        let disk_limit = options.solar_disk_degrees + 1.0e-5;
                        let diagnostics = diagnostics_ref;
                        let math_cache = math_cache;
                        let fine_cache_enabled = options.fine_facet_mode != 0
                            && chunk_ids.len().saturating_mul(input.triangles.len()) <= 65_536;
                        scope.spawn(move || {
                            let mut fine_cache: Vec<Option<FineCacheEntry>> =
                                if fine_cache_enabled {
                                    vec![None; chunk_ids.len() * input.triangles.len()]
                                } else {
                                    Vec::new()
                                };
                            let diagnostics_enabled = diagnostics.enabled();
                            let mut columns = CandidateColumns::default();
                            let mut fine_fill = 0_u64;
                            let mut fine_reject = 0_u64;
                            let mut fine_legacy = 0_u64;
                            let mut fine_fill_sum = 0.0_f64;
                            for (local, record) in records[start..end].iter().enumerate() {
                                let slot = start + local;
                                let hit_faces: &[u32] = if flat_stride > 0 {
                                    let begin = slot * flat_stride;
                                    let count = flat_counts[slot] as usize;
                                    &flat_faces[begin..begin + count]
                                } else {
                                    &record.hit_faces
                                };
                                let (time_index, direction, local_detector) =
                                    infos_ref[record.ray_id as usize];
                                let detector = targets_ref[record.ray_id as usize]
                                    .detector_index as usize;
                                let sun = suns_ref[time_index as usize];
                                let escape = [
                                    f64::from(record.escape_direction.x),
                                    f64::from(record.escape_direction.y),
                                    f64::from(record.escape_direction.z),
                                ];
                                let cosine = (escape[0] * sun[0] + escape[1] * sun[1]
                                    + escape[2] * sun[2]).clamp(-1.0, 1.0);
                                let angle = cosine.acos().to_degrees();
                                let (rule_direction, prepared_fine) =
                                    if options.fine_facet_mode == 0 {
                                        (Some(direction), Some(FineFacetPrepared::Legacy))
                                    } else if fine_cache.is_empty() {
                                        (fine_rule_direction(
                                            input, detector, direction, hit_faces, options), None)
                                    } else if let Some(&first_face) = hit_faces.first() {
                                        let triangle = first_face as usize;
                                        if local_detector >= chunk_ids.len()
                                            || triangle >= input.triangles.len()
                                        {
                                            (fine_rule_direction(
                                                input, detector, direction, hit_faces, options), None)
                                        } else {
                                            let slot =
                                                local_detector * input.triangles.len() + triangle;
                                            let entry = if let Some(entry) = fine_cache[slot] {
                                                entry
                                            } else {
                                                let entry = build_fine_cache_entry(
                                                    local_detector, triangle, input, chunk_ids,
                                                    options,
                                                );
                                                fine_cache[slot] = Some(entry);
                                                entry
                                            };
                                            let rule = match entry.rule {
                                                RuleDirectionCache::Skip => None,
                                                RuleDirectionCache::Theoretical => Some(direction),
                                                RuleDirectionCache::Centroid(direction) => {
                                                    Some(direction)
                                                }
                                            };
                                            (rule, Some(entry.prepared))
                                        }
                                    } else {
                                        (None, Some(FineFacetPrepared::Legacy))
                                    };
                                let Some(rule_direction) = rule_direction else {
                                    continue;
                                };
                                let fields = candidate_fields_with_context(
                                    rule_direction,
                                    math_cache.eye_unit[detector],
                                    math_cache.candidate_frame[detector].as_ref(),
                                    illuminances_ref[time_index as usize],
                                    f64::from(record.throughput),
                                    f64::from(record.visible_distance.unwrap_or(f32::NAN)),
                                    target_types_ref[detector],
                                    sun,
                                );
                                if let Some((luminance, theta, severity, qualified, flags)) =
                                    fields
                                {
                                    let fine = resolve_fine_choice(
                                        prepared_fine, input, detector, sun, hit_faces, options);
                                    if matches!(fine, FineFacetChoice::Reject) {
                                        fine_reject += 1;
                                        if diagnostics_enabled {
                                            push_diagnostic_sample(
                                            diagnostics, "cpu", detector as u32, time_index,
                                            candidates_ref[record.ray_id as usize].sequence_index,
                                            hit_faces, direction, rule_direction, eyes_ref[detector], sun,
                                            f64::from(record.throughput),
                                            f64::from(record.visible_distance.unwrap_or(f32::NAN)),
                                            Some((luminance, theta, flags)), f64::NAN, f64::NAN,
                                            false, "fine_facet",
                                            );
                                        }
                                        continue;
                                    }
                                    let distance = f64::from(
                                        record.visible_distance.unwrap_or(f32::NAN));
                                    columns.push(
                                        detector as u32,
                                        candidates_ref[record.ray_id as usize].sequence_index,
                                        time_index,
                                        angle,
                                        luminance,
                                        theta,
                                        severity,
                                        qualified,
                                        flags,
                                    );
                                    let accepted_limit = match fine {
                                        FineFacetChoice::Fill { fill, limit_deg } => {
                                            fine_fill += 1;
                                            fine_fill_sum += fill;
                                            if let Some(slot) = columns.fill_ratio.last_mut() {
                                                *slot = fill as f32;
                                            }
                                            if let Some(slot) =
                                                columns.accept_limit_deg.last_mut()
                                            {
                                                *slot = limit_deg as f32;
                                            }
                                            limit_deg
                                        }
                                        FineFacetChoice::Legacy
                                        | FineFacetChoice::Reject => {
                                            if options.fine_facet_mode != 0 {
                                                fine_legacy += 1;
                                            }
                                let fill = legacy_patch_fill(
                                    input, rule_direction, hit_faces, distance, omega_sun);
                                            if let Some(slot) = columns.fill_ratio.last_mut() {
                                                *slot = fill as f32;
                                            }
                                            disk_limit
                                        }
                                    };
                                    let disk_accepted = angle <= accepted_limit;
                                    if diagnostics_enabled {
                                        push_diagnostic_sample(
                                        diagnostics, "cpu", detector as u32, time_index,
                                        candidates_ref[record.ray_id as usize].sequence_index,
                                        hit_faces, direction, rule_direction, eyes_ref[detector], sun,
                                        f64::from(record.throughput), distance,
                                        Some((luminance, theta, flags)),
                                        f64::from(columns.fill_ratio.last().copied().unwrap_or(1.0)),
                                        accepted_limit, disk_accepted,
                                        if disk_accepted { "accepted" } else { "solar_disk" },
                                        );
                                    }
                                    let angles = event_geom_angles(rule_direction, sun);
                                    let horizontal_deg = math_cache.geom_frame[detector]
                                        .horizontal_deg(rule_direction);
                                    push_candidate_geom(
                                        &mut columns,
                                        rule_direction,
                                        distance,
                                        hit_faces,
                                        patch_areas_ref,
                                        triangle_groups_ref,
                                        group_normals,
                                        omega_sun,
                                        angles,
                                        horizontal_deg,
                                    );
                                    push_candidate_s2_evidence(
                                        &mut columns,
                                        luminance,
                                        hit_faces,
                                        input.triangle_faces,
                                        angles.elevation_deg,
                                    );
                                    columns.receiver_cosine.push(receiver_cosine_cached(
                                        math_cache.receiver_normal[detector], rule_direction));
                        if let Some(fill) = columns.fill_ratio.last().copied() {
                                        if let Some(row) = columns.geom.last_mut() {
                                            row.fill_ratio = fill;
                                        }
                                    }
                                    if let Some(map) = map {
                                        if angle <= accepted_limit {
                                            let code = severity.saturating_add(1);
                                            for triangle in hit_faces {
                                                let face = faces[*triangle as usize] as usize;
                                                let slot = match face_mode {
                                                    FaceMode::Aggregate => face,
                                                    _ => local_detector * face_count + face,
                                                };
                                                map.raise(slot, code);
                                            }
                                            if let Some(footprint) = footprint {
                                                if let Some(&first) = hit_faces.first() {
                                                    let normal = triangle_groups_ref
                                                        .get(first as usize)
                                                        .and_then(|group| {
                                                            group_normals.get(*group as usize)
                                                        });
                                                    if let Some(normal) = normal {
                                                        footprint.mark(
                                                            map,
                                                            face_mode,
                                                            face_count,
                                                            local_detector,
                                                            input.detectors[detector]
                                                                .position,
                                                            direction,
                                                            f64::from(
                                                                record.visible_distance
                                                                    .unwrap_or(f32::NAN),
                                                            ),
                                                            *normal,
                                                            solar_disk_degrees,
                                                            code,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    if diagnostics_enabled {
                                        push_diagnostic_sample(
                                        diagnostics, "cpu", detector as u32, time_index,
                                        candidates_ref[record.ray_id as usize].sequence_index,
                                        hit_faces, direction, rule_direction, eyes_ref[detector], sun,
                                        f64::from(record.throughput),
                                        f64::from(record.visible_distance.unwrap_or(f32::NAN)),
                                        None, f64::NAN, f64::NAN, false, "invalid_fields",
                                        );
                                    }
                                }
                            }
                            (columns, fine_fill, fine_reject, fine_legacy, fine_fill_sum)
                        })
                    })
                    .collect();
                let mut columns = Vec::new();
                for handle in handles {
                    columns.push(handle.join().unwrap());
                }
                columns
            });
            if let Some(map) = shared_map {
                map.merge_into(
                    face_mode,
                    input.face_count,
                    chunk_ids,
                    &mut face_severity,
                )?;
            }
            let mut chunk_columns = CandidateColumns::default();
            for (mut shard, fine_fill, fine_reject, fine_legacy, fine_fill_sum) in shards.drain(..) {
                counters.fine_fill += fine_fill;
                counters.fine_reject += fine_reject;
                counters.fine_legacy += fine_legacy;
                counters.fine_fill_sum += fine_fill_sum;
                chunk_columns.append(&mut shard);
            }
            for value in &chunk_columns.angle_error_degrees {
                let angle = f64::from(*value);
                if angle > counters.max_angle_error {
                    counters.max_angle_error = angle;
                }
            }
            counters.candidates += chunk_columns.len() as u64;
            coverage_counters.add_valid_fields(chunk_columns.len() as u64);
            coverage_counters.add_unique(chunk_columns.len() as u64);
            chunk_candidates = chunk_columns.len();
            chunk_ingest = ingest_started.elapsed().as_secs_f64();
            timings.ingest_seconds += chunk_ingest;
            if retained
                && options.retain_candidates == 2
                && retained_columns.len() + chunk_columns.len() > 10_000_000
            {
                let branch_started = std::time::Instant::now();
                let accept_started = std::time::Instant::now();
                let taken = std::mem::take(&mut retained_columns);
                let mut flushed = accept_parallel_owned(
                    taken, options.solar_disk_degrees, false)?;
                chunk_accepted += flushed.len() as u64;
                accept_seconds += accept_started.elapsed().as_secs_f64();
                events_sink.append(flushed);
                retained = false;
                chunk_accept = branch_started.elapsed().as_secs_f64();
            }
            if retained {
                retained_columns.append(&mut chunk_columns);
            } else {
                let branch_started = std::time::Instant::now();
                let accept_started = std::time::Instant::now();
                let candidates = chunk_columns.len();
                let mut chunk_events = accept_parallel_owned(
                    chunk_columns, options.solar_disk_degrees, false)?;
                let accepted_this = chunk_events.len() as u64;
                chunk_accepted += accepted_this;
                if candidates > 0 && accepted_this == candidates as u64 {
                    profile.accept_passthrough_chunks += 1;
                } else {
                    profile.accept_fallback_chunks += 1;
                }
                accept_seconds += accept_started.elapsed().as_secs_f64();
                events_sink.append(chunk_events);
                chunk_accept = branch_started.elapsed().as_secs_f64();
            }
            timings.build_seconds += translate_started.elapsed().as_secs_f64();
        }
        if let Some(summary) = summary_store.as_mut() {
            let EventSink::Contiguous(events) = &mut events_sink else {
                unreachable!("summary-only solves keep the contiguous event sink");
            };
            flush_summary_chunk(
                summary,
                events,
                events_before,
                &active[chunk_start..chunk_end],
                face_mode,
                input,
                options,
                backend,
                scene,
                rough_prepared.as_ref(),
                &rough_suns,
                &mut face_severity,
            )?;
        }
        if std::env::var_os("FLARE_CHUNK_TIMING").is_some() {
            write_chunk_timing(
                chunk_index,
                chunk_detector_start,
                chunk_detector_end,
                chunk_cull,
                chunk_build,
                chunk_trace,
                chunk_readback,
                chunk_ingest,
                chunk_accept,
                chunk_candidates,
                chunk_accepted,
            );
        }
        counters.chunks += 1;
        progress(chunk_end, active.len());
    }
    if retained {
        let accept_started = std::time::Instant::now();
        // Retained candidates stay available for Reaccept; accept from a
        // borrow here like the pre-1.12.1 path instead of consuming them.
        let accepted = accept_parallel(&retained_columns, options.solar_disk_degrees)?;
        events_sink.append(accepted);
        accept_seconds += accept_started.elapsed().as_secs_f64();
    }
    let events = match events_sink {
        EventSink::Contiguous(events) => events,
        EventSink::Chunks(chunks) => {
            let merge_started = std::time::Instant::now();
            let merged = merge_event_chunks(chunks);
            profile.event_merge_seconds = merge_started.elapsed().as_secs_f64();
            merged
        }
    };
    // 1.0.0 rough track: only when the switch is on and the scene carries
    // rough triangles. It shares the committed BLAS/TLAS and only the reduced
    // moments come back, never per-triangle rows.
    let mut rough_store: Option<flare_core::RoughMomentStore> = None;
    let mut rough_face_count = 0_usize;
    let mut rough_triangles = 0_usize;
    let mut rough_timings = flare_vulkan::RoughTimings::default();
    let mut rough_face_map_incomplete = false;
    if options.enable_ggx && summary_store.is_none() {
        if let Some(rough) = input.rough {
            rough_triangles = rough.triangles.len();
            rough_face_count = rough.rough_face_count;
            if !rough.triangles.is_empty() && !input.detectors.is_empty() {
                let rough_suns: Vec<flare_vulkan::RoughSun> = input
                    .suns
                    .iter()
                    .enumerate()
                    .map(|(index, sun)| flare_vulkan::RoughSun {
                        direction: [sun[0] as f32, sun[1] as f32, sun[2] as f32],
                        dni_lux: input
                            .illuminances
                            .get(index)
                            .copied()
                            .unwrap_or(0.0) as f32,
                        dni_w_m2: input.dni_w_m2.get(index).copied().unwrap_or(0.0) as f32,
                        padding: [0.0; 3],
                    })
                    .collect();
                let started = std::time::Instant::now();
                // Reduce detector-chunk by detector-chunk and append straight
                // into the CSR store: the full (detector, instant) set never
                // exists twice on the host (T3 keeps ~380M rows before the
                // eye filter). A detector whose eye points away from every
                // rough triangle has zero CIE moments by definition, so Pass C
                // skips it entirely.
                const ROUGH_DETECTOR_CHUNK: usize = 64;
                let face_stride = rough.face_count.max(1);
                // The rough map is 4 bytes per cell, so its cell cap is a quarter
                // of the byte budget.
                let rough_cells = face_mode.cells(detector_count, face_stride);
                let rough_faces_fit = face_mode != FaceMode::Off
                    && rough_cells <= face_severity_cell_limit() / 4;
                let expected_faces = face_mode.checked_cells(detector_count, face_stride)?;
                rough_face_map_incomplete = face_mode != FaceMode::Off && !rough_faces_fit;
                if rough_faces_fit && face_severity.len() != expected_faces {
                    face_severity = vec![0_u8; expected_faces];
                }
                let mut store = flare_core::RoughMomentStore::new(
                    detector_count as u32, rough_face_count as u32);
                let mut peak_irradiance = vec![0.0_f32; detector_count];
                let mut base = 0_usize;
                while base < input.detectors.len() {
                    let end = (base + ROUGH_DETECTOR_CHUNK).min(input.detectors.len());
                    let rough_detectors: Vec<flare_vulkan::RoughDetector> = input
                        .detectors[base..end]
                        .iter()
                        .enumerate()
                        .map(|(local, detector)| {
                            let eye = input
                                .eyes
                                .get(base + local)
                                .copied()
                                .unwrap_or([0.0, 1.0, 0.0]);
                            flare_vulkan::RoughDetector {
                                position: [
                                    detector.position[0] as f32,
                                    detector.position[1] as f32,
                                    detector.position[2] as f32,
                                ],
                                eye: [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                                axis: [
                                    detector.axis[0] as f32,
                                    detector.axis[1] as f32,
                                    detector.axis[2] as f32,
                                ],
                                padding: u32::from(eye_reaches_any_triangle(
                                    detector.position, eye, rough.triangles)),
                            }
                        })
                        .collect();
                    let rough_output = flare_vulkan::VulkanBackend::trace_rough(
                        backend,
                        scene,
                        &rough_detectors,
                        &rough_suns,
                        rough.triangles,
                        rough.materials,
                        rough.face_count,
                        &flare_vulkan::RoughOptions::default(),
                        &std::sync::atomic::AtomicBool::new(false),
                    )?;
                    rough_timings.visibility_seconds +=
                        rough_output.timings.visibility_seconds;
                    rough_timings.shadow_seconds += rough_output.timings.shadow_seconds;
                    rough_timings.reduce_seconds += rough_output.timings.reduce_seconds;
                    rough_timings.readback_seconds += rough_output.timings.readback_seconds;
                    let chunk_len = end - base;
                    if rough_faces_fit {
                        let active_ids: Vec<usize> = (base..end).collect();
                        merge_face_severity(
                            face_mode,
                            detector_count,
                            face_stride,
                            &active_ids,
                            &rough_output.face_severity,
                            &mut face_severity,
                        )?;
                    }
                    let records: Vec<flare_core::RoughMomentRecord> = rough_output
                        .moments
                        .iter()
                        .map(|moment| flare_core::RoughMomentRecord {
                            detector: base as u32 + moment.detector(),
                            time: moment.time(),
                            moments: moment.moments,
                            irradiance: moment.irradiance,
                            holladay: moment.holladay,
                        })
                        .collect();
                    store.append_detector_range(
                        base as u32, chunk_len as u32, &records)?;
                    for (local, peak) in rough_output.peak_irradiance.iter().enumerate() {
                        let slot = base + local;
                        if slot < peak_irradiance.len() && *peak > peak_irradiance[slot] {
                            peak_irradiance[slot] = *peak;
                        }
                    }
                    base = end;
                }
                store.peak_irradiance = peak_irradiance;
                rough_store = Some(store);
                timings.total_seconds += started.elapsed().as_secs_f64();
            }
        }
    }
    let time_count = input.suns.len() as u32;
    let accepted_total = summary_store.as_ref()
        .map_or(events.len() as u64, |summary| summary.total_specular_events);
    coverage_counters.disk_accepted = Some(accepted_total);
    coverage_counters.stored = Some(if summary_store.is_some() { 0 } else { events.len() as u64 });
    coverage_counters.summarized = Some(if summary_store.is_some() { accepted_total } else { 0 });
    let diagnostics = diagnostic_sink.finish(coverage_counters);
    let store_started = std::time::Instant::now();
    let (store, store_timings) = EventStore::new_with_timings(
        events,
        detector_count as u32,
        time_count,
        options.time_step_minutes,
    )?;
    let store_new_seconds = store_started.elapsed().as_secs_f64();
    profile.store_new_seconds = store_new_seconds;
    profile.store_validate_seconds = store_timings.validate_seconds;
    profile.store_range_seconds = store_timings.range_seconds;
    profile.store_s2_seconds = store_timings.s2_seconds;
    profile.store_index_seconds = store_timings.index_seconds;
    accept_seconds += profile.event_merge_seconds + store_new_seconds;
    timings.accept_seconds = accept_seconds;
    timings.total_seconds = started.elapsed().as_secs_f64();
    write_solve_profile(
        &profile,
        &timings,
        &counters,
        &gpu_stats,
        options.summary_only,
        input.detectors.len(),
        time_count as usize,
        store.events.len(),
    );
    if std::env::var_os("FLARE_TRACE_TIMING").is_some() {
        use std::io::Write as _;
        let text = format!(
            "detectors={detector_count} accept={accept_seconds:.3} build={:.3} \
             cull={:.3} readback={:.3} total={:.3}\n",
            timings.build_seconds, timings.cull_seconds,
            timings.readback_seconds, timings.total_seconds
        );
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true).append(true)
            .open(r"D:\Flare\.tmp\ingest_timing.txt")
        {
            let _ = file.write_all(text.as_bytes());
        }
    }
    if std::env::var_os("FLARE_FINE_DEBUG").is_some() {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(r"D:\Flare\.runs\1.9.0\fine_debug.log")
        {
            let _ = writeln!(
                file,
                "FINE_DEBUG fill={} reject={} legacy={} fill_sum={:.6} candidates={} accepted={}",
                counters.fine_fill,
                counters.fine_reject,
                counters.fine_legacy,
                counters.fine_fill_sum,
                counters.candidates,
                counters.accepted
            );
        }
    }
    Ok(SolveOutput {
        candidates: retained_columns,
        retained,
        store,
        counters,
        diagnostics,
        timings,
        face_severity,
        face_count: input.face_count,
        face_mode: face_mode as u8,
        face_severity_skipped: rough_face_map_incomplete || (faces_valid && !collect_faces),
        rough: rough_store,
        rough_face_count,
        rough_triangles,
        rough_timings,
        gpu_cull: gpu_stats,
        summary: summary_store,
    })
}

// ---------------------------------------------------------------------------
// Scene preparation: plane registry and coarse reflection sequences.
// This is a line-by-line port of targeting.PlaneRegistry and _sequences_for so
// the C# front-end never re-implements the sensitive geometric grouping.

#[derive(Clone, Copy, Debug)]
pub struct AdaptiveSamplingOptions {
    pub max_rounds: u32,
    pub max_supplemental_rays: u64,
    pub max_sequences: usize,
    pub small_face_omega_ratio: f64,
    pub solar_disk_degrees: f64,
}

impl Default for AdaptiveSamplingOptions {
    fn default() -> Self {
        Self {
            max_rounds: 0,
            max_supplemental_rays: 16_000_000,
            max_sequences: 100_000,
            small_face_omega_ratio: 4.0,
            solar_disk_degrees: 0.266,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdaptiveRoundReport {
    pub round: u32,
    pub samples_per_point: u32,
    pub rays: u64,
    pub active_detectors: u32,
    pub new_local_sequences: u32,
    pub new_global_sequences: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdaptiveSamplingReport {
    pub enabled: bool,
    pub baseline_rays: u64,
    pub supplemental_rays: u64,
    pub stable: bool,
    pub incomplete: bool,
    pub rounds: Vec<AdaptiveRoundReport>,
}

#[derive(Clone, Debug, Default)]
pub struct PreparedScene {
    pub group_normals: Vec<[f64; 3]>,
    pub group_points: Vec<[f64; 3]>,
    pub group_offsets: Vec<f64>,
    pub group_of_triangle: Vec<u32>,
    pub group_triangles: Vec<Vec<u32>>,
    pub sequences: Vec<Vec<u32>>,
    pub adaptive: AdaptiveSamplingReport,
}

const NORMAL_CELL: f64 = 1.0e-2;
const NORMAL_TOLERANCE: f64 = 1.0e-6;
const OFFSET_TOLERANCE: f64 = 1.0e-6;

/// Dense face-severity maps are allocated per worker shard, so cap the cell
/// count (detectors times faces). Larger scenes skip the C battery map
/// instead of risking an unbounded allocation.
/// 1.6.1: the dense per-(detector, face) map is 1 byte per cell and is now
/// shared between Stage 3 shards instead of copied per thread, so the cap can
/// cover a real facade (9,316 x 9,030 = 84 M cells = 84 MB).
pub const FACE_SEVERITY_CELL_LIMIT: usize = 128_000_000;
/// Rough-track face colours use a 4-byte cell; keep them bounded separately.
pub const ROUGH_FACE_SEVERITY_CELL_LIMIT: usize = 32_000_000;

/// 1.6.2: global face-map budget in MB (0 = the 128 MB default). The C# front
/// end sets this before a solve from `face_map_budget_mb_` (0 = auto tier by
/// physical RAM). 1 MB == 1 M cells because a cell is one byte.
static FACE_MAP_BUDGET_MB: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

pub fn set_face_map_budget_mb(budget_mb: u32) {
    FACE_MAP_BUDGET_MB.store(budget_mb, std::sync::atomic::Ordering::Relaxed);
}

pub fn face_map_budget_mb() -> u32 {
    FACE_MAP_BUDGET_MB.load(std::sync::atomic::Ordering::Relaxed)
}

/// 1.6.2: which face map a scene gets under a cell budget.
pub fn face_mode_for(
    detector_count: usize,
    face_count: usize,
    faces_valid: bool,
    limit_cells: usize,
) -> FaceMode {
    if !faces_valid || face_count == 0 || face_count > limit_cells {
        return FaceMode::Off;
    }
    if detector_count.saturating_mul(face_count) <= limit_cells {
        FaceMode::PerDetector
    } else {
        FaceMode::Aggregate
    }
}

fn face_severity_cell_limit() -> usize {
    if let Some(cells) = std::env::var("FLARE_FACE_MAP_LIMIT")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
    {
        return cells;
    }
    let budget = face_map_budget_mb();
    if budget > 0 {
        (budget as usize).saturating_mul(1024 * 1024)
    } else {
        FACE_SEVERITY_CELL_LIMIT
    }
}

fn vertex_point(scene: &flare_core::SceneData, slot: u32) -> flare_core::Vec3 {
    scene.vertices[slot as usize]
}

fn triangle_normal64(scene: &flare_core::SceneData, index: usize) -> Option<[f64; 3]> {
    let triangle = *scene.triangles.get(index)?;
    // RhinoCommon subtracts Point3f values in single precision, then takes
    // the cross product in double. Reproduce that split exactly: a double
    // subtraction of the float coordinates would drift by ~4e-9 and flip a
    // few plane groups at the tolerance boundary.
    let fa = vertex_point(scene, triangle[0]);
    let fb = vertex_point(scene, triangle[1]);
    let fc = vertex_point(scene, triangle[2]);
    let edge_one = [
        f64::from(fb.x - fa.x),
        f64::from(fb.y - fa.y),
        f64::from(fb.z - fa.z),
    ];
    let edge_two = [
        f64::from(fc.x - fa.x),
        f64::from(fc.y - fa.y),
        f64::from(fc.z - fa.z),
    ];
    let cross = [
        edge_one[1] * edge_two[2] - edge_one[2] * edge_two[1],
        edge_one[2] * edge_two[0] - edge_one[0] * edge_two[2],
        edge_one[0] * edge_two[1] - edge_one[1] * edge_two[0],
    ];
    let length = (cross[0] * cross[0] + cross[1] * cross[1]
        + cross[2] * cross[2]).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    Some([cross[0] / length, cross[1] / length, cross[2] / length])
}

fn normal_cell(normal: [f64; 3]) -> (i64, i64, i64) {
    (
        (normal[0] / NORMAL_CELL).floor() as i64,
        (normal[1] / NORMAL_CELL).floor() as i64,
        (normal[2] / NORMAL_CELL).floor() as i64,
    )
}

fn nearby_cells(normal: [f64; 3]) -> Vec<(i64, i64, i64)> {
    let mut cells = Vec::with_capacity(54);
    for sign in [1.0_f64, -1.0] {
        let base = normal_cell([sign * normal[0], sign * normal[1], sign * normal[2]]);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    cells.push((base.0 + dx, base.1 + dy, base.2 + dz));
                }
            }
        }
    }
    cells
}

fn build_registry(scene: &flare_core::SceneData) -> Result<PreparedScene> {
    let mut prepared = PreparedScene::default();
    // G190-02b test-only switch: keep each triangle in its own plane group so
    // the fine-facet conservation branch is exercised on every facet. Never set
    // in production; the merge is what keeps flat facades cheap.
    let disable_merging = std::env::var("FLARE_DISABLE_COPLANAR_MERGE")
        .ok()
        .is_some_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        });
    let mut cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>> =
        std::collections::HashMap::new();
    for triangle_index in 0..scene.triangles.len() {
        // Occluder-only triangles (constant reflectance 0) stay in the BVH so
        // they block traced paths, but they must not become plane groups:
        // otherwise they spawn target rays of their own and shift the group
        // numbering whenever an occluder is added. The sentinel group never
        // matches an expected sequence, so a hit on one still rejects the path.
        let material = scene.materials[scene.triangle_materials[triangle_index] as usize];
        if material.kind == flare_core::CONSTANT && material.value <= 0.0 {
            prepared.group_of_triangle.push(u32::MAX);
            continue;
        }
        let normal = triangle_normal64(scene, triangle_index).ok_or_else(|| {
            Error::invalid(
                "scene",
                format!("cannot compute a normal for triangle {triangle_index}"),
            )
        })?;
        let a = scene.vertices[scene.triangles[triangle_index][0] as usize];
        let point = [f64::from(a.x), f64::from(a.y), f64::from(a.z)];
        let offset = normal[0] * point[0] + normal[1] * point[1] + normal[2] * point[2];
        let mut matched: Option<u32> = None;
        if !disable_merging {
            for cell in nearby_cells(normal) {
                if let Some(identifiers) = cells.get(&cell) {
                    for identifier in identifiers {
                        if matched.is_some_and(|current| *identifier >= current) {
                            continue;
                        }
                        let candidate = *identifier as usize;
                        let alignment = normal[0] * prepared.group_normals[candidate][0]
                            + normal[1] * prepared.group_normals[candidate][1]
                            + normal[2] * prepared.group_normals[candidate][2];
                        if alignment.abs() < 1.0 - NORMAL_TOLERANCE {
                            continue;
                        }
                        let aligned = if alignment >= 0.0 { offset } else { -offset };
                        let allowed = OFFSET_TOLERANCE.max(
                            OFFSET_TOLERANCE * aligned.abs());
                        if (aligned - prepared.group_offsets[candidate]).abs() <= allowed {
                            matched = Some(*identifier);
                        }
                    }
                }
            }
        }
        let group = match matched {
            Some(identifier) => identifier,
            None => {
                let identifier = prepared.group_normals.len() as u32;
                prepared.group_normals.push(normal);
                prepared.group_points.push(point);
                prepared.group_offsets.push(offset);
                prepared.group_triangles.push(Vec::new());
                cells.entry(normal_cell(normal)).or_default().push(identifier);
                identifier
            }
        };
        prepared.group_of_triangle.push(group);
        prepared.group_triangles[group as usize].push(triangle_index as u32);
    }
    Ok(prepared)
}

/// Vertex key for the patch partition: 0.1 mm quantisation absorbs the
/// per-triangle vertex duplication of `ScenePacker` (and Rhino float32 noise).
fn vertex_key(point: [f64; 3]) -> (i64, i64, i64) {
    (
        (point[0] * 1.0e4).round() as i64,
        (point[1] * 1.0e4).round() as i64,
        (point[2] * 1.0e4).round() as i64,
    )
}

fn triangle_area(triangle: &CullTriangle) -> f64 {
    let one = [
        triangle.b[0] - triangle.a[0],
        triangle.b[1] - triangle.a[1],
        triangle.b[2] - triangle.a[2],
    ];
    let two = [
        triangle.c[0] - triangle.a[0],
        triangle.c[1] - triangle.a[1],
        triangle.c[2] - triangle.a[2],
    ];
    let cross = [
        one[1] * two[2] - one[2] * two[1],
        one[2] * two[0] - one[0] * two[2],
        one[0] * two[1] - one[1] * two[0],
    ];
    0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
}

/// Connected coplanar patch area of every triangle (09_01 §2.2 step A).
///
/// All triangles of one plane group share a normal and an offset, but a group
/// can still hold physically separate panels (two buildings whose glass happens
/// to be coplanar). A union-find over shared edges splits the group into
/// connected patches, so a 10 m x 10 m board gives the same 100 m^2 whether it
/// is two triangles or two hundred, while two panels 50 m apart stay separate.
pub fn compute_coplanar_patch_areas(
    triangles: &[CullTriangle],
    group_of_triangle: &[u32],
) -> Vec<f64> {
    let count = triangles.len();
    let mut areas = vec![0.0_f64; count];
    if count == 0 || group_of_triangle.len() != count {
        return areas;
    }
    let mut parent: Vec<u32> = (0..count as u32).collect();
    fn find(parent: &mut [u32], mut index: u32) -> u32 {
        while parent[index as usize] != index {
            let grand = parent[parent[index as usize] as usize];
            parent[index as usize] = grand;
            index = grand;
        }
        index
    }
    let mut edges: std::collections::HashMap<((i64, i64, i64), (i64, i64, i64)), u32> =
        std::collections::HashMap::new();
    for (index, triangle) in triangles.iter().enumerate() {
        let group = group_of_triangle[index];
        if group == u32::MAX {
            continue;
        }
        let keys = [
            vertex_key(triangle.a),
            vertex_key(triangle.b),
            vertex_key(triangle.c),
        ];
        for slot in 0..3 {
            let first = keys[slot];
            let second = keys[(slot + 1) % 3];
            let key = if first <= second { (first, second) } else { (second, first) };
            match edges.get(&key) {
                Some(previous) => {
                    // Same quantised edge inside the same plane group is a real
                    // topological neighbour.
                    let other = *previous;
                    if group_of_triangle[other as usize] == group {
                        let root_one = find(&mut parent, index as u32);
                        let root_two = find(&mut parent, other);
                        if root_one != root_two {
                            parent[root_one as usize] = root_two;
                        }
                    }
                }
                None => {
                    edges.insert(key, index as u32);
                }
            }
        }
    }
    let mut totals = vec![0.0_f64; count];
    for index in 0..count {
        if group_of_triangle[index] == u32::MAX {
            continue;
        }
        let root = find(&mut parent, index as u32) as usize;
        totals[root] += triangle_area(&triangles[index]);
    }
    for index in 0..count {
        if group_of_triangle[index] == u32::MAX {
            areas[index] = 0.0;
            continue;
        }
        let root = find(&mut parent, index as u32) as usize;
        areas[index] = totals[root];
    }
    areas
}

fn reverse_bits(mut value: u32) -> u32 {
    value = ((value >> 1) & 0x5555_5555) | ((value & 0x5555_5555) << 1);
    value = ((value >> 2) & 0x3333_3333) | ((value & 0x3333_3333) << 2);
    value = ((value >> 4) & 0x0F0F_0F0F) | ((value & 0x0F0F_0F0F) << 4);
    value = ((value >> 8) & 0x00FF_00FF) | ((value & 0x00FF_00FF) << 8);
    (value >> 16) | (value << 16)
}

fn unit_interval(value: u32) -> f64 {
    (f64::from(value) + 0.5) / 4_294_967_296.0
}

fn coarse_direction(
    axis: [f64; 3],
    detector_id: u32,
    sample_index: u32,
    samples_per_point: u32,
    seed: u64,
) -> Option<[f64; 3]> {
    let seed_low = seed as u32;
    let seed_high = (seed >> 32) as u32;
    let detector_seed = flare_core::mix32(seed_low ^ seed_high ^ detector_id);
    let jitter_z = unit_interval(flare_core::mix32(detector_seed ^ 0xA511_E9B3));
    let jitter_phi = unit_interval(flare_core::mix32(detector_seed ^ 0x63D8_3595));
    let z = ((f64::from(sample_index) + 0.5) / f64::from(samples_per_point)
        + jitter_z).fract();
    let azimuth_unit = (unit_interval(reverse_bits(sample_index)) + jitter_phi).fract();
    let azimuth = 2.0 * std::f64::consts::PI * azimuth_unit;
    let radius = (1.0 - z * z).max(0.0).sqrt();
    let local = (radius * azimuth.cos(), radius * azimuth.sin(), z);
    let axis_length = (axis[0] * axis[0] + axis[1] * axis[1]
        + axis[2] * axis[2]).sqrt();
    if !axis_length.is_finite() || axis_length <= 1.0e-15 {
        return None;
    }
    let normal = [axis[0] / axis_length, axis[1] / axis_length, axis[2] / axis_length];
    let helper = if normal[2].abs() < 0.999 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let cross = |first: [f64; 3], second: [f64; 3]| [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ];
    let tangent_raw = cross(helper, normal);
    let tangent_length = (tangent_raw[0] * tangent_raw[0]
        + tangent_raw[1] * tangent_raw[1]
        + tangent_raw[2] * tangent_raw[2]).sqrt();
    if tangent_length <= 1.0e-15 {
        return None;
    }
    let tangent = [
        tangent_raw[0] / tangent_length,
        tangent_raw[1] / tangent_length,
        tangent_raw[2] / tangent_length,
    ];
    let bitangent = cross(normal, tangent);
    let direction = [
        tangent[0] * local.0 + bitangent[0] * local.1 + normal[0] * local.2,
        tangent[1] * local.0 + bitangent[1] * local.1 + normal[1] * local.2,
        tangent[2] * local.0 + bitangent[2] * local.1 + normal[2] * local.2,
    ];
    let length = (direction[0] * direction[0] + direction[1] * direction[1]
        + direction[2] * direction[2]).sqrt();
    if length <= 1.0e-15 {
        return None;
    }
    Some([direction[0] / length, direction[1] / length, direction[2] / length])
}

/// Direct-sun visibility for a batch of shadow candidates (09_01 §5).
///
/// A zero-bounce trace answers exactly one question per ray: does the sun
/// reach the detector? An escaped record with no hits is visible; anything
/// else (an occluder, a reflector, a degenerate hit) blocks the sun and the
/// minute is not exempt. One batched GPU trace, never one call per minute.
pub fn sun_visibility(
    backend: &VulkanBackend,
    scene_handle: &flare_core::SceneHandle,
    catalog: &flare_core::SolarCatalog,
    positions: &[[f64; 3]],
    candidates: &[flare_core::ShadowCandidate],
    trace: TraceOptions,
) -> Result<Vec<bool>> {
    let epsilon = scene_handle.with_scene(|data| f64::from(data.epsilon))?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut targets = Vec::with_capacity(candidates.len());
    for (index, candidate) in candidates.iter().enumerate() {
        let sun = catalog
            .samples
            .get(candidate.time as usize)
            .ok_or_else(|| Error::invalid(
                "time_index",
                format!("{} is outside {} catalog samples",
                        candidate.time, catalog.samples.len()),
            ))?
            .direction;
        let position = positions.get(candidate.detector as usize).ok_or_else(|| {
            Error::invalid(
                "detector_index",
                format!("{} has no position", candidate.detector),
            )
        })?;
        targets.push(TargetRay {
            origin: Vec3::new(
                (position[0] + sun[0] * epsilon) as f32,
                (position[1] + sun[1] * epsilon) as f32,
                (position[2] + sun[2] * epsilon) as f32,
            ),
            direction: Vec3::new(sun[0] as f32, sun[1] as f32, sun[2] as f32),
            ray_id: index as u32,
            detector_index: candidate.detector,
        });
    }
    let expected_meta = vec![0_u32; targets.len() * 2];
    let output = backend.trace_targets(
        scene_handle,
        &targets,
        &expected_meta,
        &[],
        &[],
        false,
        TraceOptions {
            max_bounces: 0,
            ..trace
        },
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
        false,
    )?;
    let mut visible = vec![false; candidates.len()];
    for record in &output.records {
        let slot = record.ray_id as usize;
        if slot < visible.len() {
            visible[slot] = record.valid_escape() && record.hit_faces.is_empty();
        }
    }
    Ok(visible)
}

/// Build the plane registry and discover multi-bounce sequences from a coarse
/// trace. `detectors` are `(position, axis, detector_id)` triples.#[allow(clippy::too_many_arguments)]
pub fn prepare_scene(
    backend: &VulkanBackend,
    scene_handle: &flare_core::SceneHandle,
    scene: &flare_core::SceneData,
    detectors: &[([f64; 3], [f64; 3], u32)],
    samples_per_point: u32,
    seed: u64,
    trace: TraceOptions,
    cancel: &dyn Fn() -> bool,
) -> Result<PreparedScene> {
    prepare_scene_base(
        backend, scene_handle, scene, detectors, samples_per_point, seed, trace, cancel,
        false,
    ).map(|(prepared, _)| prepared)
}

#[allow(clippy::too_many_arguments)]
fn prepare_scene_base(
    backend: &VulkanBackend,
    scene_handle: &flare_core::SceneHandle,
    scene: &flare_core::SceneData,
    detectors: &[([f64; 3], [f64; 3], u32)],
    samples_per_point: u32,
    seed: u64,
    trace: TraceOptions,
    cancel: &dyn Fn() -> bool,
    track_local: bool,
) -> Result<(PreparedScene, Vec<std::collections::BTreeSet<Vec<u32>>>)> {
    let mut prepared = build_registry(scene)?;
    if detectors.is_empty() || samples_per_point == 0 {
        let mut sequences: Vec<Vec<u32>> = (0..prepared.group_normals.len())
            .map(|group| vec![group as u32])
            .collect();
        sequences.sort_by(|first, second| {
            first.len().cmp(&second.len()).then_with(|| first.cmp(second))
        });
        prepared.sequences = sequences;
        let local = if track_local {
            vec![std::collections::BTreeSet::new(); detectors.len()]
        } else {
            Vec::new()
        };
        return Ok((prepared, local));
    }
    let total = detectors.len() as u64 * u64::from(samples_per_point);
    prepared.adaptive.baseline_rays = total;
    if total > u64::from(u32::MAX) {
        return Err(Error::invalid("rays", "coarse ray count exceeds the 32-bit contract"));
    }
    let mut targets = Vec::with_capacity(total as usize);
    for (detector_index, (position, axis, detector_id)) in detectors.iter().enumerate() {
        for sample_index in 0..samples_per_point {
            let direction = coarse_direction(
                *axis, *detector_id, sample_index, samples_per_point, seed,
            ).ok_or_else(|| Error::invalid("coarse sample", "degenerate axis"))?;
            targets.push(TargetRay {
                origin: Vec3::new(
                    position[0] as f32, position[1] as f32, position[2] as f32),
                direction: Vec3::new(
                    direction[0] as f32, direction[1] as f32, direction[2] as f32),
                ray_id: (detector_index as u32) * samples_per_point + sample_index,
                detector_index: detector_index as u32,
            });
        }
    }
    let expected_meta = vec![0_u32; targets.len() * 2];
    let output = backend.trace_targets(
        scene_handle,
        &targets,
        &expected_meta,
        &[],
        &[],
        false,
        trace,
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
        false,
    )?;
    if cancel() {
        return Err(Error::Cancelled);
    }
    let mut sequences: std::collections::BTreeSet<Vec<u32>> = (0..prepared.group_normals.len())
        .map(|group| vec![group as u32])
        .collect();
    let mut local_sequences = if track_local {
        vec![std::collections::BTreeSet::new(); detectors.len()]
    } else {
        Vec::new()
    };
    for record in &output.records {
        if !record.valid_escape() || record.hit_faces.len() < 2 {
            continue;
        }
        let mut sequence = Vec::with_capacity(record.hit_faces.len());
        for triangle in &record.hit_faces {
            sequence.push(prepared.group_of_triangle[*triangle as usize]);
        }
        if sequence.iter().any(|group| *group == u32::MAX) {
            // A coarse path through an occluder is never a reflector sequence.
            continue;
        }
        if track_local {
            local_sequences[record.ray_id as usize / samples_per_point as usize]
                .insert(sequence.clone());
        }
        sequences.insert(sequence);
    }
    let mut ordered: Vec<Vec<u32>> = sequences.into_iter().collect();
    ordered.sort_by(|first, second| {
        first.len().cmp(&second.len()).then_with(|| first.cmp(second))
    });
    prepared.sequences = ordered;
    Ok((prepared, local_sequences))
}

fn small_face_targets(
    scene: &flare_core::SceneData,
    detectors: &[([f64; 3], [f64; 3], u32)],
    options: &AdaptiveSamplingOptions,
) -> Vec<TargetRay> {
    let omega_sun = flare_core::solar_disk_solid_angle(options.solar_disk_degrees);
    let mut targets = Vec::new();
    for (detector_index, (position, axis, _)) in detectors.iter().enumerate() {
        let mut faces: std::collections::BTreeMap<u32, ([f64; 3], u32, Vec<u32>)> =
            std::collections::BTreeMap::new();
        for (triangle_index, triangle) in scene.triangles.iter().enumerate() {
            let material = scene.materials[
                scene.triangle_materials[triangle_index] as usize];
            if material.kind == flare_core::CONSTANT && material.value <= 0.0 {
                continue;
            }
            let face = scene.triangle_faces[triangle_index];
            let entry = faces.entry(face).or_insert_with(|| ([0.0; 3], 0, Vec::new()));
            for slot in triangle {
                let vertex = scene.vertices[*slot as usize];
                entry.0[0] += f64::from(vertex.x) / 3.0;
                entry.0[1] += f64::from(vertex.y) / 3.0;
                entry.0[2] += f64::from(vertex.z) / 3.0;
            }
            entry.1 += 1;
            entry.2.push(triangle_index as u32);
        }
        for (_, (center_sum, count, triangles)) in faces {
            if count == 0 {
                continue;
            }
            let center = [
                center_sum[0] / f64::from(count),
                center_sum[1] / f64::from(count),
                center_sum[2] / f64::from(count),
            ];
            let mut omega = 0.0_f64;
            for triangle_index in triangles {
                let triangle = scene.triangles[triangle_index as usize];
                let point = |slot: u32| {
                    let vertex = scene.vertices[slot as usize];
                    [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
                };
                omega += flare_core::triangle_solid_angle(
                    *position,
                    point(triangle[0]),
                    point(triangle[1]),
                    point(triangle[2]),
                );
            }
            if !(omega > 0.0) || omega > options.small_face_omega_ratio * omega_sun {
                continue;
            }
            let Some(direction) = unit3([
                center[0] - position[0],
                center[1] - position[1],
                center[2] - position[2],
            ]) else {
                continue;
            };
            if dot3(direction, *axis) < 0.0 {
                continue;
            }
            targets.push(TargetRay {
                origin: Vec3::new(position[0] as f32, position[1] as f32, position[2] as f32),
                direction: Vec3::new(
                    direction[0] as f32, direction[1] as f32, direction[2] as f32),
                ray_id: targets.len() as u32,
                detector_index: detector_index as u32,
            });
        }
    }
    targets
}

fn absorb_adaptive_records(
    prepared: &PreparedScene,
    targets: &[TargetRay],
    records: &[flare_core::PathRecord],
    local_sequences: &mut [std::collections::BTreeSet<Vec<u32>>],
    global_sequences: &std::collections::BTreeSet<Vec<u32>>,
) -> Result<(Vec<u32>, std::collections::BTreeSet<Vec<u32>>)> {
    let mut new_local = vec![0_u32; local_sequences.len()];
    let mut new_global = std::collections::BTreeSet::new();
    for record in records {
        if !record.valid_escape() || record.hit_faces.len() < 2 {
            continue;
        }
        let target = targets.get(record.ray_id as usize)
            .ok_or_else(|| Error::backend("adaptive trace returned an invalid ray id"))?;
        let mut sequence = Vec::with_capacity(record.hit_faces.len());
        for triangle in &record.hit_faces {
            sequence.push(prepared.group_of_triangle[*triangle as usize]);
        }
        if sequence.iter().any(|group| *group == u32::MAX) {
            continue;
        }
        let detector = target.detector_index as usize;
        if local_sequences[detector].insert(sequence.clone()) {
            new_local[detector] += 1;
        }
        if !global_sequences.contains(&sequence) {
            new_global.insert(sequence);
        }
    }
    Ok((new_local, new_global))
}

fn append_adaptive_sequences(
    prepared: &mut PreparedScene,
    global_sequences: &mut std::collections::BTreeSet<Vec<u32>>,
    new_global: std::collections::BTreeSet<Vec<u32>>,
    max_sequences: usize,
    round: u32,
) -> Result<u32> {
    let count = new_global.len() as u32;
    let mut appended: Vec<Vec<u32>> = new_global.into_iter().collect();
    appended.sort_by(|first, second| {
        first.len().cmp(&second.len()).then_with(|| first.cmp(second))
    });
    if prepared.sequences.len().saturating_add(appended.len()) > max_sequences {
        return Err(Error::invalid(
            "adaptive_sequences",
            format!("round {round} exceeds the {max_sequences} sequence budget"),
        ));
    }
    for sequence in appended {
        global_sequences.insert(sequence.clone());
        prepared.sequences.push(sequence);
    }
    Ok(count)
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_scene_adaptive(
    backend: &VulkanBackend,
    scene_handle: &flare_core::SceneHandle,
    scene: &flare_core::SceneData,
    detectors: &[([f64; 3], [f64; 3], u32)],
    samples_per_point: u32,
    seed: u64,
    trace: TraceOptions,
    options: AdaptiveSamplingOptions,
    cancel: &dyn Fn() -> bool,
) -> Result<PreparedScene> {
    if options.max_rounds > 4 {
        return Err(Error::invalid("adaptive_rounds", "value must be within 0..4"));
    }
    if !options.small_face_omega_ratio.is_finite() || options.small_face_omega_ratio <= 0.0
        || !options.solar_disk_degrees.is_finite()
        || !(0.0..=1.0).contains(&options.solar_disk_degrees)
    {
        return Err(Error::invalid("adaptive_risk", "invalid small-face risk parameters"));
    }
    let (mut prepared, mut local_sequences) = prepare_scene_base(
        backend, scene_handle, scene, detectors, samples_per_point, seed, trace, cancel,
        true,
    )?;
    if options.max_rounds == 0 || detectors.is_empty() || samples_per_point == 0 {
        return Ok(prepared);
    }
    if prepared.sequences.len() > options.max_sequences {
        return Err(Error::invalid(
            "adaptive_sequences",
            "baseline already exceeds the adaptive sequence budget",
        ));
    }
    prepared.adaptive.enabled = true;
    let mut global_sequences: std::collections::BTreeSet<Vec<u32>> =
        prepared.sequences.iter().cloned().collect();
    let risk_targets = small_face_targets(scene, detectors, &options);
    if !risk_targets.is_empty() {
        let risk_rays = risk_targets.len() as u64;
        if risk_rays > options.max_supplemental_rays {
            return Err(Error::invalid(
                "adaptive_rays",
                "small-face directed rays exceed the supplemental budget",
            ));
        }
        let expected_meta = vec![0_u32; risk_targets.len() * 2];
        let output = backend.trace_targets(
            scene_handle,
            &risk_targets,
            &expected_meta,
            &[],
            &[],
            false,
            trace,
            &std::sync::atomic::AtomicBool::new(false),
            &|_| {},
            false,
        )?;
        if cancel() {
            return Err(Error::Cancelled);
        }
        let (new_local, new_global) = absorb_adaptive_records(
            &prepared,
            &risk_targets,
            &output.records,
            &mut local_sequences,
            &global_sequences,
        )?;
        let new_local_total = new_local.iter().sum();
        let new_global_count = append_adaptive_sequences(
            &mut prepared,
            &mut global_sequences,
            new_global,
            options.max_sequences,
            0,
        )?;
        let active_detectors = risk_targets.iter()
            .map(|target| target.detector_index)
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u32;
        prepared.adaptive.supplemental_rays += risk_rays;
        prepared.adaptive.rounds.push(AdaptiveRoundReport {
            round: 0,
            samples_per_point: 0,
            rays: risk_rays,
            active_detectors,
            new_local_sequences: new_local_total,
            new_global_sequences: new_global_count,
        });
    }
    let mut stable_rounds = vec![0_u32; detectors.len()];
    let mut active = vec![true; detectors.len()];
    for round in 1..=options.max_rounds {
        let scale = 1_u32.checked_shl(round - 1)
            .ok_or_else(|| Error::invalid("adaptive_rounds", "sample scale overflow"))?;
        let round_samples = samples_per_point.checked_mul(scale)
            .ok_or_else(|| Error::invalid("adaptive_rounds", "samples per point overflow"))?;
        let active_count = active.iter().filter(|value| **value).count();
        if active_count == 0 {
            prepared.adaptive.stable = true;
            break;
        }
        let round_rays = (active_count as u64).checked_mul(u64::from(round_samples))
            .ok_or_else(|| Error::invalid("adaptive_rays", "round ray count overflow"))?;
        if round_rays > u64::from(u32::MAX)
            || prepared.adaptive.supplemental_rays.saturating_add(round_rays)
                > options.max_supplemental_rays
        {
            return Err(Error::invalid(
                "adaptive_rays",
                format!(
                    "round {round} needs {round_rays} supplemental rays, exceeding the configured budget {}",
                    options.max_supplemental_rays,
                ),
            ));
        }
        let round_seed = seed ^ 0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(u64::from(round));
        let mut targets = Vec::with_capacity(round_rays as usize);
        for (detector_index, (position, axis, detector_id)) in detectors.iter().enumerate() {
            if !active[detector_index] {
                continue;
            }
            for sample_index in 0..round_samples {
                let direction = coarse_direction(
                    *axis, *detector_id, sample_index, round_samples, round_seed,
                ).ok_or_else(|| Error::invalid("coarse sample", "degenerate axis"))?;
                targets.push(TargetRay {
                    origin: Vec3::new(position[0] as f32, position[1] as f32, position[2] as f32),
                    direction: Vec3::new(
                        direction[0] as f32, direction[1] as f32, direction[2] as f32),
                    ray_id: targets.len() as u32,
                    detector_index: detector_index as u32,
                });
            }
        }
        let expected_meta = vec![0_u32; targets.len() * 2];
        let output = backend.trace_targets(
            scene_handle,
            &targets,
            &expected_meta,
            &[],
            &[],
            false,
            trace,
            &std::sync::atomic::AtomicBool::new(false),
            &|_| {},
            false,
        )?;
        if cancel() {
            return Err(Error::Cancelled);
        }
        let (new_local, new_global) = absorb_adaptive_records(
            &prepared,
            &targets,
            &output.records,
            &mut local_sequences,
            &global_sequences,
        )?;
        let new_local_total: u32 = new_local.iter().sum();
        let new_global_count = append_adaptive_sequences(
            &mut prepared,
            &mut global_sequences,
            new_global,
            options.max_sequences,
            round,
        )?;
        for detector in 0..detectors.len() {
            if !active[detector] {
                continue;
            }
            if new_local[detector] > 0 {
                stable_rounds[detector] = 0;
            } else {
                stable_rounds[detector] = stable_rounds[detector].saturating_add(1);
            }
            active[detector] = stable_rounds[detector] < 2;
        }
        prepared.adaptive.supplemental_rays += round_rays;
        prepared.adaptive.rounds.push(AdaptiveRoundReport {
            round,
            samples_per_point: round_samples,
            rays: round_rays,
            active_detectors: active_count as u32,
            new_local_sequences: new_local_total,
            new_global_sequences: new_global_count,
        });
        if !active.iter().any(|value| *value) {
            prepared.adaptive.stable = true;
            break;
        }
        if round == options.max_rounds {
            if new_local_total > 0 {
                prepared.adaptive.incomplete = true;
            } else {
                prepared.adaptive.stable = true;
            }
        }
    }
    Ok(prepared)
}

#[cfg(test)]
mod adaptive_sampling_tests {
    use super::*;

    fn tiny_face_scene(reflectance: f32) -> flare_core::SceneData {
        flare_core::SceneData {
            vertices: vec![
                Vec3::new(-0.01, -0.01, 10.0),
                Vec3::new(0.01, -0.01, 10.0),
                Vec3::new(0.01, 0.01, 10.0),
                Vec3::new(-0.01, 0.01, 10.0),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            triangle_materials: vec![0, 0],
            triangle_faces: vec![0, 0],
            source_faces: vec![[0, 0], [0, 0]],
            mesh_ranges: vec![flare_core::MeshRange { first_triangle: 0, triangle_count: 2 }],
            face_offsets: vec![0],
            instances: vec![flare_core::Instance::identity(0)],
            materials: vec![flare_core::Material::constant(reflectance).expect("material")],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        }
    }

    #[test]
    fn small_original_face_produces_one_center_ray_and_occluders_are_excluded() {
        let detectors = [([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0_u32)];
        let options = AdaptiveSamplingOptions { max_rounds: 1, ..AdaptiveSamplingOptions::default() };
        let targets = small_face_targets(&tiny_face_scene(1.0), &detectors, &options);
        assert_eq!(targets.len(), 1, "two triangles of one face share one center ray");
        assert!(targets[0].direction.z > 0.999);
        assert_eq!(targets[0].detector_index, 0);
        assert!(small_face_targets(&tiny_face_scene(0.0), &detectors, &options).is_empty());
    }
}

// ---------------------------------------------------------------------------
// Single detector x single instant path reconstruction.//
// The B battery (face luminance) and the HOY detail path output share this:
// both rebuild the reflected paths of one detector at one catalog instant from
// the stored sequences. `reconstruct = true` mirrors BackwardRayTracer on the
// host (f64, scene epsilon) for the detail output; `reconstruct = false` uses
// the GPU trace records (f32) for the millisecond face-luminance query.

#[derive(Clone, Debug, Default)]
pub struct DetailPath {
    pub sequence_index: u32,
    /// Target ray direction (unit); theta is measured against it.
    pub direction: [f64; 3],
    pub hit_triangles: Vec<u32>,
    /// Hit points from the host reconstruction (empty when not reconstructing).
    pub points: Vec<[f64; 3]>,
    pub escape: [f64; 3],
    pub throughput: f64,
    /// First hit distance (from the epsilon-offset origin), NaN when escaped.
    pub distance: f64,
}

#[derive(Clone, Debug, Default)]
pub struct DetectorTimeTrace {
    pub paths: Vec<DetailPath>,
    pub status_counts: [u64; 4],
}

/// Target directions for one detector at one instant, in the stored sequence
/// order; mirrors `targeting.build_targets` for a single (detector, time).
pub fn detector_time_targets(
    origin: [f64; 3],
    axis: [f64; 3],
    groups: &[CullGroup],
    sequences: &[Vec<u32>],
    sun: [f64; 3],
) -> Vec<(u32, [f64; 3])> {
    let mut targets = Vec::new();
    for (sequence_index, sequence) in sequences.iter().enumerate() {
        if sequence.is_empty() {
            continue;
        }
        let first = groups[sequence[0] as usize];
        let mut direction = sun;
        for group in sequence.iter().rev() {
            direction = reflect3(direction, groups[*group as usize].normal);
        }
        let Some(direction) = unit3(direction) else {
            continue;
        };
        if dot3(direction, axis) < 0.0 {
            continue;
        }
        let denominator = dot3(direction, first.normal);
        if denominator.abs() <= 1.0e-12 {
            continue;
        }
        let relative = [
            first.point[0] - origin[0],
            first.point[1] - origin[1],
            first.point[2] - origin[2],
        ];
        if dot3(relative, first.normal) / denominator <= 0.0 {
            continue;
        }
        targets.push((sequence_index as u32, direction));
    }
    targets
}

/// Closest triangle hit of a ray over the whole scene (Möller-Trumbore).
fn closest_hit(
    scene: &flare_core::SceneData,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Option<(f64, u32, [f64; 3])> {
    let mut best: Option<(f64, u32)> = None;
    for (index, triangle) in scene.triangles.iter().enumerate() {
        let point = |slot: u32| {
            let vertex = scene.vertices[slot as usize];
            [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
        };
        let a = point(triangle[0]);
        let b = point(triangle[1]);
        let c = point(triangle[2]);
        let edge_one = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let edge_two = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let pvec = [
            direction[1] * edge_two[2] - direction[2] * edge_two[1],
            direction[2] * edge_two[0] - direction[0] * edge_two[2],
            direction[0] * edge_two[1] - direction[1] * edge_two[0],
        ];
        let determinant = edge_one[0] * pvec[0] + edge_one[1] * pvec[1]
            + edge_one[2] * pvec[2];
        if determinant.abs() < 1.0e-18 {
            continue;
        }
        let inverse = determinant.recip();
        let offset = [origin[0] - a[0], origin[1] - a[1], origin[2] - a[2]];
        let u = (offset[0] * pvec[0] + offset[1] * pvec[1] + offset[2] * pvec[2])
            * inverse;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let qvec = [
            offset[1] * edge_one[2] - offset[2] * edge_one[1],
            offset[2] * edge_one[0] - offset[0] * edge_one[2],
            offset[0] * edge_one[1] - offset[1] * edge_one[0],
        ];
        let v = (direction[0] * qvec[0] + direction[1] * qvec[1]
            + direction[2] * qvec[2]) * inverse;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = (edge_two[0] * qvec[0] + edge_two[1] * qvec[1]
            + edge_two[2] * qvec[2]) * inverse;
        if t <= 0.0 {
            continue;
        }
        if best.is_none_or(|(current, _)| t < current) {
            best = Some((t, index as u32));
        }
    }
    best.map(|(t, index)| {
        (t, index, [
            origin[0] + direction[0] * t,
            origin[1] + direction[1] * t,
            origin[2] + direction[2] * t,
        ])
    })
}

/// Python `Material.reflect_from_cosine` in f64 (the CPU tracer reference).
fn material_reflect(material: &flare_core::Material, cosine: f64) -> Option<f64> {
    if !cosine.is_finite() {
        return None;
    }
    let cosine = cosine.abs().clamp(0.0, 1.0);
    let value = f64::from(material.value);
    if material.kind == flare_core::CONSTANT {
        return Some(value);
    }
    if material.kind == flare_core::FRESNEL_SCHLICK {
        let one_minus = 1.0 - cosine;
        return Some(value + (1.0 - value) * one_minus.powi(5));
    }
    let single = fresnel_single64(cosine, value)?;
    Some(if material.kind == flare_core::FRESNEL_PLATE {
        2.0 * single / (1.0 + single)
    } else {
        single
    })
}

fn fresnel_single64(cosine: f64, index: f64) -> Option<f64> {
    if !(index > 0.0) {
        return None;
    }
    let sin_i_squared = (1.0 - cosine * cosine).max(0.0);
    let sin_t_squared = sin_i_squared / (index * index);
    if sin_t_squared >= 1.0 {
        return Some(1.0);
    }
    let cos_t = (1.0 - sin_t_squared).sqrt();
    let perpendicular = (cosine - index * cos_t) / (cosine + index * cos_t);
    let parallel = (index * cosine - cos_t) / (index * cosine + cos_t);
    Some((0.5 * (perpendicular * perpendicular + parallel * parallel))
        .clamp(0.0, 1.0))
}

/// Host reconstruction of one ray, mirroring `core.BackwardRayTracer`.
fn reconstruct_path(
    scene: &flare_core::SceneData,
    origin: [f64; 3],
    direction: [f64; 3],
    options: TraceOptions,
) -> (Vec<[f64; 3]>, Vec<u32>, [f64; 3], f64, f64, u32) {
    let epsilon = f64::from(scene.epsilon);
    let mut point = origin;
    let mut ray = direction;
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    let mut throughput = 1.0_f64;
    let mut distance = f64::NAN;
    let mut bounce = 0_u32;
    let (escape, status) = loop {
        let start = [
            point[0] + ray[0] * epsilon,
            point[1] + ray[1] * epsilon,
            point[2] + ray[2] * epsilon,
        ];
        let Some((t, triangle, hit_point)) = closest_hit(scene, start, ray) else {
            break (ray, flare_core::ESCAPED);
        };
        if points.is_empty() {
            // Python's PathRecord.visible_distance is |points[1] - points[0]|
            // with points[0] the detector origin, and the GPU shader writes
            // distance + epsilon: both measure from the origin, not from the
            // epsilon-offset start this loop traces from.
            distance = t + epsilon;
        }
        points.push(hit_point);
        triangles.push(triangle);
        if bounce >= options.max_bounces {
            break (ray, flare_core::MAX_BOUNCES);
        }
        let Some(mut normal) = triangle_normal64(scene, triangle as usize) else {
            break (ray, flare_core::INVALID_REFLECTION);
        };
        if dot3(normal, ray) > 0.0 {
            normal = [-normal[0], -normal[1], -normal[2]];
        }
        let material = scene.materials[scene.triangle_materials[triangle as usize] as usize];
        let Some(reflectance) = material_reflect(&material, dot3(ray, normal).abs())
        else {
            break (ray, flare_core::INVALID_REFLECTION);
        };
        throughput *= reflectance;
        if throughput < f64::from(options.min_throughput) {
            break (ray, flare_core::BELOW_THRESHOLD);
        }
        let projection = 2.0 * dot3(ray, normal);
        let reflected = [
            ray[0] - projection * normal[0],
            ray[1] - projection * normal[1],
            ray[2] - projection * normal[2],
        ];
        let Some(reflected) = unit3(reflected) else {
            break (ray, flare_core::INVALID_REFLECTION);
        };
        ray = reflected;
        point = [
            hit_point[0] + normal[0] * epsilon,
            hit_point[1] + normal[1] * epsilon,
            hit_point[2] + normal[2] * epsilon,
        ];
        bounce += 1;
    };
    (points, triangles, escape, throughput, distance, status)
}

/// Reflected paths of one detector at one instant.
#[allow(clippy::too_many_arguments)]
pub fn trace_detector_time_paths(
    backend: &VulkanBackend,
    scene_handle: &flare_core::SceneHandle,
    scene: &flare_core::SceneData,
    origin: [f64; 3],
    axis: [f64; 3],
    groups: &[CullGroup],
    sequences: &[Vec<u32>],
    triangle_groups: &[u32],
    sun: [f64; 3],
    options: TraceOptions,
    solar_disk: f64,
    reconstruct: bool,
) -> Result<DetectorTimeTrace> {
    let targets = detector_time_targets(origin, axis, groups, sequences, sun);
    let limit = solar_disk + 1.0e-5;
    let mut result = DetectorTimeTrace::default();
    if reconstruct {
        for (sequence_index, direction) in targets {
            let (points, triangles, escape, throughput, distance, status) =
                reconstruct_path(scene, origin, direction, options);
            result.status_counts[status as usize] += 1;
            if status != flare_core::ESCAPED || throughput <= 0.0 || triangles.is_empty() {
                continue;
            }
            let cosine = (escape[0] * sun[0] + escape[1] * sun[1]
                + escape[2] * sun[2]).clamp(-1.0, 1.0);
            if cosine.acos().to_degrees() > limit {
                continue;
            }
            result.paths.push(DetailPath {
                sequence_index,
                direction,
                hit_triangles: triangles,
                points,
                escape,
                throughput,
                distance,
            });
        }
        return Ok(result);
    }
    if targets.is_empty() {
        return Ok(result);
    }
    let rays: Vec<TargetRay> = targets
        .iter()
        .enumerate()
        .map(|(index, (_, direction))| TargetRay {
            origin: Vec3::new(
                origin[0] as f32, origin[1] as f32, origin[2] as f32),
            direction: Vec3::new(
                direction[0] as f32, direction[1] as f32, direction[2] as f32),
            ray_id: index as u32,
            detector_index: 0,
        })
        .collect();
    let mut expected_meta = Vec::with_capacity(rays.len() * 2);
    let mut expected_flat = Vec::new();
    for (sequence_index, _) in &targets {
        let sequence = &sequences[*sequence_index as usize];
        expected_meta.push(expected_flat.len() as u32);
        expected_meta.push(sequence.len() as u32);
        expected_flat.extend_from_slice(sequence);
    }
    let output = backend.trace_targets(
        scene_handle,
        &rays,
        &expected_meta,
        &expected_flat,
        triangle_groups,
        true,
        options,
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
        false,
    )?;
    result.status_counts = output.status_counts;
    for record in &output.records {
        if !record.valid_escape() {
            continue;
        }
        let (sequence_index, direction) = targets[record.ray_id as usize];
        let escape = [
            f64::from(record.escape_direction.x),
            f64::from(record.escape_direction.y),
            f64::from(record.escape_direction.z),
        ];
        let cosine = (escape[0] * sun[0] + escape[1] * sun[1]
            + escape[2] * sun[2]).clamp(-1.0, 1.0);
        if cosine.acos().to_degrees() > limit {
            continue;
        }
        result.paths.push(DetailPath {
            sequence_index,
            direction,
            hit_triangles: record.hit_faces.clone(),
            points: Vec::new(),
            escape,
            throughput: f64::from(record.throughput),
            distance: f64::from(record.visible_distance.unwrap_or(f32::NAN)),
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks the RhinoCommon precision order: Point3f vertex differences are
    /// rounded in single precision *before* the f64 cross product. `1e-8 - 1`
    /// rounds to `-1` in f32, so the normal is exactly (1,1,1)/sqrt(3);
    /// a double subtraction keeps the 1e-8 offset and moves the normal by
    /// ~1e-8, which is what flipped plane groups near the 1e-6 tolerance
    /// boundary on the real T0/T2 scenes (1,337 vs 1,338 groups).
    #[test]
    fn triangle_normals_use_single_precision_vertex_differences() {
        let scene = flare_core::SceneData {
            vertices: vec![
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(1.0e-8, 0.0, 1.0),
            ],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        };
        let normal = triangle_normal64(&scene, 0).expect("normal");
        let expected = 1.0 / 3.0_f64.sqrt();
        for (axis, value) in normal.iter().enumerate() {
            assert!(
                (value - expected).abs() < 1.0e-15,
                "axis {axis}: {value} vs {expected} (double differences would drift)"
            );
        }
    }

    /// Occluders stay in the BVH (material `constant|0`) but never enter the
    /// plane registry: they must not spawn target rays or shift group ids.
    #[test]
    fn reflectance_zero_triangles_are_not_registered_as_planes() {        let vertices = vec![
            Vec3::new(-10.0, 1.0, -10.0),
            Vec3::new(10.0, 1.0, -10.0),
            Vec3::new(10.0, 1.0, 10.0),
            Vec3::new(-10.0, 1.0, 10.0),
            Vec3::new(-10.0, 0.5, -10.0),
            Vec3::new(10.0, 0.5, -10.0),
            Vec3::new(10.0, 0.5, 10.0),
            Vec3::new(-10.0, 0.5, 10.0),
        ];
        let scene = flare_core::SceneData {
            vertices,
            triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            triangle_materials: vec![0, 0, 1, 1],
            triangle_faces: vec![0, 0, 1, 1],
            source_faces: vec![[0, 0], [0, 0], [1, 0], [1, 0]],
            mesh_ranges: vec![
                flare_core::MeshRange { first_triangle: 0, triangle_count: 2 },
                flare_core::MeshRange { first_triangle: 2, triangle_count: 2 },
            ],
            face_offsets: vec![0, 1],
            instances: vec![
                flare_core::Instance::identity(0),
                flare_core::Instance::identity(1),
            ],
            materials: vec![
                flare_core::Material::constant(0.8).unwrap(),
                flare_core::Material::constant(0.0).unwrap(),
            ],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        };
        let prepared = build_registry(&scene).expect("registry");
        assert_eq!(prepared.group_normals.len(), 1, "only the mirror is a plane");
        assert_eq!(prepared.group_triangles[0], vec![0, 1]);
        assert_eq!(prepared.group_of_triangle, vec![0, 0, u32::MAX, u32::MAX]);
    }

    /// A board as two triangles.
    fn board_two_triangles(x0: f64, y0: f64) -> (Vec<CullTriangle>, Vec<u32>) {
        let a = [x0, y0, 0.0];
        let b = [x0 + 10.0, y0, 0.0];
        let c = [x0 + 10.0, y0 + 10.0, 0.0];
        let d = [x0, y0 + 10.0, 0.0];
        (
            vec![
                CullTriangle { a, b, c },
                CullTriangle { a, b: c, c: d },
            ],
            vec![0, 0],
        )
    }

    /// The same board as 10 x 10 quads (200 triangles).
    fn board_fine(x0: f64, y0: f64) -> (Vec<CullTriangle>, Vec<u32>) {
        let mut triangles = Vec::new();
        let mut groups = Vec::new();
        let step = 1.0_f64;
        for column in 0..10 {
            for row in 0..10 {
                let x = x0 + column as f64 * step;
                let y = y0 + row as f64 * step;
                let a = [x, y, 0.0];
                let b = [x + step, y, 0.0];
                let c = [x + step, y + step, 0.0];
                let d = [x, y + step, 0.0];
                triangles.push(CullTriangle { a, b, c });
                triangles.push(CullTriangle { a, b: c, c: d });
                groups.push(0);
                groups.push(0);
            }
        }
        (triangles, groups)
    }

    #[test]
    fn coplanar_patch_area_is_grid_independent() {
        let (coarse, coarse_groups) = board_two_triangles(0.0, 0.0);
        let coarse_areas = compute_coplanar_patch_areas(&coarse, &coarse_groups);
        assert_eq!(coarse_areas.len(), 2);
        for area in &coarse_areas {
            assert!((area - 100.0).abs() < 1.0e-9, "coarse {area}");
        }
        let (fine, fine_groups) = board_fine(0.0, 0.0);
        let fine_areas = compute_coplanar_patch_areas(&fine, &fine_groups);
        assert_eq!(fine_areas.len(), 200);
        for area in &fine_areas {
            assert!(
                (area - 100.0).abs() / 100.0 < 1.0e-3,
                "fine patch area {area} vs 100"
            );
        }
    }

    #[test]
    fn coplanar_but_detached_panels_are_not_merged() {
        // One plane group holding two boards 50 m apart: same normal, same
        // offset, no shared edge -> two independent patches.
        let (mut triangles, mut groups) = board_two_triangles(0.0, 0.0);
        let (mut second, mut second_groups) = board_two_triangles(50.0, 0.0);
        triangles.append(&mut second);
        groups.append(&mut second_groups);
        let areas = compute_coplanar_patch_areas(&triangles, &groups);
        for area in &areas {
            assert!((area - 100.0).abs() < 1.0e-9, "panel area {area}");
        }
    }

    #[test]
    fn coplanar_patch_areas_ignore_occluder_sentinels_and_bad_shapes() {
        let (triangles, mut groups) = board_two_triangles(0.0, 0.0);
        groups[1] = u32::MAX;
        let areas = compute_coplanar_patch_areas(&triangles, &groups);
        assert!((areas[0] - 50.0).abs() < 1.0e-9);
        assert_eq!(areas[1], 0.0);
        let empty = compute_coplanar_patch_areas(&[], &[]);
        assert!(empty.is_empty());
        let mismatched = compute_coplanar_patch_areas(&triangles, &[0]);
        assert_eq!(mismatched, vec![0.0, 0.0]);
    }

    /// Regression for the cancelled 1.9.1 experiment: the plane registry keeps
    /// the 1.9.0 normal (1e-6 cosine) + first-vertex offset (relative 1e-6)
    /// comparison, never the strict three-vertex 0.1 mm plane test.
    #[test]
    fn registry_keeps_offset_merge_boundaries() {
        fn scene(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> flare_core::SceneData {
            let count = triangles.len() as u32;
            flare_core::SceneData {
                vertices,
                triangles,
                triangle_materials: vec![0; count as usize],
                triangle_faces: (0..count).collect(),
                source_faces: (0..count).map(|face| [0, face]).collect(),
                mesh_ranges: vec![flare_core::MeshRange {
                    first_triangle: 0,
                    triangle_count: count,
                }],
                face_offsets: vec![0],
                instances: vec![flare_core::Instance::identity(0)],
                materials: vec![flare_core::Material::constant(0.27).unwrap()],
                tolerance: 1.0e-6,
                epsilon: 2.0e-6,
            }
        }

        // Same normal; second triangle offset 5e-7 m -> merges (<= relative 1e-6).
        let near = scene(
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(1.0, 0.0, 5.0e-7),
                Vec3::new(1.0, 1.0, 5.0e-7),
                Vec3::new(0.0, 1.0, 5.0e-7),
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        );
        let prepared = build_registry(&near).expect("registry");
        assert_eq!(prepared.group_normals.len(), 1, "5e-7 offset must merge");

        // Same normal; offset 2e-6 m -> splits (> relative 1e-6).
        let far = scene(
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(1.0, 0.0, 2.0e-6),
                Vec3::new(1.0, 1.0, 2.0e-6),
                Vec3::new(0.0, 1.0, 2.0e-6),
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        );
        let prepared = build_registry(&far).expect("registry");
        assert_eq!(prepared.group_normals.len(), 2, "2e-6 offset must split");

        fn flat_cube() -> Vec<Vec3> {
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
            ]
        }

        // 0.05 deg normal difference with matching offset -> merges
        // (acos(1 - 1e-6) is about 0.081 deg).
        let angle = 0.05_f64.to_radians();
        let nx = angle.sin();
        let nz = angle.cos();
        let mut tilted = scene(flat_cube(), vec![[0, 1, 2], [3, 4, 5]]);
        for slot in [3_usize, 4, 5] {
            let vertex = tilted.vertices[slot];
            let height = -(f64::from(vertex.x) * nx) / nz;
            tilted.vertices[slot] = Vec3::new(vertex.x, vertex.y, height as f32);
        }
        let prepared = build_registry(&tilted).expect("registry");
        assert_eq!(prepared.group_normals.len(), 1, "0.05 deg tilt must merge");

        // 0.09 deg normal difference -> splits (beyond the 0.081 deg bound).
        let angle = 0.09_f64.to_radians();
        let nx = angle.sin();
        let nz = angle.cos();
        let mut tilted = scene(flat_cube(), vec![[0, 1, 2], [3, 4, 5]]);
        for slot in [3_usize, 4, 5] {
            let vertex = tilted.vertices[slot];
            let height = -(f64::from(vertex.x) * nx) / nz;
            tilted.vertices[slot] = Vec3::new(vertex.x, vertex.y, height as f32);
        }
        let prepared = build_registry(&tilted).expect("registry");
        assert_eq!(prepared.group_normals.len(), 2, "0.09 deg tilt must split");
    }

    /// Regression for the cancelled 1.9.1 experiment: an AlwaysUnmerged
    /// request must still send a merged two-triangle group to the legacy
    /// path; only a singleton group reaches the fine decision.
    #[test]
    fn fine_choice_keeps_merged_pairs_on_the_legacy_path() {
        let triangles = vec![
            CullTriangle { a: [0.0, 0.0, 0.0], b: [1.0, 0.0, 0.0], c: [1.0, 1.0, 0.0] },
            CullTriangle { a: [0.0, 0.0, 0.0], b: [1.0, 1.0, 0.0], c: [0.0, 1.0, 0.0] },
        ];
        let detectors = vec![CullDetector {
            position: [0.5, 0.5, 400.0],
            axis: [0.0, 0.0, -1.0],
        }];
        let groups = vec![CullGroup {
            normal: [0.0, 0.0, 1.0],
            point: [0.5, 0.5, 0.0],
        }];
        let sequences = vec![vec![0_u32]];
        let suns = vec![[0.0, 0.0, 1.0]];
        let illuminances = vec![1000.0];
        let dni = vec![1000.0];
        let grid = SkyGrid::default();
        let eyes = vec![[0.0, 0.0, -1.0]];
        let target_types = vec![0_u8];
        let triangle_faces = vec![0_u32, 1];
        let patch_areas = vec![0.5, 0.5];
        let merged_groups = vec![vec![0_u32, 1]];
        let merged_map = vec![0_u32, 0];
        let input = SolveInput {
            detectors: &detectors,
            groups: &groups,
            sequences: &sequences,
            group_triangles: &merged_groups,
            group_bounds: &[],
            triangles: &triangles,
            triangle_groups: &merged_map,
            suns: &suns,
            illuminances: &illuminances,
            dni_w_m2: &dni,
            grid: &grid,
            eyes: &eyes,
            target_types: &target_types,
            triangle_faces: &triangle_faces,
            face_count: 2,
            patch_areas: &patch_areas,
            receiver_normals: &[],
            rough: None,
            catalog: None,
        };
        let options = SolveOptions {
            solar_disk_degrees: 0.266,
            time_step_minutes: 1.0,
            max_distance: 0.0,
            retain_candidates: 0,
            chunk_detectors: 1,
            trace: TraceOptions::default(),
            enable_ggx: false,
            cull_backend: 0,
            vram_budget_mb: 0,
            summary_only: false,
            disk_integration: false,
            fine_facet_mode: 2,
            fine_facet_omega_ratio: 1.0e9,
            mixed_cull: false,
        };
        assert!(matches!(
            fine_facet_choice(&input, 0, suns[0], &[0], &options),
            FineFacetChoice::Legacy
        ));

        // The same geometry as two singleton groups enters the fine decision.
        let singleton_groups = vec![vec![0_u32], vec![1_u32]];
        let singleton_map = vec![0_u32, 1];
        let groups = vec![
            CullGroup { normal: [0.0, 0.0, 1.0], point: [0.5, 0.0, 0.0] },
            CullGroup { normal: [0.0, 0.0, 1.0], point: [0.5, 1.0, 0.0] },
        ];
        let input = SolveInput {
            groups: &groups,
            group_triangles: &singleton_groups,
            triangle_groups: &singleton_map,
            ..input
        };
        assert!(matches!(
            fine_facet_choice(&input, 0, suns[0], &[0], &options),
            FineFacetChoice::Fill { .. }
        ));
    }
}

#[cfg(test)]
mod face_mode_tests {
    use super::{face_mode_for, merge_face_severity, FaceMode};

    #[test]
    fn rough_merge_uses_one_checked_layout_for_per_detector_and_aggregate() {
        let source = [0_u8, 1, 0, 2, 0, 3];
        let mut per_detector = [0_u8; 6];
        merge_face_severity(
            FaceMode::PerDetector, 2, 3, &[0, 1], &source, &mut per_detector,
        ).expect("per-detector merge");
        assert_eq!(per_detector, source);

        let mut aggregate = [0_u8; 3];
        merge_face_severity(
            FaceMode::Aggregate, 2, 3, &[0, 1], &source, &mut aggregate,
        ).expect("aggregate merge");
        assert_eq!(aggregate, [2, 1, 3]);
    }

    #[test]
    fn rough_merge_handles_zero_and_tail_only_contributions() {
        let mut aggregate = [0_u8; 3];
        merge_face_severity(
            FaceMode::Aggregate, 2, 3, &[0, 1], &[0_u8; 6], &mut aggregate,
        ).expect("zero source is still shape checked, never indexes 2*face");
        assert_eq!(aggregate, [0; 3]);

        let mut per_detector = [0_u8; 6];
        merge_face_severity(
            FaceMode::PerDetector, 2, 3, &[1], &[2_u8, 0, 3], &mut per_detector,
        ).expect("tail-only merge");
        assert_eq!(per_detector, [0, 0, 0, 2, 0, 3]);
    }

    #[test]
    fn rough_merge_rejects_bad_shapes_and_detector_ids() {
        let mut too_short = [0_u8; 3];
        let error = merge_face_severity(
            FaceMode::Aggregate, 2, 3, &[0, 1], &[0_u8; 5], &mut too_short,
        ).unwrap_err();
        assert!(error.to_string().contains("source has 5 cells"), "{error}");

        let error = merge_face_severity(
            FaceMode::Aggregate, 2, 3, &[2], &[0_u8; 3], &mut too_short,
        ).unwrap_err();
        assert!(error.to_string().contains("outside 2 detectors"), "{error}");

        let error = merge_face_severity(
            FaceMode::PerDetector, usize::MAX, 2, &[], &[0_u8; 0], &mut [],
        ).unwrap_err();
        assert!(error.to_string().contains("overflows usize"), "{error}");

        merge_face_severity(FaceMode::Off, 0, 3, &[99], &[1_u8, 2, 3], &mut [])
            .expect("Off returns before any source or destination access");
    }

    #[test]
    fn budget_tiers_pick_the_right_map() {
        // Template01 per-detector: 9,316 x 9,030 = 84.1 M cells.
        assert_eq!(face_mode_for(9_316, 9_030, true, 128_000_000), FaceMode::PerDetector);
        // City scale under the 128 M default falls back to the face aggregate.
        assert_eq!(face_mode_for(50_000, 9_030, true, 128_000_000), FaceMode::Aggregate);
        // The 8 GB tier keeps 50 k x 9,030 per-detector.
        assert_eq!(face_mode_for(50_000, 9_030, true, 8 * 1024 * 1024 * 1024),
            FaceMode::PerDetector);
        // Degenerate inputs.
        assert_eq!(face_mode_for(10, 0, true, 128_000_000), FaceMode::Off);
        assert_eq!(face_mode_for(10, 10, false, 128_000_000), FaceMode::Off);
        assert_eq!(
            face_mode_for(10, 128_000_001, true, 128_000_000),
            FaceMode::Off,
            "even a face-only aggregate must fit the budget",
        );
        // Slot layout: per-detector strides, aggregate ignores the detector.
        assert_eq!(FaceMode::PerDetector.slot(3, 7, 100), 307);
        assert_eq!(FaceMode::Aggregate.slot(3, 7, 100), 7);
        assert_eq!(FaceMode::PerDetector.cells(9_316, 9_030), 84_123_480);
        assert_eq!(FaceMode::Aggregate.cells(9_316, 9_030), 9_030);
    }
}

#[cfg(test)]
mod stage3_identity_tests {
    use super::{dedup_stage3_rows, triangle_centroid_direction, PendingFaceEvent};
    use flare_core::{CandidateColumns, CullTriangle};

    #[test]
    fn fine_rule_direction_uses_the_hit_centroid() {
        let triangle = CullTriangle {
            a: [-1.0, 0.0, 0.0],
            b: [1.0, 0.0, 0.0],
            c: [0.0, 1.0, 0.0],
        };
        let direction = triangle_centroid_direction([0.0, 0.0, -2.0], triangle)
            .expect("centroid direction");
        assert!((direction[0] - 0.0).abs() < 1.0e-12);
        assert!((direction[1] - 1.0 / 37.0_f64.sqrt()).abs() < 1.0e-12);
        assert!((direction[2] - 6.0 / 37.0_f64.sqrt()).abs() < 1.0e-12);
        assert!(triangle_centroid_direction([0.0, 1.0 / 3.0, 0.0], triangle).is_none());
    }

    fn candidate(detector: u32, sequence: u32, time: u32, luminance: f64) -> CandidateColumns {
        let mut columns = CandidateColumns::default();
        columns.push(detector, sequence, time, 0.1, luminance, 10.0, 1, true, 0);
        columns
    }

    #[test]
    fn structural_keys_cover_the_full_r3_boundary_cross_product() {
        let mut columns = CandidateColumns::default();
        let mut expected = std::collections::HashSet::new();
        for detector in [65_535_u32, 65_536] {
            for time in [(1_u32 << 24) - 1, 1_u32 << 24] {
                for sequence in [0_u32, 1] {
                    columns.push(detector, sequence, time, 0.1, 1000.0, 10.0, 1, true, 0);
                    expected.insert((detector, time, sequence));
                }
            }
        }
        // An identical physical row at the highest boundary must be the only
        // duplicate; none of the eight structural keys may alias another key.
        columns.append(&mut candidate(65_536, 1, 1 << 24, 1000.0));
        let pending = vec![PendingFaceEvent::default(); columns.len()];
        let (unique, pending, duplicates, conflicts) = dedup_stage3_rows(columns, pending)
            .expect("structural keys");
        assert_eq!(unique.len(), 8);
        assert_eq!(pending.len(), 8);
        assert_eq!(duplicates, 1);
        assert!(conflicts.is_empty());
        let actual: std::collections::HashSet<_> = (0..unique.len())
            .map(|index| (
                unique.detector_index[index],
                unique.time_index[index],
                unique.sequence_index[index],
            ))
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn duplicate_resolution_is_deterministic_first_not_maximum() {
        let mut columns = candidate(7, 2, 3, 1000.0);
        let second = candidate(7, 2, 3, 2000.0);
        columns.append(&mut second.clone());
        let pending = vec![PendingFaceEvent::default(); 2];
        let (unique, pending, duplicates, conflicts) = dedup_stage3_rows(columns, pending)
            .expect("dedup");
        assert_eq!(unique.len(), 1);
        assert_eq!(unique.luminance[0], 1000.0);
        assert_eq!(pending.len(), 1);
        assert_eq!(duplicates, 1);
        assert_eq!(conflicts.len(), 1, "different physical rows are reported");
        assert_eq!(conflicts[0].key.detector, 7);
        assert_eq!(conflicts[0].key.sequence, 2);
        assert_eq!(conflicts[0].key.time, 3);
    }

    #[test]
    fn aligned_geometry_and_pending_rows_survive_dedup() {
        let mut columns = candidate(0, 0, 0, 1000.0);
        columns.geom.push(flare_core::EventGeomMeta::default());
        let pending = vec![PendingFaceEvent::default(); columns.len()];
        let (unique, pending, _, _) = dedup_stage3_rows(columns, pending).expect("aligned");
        assert_eq!(unique.geom.len(), 1);
        assert_eq!(pending.len(), 1);
    }
    #[test]
    fn unordered_fallback_keeps_chunk_wide_identity() {
        let mut columns = candidate(0, 0, 0, 1000.0);
        columns.append(&mut candidate(1, 0, 0, 2000.0));
        columns.append(&mut candidate(0, 0, 0, 1000.0));
        let pending = vec![PendingFaceEvent::default(); columns.len()];
        let (unique, pending, duplicates, conflicts) = dedup_stage3_rows(columns, pending)
            .expect("unordered fallback");
        assert_eq!(unique.len(), 2);
        assert_eq!(unique.detector_index, [0, 1]);
        assert_eq!(pending.len(), 2);
        assert_eq!(duplicates, 1);
        assert!(conflicts.is_empty());
    }
}

#[cfg(test)]
mod r3_stage3_acceptance_tests {
    use super::{
        dedup_stage3_rows, stage3_ingest, DiagnosticSink, FaceMode, SolveInput, SolveOptions,
    };
    use flare_core::{
        accept_candidates_range, disability_scan, CandidateColumns, CullDetector, CullGroup,
        CullTriangle, DisabilityParams, EventGeomMeta, EventStore, SolarCatalog, SolarSample,
        TraceOptions,
    };
    use flare_vulkan::GpuCullEvent;

    const SUN: [f64; 3] = [0.0, 0.6, 0.8];
    const VIEW: [f64; 3] = [0.0, 0.6, -0.8];
    const SEQUENCE_COUNT: u32 = 7;

    struct Stage3Fixture {
        detectors: Vec<CullDetector>,
        groups: Vec<CullGroup>,
        sequences: Vec<Vec<u32>>,
        group_triangles: Vec<Vec<u32>>,
        triangles: Vec<CullTriangle>,
        triangle_groups: Vec<u32>,
        catalog: SolarCatalog,
        triangle_faces: Vec<u32>,
        options: SolveOptions,
    }

    impl Stage3Fixture {
        fn new() -> Self {
            let samples = vec![SolarSample {
                year: 2026,
                month: 6,
                day: 21,
                hour: 12,
                minute: 0.0,
                altitude_degrees: SUN[2].asin().to_degrees(),
                azimuth_degrees: 90.0,
                direction: SUN,
                illuminance: 100_000.0,
                dni_w_m2: 100_000.0 / 94.0,
                hoy: 0.0,
            }];
            let grid = flare_core::SkyGrid::build(&samples);
            let indices: Vec<u32> = (0..SEQUENCE_COUNT).collect();
            let mut triangles: Vec<CullTriangle> = indices.iter().map(|index| {
                let x = f64::from(*index) * 3.0;
                CullTriangle {
                    a: [x - 1.0, -1.0, 0.0],
                    b: [x + 1.0, -1.0, 0.0],
                    c: [x, 1.0, 0.0],
                }
            }).collect();
            // Two triangles of one quad, including their geometric shared edge.
            triangles[3] = CullTriangle {
                a: [8.0, -1.0, 0.0], b: [10.0, -1.0, 0.0], c: [10.0, 1.0, 0.0],
            };
            triangles[4] = CullTriangle {
                a: [8.0, -1.0, 0.0], b: [10.0, 1.0, 0.0], c: [8.0, 1.0, 0.0],
            };
            Self {
                detectors: vec![CullDetector { position: [0.0, -6.0, 8.0], axis: VIEW }],
                groups: indices.iter().map(|index| CullGroup {
                    normal: [0.0, 0.0, 1.0],
                    point: [f64::from(*index) * 3.0, 0.0, 0.0],
                }).collect(),
                sequences: indices.iter().map(|index| vec![*index]).collect(),
                group_triangles: indices.iter().map(|index| vec![*index]).collect(),
                triangles,
                triangle_groups: indices.clone(),
                catalog: SolarCatalog { samples, grid },
                // Triangles 3 and 4 share an original face. The duplicated
                // sequence-3 record below uses those two triangle ids.
                triangle_faces: vec![0, 1, 2, 3, 3, 4, 5],
                options: SolveOptions {
                    solar_disk_degrees: 0.266,
                    time_step_minutes: 1.0,
                    max_distance: 0.0,
                    retain_candidates: 0,
                    chunk_detectors: 1,
                    trace: TraceOptions::default(),
                    enable_ggx: false,
                    cull_backend: 1,
                    vram_budget_mb: 0,
                    summary_only: false,
                    disk_integration: false,
                    fine_facet_mode: 0,
                    fine_facet_omega_ratio: 4.0,
                    mixed_cull: false,
                },
            }
        }

        fn input(&self) -> SolveInput<'_> {
            SolveInput {
                detectors: &self.detectors,
                groups: &self.groups,
                sequences: &self.sequences,
                group_triangles: &self.group_triangles,
                group_bounds: &[],
                triangles: &self.triangles,
                triangle_groups: &self.triangle_groups,
                suns: &[SUN],
                illuminances: &[100_000.0],
                dni_w_m2: &[100_000.0 / 94.0],
                grid: &self.catalog.grid,
                eyes: &[VIEW],
                target_types: &[0],
                triangle_faces: &self.triangle_faces,
                face_count: 6,
                patch_areas: &[],
                receiver_normals: &[],
                rough: None,
                catalog: Some(&self.catalog),
            }
        }
    }

    fn event(sequence: u32, face: u32) -> GpuCullEvent {
        let mut event = GpuCullEvent::default();
        event.header = [0, 0, sequence, 1];
        event.path = [10.0, 0.5, 0.0, 0.0];
        event.escape = [SUN[0] as f32, SUN[1] as f32, SUN[2] as f32, 0.0];
        event.faces = [face, 0, 0, 0];
        event
    }

    fn physical_events() -> Vec<GpuCullEvent> {
        (0..SEQUENCE_COUNT).map(|sequence| event(sequence, sequence)).collect()
    }

    fn shared_edge_events() -> Vec<GpuCullEvent> {
        let mut events = physical_events();
        // Same detector/time/sequence and optical fields as sequence 3, but the
        // other triangle of its shared original edge. Sorted rows 3 and 4 cross
        // the two-thread shard boundary; eight threads put every row apart.
        events.push(event(3, 4));
        events
    }

    fn ingest(
        fixture: &Stage3Fixture,
        events: &[GpuCullEvent],
        threads: usize,
    ) -> (CandidateColumns, u64) {
        let input = fixture.input();
        let diagnostics = DiagnosticSink::from_env();
        let mut ordered = events.to_vec();
        let stage3 = stage3_ingest(
            &mut ordered,
            &[0],
            &input,
            &fixture.options,
            FaceMode::Off,
            None,
            &mut [],
            &diagnostics,
            threads,
        ).expect("stage 3 ingest");
        (stage3.columns, stage3.duplicates)
    }

    fn maximum_lv(fixture: &Stage3Fixture, columns: &CandidateColumns) -> f64 {
        let events = accept_candidates_range(
            columns, 0, columns.len(), fixture.options.solar_disk_degrees,
        ).expect("accept candidates");
        let store = EventStore::new(events, 1, 1, 1.0).expect("event store");
        let scan = disability_scan(
            &store, &fixture.catalog, &DisabilityParams::default(), false,
        ).expect("disability scan");
        scan.detectors[0].max_lv
    }

    #[test]
    fn stage3_chunk_local_face_map_merges_into_global_detector_slots() {
        let fixture = Stage3Fixture::new();
        let detectors = vec![fixture.detectors[0]; 4];
        let eyes = vec![VIEW; 4];
        let target_types = vec![0_u8; 4];
        let input = SolveInput {
            detectors: &detectors,
            eyes: &eyes,
            target_types: &target_types,
            ..fixture.input()
        };
        let diagnostics = DiagnosticSink::from_env();

        // Two events: local detector 0 -> global 2, local detector 1 -> global 0.
        let mut first = event(0, 0);
        first.header[0] = 0;
        let mut second = event(1, 1);
        second.header[0] = 1;
        let mut events = vec![first, second];
        let mut face_severity = vec![0_u8; 4 * 6];
        let stage3 = stage3_ingest(
            &mut events,
            &[2, 0],
            &input,
            &fixture.options,
            FaceMode::PerDetector,
            None,
            &mut face_severity,
            &diagnostics,
            2,
        ).expect("chunk-local per-detector map");
        let columns = stage3.columns;
        assert_eq!(columns.detector_index, [0, 2]);
        assert!(face_severity[2 * 6] > 0, "local 0 must paint global row 2");
        assert!(face_severity[1] > 0, "local 1 must paint global row 0");
        assert_eq!(face_severity.iter().filter(|code| **code > 0).count(), 2);

        let mut aggregate = vec![0_u8; 6];
        let _ = stage3_ingest(
            &mut events,
            &[2, 0],
            &input,
            &fixture.options,
            FaceMode::Aggregate,
            None,
            &mut aggregate,
            &diagnostics,
            2,
        ).expect("chunk-local aggregate map");
        assert!(aggregate[0] > 0);
        assert!(aggregate[1] > 0);
        assert_eq!(aggregate.iter().filter(|code| **code > 0).count(), 2);
    }

    #[test]
    fn t03_shared_edge_is_unique_for_shuffled_one_two_and_eight_threads() {
        let fixture = Stage3Fixture::new();
        let physical = physical_events();
        let (baseline, baseline_duplicates) = ingest(&fixture, &physical, 1);
        assert_eq!(baseline_duplicates, 0);
        assert_eq!(baseline.len(), SEQUENCE_COUNT as usize);
        let expected_lv = maximum_lv(&fixture, &baseline);
        assert!(expected_lv > 0.0, "the optical fixture must be non-degenerate");

        let duplicated = shared_edge_events();
        for threads in [1_usize, 2, 8] {
            let mut shuffled = duplicated.clone();
            shuffled.reverse();
            let rotation = threads % shuffled.len();
            shuffled.rotate_left(rotation);
            let (columns, duplicates) = ingest(&fixture, &shuffled, threads);
            assert_eq!(duplicates, 1, "threads={threads}");
            assert_eq!(columns.len(), SEQUENCE_COUNT as usize, "threads={threads}");
            assert_eq!(columns.sequence_index, baseline.sequence_index, "threads={threads}");
            assert_eq!(columns.luminance, baseline.luminance, "threads={threads}");
            assert_eq!(columns.angle_error_degrees, baseline.angle_error_degrees,
                "threads={threads}");
            assert_eq!(columns.sequence_index[3], 3, "first real path was lost");
            assert_eq!(columns.sequence_index[4], 4, "second real path was lost");
            let actual_lv = maximum_lv(&fixture, &columns);
            assert_eq!(actual_lv, expected_lv,
                "threads={threads}: shared edge multiplied Lv");
            println!("R3 T03 threads={threads}: unique={}, duplicates={}, Lv={actual_lv:.12}",
                columns.len(), duplicates);
        }
    }

    #[test]
    fn t04_structural_key_keeps_wide_detector_and_time_values_distinct() {
        // Stage 3 identity must be the exact (detector, time, sequence) tuple,
        // not a packed 16/24-bit key: 65536 must not merge with detector 0 +
        // sequence 1, and time 2^24 must not merge with time 0.
        let mut columns = CandidateColumns::default();
        for (detector, time, sequence, luminance) in [
            (65535_u32, 0_u32, 0_u32, 1000.0_f64),
            (65536, 0, 0, 2000.0),
            (0, (1 << 24) - 1, 0, 3000.0),
            (0, 1 << 24, 0, 4000.0),
            (0, 0, 1, 5000.0),
        ] {
            columns.push(detector, sequence, time, 0.25, luminance, 12.0, 1, true, 0);
            columns.geom.push(EventGeomMeta::default());
        }
        let (unique, _, duplicates, conflicts) =
            dedup_stage3_rows(columns, Vec::<u32>::new()).expect("wide key dedup");
        assert_eq!(duplicates, 0, "distinct wide keys were merged");
        assert!(conflicts.is_empty(), "distinct wide keys conflict: {conflicts:?}");
        assert_eq!(unique.len(), 5);
        assert_eq!(unique.detector_index, vec![65535, 65536, 0, 0, 0]);
        assert_eq!(unique.time_index, vec![0, 0, (1 << 24) - 1, 1 << 24, 0]);
        assert_eq!(unique.sequence_index, vec![0, 0, 0, 0, 1]);
    }

    #[test]
    fn t04_stage3_rejects_out_of_range_header_fields() {
        let fixture = Stage3Fixture::new();
        let input = fixture.input();
        let diagnostics = DiagnosticSink::from_env();
        let cases: Vec<(GpuCullEvent, &[usize], &str)> = vec![
            ({ let mut row = event(0, 0); row.header[0] = 1; row }, &[0],
                "local detector is outside the chunk"),
            (event(0, 0), &[1], "detector or time index is out of range"),
            ({ let mut row = event(0, 0); row.header[1] = 1 << 24; row }, &[0],
                "detector or time index is out of range"),
            ({ let mut row = event(0, 0); row.header[2] = SEQUENCE_COUNT; row }, &[0],
                "sequence index is out of range"),
            ({ let mut row = event(0, 0); row.header[3] = 5; row }, &[0],
                "hit count exceeds the fused face record"),
            (event(0, SEQUENCE_COUNT), &[0], "hit triangle is out of range"),
        ];
        for (row, chunk_ids, expected) in cases {
            let mut rows = vec![row];
            let error = stage3_ingest(
                &mut rows, chunk_ids, &input, &fixture.options, FaceMode::Off, None,
                &mut [], &diagnostics, 1,
            ).expect_err(expected);
            assert!(error.to_string().contains(expected),
                "expected {expected:?}, got {error}");
        }
    }
}

#[cfg(test)]
mod stage3_timing_tests {
    use super::{dedup_stage3_rows, push_stage3_row, PendingFaceEvent};
    use flare_core::{CandidateColumns, EventGeomMeta};
    use flare_vulkan::GpuCullEvent;
    use std::time::Instant;

    fn scramble(mut value: u64) -> u64 {
        value ^= value >> 30;
        value = value.wrapping_mul(0xbf58476d1ce4e5b9);
        value ^= value >> 27;
        value = value.wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }

    fn synthetic(rows: usize) -> (Vec<GpuCullEvent>, CandidateColumns, usize) {
        let unique_rows = rows / 2;
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by_key(|index| scramble(*index as u64));
        let mut events = Vec::with_capacity(rows);
        let mut columns = CandidateColumns::default();
        for index in order {
            let key = index / 2;
            let detector = (key % 64) as u32;
            let time = ((key / 64) % 1024) as u32;
            let sequence = (key / (64 * 1024)) as u32;
            let mut event = GpuCullEvent::default();
            event.header = [detector, time, sequence, 1];
            event.path = [10.0, 1.0, 0.0, 0.0];
            event.escape = [1.0, 0.0, 0.0, 0.0];
            events.push(event);
            columns.push(detector, sequence, time, 0.1, 1000.0, 10.0, 1, true, 0);
            columns.geom.push(EventGeomMeta::default());
        }
        (events, columns, unique_rows)
    }

    /// PR2's packed key and shard-local dedup, with the same column copying as
    /// PR3 so the timing isolates key/scope/conflict work rather than allocation.
    fn legacy_dedup(columns: CandidateColumns) -> CandidateColumns {
        let mut unique = CandidateColumns::default();
        let shards = 8;
        let shard_size = columns.len().div_ceil(shards);
        for start in (0..columns.len()).step_by(shard_size) {
            let end = (start + shard_size).min(columns.len());
            let mut seen = std::collections::HashSet::<u64>::new();
            for index in start..end {
                let detector = columns.detector_index[index];
                let sequence = columns.sequence_index[index];
                let time = columns.time_index[index];
                let key = u64::from(detector)
                    | (u64::from(sequence) << 16)
                    | (u64::from(time) << 40);
                if !seen.insert(key) {
                    continue;
                }
                unique.push(
                    detector,
                    sequence,
                    time,
                    f64::from(columns.angle_error_degrees[index]),
                    f64::from(columns.luminance[index]),
                    f64::from(columns.theta[index]),
                    columns.severity[index],
                    columns.rule_qualified[index] != 0,
                    columns.standard_flags[index],
                );
                let target = unique.len() - 1;
                unique.fill_ratio[target] = columns.fill_ratio[index];
                unique.accept_limit_deg[target] = columns.accept_limit_deg[index];
                unique.geom.push(columns.geom[index]);
            }
        }
        unique
    }

    fn sorted_columns(columns: &CandidateColumns) -> CandidateColumns {
        let mut order: Vec<usize> = (0..columns.len()).collect();
        order.sort_unstable_by_key(|index| (
            columns.detector_index[*index],
            columns.time_index[*index],
            columns.sequence_index[*index],
        ));
        let mut sorted = CandidateColumns::default();
        let mut pending: Vec<PendingFaceEvent> = Vec::new();
        for index in order {
            push_stage3_row(&mut sorted, columns, index, &[], &mut pending);
        }
        sorted
    }

    fn sort_like_pr3(events: &mut [GpuCullEvent]) {
        events.sort_unstable_by(|first, second| {
            let first_key = (first.header[0], first.header[1], first.header[2]);
            let second_key = (second.header[0], second.header[1], second.header[2]);
            first_key
                .cmp(&second_key)
                .then_with(|| first.header[3].cmp(&second.header[3]))
                .then_with(|| first.path.map(f32::to_bits).cmp(&second.path.map(f32::to_bits)))
                .then_with(|| first.escape.map(f32::to_bits).cmp(&second.escape.map(f32::to_bits)))
                .then_with(|| first.faces.cmp(&second.faces))
        });
    }

    fn median(mut values: Vec<f64>) -> f64 {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    }

    #[test]
    #[ignore = "explicit PR7 release-mode timing evidence"]
    fn stage3_sort_and_structural_dedup_timing() {
        for rows in [100_000_usize, 1_000_000] {
            let (events, columns, unique_rows) = synthetic(rows);
            let sorted_columns = sorted_columns(&columns);
            let mut sort_times = Vec::new();
            let mut legacy_times = Vec::new();
            let mut current_times = Vec::new();
            let mut legacy_count = 0;
            for _ in 0..7 {
                let mut ordered = events.clone();
                let started = Instant::now();
                sort_like_pr3(&mut ordered);
                sort_times.push(started.elapsed().as_secs_f64());

                let started = Instant::now();
                let legacy = legacy_dedup(columns.clone());
                legacy_times.push(started.elapsed().as_secs_f64());
                legacy_count = legacy.len();
                std::hint::black_box(legacy_count);

                let started = Instant::now();
                let (current, pending, duplicates, conflicts) = dedup_stage3_rows(
                    sorted_columns.clone(),
                    Vec::<PendingFaceEvent>::new(),
                )
                .expect("current dedup");
                current_times.push(started.elapsed().as_secs_f64());
                assert_eq!(current.len(), unique_rows);
                assert_eq!(duplicates as usize, rows - unique_rows);
                assert!(pending.is_empty());
                assert!(conflicts.is_empty(), "duplicate rows are bit-identical");
                std::hint::black_box(current.len());
            }
            let sort = median(sort_times);
            let legacy = median(legacy_times);
            let current = median(current_times);
            println!(
                "PR7_STAGE3 rows={} unique={} legacy_rows={} sort_ms={:.3} legacy_dedup_ms={:.3} current_dedup_ms={:.3} sort_plus_current_ms={:.3} delta_ms={:.3}",
                rows,
                unique_rows,
                legacy_count,
                sort * 1.0e3,
                legacy * 1.0e3,
                current * 1.0e3,
                (sort + current) * 1.0e3,
                (sort + current - legacy) * 1.0e3,
            );
        }
    }
}

#[cfg(test)]
mod disk_footprint_tests {
    use super::*;

    /// 1.7.0: one event must paint the solar-disk image, not just the hit
    /// triangle's face. A 500 m detector over a 4 m quad grid sees a 4.6 m
    /// wide ellipse, so the centre face and its four neighbours are marked.
    #[test]
    fn footprint_paints_neighbour_panels() {
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        let mut face = 0_u32;
        for ix in 0..5 {
            for iy in 0..5 {
                let x = ix as f64 * 4.0;
                let y = iy as f64 * 4.0;
                triangles.push(CullTriangle {
                    a: [x, y, 0.0], b: [x + 4.0, y, 0.0], c: [x + 4.0, y + 4.0, 0.0],
                });
                triangles.push(CullTriangle {
                    a: [x, y, 0.0], b: [x + 4.0, y + 4.0, 0.0], c: [x, y + 4.0, 0.0],
                });
                faces.push(face);
                faces.push(face);
                face += 1;
            }
        }
        let footprint = DiskFootprint::new(&triangles, &faces, face as usize);
        let map = SharedFaceMap::new(face as usize);
        footprint.mark(
            &map,
            FaceMode::Aggregate,
            face as usize,
            0,
            [10.0, 10.0, 500.0],
            [0.0, 0.0, -1.0],
            500.0,
            [0.0, 0.0, 1.0],
            0.266,
            3,
        );
        let painted = map.into_vec().iter().filter(|value| **value > 0).count();
        assert!(painted >= 3, "solar-disk footprint painted {painted} faces");
    }

    #[test]
    fn grazing_footprint_skips_instead_of_overflowing_grid_span() {
        // Plane x + y = 0, with a ray almost parallel to it (cosine ~4e-6):
        // the projected ellipse has a ~464 km major radius, so the grid AABB
        // spans ~82k cells in both x and y. The old i32 product overflowed to
        // a negative value, bypassed the 4096-cell guard, and looped billions
        // of cells. The guard must return immediately.
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for index in 0..40 {
            let z = index as f64 * 2.0;
            triangles.push(CullTriangle {
                a: [-2.0, 2.0, z],
                b: [2.0, -2.0, z],
                c: [2.0, -2.0, z + 2.0],
            });
            faces.push(index as u32 % 4);
        }
        let footprint = DiskFootprint::new(&triangles, &faces, 4);
        let map = SharedFaceMap::new(4);
        let started = std::time::Instant::now();
        footprint.mark(
            &map,
            FaceMode::Aggregate,
            4,
            0,
            [0.0, 0.0, 0.0],
            [1.0 + 4.0e-6, -1.0 + 4.0e-6, 0.0],
            400.0,
            [1.0, 1.0, 0.0],
            0.266,
            3,
        );
        assert!(started.elapsed().as_secs_f64() < 1.0);
        assert!(map.into_vec().iter().all(|value| *value == 0));
    }
}


#[cfg(test)]
mod optimization_parity_tests {
    use super::*;
    use flare_core::{
        accept_candidates, event_geom_meta, CullDetector, SkyGrid,
    };

    fn candidate_columns() -> CandidateColumns {
        let mut columns = CandidateColumns::default();
        columns.push(0, 1, 2, 0.1, 1500.0, 20.0, 1, true, 3);
        columns.push(1, 0, 1, 0.26601, 2500.0, 15.0, 2, true, 7);
        columns.push(0, 1, 3, 0.05, 900.0, 10.0, 0, false, 1);
        columns.fill_ratio[0] = 0.25;
        columns.fill_ratio[1] = 0.75;
        columns.accept_limit_deg[0] = 0.266;
        columns.accept_limit_deg[1] = 0.5;
        columns.accept_limit_deg[2] = -1.0;
        columns.receiver_cosine = vec![0.25, 0.5, 0.75];
        columns.geom = vec![
            event_geom_meta([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0],
                1.0, None, None, 1, 0.001),
            event_geom_meta([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0],
                2.0, None, None, 1, 0.001),
            event_geom_meta([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0],
                3.0, None, None, 1, 0.001),
        ];
        columns.s2_evidence_available = true;
        columns.s2_evidence = vec![
            S2EventEvidence::new_with_elevation(1500.0, 4, 10.0),
            S2EventEvidence::new_with_elevation(2500.0, 5, 20.0),
            S2EventEvidence::new_with_elevation(900.0, 6, 35.0),
        ];
        columns
    }

    fn compare_geom_rows(first: &[flare_core::EventGeomMeta], second: &[flare_core::EventGeomMeta]) {
        assert_eq!(first.len(), second.len());
        for (left, right) in first.iter().zip(second.iter()) {
            assert_eq!(left.first_hit_dist_m.to_bits(), right.first_hit_dist_m.to_bits());
            assert_eq!(left.theta_elev_deg.to_bits(), right.theta_elev_deg.to_bits());
            assert_eq!(left.theta_sun_deg.to_bits(), right.theta_sun_deg.to_bits());
            assert_eq!(left.omega_patch_sr.to_bits(), right.omega_patch_sr.to_bits());
            assert_eq!(left.fill_ratio.to_bits(), right.fill_ratio.to_bits());
            assert_eq!(left.horizontal_deg.to_bits(), right.horizontal_deg.to_bits());
            assert_eq!(left.group_and_bounce, right.group_and_bounce);
        }
    }

    fn compare_columns(first: &CandidateColumns, second: &CandidateColumns) {
        assert_eq!(first.detector_index, second.detector_index);
        assert_eq!(first.sequence_index, second.sequence_index);
        assert_eq!(first.time_index, second.time_index);
        assert_eq!(first.angle_error_degrees.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.angle_error_degrees.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.severity, second.severity);
        assert_eq!(first.rule_qualified, second.rule_qualified);
        assert_eq!(first.standard_flags, second.standard_flags);
        assert_eq!(first.fill_ratio.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.fill_ratio.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.accept_limit_deg.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.accept_limit_deg.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        compare_geom_rows(&first.geom, &second.geom);
        assert_eq!(first.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.s2_evidence.len(), second.s2_evidence.len());
        for (left, right) in first.s2_evidence.iter().zip(second.s2_evidence.iter()) {
            assert_eq!(left.luminance.to_bits(), right.luminance.to_bits());
            assert_eq!(left.elevation_deg.to_bits(), right.elevation_deg.to_bits());
            assert_eq!(left.first_face, right.first_face);
            assert_eq!(left.tier, right.tier);
        }
        assert_eq!(first.s2_evidence_available, second.s2_evidence_available);
    }

    fn legacy_dedup<P: Clone>(
        columns: &CandidateColumns,
        pending: &[P],
    ) -> (CandidateColumns, Vec<P>, u64) {
        let ordered = (1..columns.len()).all(|index| {
            stage3_key(columns, index - 1) <= stage3_key(columns, index)
        });
        let mut seen = (!ordered).then(|| {
            std::collections::HashMap::<Stage3Key, usize>::with_capacity(columns.len())
        });
        let mut previous = None;
        let mut representative = 0_usize;
        let mut unique = CandidateColumns::default();
        unique.s2_evidence_available = columns.s2_evidence_available;
        let mut unique_pending = Vec::new();
        let mut duplicates = 0_u64;
        for index in 0..columns.len() {
            let key = stage3_key(columns, index);
            let duplicate = if let Some(seen) = seen.as_ref() {
                seen.get(&key).copied()
            } else if previous == Some(key) {
                Some(representative)
            } else {
                None
            };
            if let Some(_first) = duplicate {
                duplicates += 1;
                continue;
            }
            if let Some(seen) = seen.as_mut() {
                seen.insert(key, index);
            } else {
                previous = Some(key);
            }
            representative = index;
            push_stage3_row(&mut unique, columns, index, pending, &mut unique_pending);
        }
        (unique, unique_pending, duplicates)
    }

    #[test]
    fn dedup_fast_path_matches_legacy_rebuild_and_preserves_state() {
        let columns = candidate_columns();
        let pending = vec![10_u32, 11, 12];
        let expected_columns = columns.clone();
        let (unique, unique_pending, duplicates, conflicts) =
            dedup_stage3_rows(columns.clone(), pending.clone())
                .expect("fast dedup");
        assert_eq!(duplicates, 0);
        assert!(conflicts.is_empty());
        assert_eq!(unique_pending, pending);
        compare_columns(&unique, &expected_columns);

        // Non-normalized optional defaults force the slow path and must match
        // the pre-1.12.1 rebuild exactly.
        let mut sparse = columns.clone();
        sparse.standard_flags.clear();
        sparse.fill_ratio.clear();
        sparse.accept_limit_deg.clear();
        let (expected, expected_pending, expected_duplicates) =
            legacy_dedup(&sparse, &pending);
        let (actual, actual_pending, actual_duplicates, _) =
            dedup_stage3_rows(sparse, pending.clone()).expect("slow dedup");
        assert_eq!(actual_duplicates, expected_duplicates);
        assert_eq!(actual_pending, expected_pending);
        compare_columns(&actual, &expected);

        // Non-canonical theta NaN must still take the roundtrip-preserving path.
        let mut nan_theta = columns.clone();
        nan_theta.theta[0] = f32::from_bits(0x7fc0_0001);
        let (expected, expected_pending, expected_duplicates) =
            legacy_dedup(&nan_theta, &pending);
        let (actual, actual_pending, actual_duplicates, _) =
            dedup_stage3_rows(nan_theta, pending.clone()).expect("nan dedup");
        assert_eq!(actual_duplicates, expected_duplicates);
        assert_eq!(actual_pending, expected_pending);
        compare_columns(&actual, &expected);

        // Unordered/non-adjacent duplicates use the hash fallback and keep the
        // first physical representative.
        let mut unordered = CandidateColumns::default();
        unordered.push(2, 0, 1, 0.1, 1000.0, 10.0, 1, true, 0);
        unordered.push(1, 0, 1, 0.2, 2000.0, 10.0, 1, true, 0);
        unordered.push(2, 0, 1, 0.3, 3000.0, 10.0, 1, true, 0);
        unordered.fill_ratio = vec![0.1, 0.2, 0.3];
        unordered.accept_limit_deg = vec![-1.0, -1.0, -1.0];
        let dup_pending = vec![0_u32, 1, 2];
        let (expected, expected_pending, expected_duplicates) =
            legacy_dedup(&unordered, &dup_pending);
        let (actual, actual_pending, actual_duplicates, _) =
            dedup_stage3_rows(unordered, dup_pending).expect("unordered dedup");
        assert_eq!(actual_duplicates, 1);
        assert_eq!(actual_duplicates, expected_duplicates);
        assert_eq!(actual_pending, expected_pending);
        compare_columns(&actual, &expected);
        assert_eq!(actual.luminance, vec![1000.0, 2000.0]);
    }

    fn compare_events(first: &EventColumns, second: &EventColumns) {
        assert_eq!(first.detector_index, second.detector_index);
        assert_eq!(first.sequence_index, second.sequence_index);
        assert_eq!(first.time_index, second.time_index);
        assert_eq!(first.severity, second.severity);
        assert_eq!(first.rule_qualified, second.rule_qualified);
        assert_eq!(first.standard_flags, second.standard_flags);
        assert_eq!(first.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.fill_ratio_u16, second.fill_ratio_u16);
        compare_geom_rows(&first.geom, &second.geom);
        assert_eq!(first.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.s2_evidence.len(), second.s2_evidence.len());
        for (left, right) in first.s2_evidence.iter().zip(second.s2_evidence.iter()) {
            assert_eq!(left.luminance.to_bits(), right.luminance.to_bits());
            assert_eq!(left.elevation_deg.to_bits(), right.elevation_deg.to_bits());
            assert_eq!(left.first_face, right.first_face);
            assert_eq!(left.tier, right.tier);
        }
        assert_eq!(first.s2_evidence_available, second.s2_evidence_available);
    }

    #[test]
    fn accept_owned_passthrough_matches_public_accept() {
        let columns = candidate_columns();
        let expected = accept_candidates(&columns, 0.266).expect("public accept");
        assert_eq!(expected.len(), 3, "all rows must pass this fixture");
        let actual = accept_parallel_owned(columns.clone(), 0.266, true)
            .expect("owned pass-through");
        compare_events(&expected, &actual);

        let mut mixed = columns.clone();
        mixed.accept_limit_deg[2] = 0.01;
        let expected = accept_candidates(&mixed, 0.266).expect("public mixed");
        let actual = accept_parallel_owned(mixed.clone(), 0.266, true)
            .expect("owned mixed");
        assert_eq!(actual.len(), 2);
        compare_events(&expected, &actual);

        let mut sparse = columns;
        sparse.geom.clear();
        sparse.receiver_cosine.clear();
        sparse.s2_evidence.clear();
        sparse.s2_evidence_available = false;
        let expected = accept_candidates(&sparse, 0.266).expect("public sparse");
        let actual = accept_parallel_owned(sparse, 0.266, true)
            .expect("owned sparse");
        compare_events(&expected, &actual);

        let empty = CandidateColumns {
            s2_evidence_available: true,
            ..CandidateColumns::default()
        };
        let expected = accept_candidates(&empty, 0.266).expect("public empty");
        let actual = accept_parallel_owned(empty, 0.266, true)
            .expect("owned empty");
        compare_events(&expected, &actual);
        assert!(actual.s2_evidence_available);
    }

    fn paint_fixture() -> (SolveInput<'static>, Vec<GpuCullEvent>, CandidateColumns, Vec<PendingFaceEvent>) {
        // Leaked slices keep the test fixture simple; this is a unit test only.
        let detectors: &'static [CullDetector] = Box::leak(vec![
            CullDetector { position: [0.0, 0.0, 1.0], axis: [0.0, 0.0, -1.0] },
            CullDetector { position: [2.0, 0.0, 1.0], axis: [0.0, 0.0, -1.0] },
        ].into_boxed_slice());
        let triangle_faces: &'static [u32] = Box::leak(vec![0_u32, 1, 2, 3].into_boxed_slice());
        let empty_cull: &'static [CullTriangle] = &[];
        let empty_groups: &'static [CullGroup] = &[];
        let empty_sequences: &'static [Vec<u32>] = &[];
        let empty_group_triangles: &'static [Vec<u32>] = &[];
        let empty_bounds: &'static [[f64; 6]] = &[];
        let empty_map: &'static [u32] = &[];
        let empty_suns: &'static [[f64; 3]] = &[];
        let empty_scalars: &'static [f64] = &[];
        let empty_types: &'static [u8] = &[];
        let empty_normals: &'static [[f64; 3]] = &[];
        let grid: &'static SkyGrid = Box::leak(Box::new(SkyGrid::default()));
        let input = SolveInput {
            detectors,
            groups: empty_groups,
            sequences: empty_sequences,
            group_triangles: empty_group_triangles,
            group_bounds: empty_bounds,
            triangles: empty_cull,
            triangle_groups: empty_map,
            suns: empty_suns,
            illuminances: empty_scalars,
            dni_w_m2: empty_scalars,
            grid,
            eyes: empty_normals,
            target_types: empty_types,
            triangle_faces,
            face_count: 4,
            patch_areas: empty_scalars,
            receiver_normals: empty_normals,
            rough: None,
            catalog: None,
        };
        let options = SolveOptions {
            solar_disk_degrees: 0.266,
            time_step_minutes: 1.0,
            max_distance: 0.0,
            retain_candidates: 0,
            chunk_detectors: 1,
            trace: TraceOptions::default(),
            enable_ggx: false,
            cull_backend: 0,
            vram_budget_mb: 0,
            summary_only: false,
            disk_integration: false,
            fine_facet_mode: 0,
            fine_facet_omega_ratio: 4.0,
            mixed_cull: false,
        };
        let mut events = Vec::new();
        let mut columns = CandidateColumns::default();
        let mut full_pending = Vec::new();
        for (row, (local_detector, faces, angle, limit, severity)) in [
            (0_u32, [0_u32, 1, 0, 0], 0.1_f64, 0.266_f64, 1_u8),
            (1, [2, 3, 0, 0], 0.2, 0.266, 2),
            (0, [1, 0, 0, 0], 0.3, 0.5, 0),
            (1, [3, 0, 0, 0], 0.9, 0.266, 2),
        ].into_iter().enumerate() {
            let mut event = GpuCullEvent::default();
            event.header = [local_detector, 0, 0, 2];
            event.faces = faces;
            events.push(event);
            columns.push(local_detector, 0, 0, angle, 1000.0, 10.0, severity, true, 0);
            columns.accept_limit_deg[row] = limit as f32;
            let mut pending = PendingFaceEvent::default();
            pending.local_detector = local_detector;
            pending.hit_count = 2;
            pending.hit_faces = faces;
            full_pending.push(pending);
        }
        // Keep the options value alive via a helper return? Options is local;
        // this function only returns input/events/columns/full pending.
        let _ = options;
        (input, events, columns, full_pending)
    }

    fn options_for_paint() -> SolveOptions {
        SolveOptions {
            solar_disk_degrees: 0.266,
            time_step_minutes: 1.0,
            max_distance: 0.0,
            retain_candidates: 0,
            chunk_detectors: 1,
            trace: TraceOptions::default(),
            enable_ggx: false,
            cull_backend: 0,
            vram_budget_mb: 0,
            summary_only: false,
            disk_integration: false,
            fine_facet_mode: 0,
            fine_facet_omega_ratio: 4.0,
            mixed_cull: false,
        }
    }

    fn map_cells(map: &SharedFaceMap) -> Vec<u8> {
        map.cells.iter()
            .map(|cell| cell.load(std::sync::atomic::Ordering::Relaxed))
            .collect()
    }

    #[test]
    fn compact_and_full_face_painting_match_for_both_modes() {
        let (input, events, columns, full_pending) = paint_fixture();
        let options = options_for_paint();
        let compact_pending: Vec<u32> = (0..events.len() as u32).collect();
        for face_mode in [FaceMode::PerDetector, FaceMode::Aggregate] {
            let compact_map = SharedFaceMap::new(face_mode.cells(2, 4));
            paint_faces_compact(
                &events, &columns, &compact_pending, &input, &options,
                face_mode, &compact_map, 1,
            );
            let full_map = SharedFaceMap::new(face_mode.cells(2, 4));
            paint_faces_full(
                &columns, &full_pending, &input, &options,
                face_mode, &full_map, None, 1,
            );
            assert_eq!(map_cells(&compact_map), map_cells(&full_map), "{face_mode:?}");
        }
    }

    #[test]
    fn parallel_face_painting_matches_sequential() {
        let (input, events, _columns, _full) = paint_fixture();
        let options = options_for_paint();
        let rows = 200_001_usize;
        let mut columns = CandidateColumns::default();
        for row in 0..rows {
            let source = row % 4;
            let local = events[source].header[0];
            let angle = 0.1_f64 + (source as f64) * 0.1;
            columns.push(local, 0, 0, angle, 1000.0, 10.0,
                (source % 3) as u8, true, 0);
            columns.fill_ratio[row] = 1.0;
            columns.accept_limit_deg[row] = if source == 3 { 0.266 } else { 0.5 };
        }
        let pending: Vec<u32> = (0..rows as u32).map(|row| (row % 4) as u32).collect();
        for face_mode in [FaceMode::PerDetector, FaceMode::Aggregate] {
            let sequential = SharedFaceMap::new(face_mode.cells(2, 4));
            paint_faces_compact(
                &events, &columns, &pending, &input, &options,
                face_mode, &sequential, 1,
            );
            let parallel = SharedFaceMap::new(face_mode.cells(2, 4));
            paint_faces_compact(
                &events, &columns, &pending, &input, &options,
                face_mode, &parallel, 4,
            );
            assert_eq!(map_cells(&sequential), map_cells(&parallel), "{face_mode:?}");
        }
    }
}


#[cfg(test)]
mod sort_parity_tests {
    use super::*;

    fn bits(event: &GpuCullEvent) -> ([u32; 4], [u32; 4], [u32; 4], [u32; 4]) {
        (
            event.header,
            event.path.map(f32::to_bits),
            event.faces,
            event.escape.map(f32::to_bits),
        )
    }

    #[test]
    fn bucketed_parallel_sort_matches_full_reference_order() {
        let buckets = 64_usize;
        let chunk_ids: Vec<usize> = (0..buckets).map(|index| 100 + index * 3).collect();
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut events = Vec::with_capacity(60_000);
        for index in 0..60_000 {
            let random = next();
            let mut event = GpuCullEvent::default();
            let local = (random % buckets as u64) as u32;
            event.header = [
                local,
                ((random >> 8) % 37) as u32,
                ((random >> 16) % 3) as u32,
                ((random >> 24) % 4) as u32,
            ];
            // Include repeated keys and varied bit patterns in the tie-break.
            event.path = [
                ((random >> 32) & 0x3f) as f32 * 0.25,
                (((random >> 40) & 0x7) as f32) * 0.125,
                0.0,
                0.0,
            ];
            event.escape = [
                ((random >> 48) & 0xf) as f32 * 0.1,
                ((index % 11) as f32) * 0.05,
                ((index % 7) as f32) * 0.2,
                0.0,
            ];
            event.faces = [
                ((random & 3) as u32),
                (((random >> 2) & 3) as u32),
                0,
                0,
            ];
            events.push(event);
        }
        let mut expected = events.clone();
        expected.sort_unstable_by(|first, second| {
            compare_gpu_cull_events(first, second, &chunk_ids)
        });
        sort_gpu_cull_events_bucketed(&mut events, buckets, 8);
        assert_eq!(events.len(), expected.len());
        for (index, (actual, wanted)) in events.iter().zip(expected.iter()).enumerate() {
            assert_eq!(bits(actual), bits(wanted), "row {index}");
        }
    }
}


#[cfg(test)]
mod merge_parity_tests {
    use super::*;

    fn same_event_columns(first: &EventColumns, second: &EventColumns) {
        assert_eq!(first.detector_index, second.detector_index);
        assert_eq!(first.sequence_index, second.sequence_index);
        assert_eq!(first.time_index, second.time_index);
        assert_eq!(first.severity, second.severity);
        assert_eq!(first.rule_qualified, second.rule_qualified);
        assert_eq!(first.standard_flags, second.standard_flags);
        assert_eq!(first.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.fill_ratio_u16, second.fill_ratio_u16);
        assert_eq!(first.geom.len(), second.geom.len());
        for (left, right) in first.geom.iter().zip(second.geom.iter()) {
            assert_eq!(left.first_hit_dist_m.to_bits(), right.first_hit_dist_m.to_bits());
            assert_eq!(left.theta_elev_deg.to_bits(), right.theta_elev_deg.to_bits());
            assert_eq!(left.theta_sun_deg.to_bits(), right.theta_sun_deg.to_bits());
            assert_eq!(left.omega_patch_sr.to_bits(), right.omega_patch_sr.to_bits());
            assert_eq!(left.fill_ratio.to_bits(), right.fill_ratio.to_bits());
            assert_eq!(left.horizontal_deg.to_bits(), right.horizontal_deg.to_bits());
            assert_eq!(left.group_and_bounce, right.group_and_bounce);
        }
        assert_eq!(first.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.s2_evidence.len(), second.s2_evidence.len());
        for (left, right) in first.s2_evidence.iter().zip(second.s2_evidence.iter()) {
            assert_eq!(left.luminance.to_bits(), right.luminance.to_bits());
            assert_eq!(left.elevation_deg.to_bits(), right.elevation_deg.to_bits());
            assert_eq!(left.first_face, right.first_face);
            assert_eq!(left.tier, right.tier);
        }
        assert_eq!(first.s2_evidence_available, second.s2_evidence_available);
    }

    #[test]
    fn parallel_event_merge_preserves_chunk_order_and_bits() {
        let rows_per_chunk = 14_007_usize;
        let mut chunks = Vec::new();
        for chunk_index in 0..4_usize {
            let mut events = EventColumns::default();
            events.s2_evidence_available = true;
            for row in 0..rows_per_chunk {
                let value = (chunk_index * rows_per_chunk + row) as u32;
                events.push_with_standard(
                    (value % 7), (value % 3), value,
                    (value % 3) as u8, value % 2 == 0,
                    (value as f32) * 0.25, (value as f32) * 0.5, 0.5, (value % 4) as u8,
                );
                events.geom.push(flare_core::event_geom_meta(
                    [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0],
                    value as f64, None, None, 1, 0.001,
                ));
                events.receiver_cosine.push((value as f32) * 0.0001);
                events.s2_evidence.push(S2EventEvidence::new_with_elevation(
                    value as f64 * 0.1, value, 15.0,
                ));
            }
            chunks.push(events);
        }
        let mut expected = EventColumns::default();
        expected.s2_evidence_available = true;
        for chunk in chunks.iter_mut() {
            expected.append(chunk);
        }
        // Rebuild the chunks for the parallel merge after the reference copy.
        let mut merge_chunks = Vec::new();
        for chunk_index in 0..4_usize {
            let mut events = EventColumns::default();
            events.s2_evidence_available = true;
            for row in 0..rows_per_chunk {
                let value = (chunk_index * rows_per_chunk + row) as u32;
                events.push_with_standard(
                    (value % 7), (value % 3), value,
                    (value % 3) as u8, value % 2 == 0,
                    (value as f32) * 0.25, (value as f32) * 0.5, 0.5, (value % 4) as u8,
                );
                events.geom.push(flare_core::event_geom_meta(
                    [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0],
                    value as f64, None, None, 1, 0.001,
                ));
                events.receiver_cosine.push((value as f32) * 0.0001);
                events.s2_evidence.push(S2EventEvidence::new_with_elevation(
                    value as f64 * 0.1, value, 15.0,
                ));
            }
            merge_chunks.push(events);
        }
        let merged = merge_event_chunks(merge_chunks);
        same_event_columns(&expected, &merged);
    }
}


#[cfg(test)]
mod gpu_split_tests {
    use super::{
        gpu_overflow_error, gpu_range_limits_exceeded_values, split_sequence_range,
        split_time_range, split_triangle_range, GpuCullOutput, GpuWorkRange, SolveInput,
    };
    use flare_core::{CullGroup, SkyGrid};

    fn dummy_input<'a>(
        groups: &'a [CullGroup],
        sequences: &'a [Vec<u32>],
        group_triangles: &'a [Vec<u32>],
        grid: &'a SkyGrid,
    ) -> SolveInput<'a> {
        SolveInput {
            detectors: &[],
            groups,
            sequences,
            group_triangles,
            group_bounds: &[],
            triangles: &[],
            triangle_groups: &[],
            suns: &[],
            illuminances: &[],
            dni_w_m2: &[],
            grid,
            eyes: &[],
            target_types: &[],
            triangle_faces: &[],
            face_count: 0,
            patch_areas: &[],
            receiver_normals: &[],
            rough: None,
            catalog: None,
        }
    }

    fn base_range() -> GpuWorkRange {
        GpuWorkRange {
            det_start: 0,
            det_end: 1,
            seq_start: 0,
            seq_end: 1,
            tri_start: 0,
            tri_limit: u32::MAX,
            time_start: 0,
            time_end: 9,
        }
    }

    #[test]
    fn split_ranges_partition_without_gaps_or_duplicates() {
        // Sequence split: 0..2 -> 0..1 and 1..2, preserving time/triangle.
        let mut range = base_range();
        range.seq_end = 2;
        range.tri_start = 3;
        range.tri_limit = 2;
        let (lower, upper) = split_sequence_range(range).expect("sequence split");
        assert_eq!((lower.seq_start, lower.seq_end), (0, 1));
        assert_eq!((upper.seq_start, upper.seq_end), (1, 2));
        // Sequence splits restart the per-sequence triangle range.
        assert_eq!(lower.tri_start, 0);
        assert_eq!(lower.tri_limit, u32::MAX);
        assert_eq!((lower.time_start, lower.time_end), (0, 9));
        assert_eq!((upper.time_start, upper.time_end), (0, 9));

        // First-group triangle split: 5 triangles -> singleton leaves 0..4.
        let groups = vec![CullGroup { normal: [0.0, 0.0, 1.0], point: [0.0, 0.0, 0.0] }];
        let sequences = vec![vec![0_u32]];
        let group_triangles = vec![vec![0_u32, 1, 2, 3, 4]];
        let grid = SkyGrid::default();
        let input = dummy_input(&groups, &sequences, &group_triangles, &grid);
        let mut stack = vec![base_range()];
        let mut leaves = Vec::new();
        while let Some(item) = stack.pop() {
            if let Some((lower, upper)) = split_triangle_range(item, &input) {
                stack.push(upper);
                stack.push(lower);
            } else {
                leaves.push(item);
            }
        }
        let triangles: Vec<u32> = leaves
            .iter()
            .map(|leaf| {
                assert_eq!(leaf.tri_limit, 1);
                leaf.tri_start
            })
            .collect();
        assert_eq!(triangles, vec![0, 1, 2, 3, 4]);

        // Time split: each triangle leaf partitions CSR 0..9 into 9 positions.
        let mut time_stack = vec![base_range()];
        let mut positions = Vec::new();
        while let Some(item) = time_stack.pop() {
            if let Some((lower, upper)) = split_time_range(item) {
                time_stack.push(upper);
                time_stack.push(lower);
            } else {
                assert_eq!(item.time_end, item.time_start + 1);
                positions.push(item.time_start);
            }
        }
        positions.sort_unstable();
        assert_eq!(positions, (0..9).collect::<Vec<u32>>());
        assert!(split_time_range(GpuWorkRange { time_start: 4, time_end: 5, ..base_range() }).is_none());
    }

    #[test]
    fn gpu_range_limit_math_checks_dispatch_and_overshoot() {
        // Review §5.1: 64 detectors x 8,866 sequences and 21,479 sequences
        // both fit the dynamic reserve under the real device X limit.
        let max = u32::MAX;
        assert!(!gpu_range_limits_exceeded_values(max, false, 4145, 64, 8_866));
        assert!(!gpu_range_limits_exceeded_values(max, false, 4145, 64, 21_479));
        // 64 x 16,384 overshoot is exactly the old 64 Mi reserve; dynamic cap
        // still fits without a split.
        assert!(!gpu_range_limits_exceeded_values(max, false, 0, 64, 16_384));
        // Device X workgroup bound: 64,001 threads -> 1,001 groups.
        assert!(gpu_range_limits_exceeded_values(1_000, false, 0, 1, 64_001));
        assert!(!gpu_range_limits_exceeded_values(1_001, false, 0, 1, 64_001));
        // C2 thread count D*S*B: 1 * 20,000 * 4,145 = 82.9M threads,
        // 64x overshoot exceeds u32::MAX and must split.
        assert!(gpu_range_limits_exceeded_values(max, true, 4145, 1, 20_000));
        // Legacy D*S for the same range is only 20,000 threads.
        assert!(!gpu_range_limits_exceeded_values(max, false, 4145, 1, 20_000));
        // Checked multiplication cannot hide an overflow.
        assert!(gpu_range_limits_exceeded_values(
            max, false, 0, usize::MAX, 2
        ));
    }

    #[test]
    fn overflow_error_names_detector_sequence_time_triangle_and_budgets() {
        let groups = vec![CullGroup { normal: [0.0, 0.0, 1.0], point: [0.0, 0.0, 0.0] }];
        let sequences = vec![vec![4_u32]];
        let group_triangles = vec![vec![0_u32, 1]];
        let grid = SkyGrid::default();
        let input = dummy_input(&groups, &sequences, &group_triangles, &grid);
        let range = GpuWorkRange {
            det_start: 0,
            det_end: 1,
            seq_start: 2,
            seq_end: 3,
            tri_start: 1,
            tri_limit: 1,
            time_start: 5,
            time_end: 9,
        };
        let output = GpuCullOutput {
            events: Vec::new(),
            item_count: 10,
            item_attempts: 12,
            times_count: 20,
            time_attempts: 24,
            trace_candidates: 0,
            ray_queries: 0,
            out_count: 8,
            item_overflow: false,
            times_overflow: false,
            out_overflow: true,
            pair_budget_overflow: true,
            chain_seconds: 0.0,
            stage1_gpu_seconds: 0.0,
            prep_gpu_seconds: 0.0,
            stage2_gpu_seconds: 0.0,
            readback_seconds: 0.0,
            c2_active: false,
            c2_blocks_tested: 0,
            mixed_pairs: [0; 2],
            diagnostic: [0; 5],
            item_cap: 100,
            times_cap: 200,
            out_cap: 300,
            pair_times_budget: 400,
        };
        let message = gpu_overflow_error(&[7], range, &input, &output).to_string();
        for needle in [
            "detector 7",
            "sequence 2..3",
            "time 5..9",
            "first_group 4",
            "triangle_start 1 triangle_limit 1",
            "pair_budget=true",
            "caps item=100 times=200 out=300 pair_budget=400",
        ] {
            assert!(message.contains(needle), "missing {needle}: {message}");
        }
    }
}
