//! 1.5.0 GPU fused cull: static upload plus the per-chunk submission chain.
//!
//! The chain is Stage 1 (`gpu_cull_worklist.comp`, conservative sky-grid
//! candidate compaction) -> `gpu_prep_indirect.comp` (indirect dispatch count)
//! -> Stage 2 (`gpu_fused_cull_trace.comp`, indirect ray query). All three
//! records go into one command buffer and one fence wait, followed by a
//! count-bounded copy of the accepted events. A worklist or event overflow is
//! reported to the caller, which halves the detector chunk and retries:
//! nothing is ever truncated.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use bytemuck::{Pod, Zeroable};

use flare_core::{CullDetector, CullGroup, CullTriangle, Error, Result, SkyGrid, TraceOptions};

use crate::runtime::{backend, validate_dispatch_groups, Buffer, Context, Pipeline};

/// The fused cull runs at most this many detectors per chunk: it bounds the
/// per-chunk event buffer (40k events/detector on T3 -> 2.56M < 2.66M cap).
pub const GPU_CHUNK_DETECTORS: usize = 64;
/// 1.6.0: the two stream pools are derived from one VRAM budget instead of
/// hard-coded limits, so `vram_budget_mb_` and the auto tier agree.
///
/// `times_cap` is a counter ceiling (no times buffer is allocated). It must
/// hold one legacy detector's candidate slots without reaching the u32 wrap
/// point. London City 4B faceted scenes need ~1.07 B slots for one dense
/// detector, above the old 1 Gi ceiling; use the largest safe ceiling,
/// leaving 64 Mi (more than the worst in-flight overshoot of 64 detectors x
/// 8866 sequences x 64 slots) below 2^32.
pub const GPU_TIMES_CAP_DEFAULT: u32 = u32::MAX - 64 * 1024 * 1024;
const GPU_WORKLIST_CAP_LIMIT: u32 = 128 * 1024 * 1024;
const GPU_TIMES_CAP_LIMIT: u32 = u32::MAX - 64 * 1024 * 1024;
const GPU_OUT_CAP_LIMIT: u32 = 6 * 1024 * 1024;

/// One VRAM budget split into the two stream pools (REVIEW_42 §3 / SPEC 1.6.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuPoolCaps {
    /// Effective budget after the auto tier or the user clamp.
    pub budget_mb: u32,
    pub worklist_cap: u32,
    pub out_cap: u32,
}

/// Auto tier when `vram_budget_mb == 0`: < 6 GB -> 512 MB, 6-10 GB -> 1024 MB,
/// >= 10 GB -> 4096 MB. The 1.8.0 4B pressure run found one detector needing
/// ~91 M worklist tiles (1.46 GB); the old 1.5 GB tier could not hold it, and
/// a 4 GB tier gives the 50 % worklist pool a 2 GB / 128 M-tile ceiling.
pub fn auto_vram_tier_mb(device_local_mb: u64) -> u32 {
    if device_local_mb < 6 * 1024 {
        512
    } else if device_local_mb < 10 * 1024 {
        1024
    } else {
        4096
    }
}

/// Split one budget (REVIEW_44 §1, 1.8.0 rebalance): 50 % worklist
/// (16 B/tile), 25 % event block (64 B/event, staging included), 25 %
/// scene/TLAS/control. The 1.8.0 city-scale summary runs hit ~91 M worklist
/// items on one dense detector; 50 % of the automatic 4 GB tier is 2 GB
/// (128 M tiles), while the event pool keeps its 6 M-event ceiling.
/// A user budget is clamped to `[256 MB, min(4096 MB, 60 % of DEVICE_LOCAL)]`.
const C2_BOUNDS_MIN_MB: u64 = 32;
const C2_BOUNDS_AUTO_MAX_MB: u64 = 512;
const C2_BOUNDS_OVERRIDE_MAX_MB: u64 = 1024;
const C2_BOUNDS_FRACTION_PERCENT: u64 = 10;
const C2_BOUNDS_MIN_OVERRIDE_MB: u64 = 1;

/// Scheme C2 direction-bound table capacity in `vec4` entries (16 B each).
/// The automatic allowance is 10 % of the effective GPU pool budget clamped
/// to [32 MB, 512 MB]; `FLARE_C2_BOUNDS_MB=<MB>` overrides it in MB, clamped
/// to [1 MB, min(1024 MB, device_local / 4, effective_budget / 2)] so an
/// explicit request cannot starve the worklist/event pools.
pub fn compute_c2_bounds_cap_entries(device_local_mb: u64, user_budget_mb: u32) -> usize {
    let override_mb = std::env::var("FLARE_C2_BOUNDS_MB")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0);
    compute_c2_bounds_cap_entries_for(device_local_mb, user_budget_mb, override_mb)
}

fn compute_c2_bounds_cap_entries_for(
    device_local_mb: u64,
    user_budget_mb: u32,
    override_mb: Option<u64>,
) -> usize {
    let pool = compute_gpu_pool_caps(device_local_mb, user_budget_mb);
    let budget_mb = u64::from(pool.budget_mb);
    let auto_mb = (budget_mb * C2_BOUNDS_FRACTION_PERCENT / 100)
        .clamp(C2_BOUNDS_MIN_MB, C2_BOUNDS_AUTO_MAX_MB);
    let cap_mb = match override_mb {
        Some(value) => {
            let max_mb = C2_BOUNDS_OVERRIDE_MAX_MB
                .min(device_local_mb / 4)
                .min(budget_mb / 2)
                .max(C2_BOUNDS_MIN_MB);
            value.clamp(C2_BOUNDS_MIN_OVERRIDE_MB, max_mb)
        }
        None => auto_mb,
    };
    ((cap_mb * 1024 * 1024) / 16) as usize
}

pub fn compute_gpu_pool_caps(device_local_mb: u64, user_budget_mb: u32) -> GpuPoolCaps {
    let ceiling = ((device_local_mb * 60 / 100).min(4096)).max(256) as u32;
    let budget_mb = if user_budget_mb == 0 {
        auto_vram_tier_mb(device_local_mb)
    } else {
        user_budget_mb.clamp(256, ceiling)
    };
    let bytes = u64::from(budget_mb) * 1024 * 1024;
    // 50 % worklist, 25 % event block, 25 % scene / rough pool / TLAS. The
    // 1.8.0 4B pressure run needs ~91 M items for one detector; the automatic
    // 4 GB tier yields the full 128 M-tile ceiling.
    let worklist_bytes = bytes * 50 / 100;
    let event_bytes = bytes * 25 / 100;
    let mut worklist = (worklist_bytes / 16) as u32;
    worklist = worklist.clamp(1 << 20, GPU_WORKLIST_CAP_LIMIT);
    worklist = (worklist / (256 * 1024)) * (256 * 1024);
    let out = ((event_bytes / 64) as u32).clamp(256 * 1024, GPU_OUT_CAP_LIMIT);
    GpuPoolCaps { budget_mb, worklist_cap: worklist, out_cap: out }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct GpuCullEvent {
    /// detector_local, time_index, sequence_index, hit_count.
    pub header: [u32; 4],
    /// first_hit_distance, throughput, 0, 0.
    pub path: [f32; 4],
    /// hit faces 0..3.
    pub faces: [u32; 4],
    /// escape direction xyz, 0.
    pub escape: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct WorklistUniforms {
    detector_count: u32,
    sequence_count: u32,
    azimuth_cells: u32,
    altitude_cells: u32,
    item_cap: u32,
    times_cap: u32,
    bary_epsilon: f32,
    diagnostic: u32,
    near_zero: f32,
    denom_epsilon: f32,
    pair_times_budget: u32,
    block_count: u32,
    c2_margin: f32,
    sequence_start: u32,
    triangle_start: u32,
    triangle_limit: u32,
    rect_mode: u32,
    fine_mode: u32,
    fine_ratio: f32,
    solar_disk_radians: f32,
    time_start: u32,
    time_end: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct PrepUniforms {
    item_cap: u32,
    max_groups_x: u32,
    max_groups_y: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TraceUniforms {
    face_stride: u32,
    max_bounces: u32,
    active_mask: u32,
    out_cap: u32,
    min_throughput: f32,
    epsilon: f32,
    disk_radians: f32,
    bary_epsilon: f32,
    denominator_epsilon: f32,
    /// 1.9.0: 0 = 1.8.0 centroid-only window; otherwise unmerged triangles use
    /// the `2 beta + 1e-4 rad` wide-in window (Stage 3 decides the fill).
    fine_mode: u32,
    /// 1.9.0 automatic fine-facet cutoff, `Omega <= fine_ratio * Omega_sun`.
    fine_ratio: f32,
}

/// Per-solve scene inputs the fused cull keeps resident on the device.
pub struct GpuCullStatic<'a> {
    pub suns: &'a [[f64; 3]],
    pub illuminances: &'a [f64],
    pub groups: &'a [CullGroup],
    pub sequences: &'a [Vec<u32>],
    pub group_triangles: &'a [Vec<u32>],
    pub triangles: &'a [CullTriangle],
    pub grid: &'a SkyGrid,
    pub bary_epsilon: f32,
    /// 1.6.0: 0 = auto tier from DEVICE_LOCAL, otherwise the user budget in MB.
    pub vram_budget_mb: u32,
    /// True when SceneData.triangle_faces is the identity map (production
    /// FFI). Scheme C2 requires this for exact legacy face-matching semantics.
    pub triangle_faces_identity: bool,
    /// False when any (detector, sequence) can have its mapped spherical
    /// triangle contain the zenith; the legacy Stage 1 rectangle can miss the
    /// interior maximum there, so C2 stays on the legacy path to preserve the
    /// historical event set.
    pub c2_zenith_safe: bool,
    /// Per-solve request from the Solver Settings toggle. The environment
    /// variable remains the explicit diagnostic override (see
    /// `mixed_cull_active`).
    pub mixed_cull: bool,
}

pub struct GpuCullBuffers {
    suns: Buffer,
    sky_offsets: Buffer,
    sky_times: Buffer,
    group_bounds: Buffer,
    group_planes: Buffer,
    sequence_meta: Buffer,
    sequence_steps: Buffer,
    group_triangle_offsets: Buffer,
    group_triangle_indices: Buffer,
    triangles: Buffer,
    /// 1.9.0: 1 for an unmerged (one-triangle) plane group, 0 for a merged
    /// planar patch. Stage 2 only widens the solar-disk window for these.
    fine_flags: Buffer,
    detectors: Buffer,
    worklist: Buffer,
    out_events: Buffer,
    control: Buffer,
    debug_rects: Buffer,
    c2_blocks: Buffer,
    c2_block_bounds: Buffer,
    mixed: Option<(Buffer, u32)>,
    load_prefix: Option<Buffer>,
    largest_group: u32,
    pub(crate) block_count: u32,
    pub(crate) c2_eligible: bool,
    detector_capacity: usize,
    item_cap: u32,
    times_cap: u32,
    out_cap: u32,
    pool: GpuPoolCaps,
    sequence_count: u32,
    azimuth_cells: u32,
    altitude_cells: u32,
    bary_epsilon: f32,
    pub(crate) max_groups_x: u32,
    max_groups_y: u32,
    rect_mode: u32,
    sky_time_count: u32,
}

/// Active sub-range for one fused-cull submission. Sequence and triangle
/// indexes are GLOBAL; the host never renumbers sequences or groups when a
/// detector is split on overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuCullRange {
    pub sequence_start: u32,
    pub sequence_count: u32,
    /// Offset into each sequence's first-group triangle list (Legacy only).
    pub triangle_start: u32,
    /// Number of first-group triangles; `u32::MAX` means all remaining.
    pub triangle_limit: u32,
    /// Half-open range of global `sky_times` CSR positions. Worklist tiles are
    /// clipped to this range; `u32::MAX` end means the whole catalog.
    pub time_start: u32,
    pub time_end: u32,
}

impl GpuCullRange {
    pub fn all(sequence_count: u32) -> Self {
        Self {
            sequence_start: 0,
            sequence_count,
            triangle_start: 0,
            triangle_limit: u32::MAX,
            time_start: 0,
            time_end: u32::MAX,
        }
    }
}

pub struct GpuCullOutput {
    pub events: Vec<GpuCullEvent>,
    /// Accepted worklist items (within `item_cap`).
    pub item_count: u32,
    /// All item emission attempts up to the overflow stop; kept separate
    /// from `item_count` for overflow diagnostics.
    pub item_attempts: u64,
    /// Accepted lane slots across emitted worklist items (within `times_cap`).
    pub times_count: u32,
    /// All lane-slot emission attempts before `times_cap` rejection.
    pub time_attempts: u64,
    /// Stage 2 lanes that passed the cheap filters and entered tracing.
    pub trace_candidates: u64,
    /// Ray-query initializations actually issued by Stage 2 (all bounces).
    pub ray_queries: u64,
    pub out_count: u32,
    pub item_overflow: bool,
    pub times_overflow: bool,
    pub out_overflow: bool,
    /// A single (detector, sequence) invocation exceeded the per-pair time
    /// budget (guards near-coplanar full-sky degeneracy).
    pub pair_budget_overflow: bool,
    /// Whole Stage 1 + prep + Stage 2 submission, including the fence wait.
    pub chain_seconds: f64,
    /// GPU timestamp deltas for Stage 1, prep and Stage 2 (0 when the queue
    /// does not expose timestamps).
    pub stage1_gpu_seconds: f64,
    pub prep_gpu_seconds: f64,
    pub stage2_gpu_seconds: f64,
    /// Control read plus the count-bounded event copy.
    pub readback_seconds: f64,
    /// Scheme C2 group-level Stage 1 ran for this chunk.
    pub c2_active: bool,
    /// (detector, sequence, block) tests dispatched by C2 Stage 1.
    pub c2_blocks_tested: u64,
    pub mixed_pairs: [u32; 2],
    /// `FLARE_GPU_DIAG=1`: triangles visited, compacted tile count, then three
    /// reserved zeros. The shader does not write denominator/signed/Moller counters.
    pub diagnostic: [u32; 5],
    /// Effective capacities used by this submission (for explicit overflow
    /// errors; the counters above are per call).
    pub item_cap: u32,
    pub times_cap: u32,
    pub out_cap: u32,
    pub pair_times_budget: u32,
}

impl GpuCullBuffers {
    /// Effective pools after the budget/tier/env resolution (report input).
    pub fn pool(&self) -> GpuPoolCaps {
        self.pool
    }
}

impl GpuCullOutput {
    pub fn overflow(&self) -> bool {
        self.item_overflow || self.times_overflow || self.out_overflow
            || self.pair_budget_overflow
    }
}

fn env_positive_u32(name: &str) -> Option<u32> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|value| *value > 0)
}

/// Read an optional positive environment cap and clamp BOTH an explicit value
/// and the computed default to `limit`. Clamping only the parsed value let a
/// configured `FLARE_GPU_WL_CAP` derive a times default above
/// `GPU_TIMES_CAP_LIMIT` (the review's default-branch bypass).
fn env_cap(name: &str, default: u32, limit: u32) -> u32 {
    env_positive_u32(name)
        .unwrap_or(default)
        .min(limit)
}

/// Effective `(worklist_cap, times_cap, out_cap)`. The environment overrides
/// stay the highest priority (overflow tests and diagnostics), then the user
/// budget, then the device auto tier.
pub fn caps(device_local_mb: u64, user_budget_mb: u32) -> (u32, u32, u32, GpuPoolCaps) {
    let pool = compute_gpu_pool_caps(device_local_mb, user_budget_mb);
    let item_override = env_positive_u32("FLARE_GPU_WL_CAP");
    let item_cap = item_override
        .unwrap_or(pool.worklist_cap)
        .min(GPU_WORKLIST_CAP_LIMIT);
    let default_times = if item_override.is_some() {
        item_cap.saturating_mul(64)
    } else {
        GPU_TIMES_CAP_DEFAULT
    };
    let times_cap = env_cap("FLARE_GPU_TIMES_CAP", default_times, GPU_TIMES_CAP_LIMIT);
    let out_cap = env_cap("FLARE_GPU_OUT_CAP", pool.out_cap, GPU_OUT_CAP_LIMIT);
    (item_cap, times_cap, out_cap, pool)
}

const C2_DIRECTION_MARGIN: f32 = 1.0e-4;
const C2_AABB_MARGIN: f32 = 1.0e-4;

const GPU_WORKLIST_TRIANGLE_LIMIT: usize = 1 << 25;

/// Force-Legacy environment switch. `FLARE_GPU_CULL_ALGO=legacy` selects the
/// legacy worklist/rectangle implementation (rect_mode is independent).
pub(crate) fn force_legacy_cull() -> bool {
    let algorithm = std::env::var("FLARE_GPU_CULL_ALGO")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(algorithm.as_str(), "legacy" | "old" | "0" | "false" | "off")
}

/// Effective mixed-cull request: an explicit environment value overrides the
/// per-solve Settings toggle for diagnostics/regression runs:
/// legacy/old/0/false/off/c2 disable mixed; mixed enables it; empty/auto or an
/// unrecognised value follows `requested`.
pub fn mixed_cull_active(requested: bool) -> bool {
    let algorithm = std::env::var("FLARE_GPU_CULL_ALGO")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match algorithm.as_str() {
        "mixed" => true,
        "legacy" | "old" | "0" | "false" | "off" | "c2" => false,
        _ => requested,
    }
}

/// Exact C2 dispatch decision shared by the submission and the host preflight.
pub(crate) fn c2_selected(
    force_legacy: bool,
    c2_eligible: bool,
    block_count: u32,
    max_groups_x: u32,
    detector_count: usize,
    sequence_count: u32,
    fine_mode: u32,
) -> bool {
    if force_legacy || !c2_eligible || fine_mode == 0
        || detector_count == 0 || sequence_count == 0 || block_count == 0 {
        return false;
    }
    let Some(threads) = (detector_count as u64)
        .checked_mul(u64::from(sequence_count))
        .and_then(|value| value.checked_mul(u64::from(block_count)))
    else {
        return false;
    };
    threads > 0
        && threads <= u64::from(u32::MAX) / 64
        && threads.div_ceil(64) <= u64::from(max_groups_x.max(1))
}

/// Dynamic times-counter reserve (review §5.1): `cap + 64*threads <= u32::MAX`
/// so a thread's single rejected tile can never wrap the atomic counter.
fn effective_times_cap(requested: u32, counter_threads: u64) -> Result<u32> {
    let overshoot = counter_threads
        .checked_mul(64)
        .ok_or_else(|| backend("gpu cull times counter reserve overflow"))?;
    let hard_limit = u64::from(u32::MAX);
    if overshoot >= hard_limit {
        return Err(Error::invalid(
            "gpu_cull_times_counter",
            "active thread count is too large for the u32 times counter",
        ));
    }
    let effective = requested
        .min((hard_limit - overshoot).min(u64::from(u32::MAX)) as u32);
    if effective == 0 {
        return Err(Error::invalid(
            "gpu_cull_times_counter",
            "no safe times counter capacity remains for this range",
        ));
    }
    Ok(effective)
}

fn validate_packed_triangle_count(count: usize) -> Result<()> {
    if count > GPU_WORKLIST_TRIANGLE_LIMIT {
        return Err(Error::invalid(
            "triangles",
            format!(
                "GPU worklist packs triangle indices into 25 bits; {count} triangles exceeds the {}-triangle capacity",
                GPU_WORKLIST_TRIANGLE_LIMIT
            ),
        ));
    }
    Ok(())
}

pub fn prepare(context: &Arc<Context>, input: &GpuCullStatic<'_>) -> Result<GpuCullBuffers> {
    validate_packed_triangle_count(input.triangles.len())?;
    if input.group_triangles.len() < input.groups.len() {
        return Err(Error::shape(
            "group_triangles",
            "one triangle list per plane group is required for the GPU cull",
        ));
    }
    for (group, triangles) in input.group_triangles.iter().enumerate() {
        if let Some(invalid) = triangles.iter().find(|index| **index as usize >= input.triangles.len()) {
            return Err(Error::invalid(
                "group_triangles",
                format!("triangle {invalid} in group {group} is outside {} triangles", input.triangles.len()),
            ));
        }
    }
    for (sequence_index, sequence) in input.sequences.iter().enumerate() {
        if let Some(invalid) = sequence.iter().find(|group| **group as usize >= input.groups.len()) {
            return Err(Error::invalid(
                "sequences",
                format!("group {invalid} in sequence {sequence_index} is outside {} groups", input.groups.len()),
            ));
        }
    }
    let mut sun_values: Vec<[f32; 4]> = Vec::with_capacity(input.suns.len());
    for (index, sun) in input.suns.iter().enumerate() {
        let illuminance = input.illuminances.get(index).copied().unwrap_or(0.0);
        sun_values.push([sun[0] as f32, sun[1] as f32, sun[2] as f32, illuminance as f32]);
    }
    // The AABB is derived from the group's own triangles, so every caller gets
    // the same exact hemisphere pre-rejection without supplying bounds. An
    // empty group writes an inverted box; the shader reads that as "keep".
    let mut bounds_values: Vec<[f32; 4]> = Vec::with_capacity(input.groups.len() * 2);
    for group in 0..input.groups.len() {
        let mut minimum = [f32::INFINITY; 3];
        let mut maximum = [f32::NEG_INFINITY; 3];
        for triangle in &input.group_triangles[group] {
            let triangle = &input.triangles[*triangle as usize];
            for point in [triangle.a, triangle.b, triangle.c] {
                for axis in 0..3 {
                    minimum[axis] = minimum[axis].min(point[axis] as f32);
                    maximum[axis] = maximum[axis].max(point[axis] as f32);
                }
            }
        }
        bounds_values.push([minimum[0], minimum[1], minimum[2], 0.0]);
        bounds_values.push([maximum[0], maximum[1], maximum[2], 0.0]);
    }
    let mut plane_values: Vec<[f32; 4]> = Vec::with_capacity(input.groups.len() * 2);
    for group in input.groups {
        plane_values.push([
            group.point[0] as f32,
            group.point[1] as f32,
            group.point[2] as f32,
            0.0,
        ]);
        plane_values.push([
            group.normal[0] as f32,
            group.normal[1] as f32,
            group.normal[2] as f32,
            0.0,
        ]);
    }
    let mut meta_values: Vec<[u32; 4]> = Vec::with_capacity(input.sequences.len());
    let mut step_values: Vec<[f32; 4]> = Vec::new();
    for sequence in input.sequences {
        meta_values.push([
            step_values.len() as u32,
            sequence.len() as u32,
            sequence.first().copied().unwrap_or(0),
            0,
        ]);
        for group in sequence {
            let plane = &input.groups[*group as usize];
            step_values.push([
                plane.normal[0] as f32,
                plane.normal[1] as f32,
                plane.normal[2] as f32,
                f32::from_bits(*group),
            ]);
        }
    }
    let mut triangle_offset_values: Vec<u32> = Vec::with_capacity(input.group_triangles.len() + 1);
    let mut triangle_index_values: Vec<u32> = Vec::new();
    triangle_offset_values.push(0);
    for triangles in input.group_triangles {
        triangle_index_values.extend_from_slice(triangles);
        triangle_offset_values.push(triangle_index_values.len() as u32);
    }
    let mut triangle_values: Vec<[f32; 4]> = Vec::with_capacity(input.triangles.len() * 3);
    for triangle in input.triangles {
        for point in [triangle.a, triangle.b, triangle.c] {
            triangle_values.push([point[0] as f32, point[1] as f32, point[2] as f32, 0.0]);
        }
    }
    // 1.9.0: a triangle whose group holds exactly one triangle was never
    // coplanar-merged, so its single facet can be widened by its own `2 beta`
    // bound in Stage 2. Keyed by triangle index to match Stage 3's
    // `triangle_groups[first]` lookup exactly.
    let mut fine_flag_values: Vec<u32> = vec![0; input.triangles.len()];
    for triangles in input.group_triangles {
        if triangles.len() == 1 {
            if let Some(&first) = triangles.first() {
                if let Some(slot) = fine_flag_values.get_mut(first as usize) {
                    *slot = 1;
                }
            }
        }
    }
    // Scheme C2: partition each sky-grid row's contiguous CSR slice into
    // blocks of at most 64 times and precompute the reflected-direction
    // component interval per (sequence, block). The CSR assigns every solar
    // sample to exactly one cell, so the blocks partition the whole catalog.
    let mut device_local = 0_u64;
    for index in 0..context.memory.memory_heap_count as usize {
        let heap = context.memory.memory_heaps[index];
        if heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
            device_local += heap.size;
        }
    }
    let device_local_mb = device_local / (1024 * 1024);
    let c2_bounds_cap_entries =
        compute_c2_bounds_cap_entries(device_local_mb, input.vram_budget_mb);
    let azimuth_cells = input.grid.azimuth_cells as usize;
    let altitude_cells = input.grid.altitude_cells as usize;
    let mut c2_blocks: Vec<[u32; 2]> = Vec::new();
    let mut grid_healthy = azimuth_cells > 0
        && altitude_cells > 0
        && input.grid.cell_start.len() >= azimuth_cells * altitude_cells + 1
        && input.grid.cell_times.len() <= u32::MAX as usize;
    if grid_healthy {
        for row in 0..altitude_cells {
            let start = input.grid.cell_start[row * azimuth_cells] as usize;
            let end = input.grid.cell_start[(row + 1) * azimuth_cells] as usize;
            if start > end || end > input.grid.cell_times.len() {
                grid_healthy = false;
                break;
            }
            let mut position = start;
            while position < end {
                let count = (end - position).min(64);
                c2_blocks.push([position as u32, count as u32]);
                position += count;
            }
        }
    }
    let sequence_count = input.sequences.len();
    let sequences_ok = !input.sequences.is_empty()
        && input.sequences.iter().all(|sequence| {
            !sequence.is_empty()
                && sequence.len() <= 4
                && sequence.iter().all(|group| (*group as usize) < input.groups.len())
                && sequence
                    .first()
                    .and_then(|group| input.group_triangles.get(*group as usize))
                    .map(|triangles| triangles.len() > 1)
                    .unwrap_or(false)
        });
    let bounds_entries = sequence_count
        .saturating_mul(c2_blocks.len())
        .saturating_mul(2);
    let groups_finite = input.groups.iter().all(|group| {
        group.point.iter().all(|value| value.is_finite())
            && group.normal.iter().all(|value| value.is_finite())
    });
    let mixed_requested = mixed_cull_active(input.mixed_cull);
    let mixed = if mixed_requested && grid_healthy && groups_finite
        && input.triangle_faces_identity && !c2_blocks.is_empty()
    {
        let capacity = std::env::var("FLARE_GPU_MIXED_PAGE_LIMIT").ok()
            .and_then(|s| s.trim().parse::<usize>().ok()).filter(|&n| n > 0)
            .map_or(c2_bounds_cap_entries, |n| c2_bounds_cap_entries.min(
                input.groups.len().saturating_add(n).saturating_mul(4)));
        if let Some(table) = crate::solar_tree::build(input, capacity) {
            if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
                eprintln!("[gpu_cull] mixed tree bytes={} pages={} groups={}",
                    table.len()*16, (table.len()-input.groups.len()*4+2)/4, input.groups.len());
            }
            Some((Buffer::from_data(context, &table, vk::BufferUsageFlags::STORAGE_BUFFER)?,
                  (input.groups.len()*4) as u32))
        } else { None }
    } else { None };
    let c2_eligible = !mixed_requested && !force_legacy_cull() && grid_healthy
        && input.triangle_faces_identity
        && input.c2_zenith_safe
        && sequences_ok
        && !c2_blocks.is_empty()
        && bounds_entries <= c2_bounds_cap_entries
        && groups_finite;
    if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "[gpu_cull] prepare seq={} blocks={} bounds_entries={} c2_bound_cap_entries={} c2_eligible={} conditions[grid_healthy={} faces_identity={} zenith_safe={} sequences_ok={} blocks_nonempty={} bounds_fit={} groups_finite={}] force_legacy={} device_local_mb={} vram_budget_mb={}",
            sequence_count,
            c2_blocks.len(),
            bounds_entries,
            c2_bounds_cap_entries,
            c2_eligible,
            grid_healthy,
            input.triangle_faces_identity,
            input.c2_zenith_safe,
            sequences_ok,
            !c2_blocks.is_empty(),
            bounds_entries <= c2_bounds_cap_entries,
            groups_finite,
            force_legacy_cull(),
            device_local_mb,
            input.vram_budget_mb,
        );
        let _ = std::io::stderr().flush();
    }
    let mut c2_block_bound_values: Vec<[f32; 4]> = Vec::new();
    if c2_eligible {
        c2_block_bound_values.reserve(bounds_entries);
        for sequence in input.sequences {
            let normals: Vec<[f32; 3]> = sequence
                .iter()
                .map(|group| {
                    let normal = input.groups[*group as usize].normal;
                    [normal[0] as f32, normal[1] as f32, normal[2] as f32]
                })
                .collect();
            for block in &c2_blocks {
                let mut minimum = [f32::INFINITY; 3];
                let mut maximum = [f32::NEG_INFINITY; 3];
                let mut valid = true;
                for offset in block[0]..block[0] + block[1] {
                    let time = input.grid.cell_times[offset as usize] as usize;
                    if time >= sun_values.len() {
                        valid = false;
                        break;
                    }
                    let mut direction = [
                        sun_values[time][0],
                        sun_values[time][1],
                        sun_values[time][2],
                    ];
                    for normal in normals.iter().rev() {
                        let projection = direction[0] * normal[0]
                            + direction[1] * normal[1]
                            + direction[2] * normal[2];
                        let factor = 2.0_f32 * projection;
                        direction[0] -= factor * normal[0];
                        direction[1] -= factor * normal[1];
                        direction[2] -= factor * normal[2];
                    }
                    let length_squared = direction[0] * direction[0]
                        + direction[1] * direction[1]
                        + direction[2] * direction[2];
                    if !length_squared.is_finite() || length_squared <= 1.0e-30 {
                        valid = false;
                        break;
                    }
                    let inverse = 1.0_f32 / length_squared.sqrt();
                    for axis in 0..3 {
                        let value = direction[axis] * inverse;
                        if !value.is_finite() {
                            valid = false;
                        }
                        minimum[axis] = minimum[axis].min(value);
                        maximum[axis] = maximum[axis].max(value);
                    }
                    if !valid {
                        break;
                    }
                }
                if !valid || !minimum[0].is_finite() || !maximum[0].is_finite() {
                    c2_block_bound_values.push([-1.0, -1.0, -1.0, 0.0]);
                    c2_block_bound_values.push([1.0, 1.0, 1.0, 0.0]);
                } else {
                    for axis in 0..3 {
                        minimum[axis] =
                            (minimum[axis] - C2_DIRECTION_MARGIN).max(-1.0);
                        maximum[axis] =
                            (maximum[axis] + C2_DIRECTION_MARGIN).min(1.0);
                    }
                    c2_block_bound_values.push([
                        minimum[0], minimum[1], minimum[2], 0.0,
                    ]);
                    c2_block_bound_values.push([
                        maximum[0], maximum[1], maximum[2], 0.0,
                    ]);
                }
            }
        }
    } else {
        // Descriptor bindings must always be valid buffers; the C2 pipeline
        // is simply not dispatched when block_count is zero.
        c2_blocks.push([0, 0]);
        c2_block_bound_values.push([0.0; 4]);
    }
    let block_count = if c2_eligible { c2_blocks.len() as u32 } else { 0 };

    // The reviewed reduced triangle_rect is opt-in until coverage validation
    // is signed off; default remains the conservative legacy full-rect rule.
    let rect_mode = match std::env::var("FLARE_GPU_RECT_MODE")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "reduced" | "new" | "reviewed" | "1" | "true" | "on" => 1,
        _ => 0,
    };

    let sky_time_count = u32::try_from(input.grid.cell_times.len()).map_err(|_| {
        Error::invalid(
            "skygrid",
            "GPU cull sky_times CSR exceeds the u32 offset capacity",
        )
    })?;
    let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
    let load_prefix = if grid_healthy && !c2_eligible && mixed.is_none()
        && (enabled("FLARE_GPU_PLAN") || enabled("FLARE_GPU_LOAD_DIAG"))
    {
        // The prefix is a planning aid, never a requirement for solving.
        match flare_core::SkyGridPrefix::build(input.grid).and_then(|p| p.gpu_table()) {
            Some(data) if data.len() <= (128 << 20) / 8 =>
                Some(Buffer::from_data(context, &data, storage)?),
            _ => None,
        }
    } else { None };
    let (mut item_cap, times_cap, out_cap, pool) =
        caps(device_local_mb, input.vram_budget_mb);
    // Never truncate an indirect dispatch. Stage 2 runs one workgroup per
    // item, so the indirect dispatch is 2D: X and Y are both workgroup counts
    // bounded by maxComputeWorkGroupCount[0/1]. Clamp the item cap to the
    // product; a smaller pool drives the overflow/halving path and a single
    // overflowing detector still errors.
    let max_groups_x = context.max_workgroup_count[0].max(1);
    let max_groups_y = context.max_workgroup_count[1].max(1);
    let dispatch_item_cap = u64::from(max_groups_x)
        .saturating_mul(u64::from(max_groups_y))
        .min(u64::from(u32::MAX)) as u32;
    item_cap = item_cap.min(dispatch_item_cap.max(1));
    Ok(GpuCullBuffers {
        suns: Buffer::from_data(context, &sun_values, storage)?,
        sky_offsets: Buffer::from_data(context, &input.grid.cell_start, storage)?,
        sky_times: Buffer::from_data(context, &input.grid.cell_times, storage)?,
        group_bounds: Buffer::from_data(context, &bounds_values, storage)?,
        group_planes: Buffer::from_data(context, &plane_values, storage)?,
        sequence_meta: Buffer::from_data(context, &meta_values, storage)?,
        sequence_steps: Buffer::from_data(context, &step_values, storage)?,
        group_triangle_offsets: Buffer::from_data(context, &triangle_offset_values, storage)?,
        group_triangle_indices: Buffer::from_data(context, &triangle_index_values, storage)?,
        triangles: Buffer::from_data(context, &triangle_values, storage)?,
        fine_flags: Buffer::from_data(context, &fine_flag_values, storage)?,
        detectors: Buffer::uninitialized(context, GPU_CHUNK_DETECTORS * 32, storage)?,
        worklist: Buffer::uninitialized(context, item_cap as usize * 16, storage)?,
        out_events: Buffer::uninitialized(
            context,
            out_cap as usize * std::mem::size_of::<GpuCullEvent>(),
            storage,
        )?,
        control: Buffer::zeroed(
            context,
            128,
            storage | vk::BufferUsageFlags::INDIRECT_BUFFER,
        )?,
        debug_rects: Buffer::uninitialized(context, 4096 * 48, storage)?,
        c2_blocks: Buffer::from_data(context, &c2_blocks, storage)?,
        c2_block_bounds: Buffer::from_data(context, &c2_block_bound_values, storage)?,
        mixed,
        load_prefix,
        largest_group: input.group_triangles.iter().map(Vec::len).max().unwrap_or(0) as u32,
        block_count,
        c2_eligible,
        detector_capacity: GPU_CHUNK_DETECTORS,
        item_cap,
        times_cap,
        out_cap,
        pool,
        sequence_count: input.sequences.len() as u32,
        azimuth_cells: input.grid.azimuth_cells,
        altitude_cells: input.grid.altitude_cells,
        bary_epsilon: input.bary_epsilon,
        max_groups_x,
        max_groups_y,
        rect_mode,
        sky_time_count,
    })
}

/// Upload one chunk's detectors; the buffer grows if a caller ever sends more
/// than `GPU_CHUNK_DETECTORS`.
fn enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v.trim() == "1")
}

fn denominator_threshold() -> f32 {
    match std::env::var("FLARE_GPU_STRICT_DENOM") {
        Ok(value) if value.trim() != "0" && !value.trim().is_empty() => 1.0e-12,
        _ => 1.0e-7,
    }
}

fn pair_limit(cap: u32) -> u32 {
    std::env::var("FLARE_GPU_PAIR_TIMES_BUDGET").ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|&v| v > 0).unwrap_or(128 * 1024 * 1024).min(cap)
}

pub struct GpuLoadPlan {
    /// Row-major [times, items, maximum triangle times, maximum triangle items].
    /// u32::MAX is a saturation marker. The host always treats it as oversize.
    pub pairs: Vec<[u32; 4]>,
    pub reasons: Vec<u32>,
    /// Optional single-triangle coverage probe, indexed like pairs.
    pub rectangles: Vec<[u32; 8]>,
    pub times_cap: u32,
    pub item_cap: u32,
    pub pair_cap: u32,
}

pub(crate) fn plan(
    context: &Arc<Context>, pipeline: &Pipeline, buffers: &mut GpuCullBuffers,
    detectors: &[CullDetector], epsilon: f32, solar_disk_degrees: f64,
    fine_mode: u32, fine_ratio: f32,
) -> Result<Option<GpuLoadPlan>> {
    let count = detectors.len().saturating_mul(buffers.sequence_count as usize);
    if buffers.load_prefix.is_none() || count == 0 || count > buffers.item_cap as usize
        || count.div_ceil(64) > buffers.max_groups_x as usize
        || count > u32::MAX as usize / 64 {
        return Ok(None);
    }
    upload_detectors(context, buffers, detectors)?;
    let times_cap = effective_times_cap(buffers.times_cap, count as u64)?;
    let constants = WorklistUniforms {
        detector_count: detectors.len() as u32, sequence_count: buffers.sequence_count,
        azimuth_cells: buffers.azimuth_cells, altitude_cells: buffers.altitude_cells,
        item_cap: buffers.item_cap, times_cap, bary_epsilon: buffers.bary_epsilon,
        diagnostic: if enabled("FLARE_GPU_PLAN_RECTS") && count <= 6144 {
            2
        } else { u32::from(enabled("FLARE_GPU_LOAD_DIAG")) },
        near_zero: epsilon, denom_epsilon: denominator_threshold(),
        pair_times_budget: pair_limit(times_cap), block_count: 0, c2_margin: C2_AABB_MARGIN,
        sequence_start: 0, triangle_start: 0, triangle_limit: u32::MAX,
        rect_mode: buffers.rect_mode, fine_mode, fine_ratio,
        solar_disk_radians: solar_disk_degrees.to_radians() as f32,
        time_start: 0, time_end: buffers.sky_time_count,
    };
    // Reuse the idle worklist. Its first count rows are overwritten, even on
    // hemisphere/plane rejection. The regular chain independently clears control.
    let bound = pipeline.bind_descriptors(context, &[
        &buffers.detectors, &buffers.group_bounds, &buffers.group_planes, &buffers.sequence_meta,
        &buffers.sequence_steps, &buffers.group_triangle_offsets, &buffers.group_triangle_indices,
        &buffers.triangles, &buffers.sky_offsets, buffers.load_prefix.as_ref().unwrap(),
        &buffers.suns, &buffers.worklist, &buffers.control, &buffers.debug_rects, &buffers.fine_flags,
    ], None)?;
    context.submit(|command| unsafe {
        let device = &context.device;
        device.cmd_fill_buffer(command, buffers.control.handle, 0, vk::WHOLE_SIZE, 0u32);
        if constants.diagnostic == 2 {
            device.cmd_fill_buffer(command, buffers.debug_rects.handle, 0, vk::WHOLE_SIZE, 0u32);
        }
        let pre = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
        device.cmd_pipeline_barrier(command, vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::COMPUTE_SHADER, vk::DependencyFlags::empty(), &pre, &[], &[]);
        pipeline.record_dispatch(context, command, &bound, bytemuck::bytes_of(&constants),
            [count.div_ceil(64) as u32, 1, 1]);
        let post = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
        device.cmd_pipeline_barrier(command, vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &post, &[], &[]);
    })?;
    let (pairs, reasons) = buffers.worklist.read_pair(context, &buffers.control, count, 16)?;
    let rectangles = if constants.diagnostic == 2 {
        buffers.debug_rects.read(context, count)?
    } else { Vec::new() };
    Ok(Some(GpuLoadPlan { pairs, reasons, rectangles, times_cap, item_cap: buffers.item_cap,
        pair_cap: constants.pair_times_budget }))
}

fn upload_detectors(
    context: &Arc<Context>,
    buffers: &mut GpuCullBuffers,
    detectors: &[CullDetector],
) -> Result<()> {
    if detectors.len() > buffers.detector_capacity {
        buffers.detectors = Buffer::uninitialized(
            context,
            detectors.len() * 32,
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        buffers.detector_capacity = detectors.len();
    }
    let mut values: Vec<[f32; 4]> = Vec::with_capacity(detectors.len() * 2);
    for detector in detectors {
        values.push([
            detector.position[0] as f32,
            detector.position[1] as f32,
            detector.position[2] as f32,
            0.0,
        ]);
        values.push([
            detector.axis[0] as f32,
            detector.axis[1] as f32,
            detector.axis[2] as f32,
            0.0,
        ]);
    }
    buffers.detectors.write(context, &values)
}

/// Run one fused-cull chunk: Stage 1 -> prep -> Stage 2 in one submission,
/// then a count-bounded event readback (a zero-event chunk skips the copy).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_chunk(
    context: &Arc<Context>,
    worklist_pipeline: &Pipeline,
    mixed_pipeline: &Pipeline,
    c2_worklist_pipeline: &Pipeline,
    prep_pipeline: &Pipeline,
    trace_pipeline: &Pipeline,
    buffers: &mut GpuCullBuffers,
    acceleration: vk::AccelerationStructureKHR,
    face_groups: &Buffer,
    scene_buffers: &crate::SceneBuffers,
    detectors: &[CullDetector],
    options: &TraceOptions,
    solar_disk_degrees: f64,
    scene_epsilon: f32,
    fine_mode: u32,
    fine_ratio: f32,
    range: GpuCullRange,
    _cancelled: &AtomicBool,
) -> Result<GpuCullOutput> {
    if detectors.is_empty() || range.sequence_count == 0 {
        return Ok(GpuCullOutput {
            events: Vec::new(),
            item_count: 0,
            item_attempts: 0,
            times_count: 0,
            time_attempts: 0,
            trace_candidates: 0,
            ray_queries: 0,
            out_count: 0,
            item_overflow: false,
            times_overflow: false,
            out_overflow: false,
            pair_budget_overflow: false,
            chain_seconds: 0.0,
            stage1_gpu_seconds: 0.0,
            prep_gpu_seconds: 0.0,
            stage2_gpu_seconds: 0.0,
            readback_seconds: 0.0,
            c2_active: false,
            c2_blocks_tested: 0,
            mixed_pairs: [0; 2],
            diagnostic: [0; 5],
            item_cap: buffers.item_cap,
            times_cap: buffers.times_cap,
            out_cap: buffers.out_cap,
            pair_times_budget: 0,
        });
    }
    let sequence_end = u64::from(range.sequence_start)
        .checked_add(u64::from(range.sequence_count))
        .ok_or_else(|| backend("gpu cull sequence range overflow"))?;
    if sequence_end > u64::from(buffers.sequence_count) {
        return Err(Error::invalid(
            "gpu_cull_range",
            format!(
                "sequence range {}..{} is outside {} sequences",
                range.sequence_start,
                sequence_end,
                buffers.sequence_count
            ),
        ));
    }
    let time_start = range.time_start;
    let time_end = if range.time_end == u32::MAX {
        buffers.sky_time_count
    } else {
        range.time_end
    };
    if time_start > time_end || time_end > buffers.sky_time_count {
        return Err(Error::invalid(
            "gpu_cull_range",
            format!(
                "time range {}..{} is outside the {}-sample CSR",
                time_start, time_end, buffers.sky_time_count
            ),
        ));
    }
    if time_start == time_end {
        return Ok(GpuCullOutput {
            events: Vec::new(),
            item_count: 0,
            item_attempts: 0,
            times_count: 0,
            time_attempts: 0,
            trace_candidates: 0,
            ray_queries: 0,
            out_count: 0,
            item_overflow: false,
            times_overflow: false,
            out_overflow: false,
            pair_budget_overflow: false,
            chain_seconds: 0.0,
            stage1_gpu_seconds: 0.0,
            prep_gpu_seconds: 0.0,
            stage2_gpu_seconds: 0.0,
            readback_seconds: 0.0,
            c2_active: false,
            c2_blocks_tested: 0,
            mixed_pairs: [0; 2],
            diagnostic: [0; 5],
            item_cap: buffers.item_cap,
            times_cap: buffers.times_cap,
            out_cap: buffers.out_cap,
            pair_times_budget: 0,
        });
    }
    let worklist_threads = (detectors.len() as u64)
        .checked_mul(u64::from(range.sequence_count))
        .ok_or_else(|| backend("gpu cull worklist thread count overflow"))?;
    let worklist_groups_x = worklist_threads.div_ceil(64);
    if worklist_groups_x > u64::from(buffers.max_groups_x) {
        return Err(Error::invalid(
            "gpu_cull_dispatch",
            format!(
                "{worklist_groups_x} worklist workgroups exceed device limit {}",
                buffers.max_groups_x
            ),
        ));
    }
    let force_legacy = force_legacy_cull();
    let c2_threads = (detectors.len() as u64)
        .checked_mul(u64::from(range.sequence_count))
        .and_then(|value| value.checked_mul(u64::from(buffers.block_count)))
        .unwrap_or(u64::MAX);
    let c2_groups = c2_threads.div_ceil(64);
    let use_c2 = range.triangle_start == 0 && range.triangle_limit == u32::MAX && c2_selected(
        force_legacy,
        buffers.c2_eligible,
        buffers.block_count,
        buffers.max_groups_x,
        detectors.len(),
        range.sequence_count,
        fine_mode,
    );
    let c2_groups_u32 = c2_groups.min(u64::from(u32::MAX)) as u32;

    // Counter safety (review §5.1): every active thread may add at most one
    // rejected tile of <=64 slots after the cap is reached. Lower the
    // effective cap so cap + worst in-flight overshoot never wraps u32.
    // Under tight explicit budgets, distribute triangles over Y lanes. A
    // wrapped rectangle may visit a cell twice. The actual budget guard is
    // still enforced for each lane, including a single oversized triangle.
    let stripes = if !use_c2 && buffers.mixed.is_none() && buffers.load_prefix.is_some()
        && enabled("FLARE_GPU_PLAN") && detectors.len() == 1
    {
        let upper = buffers.largest_group.saturating_sub(range.triangle_start)
            .min(range.triangle_limit);
        let bound = (time_end - time_start).saturating_mul(2).max(1);
        let per_lane = (pair_limit(buffers.times_cap) / bound).max(1);
        let wanted = upper.div_ceil(per_lane).max(1);
        if wanted <= buffers.max_groups_y && worklist_threads * u64::from(wanted) <= u64::from(u32::MAX) / 128 {
            wanted
        } else { 1 }
    } else { 1 };
    let counter_threads = if use_c2 { c2_threads } else { worklist_threads * u64::from(stripes) };
    let effective_times_cap = effective_times_cap(buffers.times_cap, counter_threads)?;
    upload_detectors(context, buffers, detectors)?;
    let denominator_epsilon = denominator_threshold();
    // Per-(detector, sequence) time-slot budget. 128 M slots is above the
    // legitimate 0.5 m P1 per-sequence demand (~34 M) yet stops a
    // near-coplanar full-sky degeneration long before it can stall the GPU.
    let pair_times_budget = pair_limit(effective_times_cap);
    let mixed = buffers.mixed.as_ref().filter(|_| !force_legacy && fine_mode != 0);
    let worklist_pipeline = if mixed.is_some() { mixed_pipeline } else { worklist_pipeline };
    let worklist_uniforms = WorklistUniforms {
        detector_count: detectors.len() as u32,
        sequence_count: range.sequence_count,
        azimuth_cells: buffers.azimuth_cells,
        altitude_cells: buffers.altitude_cells,
        item_cap: buffers.item_cap,
        times_cap: effective_times_cap,
        bary_epsilon: buffers.bary_epsilon,
        diagnostic: match std::env::var("FLARE_GPU_DIAG").as_deref() {
            Ok("2") => 2,
            Ok(value) if value != "0" => 1,
            _ => 0,
        },
        near_zero: scene_epsilon,
        denom_epsilon: denominator_epsilon,
        pair_times_budget,
        block_count: mixed.map_or(buffers.block_count, |(_, offset)| *offset),
        c2_margin: C2_AABB_MARGIN,
        sequence_start: range.sequence_start,
        triangle_start: range.triangle_start,
        triangle_limit: range.triangle_limit,
        rect_mode: buffers.rect_mode,
        fine_mode,
        fine_ratio,
        solar_disk_radians: solar_disk_degrees.to_radians() as f32,
        time_start,
        time_end,
    };
    let legacy_bound = if use_c2 {
        None
    } else {
        let mut desc = vec![
                &buffers.detectors,
                &buffers.group_bounds,
                &buffers.group_planes,
                &buffers.sequence_meta,
                &buffers.sequence_steps,
                &buffers.group_triangle_offsets,
                &buffers.group_triangle_indices,
                &buffers.triangles,
                &buffers.sky_offsets,
                &buffers.sky_times,
                &buffers.suns,
                &buffers.worklist,
                &buffers.control,
                &buffers.debug_rects,
                &buffers.fine_flags,
        ];
        if let Some((tree, _)) = mixed { desc.push(tree); }
        Some(worklist_pipeline.bind_descriptors(context, &desc, None)?)
    };
    let c2_bound = if use_c2 {
        Some(c2_worklist_pipeline.bind_descriptors(
            context,
            &[
                &buffers.detectors,
                &buffers.group_bounds,
                &buffers.group_planes,
                &buffers.sequence_meta,
                &buffers.sequence_steps,
                &buffers.group_triangle_offsets,
                &buffers.group_triangle_indices,
                &buffers.triangles,
                &buffers.sky_offsets,
                &buffers.sky_times,
                &buffers.suns,
                &buffers.worklist,
                &buffers.control,
                &buffers.debug_rects,
                &buffers.c2_blocks,
                &buffers.c2_block_bounds,
            ],
            None,
        )?)
    } else {
        None
    };
    let prep_uniforms = PrepUniforms {
        item_cap: buffers.item_cap,
        max_groups_x: buffers.max_groups_x,
        max_groups_y: buffers.max_groups_y,
    };
    let prep_bound = prep_pipeline.bind_descriptors(context, &[&buffers.control], None)?;
    let trace_uniforms = TraceUniforms {
        face_stride: options.max_bounces + 1,
        max_bounces: options.max_bounces,
        active_mask: u32::MAX,
        out_cap: buffers.out_cap,
        min_throughput: options.min_throughput,
        epsilon: scene_epsilon,
        disk_radians: solar_disk_degrees.to_radians() as f32,
        bary_epsilon: buffers.bary_epsilon,
        // G16-07: the CPU reference uses 1e-12; the default 1e-7 keeps the
        // wide-in margin. The switch exists only to quantify the difference.
        denominator_epsilon,
        fine_mode,
        fine_ratio,
    };
    let trace_bound = trace_pipeline.bind_descriptors(
        context,
        &[
            &buffers.worklist,
            &buffers.triangles,
            &buffers.sky_offsets,
            &buffers.sky_times,
            &buffers.suns,
            &buffers.detectors,
            &buffers.group_planes,
            &buffers.sequence_meta,
            &buffers.sequence_steps,
            &scene_buffers.metadata,
            &scene_buffers.triangle_materials,
            &scene_buffers.triangle_faces,
            &scene_buffers.materials,
            &scene_buffers.triangle_normals,
            &scene_buffers.normal_transforms,
            face_groups,
            &buffers.fine_flags,
            &buffers.out_events,
            &buffers.control,
        ],
        Some(acceleration),
    )?;
    let threads = worklist_threads.min(u64::from(u32::MAX)) as u32;
    let worklist_groups = [threads.div_ceil(64).max(1), stripes, 1];
    validate_dispatch_groups(context.max_workgroup_count, worklist_groups)?;
    if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "[gpu_cull] submit detectors={} seq={} (start {} of {}) time={}..{} tri={}..+{} blocks={} use_c2={} c2_threads={} c2_groups={} wl_groups={:?} rect_mode={} fine_mode={} item_cap={} times_cap_requested={} times_cap_effective={} out_cap={} pair_budget={}",
            detectors.len(),
            range.sequence_count,
            range.sequence_start,
            buffers.sequence_count,
            time_start,
            time_end,
            range.triangle_start,
            range.triangle_limit,
            buffers.block_count,
            use_c2,
            c2_threads,
            c2_groups_u32,
            worklist_groups,
            buffers.rect_mode,
            fine_mode,
            buffers.item_cap,
            buffers.times_cap,
            effective_times_cap,
            buffers.out_cap,
            pair_times_budget,
        );
        let _ = std::io::stderr().flush();
    }
    let control_staging = context.take_staging(128)?;
    let chain_started = Instant::now();
    let recorded = context.submit(|command| unsafe {
        let device = &context.device;
        device.cmd_fill_buffer(command, buffers.control.handle, 0, vk::WHOLE_SIZE, 0u32);
        if worklist_uniforms.diagnostic == 2 {
            device.cmd_fill_buffer(command, buffers.debug_rects.handle, 0, vk::WHOLE_SIZE, 0u32);
        }
        let pre = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &pre,
            &[],
            &[],
        );
        context.begin_stage_timestamps(command);
        if use_c2 {
            c2_worklist_pipeline.record_dispatch(
                context,
                command,
                c2_bound.as_ref().expect("C2 descriptor set"),
                bytemuck::bytes_of(&worklist_uniforms),
                [c2_groups_u32, 1, 1],
            );
        } else {
            worklist_pipeline.record_dispatch(
                context,
                command,
                legacy_bound.as_ref().expect("legacy descriptor set"),
                bytemuck::bytes_of(&worklist_uniforms),
                worklist_groups,
            );
        }
        context.write_stage_timestamp(command, 1);
        // Compute -> compute: worklist, instant array and control counters
        // must be visible to prep. Indirect-command visibility is the
        // separate DRAW_INDIRECT dependency below.
        let between = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &between,
            &[],
            &[],
        );
        prep_pipeline.record_dispatch(
            context,
            command,
            &prep_bound,
            bytemuck::bytes_of(&prep_uniforms),
            [1, 1, 1],
        );
        context.write_stage_timestamp(command, 2);
        // Prep writes the indirect dispatch command; Stage 2 reads it at the
        // DRAW_INDIRECT stage and reads/writes control storage at COMPUTE.
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &between,
            &[],
            &[],
        );
        let indirect = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::INDIRECT_COMMAND_READ)];
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::DRAW_INDIRECT,
            vk::DependencyFlags::empty(),
            &indirect,
            &[],
            &[],
        );
        trace_pipeline.record_dispatch_indirect(
            context,
            command,
            &trace_bound,
            bytemuck::bytes_of(&trace_uniforms),
            &buffers.control,
            16,
        );
        context.write_stage_timestamp(command, 3);
        let to_transfer = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &to_transfer,
            &[],
            &[],
        );
        let region = [vk::BufferCopy::default().size(128)];
        device.cmd_copy_buffer(
            command,
            buffers.control.handle,
            control_staging.handle,
            &region,
        );
    });
    let chain_seconds = chain_started.elapsed().as_secs_f64();
    if let Err(error) = recorded {
        context.return_staging(control_staging);
        return Err(error);
    }
    let stage_timings = context.read_stage_timestamps().map(|ticks| {
        (
            (ticks[1] - ticks[0]).max(0.0),
            (ticks[2] - ticks[1]).max(0.0),
            (ticks[3] - ticks[2]).max(0.0),
        )
    });
    let readback_started = Instant::now();
    let control_values: Vec<u32> = control_staging.read(context, 32)?;
    context.return_staging(control_staging);
    let item_count = control_values[0];
    let item_overflow = control_values[1] != 0;
    let out_count = control_values[2];
    let out_overflow = control_values[3] != 0;
    let times_count = control_values[8];
    let times_overflow = control_values[9] != 0;
    let trace_candidates = u64::from(control_values[24]) << 32
        | u64::from(control_values[10]);
    let ray_queries = u64::from(control_values[25]) << 32
        | u64::from(control_values[11]);
    let item_attempts = u64::from(control_values[26]) << 32
        | u64::from(control_values[20]);
    let time_attempts = u64::from(control_values[27]) << 32
        | u64::from(control_values[21]);
    let pair_budget_overflow = control_values[22] != 0;
    let any_overflow = item_overflow || times_overflow || out_overflow || pair_budget_overflow;
    // A failed batch is discarded atomically by the caller. Do not read back a
    // potentially wrapped / truncated event block for it.
    let take = if any_overflow {
        0
    } else {
        (out_count as usize).min(buffers.out_cap as usize)
    };
    let events = if take > 0 {
        buffers.out_events.read::<GpuCullEvent>(context, take)?
    } else {
        Vec::new()
    };
    if events.len() != take {
        return Err(backend("GPU cull returned a truncated event block"));
    }
    let readback_seconds = readback_started.elapsed().as_secs_f64();
    if std::env::var_os("FLARE_GPU_PROGRESS").is_some() {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "[gpu_cull] done detectors={} items={} item_ov={} times={} times_ov={} out={} out_ov={} c2={} mixed_pairs=[{},{}] chain={:.4}s gpu=[{:.4},{:.4},{:.4}] readback={:.4}s",
            detectors.len(),
            item_count,
            item_overflow,
            times_count,
            times_overflow,
            out_count,
            out_overflow,
            use_c2 || control_values[29] != 0, control_values[29], control_values[31],
            chain_seconds,
            stage_timings.map_or(0.0, |v| v.0),
            stage_timings.map_or(0.0, |v| v.1),
            stage_timings.map_or(0.0, |v| v.2),
            readback_seconds,
        );
        let _ = std::io::stderr().flush();
    }
    let diagnostic = [
        control_values[12],
        control_values[15],
        0,
        0,
        0,
    ];
    let pair_diagnostic = [
        control_values[13],
        control_values[14],
        control_values[19],
    ];
    if std::env::var("FLARE_GPU_DIAG").map(|value| value != "0").unwrap_or(false) {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(r"D:\Flare\.tmp\gpu_cull_diag.csv")
        {
            let _ = writeln!(
                file,
                "{detectors},{triangles},{pairs},{coplanar},{aabb},{tiles},{times},{events}",
                detectors = detectors.len(),
                triangles = diagnostic[0],
                pairs = pair_diagnostic[2],
                coplanar = pair_diagnostic[0],
                aabb = pair_diagnostic[1],
                tiles = diagnostic[1],
                times = times_count,
                events = out_count,
            );
        }
    }
    if std::env::var("FLARE_GPU_DIAG").map(|value| value == "2").unwrap_or(false) {
        use std::io::Write as _;
        if let Ok(records) = buffers.debug_rects.read::<[u32; 4]>(context, 4096 * 3) {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(r"D:\Flare\.tmp\gpu_rects.csv")
            {
                for slot in 0..4096 {
                    let head = records[slot * 3];
                    if head[3] == 0 {
                        continue;
                    }
                    let body = records[slot * 3 + 1];
                    let tail = records[slot * 3 + 2];
                    let _ = writeln!(
                        file,
                        "gpu,{det},{seq},{tri},{flags},{row_start},{row_end},{c0s},{c0e},{c1s},{c1e},{}",
                        head[3],
                        det = head[0],
                        seq = head[1],
                        tri = head[3] >> 8,
                        flags = (head[3] & 0xff) >> 1,
                        row_start = body[0],
                        row_end = body[1],
                        c0s = body[2],
                        c0e = body[3],
                        c1s = tail[0],
                        c1e = tail[1],
                    );
                }
            }
        }
    }
    Ok(GpuCullOutput {
        events,
        item_count,
        item_attempts,
        times_count,
        time_attempts,
        trace_candidates,
        ray_queries,
        out_count,
        item_overflow,
        times_overflow,
        out_overflow,
        pair_budget_overflow,
        chain_seconds,
        stage1_gpu_seconds: stage_timings.map_or(0.0, |value| value.0),
        prep_gpu_seconds: stage_timings.map_or(0.0, |value| value.1),
        stage2_gpu_seconds: stage_timings.map_or(0.0, |value| value.2),
        readback_seconds,
        c2_active: use_c2 || control_values[29] > 0,
        c2_blocks_tested: if use_c2 { c2_threads } else {
            (u64::from(control_values[30]) << 32) | u64::from(control_values[28])
        },
        mixed_pairs: [control_values[29], control_values[31]],
        diagnostic,
        item_cap: buffers.item_cap,
        times_cap: effective_times_cap,
        out_cap: buffers.out_cap,
        pair_times_budget,
    })
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    /// G16-04: the budget -> (worklist, out) mapping and its clamps.
    #[test]
    fn budget_tiers_resolve_to_the_documented_pools() {
        // 4 GB card: auto 512 MB.
        let small = compute_gpu_pool_caps(4 * 1024, 0);
        assert_eq!(small.budget_mb, 512);
        assert!(small.worklist_cap >= 8 * 1024 * 1024 && small.worklist_cap <= 16 * 1024 * 1024);
        assert!(small.out_cap >= 2 * 1024 * 1024 && small.out_cap <= 4 * 1024 * 1024);

        // 8 GB card: auto 1024 MB.
        let mid = compute_gpu_pool_caps(8 * 1024, 0);
        assert_eq!(mid.budget_mb, 1024);
        assert!(mid.out_cap > small.out_cap);

        // 12 GB card: auto 4096 MB; 50 % worklist clears the 4B single-detector
        // ~91 M overflow, and the event pool stays at its 6 M ceiling.
        let large = compute_gpu_pool_caps(12 * 1024, 0);
        assert_eq!(large.budget_mb, 4096);
        assert!(large.worklist_cap >= 64 * 1024 * 1024);
        assert!(large.worklist_cap <= GPU_WORKLIST_CAP_LIMIT);
        assert_eq!(large.out_cap, GPU_OUT_CAP_LIMIT);

        // A manual budget wins but is clamped to [256, min(4096, 60%)].
        let manual = compute_gpu_pool_caps(12 * 1024, 2048);
        assert_eq!(manual.budget_mb, 2048);
        let tiny = compute_gpu_pool_caps(12 * 1024, 1);
        assert_eq!(tiny.budget_mb, 256);
        let huge = compute_gpu_pool_caps(12 * 1024, 99_999);
        assert_eq!(huge.budget_mb, 4096);
        // 60 % of a 4 GB card is 2.4 GB, so 4096 is clamped to 2457.
        let small_card = compute_gpu_pool_caps(4 * 1024, 4096);
        assert_eq!(small_card.budget_mb, 2457);
    }

    #[test]
    fn c2_bounds_cap_adapts_to_the_effective_pool_budget() {
        let entries = |mb: u64| (mb * 1024 * 1024 / 16) as usize;
        // Auto tiers: 512 MB -> 51 MB, 1024 MB -> 102 MB, 4096 MB -> 409 MB.
        assert_eq!(compute_c2_bounds_cap_entries_for(4 * 1024, 0, None), entries(51));
        assert_eq!(compute_c2_bounds_cap_entries_for(8 * 1024, 0, None), entries(102));
        assert_eq!(compute_c2_bounds_cap_entries_for(12 * 1024, 0, None), entries(409));
        // A manual 2048 MB budget gives 10 % = 204 MB.
        assert_eq!(compute_c2_bounds_cap_entries_for(12 * 1024, 2048, None), entries(204));
        // The override is clamped to [1 MB, min(1024 MB, VRAM/4, budget/2)].
        assert_eq!(compute_c2_bounds_cap_entries_for(12 * 1024, 0, Some(1)), entries(1));
        assert_eq!(compute_c2_bounds_cap_entries_for(12 * 1024, 0, Some(99_999)), entries(1024));
        // 4 GB card with a 512 MB auto budget caps the override at budget/2=256 MB.
        assert_eq!(compute_c2_bounds_cap_entries_for(4 * 1024, 0, Some(600)), entries(256));
    }

    #[test]
    fn packed_triangle_count_has_an_explicit_twenty_five_bit_limit() {
        assert!(validate_packed_triangle_count(GPU_WORKLIST_TRIANGLE_LIMIT).is_ok());
        assert!(validate_packed_triangle_count(GPU_WORKLIST_TRIANGLE_LIMIT + 1).is_err());
    }

    static ENV_CAP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn clear_cap_env() {
        for name in [
            "FLARE_GPU_WL_CAP",
            "FLARE_GPU_TIMES_CAP",
            "FLARE_GPU_OUT_CAP",
        ] {
            std::env::remove_var(name);
        }
    }

    #[test]
    fn caps_clamps_derived_defaults_and_invalid_overrides() {
        let _guard = ENV_CAP_LOCK.lock().expect("env cap lock");
        clear_cap_env();
        let (item, times, out, _) = caps(12 * 1024, 0);
        assert_eq!(item, 128 * 1024 * 1024);
        assert_eq!(times, GPU_TIMES_CAP_DEFAULT);
        assert_eq!(out, GPU_OUT_CAP_LIMIT);

        // Review regression: WL_CAP alone (67,108,864) used to derive
        // item*64 = 4,294,967,295 above GPU_TIMES_CAP_LIMIT because the
        // default branch of env_cap() was not clamped.
        std::env::set_var("FLARE_GPU_WL_CAP", "67108864");
        let (item, times, out, _) = caps(12 * 1024, 0);
        assert_eq!(item, 67_108_864);
        assert_eq!(times, GPU_TIMES_CAP_LIMIT);
        assert!(times <= GPU_TIMES_CAP_LIMIT);
        assert_eq!(out, GPU_OUT_CAP_LIMIT);

        // Invalid / zero / empty values are ignored and still clamped.
        for bad in ["", "0", "abc", "-1"] {
            std::env::set_var("FLARE_GPU_WL_CAP", bad);
            let (item, times, _, _) = caps(12 * 1024, 0);
            assert_eq!(item, 128 * 1024 * 1024);
            assert_eq!(times, GPU_TIMES_CAP_DEFAULT);
        }
        // Explicit times/out values clamp to their limits.
        std::env::set_var("FLARE_GPU_WL_CAP", "67108864");
        std::env::set_var("FLARE_GPU_TIMES_CAP", "300");
        std::env::set_var("FLARE_GPU_OUT_CAP", "999999999");
        let (_, times, out, _) = caps(12 * 1024, 0);
        assert_eq!(times, 300);
        assert_eq!(out, GPU_OUT_CAP_LIMIT);
        clear_cap_env();
    }

    #[test]
    fn dynamic_times_cap_matches_the_review_table() {
        let default = GPU_TIMES_CAP_DEFAULT;
        // 64 detectors x 8,866 sequences: overshoot fits under the default.
        let cap = effective_times_cap(default, 64 * 8_866).unwrap();
        assert_eq!(cap, default);
        // 64 x 16,384 is the exact boundary for the legacy 64 Mi reserve.
        assert_eq!(effective_times_cap(default, 64 * 16_384).unwrap(), default);
        // 64 x 21,479 needs 87,977,984 slots of reserve; dynamic cap lowers
        // the ceiling to 4,206,989,311 (review §5.1 table).
        let city_threads = 64 * 21_479;
        assert_eq!(city_threads * 64, 87_977_984);
        assert_eq!(
            effective_times_cap(default, city_threads).unwrap(),
            4_206_989_311
        );
        // A user low cap is preserved, never raised.
        assert_eq!(effective_times_cap(300, 64 * 21_479).unwrap(), 300);
        // No reserve can make a >67M-thread submission safe.
        assert!(effective_times_cap(default, 70_000_000).is_err());
    }

    #[test]
    fn mixed_cull_uses_settings_unless_env_overrides() {
        let _guard = ENV_CAP_LOCK.lock().expect("env cap lock");
        std::env::remove_var("FLARE_GPU_CULL_ALGO");
        assert!(!mixed_cull_active(false));
        assert!(mixed_cull_active(true));
        std::env::set_var("FLARE_GPU_CULL_ALGO", "legacy");
        assert!(!mixed_cull_active(true));
        std::env::set_var("FLARE_GPU_CULL_ALGO", "c2");
        assert!(!mixed_cull_active(true));
        std::env::set_var("FLARE_GPU_CULL_ALGO", "mixed");
        assert!(mixed_cull_active(false));
        std::env::remove_var("FLARE_GPU_CULL_ALGO");
    }

    #[test]
    fn c2_selection_checks_threads_and_device_groups() {
        assert!(c2_selected(false, true, 4, 1000, 2, 10, 1));
        assert!(!c2_selected(true, true, 4, 1000, 2, 10, 1), "force legacy");
        assert!(!c2_selected(false, false, 4, 1000, 2, 10, 1), "not eligible");
        assert!(!c2_selected(false, true, 4, 1000, 2, 10, 0), "fine mode 0");
        // 2*10*4 = 80 threads -> 2 groups; one group limit rejects.
        assert!(!c2_selected(false, true, 4, 1, 2, 10, 1), "dispatch groups");
        // Huge thread count beyond u32 is rejected before division.
        assert!(!c2_selected(false, true, 100_000, u32::MAX, 1, 100_000, 1));
        assert!(!c2_selected(false, true, 1 << 26, u32::MAX, 1, 1, 1),
                "counter reserve alone would exhaust u32");
    }
}
