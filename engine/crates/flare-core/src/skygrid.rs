//! Sky-grid culling: the M2b acceleration of `cull_targets`.
//!
//! For one (detector, sequence, triangle) the set of valid sun directions is
//! a spherical triangle: map the three corner directions V_j - P into sun
//! space with the inverse reflection chain, then look up only the cells of the
//! static sky grid that the triangle covers. Every candidate instant is still
//! checked with the exact legacy filters and the conservative Moller-Trumbore
//! test, so the accepted set cannot change.
//!
//! Degenerate geometry falls back to scanning every catalog instant: a corner
//! within 1e-9 of the detector, a triangle whose mapped directions are
//! coplanar (the detector lies in the plane of the triangle), nearly antipodal
//! corners, or a great circle through the pole.
//!
//! The result is ordered exactly like `cull_targets` (detector, sequence,
//! time, triangle) and deduplicated by (detector, sequence, time), keeping the
//! lowest triangle index like the brute-force group loop.

use crate::culling::{cross, dot, intersects, reflect, sub, unit, CullCandidate, CullInput};
use crate::SkyGrid;

const ANGLE_EPSILON: f64 = 0.05; // degrees, only ever widens the range
const MIN_DISTANCE: f64 = 1.0e-9;
// Azimuth has no useful arc-length bound near a pole. Above this altitude the
// rectangle conservatively covers every azimuth column on both CPU and GPU.
const POLE_AZIMUTH_FALLBACK_DEGREES: f64 = 80.0;

fn altitude_degrees(value: [f64; 3]) -> f64 {
    value[2].clamp(-1.0, 1.0).asin().to_degrees()
}

fn azimuth_degrees(value: [f64; 3]) -> f64 {
    let azimuth = value[1].atan2(value[0]).to_degrees();
    if azimuth < 0.0 {
        azimuth + 360.0
    } else {
        azimuth
    }
}

fn angle_between(first: [f64; 3], second: [f64; 3]) -> f64 {
    dot(first, second).clamp(-1.0, 1.0).acos()
}

/// True when at least one AABB corner is at or in front of the detector's
/// hemisphere plane. If every corner is strictly behind (`dot < 0`), every
/// point of the box is behind the plane and a ray with `dot >= 0` cannot hit
/// it. Corners exactly on the plane must keep the box: `legacy_hit` accepts
/// grazing directions with `dot == 0`.
fn aabb_in_front(bounds: &[f64; 6], detector: &crate::CullDetector) -> bool {
    if dot(detector.axis, detector.axis) <= 1.0e-30 {
        // Degenerate axis: keep the legacy behaviour (no early rejection).
        return true;
    }
    for bits in 0..8 {
        let corner = [
            if bits & 1 == 0 { bounds[0] } else { bounds[3] },
            if bits & 2 == 0 { bounds[1] } else { bounds[4] },
            if bits & 4 == 0 { bounds[2] } else { bounds[5] },
        ];
        if dot(sub(corner, detector.position), detector.axis) >= 0.0 {
            return true;
        }
    }
    false
}

/// Apply R1, then R2, ... so a ray direction maps back to its sun direction.
fn inverse_chain(direction: [f64; 3], normals: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut value = direction;
    for normal in normals {
        value = reflect(value, *normal);
    }
    unit(value)
}

/// True when the highest/lowest point of the great circle lies on the arc.
fn on_arc(first: [f64; 3], point: [f64; 3], second: [f64; 3], arc: f64) -> bool {
    angle_between(first, point) + angle_between(point, second) <= arc + 1.0e-6
}

#[derive(Debug)]
struct CellRange {
    row_start: u32,
    row_end: u32,
    column_ranges: Vec<(u32, u32)>,
}

fn clamp_row(value: f64, cells: u32) -> u32 {
    value.floor().clamp(0.0, f64::from(cells - 1)) as u32
}

fn clamp_column(value: f64) -> u32 {
    value.floor().clamp(0.0, 359.0) as u32
}

/// Whether the zenith direction `(0,0,1)` lies in the cone spanned by the
/// mapped corners. A near-coplanar mapped triangle returns `true` because its
/// orientation is numerically uncertain: the caller then widens altitude to
/// +90 deg and all azimuth columns instead of risking a missed interior pole.
fn mapped_triangle_contains_zenith(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> bool {
    let det = dot(a, cross(b, c));
    if det.abs() <= 1.0e-15 {
        return true;
    }
    let z = [0.0_f64, 0.0, 1.0];
    let alpha = dot(z, cross(b, c));
    let beta = dot(a, cross(z, c));
    let gamma = dot(a, cross(b, z));
    let eps = 1.0e-12 * det.abs();
    alpha * det >= -eps && beta * det >= -eps && gamma * det >= -eps
}

/// Conservative cell rectangle of one mapped triangle; None asks for the
/// whole catalog (degenerate geometry). `margin_degrees` is the extra angular
/// radius that accepted sun directions may deviate from the mapped centroid
/// (fine-facet `solar_half + 2 beta + 1e-4 rad`; zero for specular paths).
fn mapped_cell_range(
    grid: &SkyGrid,
    detector: &crate::CullDetector,
    normals: &[[f64; 3]],
    triangle: &crate::CullTriangle,
    margin_degrees: f64,
) -> Option<CellRange> {
    let margin = margin_degrees.max(0.0);
    let corners = [triangle.a, triangle.b, triangle.c];
    let mut mapped = [[0.0_f64; 3]; 3];
    for index in 0..3 {
        let offset = sub(corners[index], detector.position);
        if dot(offset, offset).sqrt() < MIN_DISTANCE {
            return None;
        }
        mapped[index] = inverse_chain(offset, normals)?;
    }
    // Coplanar mapped corners mean the detector lies in the triangle's plane:
    // the valid sun set is a hemisphere boundary, not a spherical triangle.
    let normal = cross(mapped[0], mapped[1]);
    let normal_length = dot(normal, normal).sqrt();
    if normal_length <= 1.0e-15 {
        return None;
    }
    let scaled = dot(mapped[2], normal) / normal_length;
    if scaled.abs() <= 1.0e-12 {
        return None;
    }

    let mut altitude_min = f64::INFINITY;
    let mut altitude_max = f64::NEG_INFINITY;
    for corner in &mapped {
        let altitude = altitude_degrees(*corner);
        altitude_min = altitude_min.min(altitude);
        altitude_max = altitude_max.max(altitude);
    }
    let mut full_azimuth = altitude_max >= POLE_AZIMUTH_FALLBACK_DEGREES;
    if mapped_triangle_contains_zenith(mapped[0], mapped[1], mapped[2]) {
        altitude_max = 90.0;
        full_azimuth = true;
    }
    let mut max_edge = 0.0_f64;
    for (first, second) in [(0, 1), (1, 2), (2, 0)] {
        let a = mapped[first];
        let b = mapped[second];
        let arc = angle_between(a, b);
        max_edge = max_edge.max(arc.to_degrees());
        let axis = cross(a, b);
        let axis_length = dot(axis, axis).sqrt();
        if axis_length <= 1.0e-15 {
            // Parallel corners: no bulge. Antipodal corners are degenerate.
            if dot(a, b) < 0.0 {
                return None;
            }
            continue;
        }
        let normal = [
            axis[0] / axis_length,
            axis[1] / axis_length,
            axis[2] / axis_length,
        ];
        // Highest point of the great circle: e_z projected onto its plane.
        let projected = [
            -normal[0] * normal[2],
            -normal[1] * normal[2],
            1.0 - normal[2] * normal[2],
        ];
        let projected_length = dot(projected, projected).sqrt();
        if projected_length <= 1.0e-9 {
            // The great circle lies in a horizontal plane (its normal is
            // parallel to the z axis): every point on it is within
            // asin(projected_length) of altitude zero. The old full-sky
            // fallback over-widened horizontal panel edges — for a detector
            // aligned with a panel edge this selected every sky row even
            // though the mapped arc stays at the horizon.
            let amplitude = projected_length.clamp(0.0, 1.0).asin().to_degrees();
            altitude_max = altitude_max.max(amplitude);
            altitude_min = altitude_min.min(-amplitude);
            continue;
        }
        let highest = [
            projected[0] / projected_length,
            projected[1] / projected_length,
            projected[2] / projected_length,
        ];
        if on_arc(a, highest, b, arc) {
            altitude_max = altitude_max.max(altitude_degrees(highest));
        }
        let lowest = [-highest[0], -highest[1], -highest[2]];
        if on_arc(a, lowest, b, arc) {
            altitude_min = altitude_min.min(altitude_degrees(lowest));
        }
    }
    altitude_max = (altitude_max + ANGLE_EPSILON + margin).min(90.0);
    altitude_min = (altitude_min - ANGLE_EPSILON - margin).max(-90.0);
    full_azimuth = full_azimuth || altitude_max >= POLE_AZIMUTH_FALLBACK_DEGREES;
    if altitude_max < 0.0 {
        // The catalog only holds sun-up instants, so no cell can match.
        return Some(CellRange { row_start: 0, row_end: 0, column_ranges: Vec::new() });
    }
    let row_start = clamp_row((altitude_min + 90.0) / 2.0 - 1.0, grid.altitude_cells);
    let row_end = clamp_row((altitude_max + 90.0) / 2.0 + 1.0, grid.altitude_cells);
    if full_azimuth {
        return Some(CellRange {
            row_start,
            row_end,
            column_ranges: vec![(0, grid.azimuth_cells - 1)],
        });
    }
    let mut azimuth_min = f64::INFINITY;
    let mut azimuth_max = f64::NEG_INFINITY;
    for corner in &mapped {
        let azimuth = azimuth_degrees(*corner);
        azimuth_min = azimuth_min.min(azimuth);
        azimuth_max = azimuth_max.max(azimuth);
    }
    // Away from the pole, widen the vertex interval by the longest edge and a
    // margin. Near the pole we already widened to every azimuth column because
    // azimuth can change much faster than the great-circle arc length.
    let delta = max_edge + ANGLE_EPSILON + 1.0 + margin;
    if (azimuth_max - azimuth_min) + 2.0 * delta >= 360.0 {
        return Some(CellRange {
            row_start,
            row_end,
            column_ranges: vec![(0, grid.azimuth_cells - 1)],
        });
    }
    let low = azimuth_min - delta;
    let width = (azimuth_max - azimuth_min) + 2.0 * delta;
    let start = low.rem_euclid(360.0);
    let mut column_ranges = Vec::new();
    if start + width <= 360.0 {
        column_ranges.push((clamp_column(start - 1.0), clamp_column(start + width + 1.0)));
    } else {
        column_ranges.push((clamp_column(start - 1.0), 359));
        column_ranges.push((0, clamp_column(start + width + 1.0 - 360.0)));
    }
    Some(CellRange { row_start, row_end, column_ranges })
}

/// Two-dimensional prefix sums of the sky-grid CSR (review §7.1).
///
/// `times[r, c]` is the number of catalog samples in cell `(r, c)` and
/// `items[r, c]` is `ceil(times / 64)`, the exact Legacy tile count emitted
/// by the worklist shader for a full cell. Both tables are padded to
/// `(rows + 1) * (cols + 1)` so a closed cell rectangle is four reads.
#[derive(Clone, Debug)]
pub struct SkyGridPrefix {
    rows: u32,
    cols: u32,
    times: Vec<u64>,
    items: Vec<u64>,
}

impl SkyGridPrefix {
    /// Interleaved inclusive sums, with the leading zero row/column retained.
    /// A valid u32 CSR has at most u32::MAX samples and at most as many tiles.
    pub fn gpu_table(&self) -> Option<Vec<[u32; 2]>> {
        self.times.iter().zip(&self.items).map(|(&t, &i)| {
            Some([u32::try_from(t).ok()?, u32::try_from(i).ok()?])
        }).collect()
    }

    pub fn build(grid: &SkyGrid) -> Option<Self> {
        let rows = grid.altitude_cells;
        let cols = grid.azimuth_cells;
        let cells = (rows as usize).checked_mul(cols as usize)?;
        if rows == 0 || cols == 0 || grid.cell_start.len() < cells + 1 {
            return None;
        }
        let stride = cols as usize + 1;
        let mut times = vec![0_u64; (rows as usize + 1) * stride];
        let mut items = vec![0_u64; (rows as usize + 1) * stride];
        for row in 0..rows as usize {
            let mut row_times = 0_u64;
            let mut row_items = 0_u64;
            for col in 0..cols as usize {
                let cell = row * cols as usize + col;
                let start = *grid.cell_start.get(cell)? as usize;
                let end = *grid.cell_start.get(cell + 1)? as usize;
                if start > end || end > grid.cell_times.len() {
                    return None;
                }
                let count = (end - start) as u64;
                let tiles = count.div_ceil(64);
                row_times = row_times.checked_add(count)?;
                row_items = row_items.checked_add(tiles)?;
                let index = (row + 1) * stride + col + 1;
                times[index] = times[row * stride + col + 1]
                    .checked_add(row_times)?;
                items[index] = items[row * stride + col + 1]
                    .checked_add(row_items)?;
            }
        }
        Some(Self { rows, cols, times, items })
    }

    /// Closed, clamped cell rectangle `[row_start, row_end] x [c0, c1]`.
    /// Returns `(times, items)`; an inverted/out-of-grid rectangle is `(0, 0)`.
    pub fn query(&self, row_start: u32, row_end: u32, col_start: u32, col_end: u32) -> (u64, u64) {
        if self.rows == 0 || self.cols == 0
            || row_start > row_end || col_start > col_end
            || row_start >= self.rows || col_start >= self.cols
        {
            return (0, 0);
        }
        let r0 = row_start as usize;
        let r1 = row_end.min(self.rows - 1) as usize;
        let c0 = col_start as usize;
        let c1 = col_end.min(self.cols - 1) as usize;
        let stride = self.cols as usize + 1;
        let sum = |table: &[u64]| -> u64 {
            let a = table[(r1 + 1) * stride + (c1 + 1)]
                - table[r0 * stride + (c1 + 1)];
            let b = table[(r1 + 1) * stride + c0] - table[r0 * stride + c0];
            a - b
        };
        (sum(&self.times), sum(&self.items))
    }
}

/// Reference implementation kept for parity audits: the uncached form of the
/// exact filters. The production path inlines the same steps through
/// `DirectionCache`.
#[allow(dead_code)]
fn legacy_hit(
    input: &CullInput<'_>,
    detector: &crate::CullDetector,
    first: &crate::CullGroup,
    triangle_index: u32,
    sun: [f64; 3],
    normals: &[[f64; 3]],
) -> Option<[f64; 3]> {
    let mut direction = sun;
    for normal in normals.iter().rev() {
        direction = reflect(direction, *normal);
    }
    let direction = unit(direction)?;
    if dot(direction, detector.axis) < 0.0 {
        return None;
    }
    let denominator = dot(direction, first.normal);
    if denominator.abs() <= input.options.denominator_epsilon {
        return None;
    }
    let relative = sub(first.point, detector.position);
    if dot(relative, first.normal) / denominator <= 0.0 {
        return None;
    }
    let triangle = &input.triangles[triangle_index as usize];
    if intersects(detector.position, direction, triangle, input.options.bary_epsilon) {
        Some(direction)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct CachedDirection {
    direction: [f64; 3],
    /// `dot(direction, first.normal)`; NaN means "no valid direction".
    denominator: f64,
}

/// The reflection chain + first-plane denominator for one `(sequence, time)`.
/// Independent of the detector and of the triangle being tested.
#[inline]
fn compute_cached(
    time_index: usize,
    normals: &[[f64; 3]],
    first: &crate::CullGroup,
    suns: &[[f64; 3]],
    denominator_epsilon: f64,
) -> CachedDirection {
    let mut direction = suns[time_index];
    for normal in normals.iter().rev() {
        direction = reflect(direction, *normal);
    }
    match unit(direction) {
        Some(direction) => {
            let denominator = dot(direction, first.normal);
            CachedDirection {
                direction,
                denominator: if denominator.abs() > denominator_epsilon {
                    denominator
                } else {
                    f64::NAN
                },
            }
        }
        None => CachedDirection {
            direction: [0.0; 3],
            denominator: f64::NAN,
        },
    }
}

/// Per-thread lazy cache of the reflection chain and first-plane denominator.
///
/// The chain depends only on `(sequence, time)`; this table avoids recomputing
/// it for every `(detector, triangle, time)` pair in the same shard. A `u32`
/// generation per time avoids clearing the table between sequences.
/// `denominator = NaN` marks an invalid chain (degenerate reflection or a
/// denominator at/below the epsilon), exactly where `legacy_hit` returns
/// `None`.
struct DirectionCache {
    entries: Vec<CachedDirection>,
    generations: Vec<u32>,
    generation: u32,
}

impl DirectionCache {
    fn new(len: usize) -> Self {
        Self {
            entries: vec![
                CachedDirection {
                    direction: [0.0; 3],
                    denominator: f64::NAN,
                };
                len
            ],
            generations: vec![0; len],
            generation: 0,
        }
    }

    fn ensure_len(&mut self, len: usize) {
        if self.entries.len() != len {
            *self = Self::new(len);
        }
    }

    fn begin_sequence(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generations.fill(0);
            self.generation = 1;
        }
    }

    #[inline]
    fn get(
        &mut self,
        time_index: usize,
        normals: &[[f64; 3]],
        first: &crate::CullGroup,
        suns: &[[f64; 3]],
        denominator_epsilon: f64,
    ) -> Option<([f64; 3], f64)> {
        if self.generations[time_index] != self.generation {
            let entry = compute_cached(
                time_index,
                normals,
                first,
                suns,
                denominator_epsilon,
            );
            self.entries[time_index] = entry;
            self.generations[time_index] = self.generation;
        }
        let entry = self.entries[time_index];
        if entry.denominator.is_nan() {
            None
        } else {
            Some((entry.direction, entry.denominator))
        }
    }
}

/// Uncached reflection chain, bit-identical to the cached path and to
/// `legacy_hit`. Used for single-bounce sequences over tiny plane groups,
/// where a 9.5 MB table costs more than one inline `reflect` + `sqrt`.
#[inline]
fn inline_direction(
    time_index: usize,
    normals: &[[f64; 3]],
    first: &crate::CullGroup,
    suns: &[[f64; 3]],
    denominator_epsilon: f64,
) -> Option<([f64; 3], f64)> {
    let entry = compute_cached(
        time_index,
        normals,
        first,
        suns,
        denominator_epsilon,
    );
    if entry.denominator.is_nan() {
        None
    } else {
        Some((entry.direction, entry.denominator))
    }
}

/// `FLARE_GPU_DIAG=2` rectangle dump shared with the Vulkan Stage 1 track, so
/// the two rectangles for the same (detector, sequence, triangle) can be
/// compared field by field.
fn dump_rect(detector: usize, sequence: usize, triangle: u32, range: &Option<CellRange>) {
    use std::io::Write as _;
    use std::sync::Mutex;
    static LOCK: Mutex<()> = Mutex::new(());
    let Ok(_guard) = LOCK.lock() else { return };
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"D:\Flare\.tmp\cpu_rects.csv")
    else {
        return;
    };
    match range {
        None => {
            let _ = writeln!(
                file,
                "cpu,{detector},{sequence},{triangle},3,0,89,0,359,0,0");
        }
        Some(rect) => {
            let first = rect.column_ranges.first().copied().unwrap_or((0, 0));
            let second = rect.column_ranges.get(1).copied().unwrap_or((0, 0));
            let flags = if rect.column_ranges.len() > 1 { 1 } else { 0 };
            let empty = if rect.column_ranges.is_empty() { 3 } else { flags };
            let _ = writeln!(
                file,
                "cpu,{detector},{sequence},{triangle},{empty},{},{},{},{},{},{}",
                rect.row_start, rect.row_end, first.0, first.1, second.0, second.1);
        }
    }
}

fn cull_range(
    input: &CullInput<'_>,
    grid: &SkyGrid,
    detector_start: usize,
    detector_end: usize,
) -> (Vec<CullCandidate>, [u64; 8]) {
    // 1.5.0 parity diagnostics (`FLARE_GPU_DIAG`): the same counters the GPU
    // Stage 1 accumulates, so a candidate-set difference can be attributed.
    let diagnostic = std::env::var("FLARE_GPU_DIAG")
        .map(|value| value != "0")
        .unwrap_or(false);
    let dump_rects = std::env::var("FLARE_GPU_DIAG")
        .map(|value| value == "2")
        .unwrap_or(false);
    let mut diag_pairs = 0_u64;
    let mut diag_scanned = 0_u64;
    let mut diag_dot = 0_u64;
    let mut diag_denominator = 0_u64;
    let mut diag_signed = 0_u64;
    let mut diag_moller = 0_u64;
    let mut diag_coplanar = 0_u64;
    let mut diag_aabb = 0_u64;
    let mut out = Vec::new();
    // 1.9.0: only a sequence whose first group is a single unmerged triangle
    // may keep more than one candidate per (detector, sequence, time).
    let fine_sequence: Vec<bool> = input
        .sequences
        .iter()
        .map(|sequence| {
            sequence.len() == 1
                && input
                    .group_triangles
                    .get(sequence[0] as usize)
                    .is_some_and(|triangles| triangles.len() == 1)
        })
        .collect();
    // Only needed when at least one (detector, sequence) passes the coplanar
    // early-out. A fully coplanar chunk then costs no allocation at all (the
    // P-01 cliff test).
    let mut visited: Option<Vec<u32>> = None;
    let mut cache: Option<DirectionCache> = None;
    let mut visit_generation = 0_u32;
    for (sequence_index, sequence) in input.sequences.iter().enumerate() {
        if sequence.is_empty() {
            continue;
        }
        let normals: Vec<[f64; 3]> = sequence
            .iter()
            .map(|group| input.groups[*group as usize].normal)
            .collect();
        let first = &input.groups[sequence[0] as usize];
        let triangles = &input.group_triangles[sequence[0] as usize];
        let first_bounds = input
            .group_bounds
            .get(sequence[0] as usize)
            .copied();
        // 1.4.2: a single-bounce sequence over a tiny plane group does not
        // justify a 9.5 MB direction table. The inline chain is cheaper than
        // the table's L3 misses, and the table is not even allocated when no
        // large group is present (the T3 case: 1,338 groups, 1.3 triangles).
        let use_cache = !(sequence.len() == 1 && triangles.len() < 4);
        // Cheap pre-scan: if every detector in this shard is exactly on the
        // first plane, `legacy_hit` rejects the whole sequence and no cache is
        // worth allocating.
        let mut any_detector = false;
        for detector_index in detector_start..detector_end {
            let detector = &input.detectors[detector_index];
            let relative = sub(first.point, detector.position);
            if dot(relative, first.normal) != 0.0 {
                any_detector = true;
                break;
            }
        }
        if !any_detector {
            continue;
        }
        let visited = visited.get_or_insert_with(|| vec![0_u32; input.suns.len()]);
        if use_cache {
            let cache = cache
                .get_or_insert_with(|| DirectionCache::new(input.suns.len()));
            cache.ensure_len(input.suns.len());
            cache.begin_sequence();
        }
        for detector_index in detector_start..detector_end {
            let detector = &input.detectors[detector_index];
            // The first-plane distance numerator is constant for this
            // (detector, sequence); hoisting it keeps the exact same f64
            // expression as `legacy_hit` while saving one sub+dot per time.
            let relative = sub(first.point, detector.position);
            let signed_distance = dot(relative, first.normal);
            if signed_distance == 0.0 {
                diag_coplanar += 1;
                // `legacy_hit` computes `signed_distance / denominator <= 0.0`
                // for every instant; an exactly zero numerator is never > 0, so
                // the whole (detector, sequence) pair cannot produce a hit.
                // This is the coplanar-detector cliff: previously the sky grid
                // fell back to scanning the entire catalog for every triangle.
                continue;
            }
            // 1.4.1 S1.3: if the whole first group is behind the detector's
            // hemisphere plane, no ray that passes `dot(direction, axis) >= 0`
            // can reach it. Exact: the maximum of the linear dot product over
            // the AABB is attained at a corner.
            if let Some(bounds) = first_bounds {
                if !aabb_in_front(&bounds, detector) {
                    diag_aabb += 1;
                    continue;
                }
            }
            diag_pairs += 1;
            let omega_sun = if input.options.fine_facet_mode != 0 && triangles.len() == 1 {
                crate::disability_glare::solar_disk_solid_angle(
                    input.options.solar_disk_degrees,
                )
            } else {
                0.0
            };
            for triangle_index in triangles {
                visit_generation = visit_generation.wrapping_add(1);
                if visit_generation == 0 {
                    visited.fill(0);
                    visit_generation = 1;
                }
                let triangle = &input.triangles[*triangle_index as usize];
                // 1.9.0 fine facets: one view ray per unmerged triangle whose
                // `2 beta` cone can reach the solar disk. The cell range is a
                // conservative superset of the accepted sun directions, so it
                // must include the same `solar_half + 2 beta + 1e-4 rad`
                // window (including across the horizon) before any horizon
                // empty-range early return.
                let fine_branch = input.options.fine_facet_mode != 0
                    && triangles.len() == 1
                    && {
                        let omega = crate::fine_facet::triangle_solid_angle(
                            detector.position,
                            triangle.a,
                            triangle.b,
                            triangle.c,
                        );
                        omega_sun > 0.0
                            && omega
                                <= input.options.fine_facet_omega_ratio * omega_sun
                    };
                let fine_limit_deg = if fine_branch {
                    crate::fine_facet::fine_facet_accept_limit_deg(
                        detector.position,
                        triangle.a,
                        triangle.b,
                        triangle.c,
                        input.options.solar_disk_degrees,
                    )
                } else {
                    0.0
                };
                let range = mapped_cell_range(
                    grid, detector, &normals, triangle,
                    if fine_branch { fine_limit_deg } else { 0.0 },
                );
                if dump_rects && detector_index == 0 {
                    dump_rect(detector_index, sequence_index, *triangle_index, &range);
                }
                let fine_limit = if fine_branch {
                    fine_limit_deg.to_radians().cos()
                } else {
                    0.0
                };
                let mut scan = |time_index: usize, out: &mut Vec<CullCandidate>| {
                    if visited[time_index] == visit_generation {
                        return;
                    }
                    visited[time_index] = visit_generation;
                    diag_scanned += 1;
                    if fine_branch {
                        let center = [
                            (triangle.a[0] + triangle.b[0] + triangle.c[0]) / 3.0,
                            (triangle.a[1] + triangle.b[1] + triangle.c[1]) / 3.0,
                            (triangle.a[2] + triangle.b[2] + triangle.c[2]) / 3.0,
                        ];
                        let Some(view) = unit(sub(center, detector.position)) else {
                            return;
                        };
                        if dot(view, detector.axis) < 0.0 {
                            return;
                        }
                        let outgoing = reflect(view, first.normal);
                        if dot(outgoing, input.suns[time_index]) < fine_limit {
                            return;
                        }
                        out.push(CullCandidate {
                            detector_index: detector_index as u32,
                            sequence_index: sequence_index as u32,
                            time_index: time_index as u32,
                            triangle_index: *triangle_index,
                            direction: view,
                        });
                        return;
                    }
                    let resolved = if use_cache {
                        cache
                            .as_mut()
                            .expect("direction cache")
                            .get(
                                time_index,
                                &normals,
                                first,
                                input.suns,
                                input.options.denominator_epsilon,
                            )
                    } else {
                        inline_direction(
                            time_index,
                            &normals,
                            first,
                            input.suns,
                            input.options.denominator_epsilon,
                        )
                    };
                    let Some((direction, denominator)) = resolved else {
                        diag_denominator += 1;
                        return;
                    };
                    if dot(direction, detector.axis) < 0.0 {
                        diag_dot += 1;
                        return;
                    }
                    if signed_distance / denominator <= 0.0 {
                        diag_signed += 1;
                        return;
                    }
                    if intersects(
                        detector.position,
                        direction,
                        triangle,
                        input.options.bary_epsilon,
                    ) {
                        diag_moller += 1;
                        out.push(CullCandidate {
                            detector_index: detector_index as u32,
                            sequence_index: sequence_index as u32,
                            time_index: time_index as u32,
                            triangle_index: *triangle_index,
                            direction,
                        });
                    }
                };
                match range {
                    None => {
                        for time_index in 0..input.suns.len() {
                            scan(time_index, &mut out);
                        }
                    }
                    Some(range) => {
                        for range_index in &range.column_ranges {
                            for row in range.row_start..=range.row_end {
                                for column in range_index.0..=range_index.1 {
                                    let cell = row * grid.azimuth_cells + column;
                                    for time_index in grid.times(cell) {
                                        scan(*time_index as usize, &mut out);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort_unstable_by_key(|candidate| {
        (candidate.detector_index, candidate.sequence_index,
         candidate.time_index, candidate.triangle_index)
    });
    // 1.9.0: fine-facet mode keeps one candidate per triangle; the legacy
    // path keeps the first triangle only, exactly like 1.8.0.
    let keep_triangles = input.options.fine_facet_mode != 0;
    out.dedup_by_key(|candidate| {
        (
            candidate.detector_index,
            candidate.sequence_index,
            candidate.time_index,
            if keep_triangles && fine_sequence[candidate.sequence_index as usize] {
                candidate.triangle_index
            } else {
                0
            },
        )
    });
    let _ = diagnostic;
    (
        out,
        [
            diag_pairs,
            diag_scanned,
            diag_dot,
            diag_denominator,
            diag_signed,
            diag_moller,
            diag_coplanar,
            diag_aabb,
        ],
    )
}

/// Sky-grid culling; the candidate set equals `cull_targets` exactly.
pub fn cull_targets_skygrid(input: &CullInput<'_>, grid: &SkyGrid) -> Vec<CullCandidate> {
    let detector_count = input.detectors.len();
    if detector_count == 0 {
        return Vec::new();
    }
    let threads = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .max(1)
        .min(detector_count);
    let chunk = detector_count.div_ceil(threads);
    let mut shards = Vec::with_capacity(threads);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        let mut start = 0;
        while start < detector_count {
            let end = (start + chunk).min(detector_count);
            handles.push(scope.spawn(move || cull_range(input, grid, start, end)));
            start = end;
        }
        for handle in handles {
            shards.push(handle.join().expect("sky-grid cull shard"));
        }
    });
    let mut candidates = Vec::new();
    let mut totals = [0_u64; 8];
    for (shard, counters) in shards {
        candidates.extend(shard);
        for (slot, value) in counters.iter().enumerate() {
            totals[slot] += *value;
        }
    }
    if std::env::var("FLARE_GPU_DIAG").map(|value| value != "0").unwrap_or(false) {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(r"D:\Flare\.tmp\cpu_cull_diag.csv")
        {
            let _ = writeln!(
                file,
                "{},{},{},{},{},{},{},{},{}",
                detector_count,
                totals[0],
                totals[1],
                totals[2],
                totals[3],
                totals[4],
                totals[5],
                totals[6],
                totals[7],
            );
        }
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::culling::{cull_targets, CullGroup, CullTriangle};
    use crate::solar::{SolarSample, SkyGrid};

    fn grid_for(suns: &[[f64; 3]]) -> SkyGrid {
        let samples: Vec<SolarSample> = suns
            .iter()
            .enumerate()
            .map(|(index, sun)| SolarSample {
                year: 2026,
                month: 6,
                day: 1,
                hour: index as u32 % 24,
                minute: 0.0,
                altitude_degrees: altitude_degrees(*sun),
                azimuth_degrees: azimuth_degrees(*sun),
                direction: *sun,
                illuminance: 0.0,
                dni_w_m2: 0.0,
                hoy: index as f64,
            })
            .collect();
        SkyGrid::build(&samples)
    }

    fn unit_vec(values: [f64; 3]) -> [f64; 3] {
        unit(values).expect("unit vector")
    }

    fn direction(azimuth: f64, altitude: f64) -> [f64; 3] {
        let azimuth = azimuth.to_radians();
        let altitude = altitude.to_radians();
        unit_vec([
            azimuth.sin() * altitude.cos(),
            -azimuth.cos() * altitude.cos(),
            altitude.sin(),
        ])
    }

    fn bounds_for(
        group_triangles: &[Vec<u32>],
        triangles: &[CullTriangle],
    ) -> Vec<[f64; 6]> {
        group_triangles
            .iter()
            .map(|ids| {
                if ids.is_empty() {
                    return [0.0; 6];
                }
                let mut bounds = [
                    f64::INFINITY, f64::INFINITY, f64::INFINITY,
                    f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY,
                ];
                for &identifier in ids {
                    let triangle = &triangles[identifier as usize];
                    for point in [triangle.a, triangle.b, triangle.c] {
                        for axis in 0..3 {
                            if point[axis] < bounds[axis] {
                                bounds[axis] = point[axis];
                            }
                            if point[axis] > bounds[axis + 3] {
                                bounds[axis + 3] = point[axis];
                            }
                        }
                    }
                }
                bounds
            })
            .collect()
    }

    fn compare(detectors: &[crate::CullDetector], groups: &[CullGroup],
               sequences: &[Vec<u32>], group_triangles: &[Vec<u32>],
               triangles: &[CullTriangle], suns: &[[f64; 3]]) {
        let grid = grid_for(suns);
        let group_bounds = bounds_for(group_triangles, triangles);
        let input = CullInput {
            detectors,
            suns,
            groups,
            sequences,
            group_triangles,
            group_bounds: &group_bounds,
            triangles,
            options: crate::CullOptions::default(),
        };
        let brute: Vec<(u32, u32, u32, u32)> = cull_targets(&input)
            .into_iter()
            .map(|c| (c.detector_index, c.sequence_index, c.time_index, c.triangle_index))
            .collect();
        let sky: Vec<(u32, u32, u32, u32)> = cull_targets_skygrid(&input, &grid)
            .into_iter()
            .map(|c| (c.detector_index, c.sequence_index, c.time_index, c.triangle_index))
            .collect();
        assert_eq!(sky, brute);
    }

    #[test]
    fn group_aabb_hemisphere_rejection_is_exact() {
        // Box on the y=0 plane; detector at y=5.
        let bounds = [-2.0, 0.0, -2.0, 2.0, 0.0, 2.0];
        let looking_down = crate::CullDetector {
            position: [0.0, 5.0, 0.0],
            axis: [0.0, -1.0, 0.0],
        };
        let looking_up = crate::CullDetector {
            position: [0.0, 5.0, 0.0],
            axis: [0.0, 1.0, 0.0],
        };
        assert!(aabb_in_front(&bounds, &looking_down));
        assert!(!aabb_in_front(&bounds, &looking_up));
        // A degenerate axis keeps the legacy behaviour (no rejection).
        let degenerate = crate::CullDetector {
            position: [0.0, 5.0, 0.0],
            axis: [0.0, 0.0, 0.0],
        };
        assert!(aabb_in_front(&bounds, &degenerate));
        // A detector inside the box is always in front.
        let inside = crate::CullDetector {
            position: [0.0, 0.0, 0.0],
            axis: [0.0, 1.0, 0.0],
        };
        assert!(aabb_in_front(&bounds, &inside));
    }

    #[test]
    fn skygrid_matches_brute_on_the_t_edge_cases() {
        // T-EDGE-1: near-coplanar sibling, shared edge through the origin.
        let a = [0.0, 0.0, 0.0];
        let b = [0.0, 0.0, 2.0];
        let small = [0.2, 0.0, 1.0];
        let large = [-5.0, 0.006, 1.0];
        let normal = unit_vec(cross(sub(b, a), sub(small, a)));
        let groups = [CullGroup { normal, point: a }];
        let triangles = [
            CullTriangle { a, b, c: small },
            CullTriangle { a: b, b: large, c: a },
        ];
        let detectors = [crate::CullDetector {
            position: [-0.5, -1.0, 0.3],
            axis: [0.0, 0.0, 1.0],
        }];
        let suns = [unit_vec([-0.3, -1.0, 0.4])];
        compare(&detectors, &groups, &[vec![0u32]], &[vec![0u32, 1]], &triangles, &suns);

        // T-EDGE-2 corrected: two equal-altitude suns plus their midpoint.
        let wall_group = CullGroup { normal: [0.0, -1.0, 0.0], point: [-80.0, 10.0, -40.0] };
        let wall = CullTriangle {
            a: [-80.0, 10.0, -40.0],
            b: [80.0, 10.0, -40.0],
            c: [0.0, 10.0, 80.0],
        };
        let first = direction(-20.0, 30.0);
        let second = direction(20.0, 30.0);
        let midpoint = unit_vec([
            first[0] + second[0], first[1] + second[1], first[2] + second[2],
        ]);
        let detectors = [crate::CullDetector {
            position: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
        }];
        compare(&detectors, &[wall_group], &[vec![0u32]], &[vec![0u32]], &[wall],
                &[first, second, midpoint]);

        // Wraparound suns.
        let wrap_suns = [direction(-1.0, 20.0), direction(1.0, 20.0)];
        compare(&detectors, &[wall_group], &[vec![0u32]], &[vec![0u32]], &[wall], &wrap_suns);

        // Zenith: horizontal mirror below the detector.
        let mirror = CullTriangle {
            a: [-40.0, -40.0, 0.0],
            b: [40.0, -40.0, 0.0],
            c: [40.0, 40.0, 0.0],
        };
        let mirror_group = CullGroup { normal: [0.0, 0.0, 1.0], point: [-40.0, -40.0, 0.0] };
        let detectors = [crate::CullDetector {
            position: [0.37, 0.0, 10.0],
            axis: [0.0, 0.0, -1.0],
        }];
        let zenith_suns = [
            unit_vec([0.02, -0.01, 0.99975]),
            unit_vec([0.005, -0.002, 0.999985]),
        ];
        compare(&detectors, &[mirror_group], &[vec![0u32]], &[vec![0u32]], &[mirror],
                &zenith_suns);
    }

    #[test]
    fn skygrid_matches_brute_on_random_scenes() {
        let mut seed = 424242_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as f64) / ((1u64 << 31) as f64) - 1.0
        };
        for _ in 0..40 {
            let mut triangles = Vec::new();
            for _ in 0..3 {
                let base = [next() * 4.0, next() * 4.0, next() * 4.0];
                triangles.push(CullTriangle {
                    a: base,
                    b: [base[0] + next().abs() + 0.5, base[1] + next() * 0.5,
                        base[2] + next() * 0.5],
                    c: [base[0] + next() * 0.5, base[1] + next() * 0.5,
                        base[2] + next().abs() + 0.5],
                });
            }
            let mut groups = Vec::new();
            let mut group_triangles: Vec<Vec<u32>> = Vec::new();
            for (index, triangle) in triangles.iter().enumerate() {
                let edge_one = sub(triangle.b, triangle.a);
                let edge_two = sub(triangle.c, triangle.a);
                if let Some(normal) = unit(cross(edge_one, edge_two)) {
                    groups.push(CullGroup { normal, point: triangle.a });
                    group_triangles.push(vec![index as u32]);
                }
            }
            if groups.len() < 2 {
                continue;
            }
            let detectors: Vec<crate::CullDetector> = (0..2)
                .map(|_| crate::CullDetector {
                    position: [next() * 3.0, next() * 3.0, next() * 3.0],
                    axis: [0.0, 0.0, 1.0],
                })
                .collect();
            let suns: Vec<[f64; 3]> = (0..60)
                .map(|_| unit_vec([next(), next(), next().abs() + 0.1]))
                .collect();
            let sequences: Vec<Vec<u32>> = (0..groups.len() as u32).map(|g| vec![g]).collect();
            compare(&detectors, &groups, &sequences, &group_triangles, &triangles, &suns);
        }
    }

    #[test]
    fn skygrid_matches_brute_with_the_production_catalog() {
        // Build the grid through solar::generate, exactly like the pipeline.
        // A hand-made SolarSample list hid an azimuth-convention mismatch once,
        // so the regression uses the production path.
        let catalog = crate::solar::generate(&crate::solar::SolarOptions {
            year: 2026,
            months: vec![6],
            days: vec![21],
            hours: vec![8, 10, 12, 14, 16],
            time_step_minutes: Some(10.0),
            ..crate::solar::SolarOptions::default()
        })
        .expect("catalog");
        let suns: Vec<[f64; 3]> = catalog.samples.iter().map(|s| s.direction).collect();
        let mut seed = 99991_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as f64) / ((1u64 << 31) as f64) - 1.0
        };
        for _ in 0..20 {
            let base = [next() * 4.0, next() * 4.0 + 6.0, next() * 4.0];
            let triangle = CullTriangle {
                a: base,
                b: [base[0] + next().abs() + 0.5, base[1] + next() * 0.3,
                    base[2] + next() * 0.3],
                c: [base[0] + next() * 0.3, base[1] + next() * 0.3,
                    base[2] + next().abs() + 0.5],
            };
            let normal = match unit_vec(cross(sub(triangle.b, triangle.a),
                                             sub(triangle.c, triangle.a))) {
                normal => normal,
            };
            let groups = [CullGroup { normal, point: triangle.a }];
            let detectors = [crate::CullDetector {
                position: [next() * 2.0, 0.0, next() * 2.0],
                axis: [0.0, 0.0, 1.0],
            }];
            compare(&detectors, &groups, &[vec![0u32]], &[vec![0u32]],
                    &[triangle], &suns);
        }
    }

    #[test]
    fn near_pole_azimuth_spread_uses_the_full_conservative_range() {
        let grid = grid_for(&[direction(0.0, 10.0)]);
        let detector = crate::CullDetector {
            position: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
        };
        let triangle = CullTriangle {
            a: direction(0.0, 89.0),
            b: direction(90.0, 89.0),
            c: direction(180.0, 89.0),
        };
        let range = mapped_cell_range(&grid, &detector, &[], &triangle, 0.0)
            .expect("nondegenerate near-pole triangle");
        assert_eq!(range.column_ranges, vec![(0, grid.azimuth_cells - 1)]);
    }

    #[test]
    fn horizontal_mapped_edge_keeps_the_real_altitude_range() {
        // Detector at (0, 0, 1), identity reflection chain. The mapped corners
        // are (1,0,0), (0,1,0), (0, cos 30, sin 30): A-B is a horizontal
        // great-circle edge and C is at altitude 30 deg. The old degenerate
        // branch treated every horizontal edge as a full-sky great circle
        // and forced altitude_max=90 / every azimuth column.
        let grid = grid_for(&[direction(0.0, 30.0)]);
        let detector = crate::CullDetector {
            position: [0.0, 0.0, 1.0],
            axis: [0.0, 0.0, 1.0],
        };
        let triangle = CullTriangle {
            a: [1.0, 0.0, 1.0],
            b: [0.0, 1.0, 1.0],
            c: [0.0, 0.866_025_403_784_438_6, 1.5],
        };
        let range = mapped_cell_range(&grid, &detector, &[], &triangle, 0.0)
            .expect("nondegenerate horizontal-edge triangle");
        assert!(
            range.row_end < 75,
            "unexpected full-sky row range: {}",
            range.row_end
        );
        assert!(range.row_end >= 60, "row range too narrow: {}", range.row_end);
    }

    #[test]
    fn horizontal_panel_edge_aligns_without_widening_sky_rows() {
        // Vertical mirror at x=10 with a horizontal top edge at z=4.5. For
        // detector heights on, just below and just above the edge height the
        // mapped horizontal edge stays near altitude zero; none of these
        // heights may trigger the old full-sky row range.
        let grid = grid_for(&[direction(0.0, 30.0)]);
        let normal = [-1.0, 0.0, 0.0];
        let normals = [normal];
        let triangle = CullTriangle {
            a: [10.0, -1.0, 4.5],
            b: [10.0, 1.0, 4.5],
            c: [10.0, -1.0, 5.5],
        };
        for height in [4.5, 4.5 - 1.0e-7, 4.5 + 1.0e-7, 4.49, 4.51] {
            let detector = crate::CullDetector {
                position: [0.0, 0.0, height],
                axis: [1.0, 0.0, 0.0],
            };
            let range = mapped_cell_range(&grid, &detector, &normals, &triangle, 0.0)
                .expect("nondegenerate vertical panel triangle");
            assert!(
                range.row_end < 89,
                "height {height} triggered full-sky row_end={}",
                range.row_end
            );
        }
    }

    #[test]
    fn london_horizon_fine_facet_keeps_positive_coverage() {
        // Review Appendix A: a far, tiny unmerged triangle whose mapped
        // spherical triangle is below the horizon, but its 2*beta + solar-disk
        // acceptance window overlaps sun samples 46007, 46008 and 209918.
        let cat = crate::generate(&crate::SolarOptions {
            year: 2001,
            latitude: 51.5113,
            longitude: -0.0836,
            timezone: 0.0,
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cat.samples.len(), 264_353);
        let suns: Vec<_> = cat.samples.iter().map(|s| s.direction).collect();
        let p = [0.0, 0.0, 0.0];
        let n = [1.0, 0.0, 0.0];
        let tr = CullTriangle {
            a: [1000.0, 0.25, -1.25],
            b: [1000.0, 2.25, -1.25],
            c: [1000.0, 1.25, f64::from(-1.2492_f32)],
        };
        let input = CullInput {
            detectors: &[crate::CullDetector { position: p, axis: n }],
            suns: &suns,
            groups: &[CullGroup { normal: n, point: tr.a }],
            sequences: &[vec![0]],
            group_triangles: &[vec![0]],
            group_bounds: &[[1000.0, 0.25, -1.25, 1000.0, 2.25, tr.c[2]]],
            triangles: &[tr],
            options: crate::CullOptions {
                fine_facet_mode: 1,
                fine_facet_omega_ratio: 1.0,
                solar_disk_degrees: 0.266,
                ..Default::default()
            },
        };
        let brute = cull_targets(&input);
        let sky = cull_targets_skygrid(&input, &cat.grid);
        let prepared = crate::fine_facet::prepare_fine_facet(
            p, tr.a, tr.b, tr.c, 0.266, 1.0, crate::FineFacetMode::Auto,
        );
        let mut positive = Vec::new();
        let mut missing = Vec::new();
        for c in &brute {
            let sun = suns[c.time_index as usize];
            if let crate::FineFacetDecision::Fill(f) =
                prepared.evaluate(p, sun, tr.a, tr.b, tr.c)
            {
                if f.fill > 0.0 && f.coverage > 0.0 {
                    positive.push(c.time_index);
                    if !sky.iter().any(|k| {
                        k.detector_index == c.detector_index
                            && k.sequence_index == c.sequence_index
                            && k.time_index == c.time_index
                            && k.triangle_index == c.triangle_index
                    }) {
                        missing.push(c.time_index);
                    }
                }
            }
        }
        positive.sort_unstable();
        assert_eq!(positive, vec![46007, 46008, 209918]);
        assert!(missing.is_empty(), "missing positive-coverage samples: {missing:?}");
        // The fix must keep a tight horizon rectangle, not fall back to the
        // whole sky: BOTH altitude rows and azimuth columns stay local.
        let detector = crate::CullDetector { position: p, axis: n };
        let limit = crate::fine_facet::fine_facet_accept_limit_deg(
            p, tr.a, tr.b, tr.c, 0.266,
        );
        let range = mapped_cell_range(&cat.grid, &detector, &[n], &tr, limit)
            .expect("horizon fine triangle range");
        assert!(range.row_end < 60, "unexpected altitude range {range:?}");
        assert!(
            !(range.column_ranges == vec![(0, 359)]),
            "unexpected full-azimuth fallback: {range:?}"
        );
    }

    #[test]
    fn mapped_triangle_covering_zenith_widens_to_pole() {
        let grid = grid_for(&[direction(0.0, 10.0)]);
        let detector = crate::CullDetector {
            position: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
        };
        let point = |azimuth: f64| -> [f64; 3] {
            let direction = direction(azimuth, 80.0);
            [direction[0] * 10.0, direction[1] * 10.0, direction[2] * 10.0]
        };
        let triangle = CullTriangle {
            a: point(0.0),
            b: point(120.0),
            c: point(240.0),
        };
        let range = mapped_cell_range(&grid, &detector, &[], &triangle, 0.0)
            .expect("zenith-containing mapped triangle");
        assert_eq!(range.row_end, grid.altitude_cells - 1);
        assert_eq!(range.column_ranges, vec![(0, grid.azimuth_cells - 1)]);
    }

    #[test]
    fn degenerate_detector_on_the_triangle_plane_falls_back() {
        // The detector lies exactly in the triangle's plane: the mapped
        // corners are coplanar, so the sky grid must scan every instant.
        let triangle = CullTriangle {
            a: [-1.0, 0.0, -1.0],
            b: [1.0, 0.0, -1.0],
            c: [0.0, 0.0, 1.0],
        };
        let groups = [CullGroup { normal: [0.0, 1.0, 0.0], point: [-1.0, 0.0, -1.0] }];
        let detectors = [crate::CullDetector {
            position: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
        }];
        let suns = [unit_vec([0.0, -1.0, 0.2])];
        compare(&detectors, &groups, &[vec![0u32]], &[vec![0u32]], &[triangle], &suns);
    }

    #[test]
    fn skygrid_prefix_matches_the_review_full_sky_totals() {
        let catalog = crate::solar::generate(&crate::solar::SolarOptions {
            year: 2001,
            latitude: 51.5113,
            longitude: -0.0836,
            timezone: 0.0,
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
            ..Default::default()
        })
        .expect("London catalog");
        assert_eq!(catalog.samples.len(), 264_353);
        let prefix = SkyGridPrefix::build(&catalog.grid).expect("prefix");
        assert_eq!(
            prefix.query(0, 89, 0, 359),
            (264_353, 6_148),
            "full-sky CSR totals must match review §7.1"
        );
        // A single cell equals ceil_div(times,64) items; rectangles add up.
        let cell = catalog.grid.altitude_cells - 1;
        let (times, items) = prefix.query(cell, cell, 0, 0);
        assert_eq!(items, times.div_ceil(64));
        let split = prefix.query(0, 44, 0, 359);
        let rest = prefix.query(45, 89, 0, 359);
        assert_eq!(
            (split.0 + rest.0, split.1 + rest.1),
            prefix.query(0, 89, 0, 359)
        );
        assert_eq!(prefix.query(89, 0, 0, 0), (0, 0));
    }
}
