//! Host-side analytic culling for known sun directions (M2).
//!
//! The culling stage reproduces the legacy target-generation filters exactly
//! (direction validity, hemisphere axis, first-plane positive distance) and
//! then keeps a ray only when it hits at least one triangle of its first plane
//! group. Every triangle of the group is tested with a conservative
//! Moller-Trumbore test: a ray that misses all of them can never be accepted
//! for that sequence, so dropping it cannot change the accepted path set.
//! Rays that hit a triangle stay candidates; occlusion, the actual hit
//! sequence and the solar disk are still decided by the real tracer.
//!
//! The reflection direction of a sequence does not depend on the detector, so
//! it is computed once per (sequence, time) and shared by every detector. That
//! is the deduplication the Python streaming pipeline could not do without
//! materializing a full direction table.

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug)]
pub struct CullGroup {
    pub normal: [f64; 3],
    pub point: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct CullDetector {
    pub position: [f64; 3],
    pub axis: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct CullTriangle {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub c: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CullCandidate {
    pub detector_index: u32,
    pub sequence_index: u32,
    pub time_index: u32,
    pub triangle_index: u32,
    pub direction: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct CullOptions {
    /// Denominator below which the first-plane solve is treated as parallel;
    /// matches the 1e-12 guard in targeting.py.
    pub denominator_epsilon: f64,
    /// Barycentric slack. Positive values only widen the acceptance region, so
    /// a rounding difference between this test and the tracer can only keep a
    /// candidate, never drop a path the tracer would have accepted.
    pub bary_epsilon: f64,
    /// 1.9.0: 0 = 1.8.0 exact specular candidates, 1/2 = also emit one view ray
    /// per unmerged fine facet whose `2 beta` cone can reach the solar disk.
    pub fine_facet_mode: u8,
    /// 1.9.0: solar disk angular radius in degrees (the fine cone centre).
    pub solar_disk_degrees: f64,
    /// 1.9.0 automatic fine-facet cutoff, `Omega <= ratio * Omega_sun`.
    pub fine_facet_omega_ratio: f64,
}

impl Default for CullOptions {
    fn default() -> Self {
        Self {
            denominator_epsilon: 1.0e-12,
            bary_epsilon: 1.0e-5,
            fine_facet_mode: 0,
            solar_disk_degrees: 0.266,
            fine_facet_omega_ratio: 1.0,
        }
    }
}

#[derive(Clone, Copy)]
pub struct CullInput<'a> {
    pub detectors: &'a [CullDetector],
    /// Unit sun directions from the catalog, in time order.
    pub suns: &'a [[f64; 3]],
    pub groups: &'a [CullGroup],
    /// Group ids per sequence, in the legacy reflection order.
    pub sequences: &'a [Vec<u32>],
    /// Triangle ids per group, in scene triangle order.
    pub group_triangles: &'a [Vec<u32>],
    /// `[min_x, min_y, min_z, max_x, max_y, max_z]` per plane group. Used for
    /// an exact hemisphere pre-rejection; empty disables the test.
    pub group_bounds: &'a [[f64; 6]],
    pub triangles: &'a [CullTriangle],
    pub options: CullOptions,
}

pub(crate) fn dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

pub(crate) fn sub(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [first[0] - second[0], first[1] - second[1], first[2] - second[2]]
}

pub(crate) fn cross(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

/// One reflection about a unit normal; direction need not be unit.
pub(crate) fn reflect(direction: [f64; 3], normal: [f64; 3]) -> [f64; 3] {
    let projection = 2.0 * dot(direction, normal);
    [
        direction[0] - projection * normal[0],
        direction[1] - projection * normal[1],
        direction[2] - projection * normal[2],
    ]
}

/// Unit vector or None below the 1e-15 length guard of _unit_target.
pub(crate) fn unit(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

fn add(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [first[0] + second[0], first[1] + second[1], first[2] + second[2]]
}

fn scale(value: [f64; 3], factor: f64) -> [f64; 3] {
    [value[0] * factor, value[1] * factor, value[2] * factor]
}

fn length(value: [f64; 3]) -> f64 {
    dot(value, value).sqrt()
}

/// Euclidean distance from a point to a triangle (Ericson's closest point).
/// Used by the user-facing detector-to-mesh distance cutoff.
pub fn point_triangle_distance(
    point: [f64; 3],
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
) -> f64 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(point, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return length(ap);
    }
    let bp = sub(point, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return length(bp);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return length(sub(point, add(a, scale(ab, v))));
    }
    let cp = sub(point, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return length(cp);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return length(sub(point, add(a, scale(ac, w))));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return length(sub(point, add(b, scale(sub(c, b), w))));
    }
    let denominator = 1.0 / (va + vb + vc);
    let v = vb * denominator;
    let w = vc * denominator;
    let closest = add(a, add(scale(ab, v), scale(ac, w)));
    length(sub(point, closest))
}

/// Conservative Moller-Trumbore: barycentric values may fall `eps` outside.
pub fn intersects(    origin: [f64; 3],
    direction: [f64; 3],
    triangle: &CullTriangle,
    eps: f64,
) -> bool {
    let edge_one = sub(triangle.b, triangle.a);
    let edge_two = sub(triangle.c, triangle.a);
    let pvec = cross(direction, edge_two);
    let determinant = dot(edge_one, pvec);
    if determinant.abs() < 1.0e-18 {
        return false;
    }
    let inverse = determinant.recip();
    let offset = sub(origin, triangle.a);
    let u = inverse * dot(offset, pvec);
    if u < -eps || u > 1.0 + eps {
        return false;
    }
    let qvec = cross(offset, edge_one);
    let v = inverse * dot(direction, qvec);
    if v < -eps || u + v > 1.0 + eps {
        return false;
    }
    inverse * dot(edge_two, qvec) > 0.0
}

/// Cull one sequence: shared direction per time, then every detector.
fn cull_sequence(
    input: &CullInput<'_>,
    sequence_index: usize,
    sequence: &[u32],
    out: &mut Vec<CullCandidate>,
) {
    if sequence.is_empty() {
        return;
    }
    let normals: Vec<[f64; 3]> = sequence
        .iter()
        .map(|group| input.groups[*group as usize].normal)
        .collect();
    let first = input.groups[sequence[0] as usize];
    let triangles = &input.group_triangles[sequence[0] as usize];
    for (time_index, sun) in input.suns.iter().enumerate() {
        let mut direction = *sun;
        for normal in normals.iter().rev() {
            direction = reflect(direction, *normal);
        }
        let direction = match unit(direction) {
            Some(value) => value,
            None => continue,
        };
        let denominator = dot(direction, first.normal);
        if denominator.abs() <= input.options.denominator_epsilon {
            continue;
        }
        for (detector_index, detector) in input.detectors.iter().enumerate() {
            // 1.9.0 fine facets: only an unmerged singleton group emits a
            // per-facet view ray whose conservative `2 beta` cone can reach
            // the solar disk. Merged groups keep the 1.8.0 shared specular ray.
            if input.options.fine_facet_mode != 0 && triangles.len() == 1 {
                let omega_sun = crate::disability_glare::solar_disk_solid_angle(
                    input.options.solar_disk_degrees,
                );
                let mut emitted = false;
                for &triangle_index in triangles {
                    let triangle = &input.triangles[triangle_index as usize];
                    let omega = crate::fine_facet::triangle_solid_angle(
                        detector.position,
                        triangle.a,
                        triangle.b,
                        triangle.c,
                    );
                    if omega_sun <= 0.0
                        || omega > input.options.fine_facet_omega_ratio * omega_sun
                    {
                        continue;
                    }
                    let center = [
                        (triangle.a[0] + triangle.b[0] + triangle.c[0]) / 3.0,
                        (triangle.a[1] + triangle.b[1] + triangle.c[1]) / 3.0,
                        (triangle.a[2] + triangle.b[2] + triangle.c[2]) / 3.0,
                    ];
                    let Some(view) = unit(sub(center, detector.position)) else {
                        continue;
                    };
                    if dot(view, detector.axis) < 0.0 {
                        continue;
                    }
                    let outgoing = reflect(view, first.normal);
                    let beta = crate::fine_facet::triangle_angular_radius(
                        detector.position,
                        triangle.a,
                        triangle.b,
                        triangle.c,
                    );
                    let limit = (input.options.solar_disk_degrees.to_radians()
                        + 2.0 * beta)
                        .cos();
                    if dot(outgoing, *sun) < limit {
                        continue;
                    }
                    out.push(CullCandidate {
                        detector_index: detector_index as u32,
                        sequence_index: sequence_index as u32,
                        time_index: time_index as u32,
                        triangle_index,
                        direction: view,
                    });
                    emitted = true;
                }
                if emitted {
                    continue;
                }
            }
            if dot(direction, detector.axis) < 0.0 {
                continue;
            }
            let relative = sub(first.point, detector.position);
            if dot(relative, first.normal) / denominator <= 0.0 {
                continue;
            }
            for triangle_index in triangles {
                let triangle = &input.triangles[*triangle_index as usize];
                if intersects(detector.position, direction, triangle,
                              input.options.bary_epsilon) {
                    out.push(CullCandidate {
                        detector_index: detector_index as u32,
                        sequence_index: sequence_index as u32,
                        time_index: time_index as u32,
                        triangle_index: *triangle_index,
                        direction,
                    });
                    break;
                }
            }
        }
    }
}

/// Cull every (detector, sequence, time) work unit, ordered like the legacy
/// generator: detector, then sequence, then time.
pub fn cull_targets(input: &CullInput<'_>) -> Vec<CullCandidate> {
    let mut out = Vec::new();
    for (sequence_index, sequence) in input.sequences.iter().enumerate() {
        cull_sequence(input, sequence_index, sequence, &mut out);
    }
    out.sort_by(|left, right| {
        left.detector_index
            .cmp(&right.detector_index)
            .then(left.sequence_index.cmp(&right.sequence_index))
            .then(left.time_index.cmp(&right.time_index))
            .then_with(|| Ordering::Equal)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_vec(values: [f64; 3]) -> [f64; 3] {
        unit(values).expect("unit vector")
    }

    fn direction(azimuth_degrees: f64, altitude_degrees: f64) -> [f64; 3] {
        let azimuth = azimuth_degrees.to_radians();
        let altitude = altitude_degrees.to_radians();
        unit_vec([
            azimuth.sin() * altitude.cos(),
            -azimuth.cos() * altitude.cos(),
            altitude.sin(),
        ])
    }

    fn wall_group(height: f64) -> CullGroup {
        CullGroup { normal: [0.0, -1.0, 0.0], point: [-80.0, height, -40.0] }
    }

    fn wall_triangle(height: f64) -> CullTriangle {
        CullTriangle {
            a: [-80.0, height, -40.0],
            b: [80.0, height, -40.0],
            c: [0.0, height, 80.0],
        }
    }

    fn detector(position: [f64; 3]) -> CullDetector {
        CullDetector { position, axis: [0.0, 0.0, 1.0] }
    }

    #[test]
    fn reflection_chain_matches_the_composed_matrix() {
        let normals = [[0.0, 1.0, 0.0], unit_vec([0.3, 0.2, 0.9])];
        let sun = unit_vec([0.2, -1.0, 0.3]);
        let mut chained = sun;
        for normal in normals.iter().rev() {
            chained = reflect(chained, *normal);
        }
        let chained = unit_vec(chained);
        let mut matrix = [[0.0f64; 3]; 3];
        for row in 0..3 {
            let mut basis = [0.0; 3];
            basis[row] = 1.0;
            let mut value = basis;
            for normal in normals.iter().rev() {
                value = reflect(value, *normal);
            }
            for column in 0..3 {
                matrix[column][row] = value[column];
            }
        }
        let applied = [
            dot(matrix[0], sun),
            dot(matrix[1], sun),
            dot(matrix[2], sun),
        ];
        for index in 0..3 {
            assert!((chained[index] - applied[index]).abs() < 1.0e-12);
        }
    }

    #[test]
    fn legacy_filters_are_reproduced() {
        let group = wall_group(10.0);
        let triangle = wall_triangle(10.0);
        let sun = unit_vec([0.02, -0.99, 0.14]);
        let groups = [group];
        let sequences = vec![vec![0u32]];
        let group_triangles = vec![vec![0u32]];
        let triangles = [triangle];
        let options = CullOptions::default();
        let axis_cases = vec![
            // Axis points away from the reflected direction: dropped.
            CullDetector { position: [0.0, 0.0, 0.0], axis: [0.0, 0.0, -1.0] },
            // Axis points at the wall: kept.
            CullDetector { position: [0.0, 0.0, 0.0], axis: [0.0, 0.0, 1.0] },
        ];
        let input = CullInput {
            detectors: &axis_cases,
            suns: &[sun],
            groups: &groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &triangles,
            options,
        };
        let candidates = cull_targets(&input);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].detector_index, 1);

        // A sun parallel to the wall normal gives no reflection direction.
        let parallel = [0.0, 1.0, 0.0];
        let input = CullInput { suns: &[parallel], ..input };
        assert!(cull_targets(&input).is_empty());

        // A detector on the far side of the wall has a negative first distance.
        let far = vec![CullDetector { position: [0.0, 20.0, 0.0], axis: [0.0, 0.0, 1.0] }];
        let input = CullInput { detectors: &far, suns: &[sun], ..input };
        assert!(cull_targets(&input).is_empty());
    }

    #[test]
    fn moller_trumbore_matches_plane_barycentric() {
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as f64) / ((1u64 << 31) as f64) - 1.0
        };
        let mut compared = 0;
        for _ in 0..2000 {
            let triangle = CullTriangle {
                a: [next() * 5.0, next() * 5.0, next() * 5.0],
                b: [next() * 5.0, next() * 5.0, next() * 5.0],
                c: [next() * 5.0, next() * 5.0, next() * 5.0],
            };
            let origin = [next() * 10.0, next() * 10.0, next() * 10.0];
            let direction = unit_vec([next(), next(), next()]);
            let hit = intersects(origin, direction, &triangle, 0.0);
            // Independent reference: plane intersection, then barycentric.
            let edge_one = sub(triangle.b, triangle.a);
            let edge_two = sub(triangle.c, triangle.a);
            let normal = cross(edge_one, edge_two);
            let denominator = dot(normal, direction);
            if denominator.abs() < 1.0e-18 {
                assert!(!hit);
                continue;
            }
            let t = dot(normal, sub(triangle.a, origin)) / denominator;
            let point = [
                origin[0] + direction[0] * t,
                origin[1] + direction[1] * t,
                origin[2] + direction[2] * t,
            ];
            let relative = sub(point, triangle.a);
            let dot00 = dot(edge_one, edge_one);
            let dot01 = dot(edge_one, edge_two);
            let dot02 = dot(edge_one, relative);
            let dot11 = dot(edge_two, edge_two);
            let dot12 = dot(edge_two, relative);
            let denominator = dot00 * dot11 - dot01 * dot01;
            let u = (dot11 * dot02 - dot01 * dot12) / denominator;
            let v = (dot00 * dot12 - dot01 * dot02) / denominator;
            let margin = 1.0e-6;
            let inside = t > 0.0 && u >= margin && v >= margin && u + v <= 1.0 - margin;
            let outside = t <= 0.0 || u <= -margin || v <= -margin || u + v >= 1.0 + margin;
            if inside {
                assert!(hit, "reference inside but Moller-Trumbore missed");
                compared += 1;
            } else if outside {
                assert!(!hit, "reference outside but Moller-Trumbore hit");
                compared += 1;
            }
        }
        assert!(compared > 50, "too few unambiguous cases: {compared}");
    }

    #[test]
    fn near_coplanar_sibling_is_kept() {
        // The T-EDGE-1 geometry: shared edge through the origin, both planes
        // have offset 0, the normals differ by 0.0688 degrees. The small wing
        // does not contain the representative specular point; the ray hits the
        // large sibling instead. Culling must keep exactly that sibling.
        let a = [0.0, 0.0, 0.0];
        let b = [0.0, 0.0, 2.0];
        let small = [0.2, 0.0, 1.0];
        let large = [-5.0, 0.006, 1.0];
        let group = CullGroup { normal: unit_vec(cross(sub(b, a), sub(small, a))), point: a };
        let triangles = [
            CullTriangle { a, b, c: small },
            CullTriangle { a: b, b: large, c: a },
        ];
        let detectors = [detector([-0.5, -1.0, 0.3])];
        let sun = unit_vec([-0.3, -1.0, 0.4]);
        let groups = [group];
        let sequences = vec![vec![0u32]];
        let group_triangles = vec![vec![0u32, 1u32]];
        let input = CullInput {
            detectors: &detectors,
            suns: &[sun],
            groups: &groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &triangles,
            options: CullOptions::default(),
        };
        let candidates = cull_targets(&input);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].triangle_index, 1);
    }

    #[test]
    fn midpoint_of_two_vertices_cannot_reflect_on_their_plane() {
        // For a plane through A and B the specular distance of the midpoint
        // sun is -|A+B|/2 < 0, so no triangle of that plane can be hit.
        let first = direction(45.0, 8.0);
        let second = direction(335.0, 8.0);
        let third = direction(180.0, 25.0);
        let scale = 40.0;
        let points: Vec<[f64; 3]> = [first, second, third]
            .iter()
            .map(|value| [value[0] * scale, value[1] * scale, value[2] * scale])
            .collect();
        let normal = unit_vec(cross(sub(points[1], points[0]), sub(points[2], points[0])));
        let group = CullGroup { normal, point: points[0] };
        let triangles = [CullTriangle { a: points[0], b: points[1], c: points[2] }];
        let midpoint = unit_vec([
            first[0] + second[0],
            first[1] + second[1],
            first[2] + second[2],
        ]);
        let detectors = [detector([0.0, 0.0, 0.0])];
        let groups = [group];
        let sequences = vec![vec![0u32]];
        let group_triangles = vec![vec![0u32]];
        let input = CullInput {
            detectors: &detectors,
            suns: &[midpoint],
            groups: &groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &triangles,
            options: CullOptions::default(),
        };
        assert!(cull_targets(&input).is_empty());
    }

    #[test]
    fn great_circle_midpoint_of_two_suns_is_kept() {
        // The corrected T-EDGE-2 case: two equal-altitude suns and their
        // spherical midpoint (higher altitude) all reflect off the wall.
        let group = wall_group(10.0);
        let triangle = wall_triangle(10.0);
        let first = direction(-20.0, 30.0);
        let second = direction(20.0, 30.0);
        let midpoint = unit_vec([
            first[0] + second[0],
            first[1] + second[1],
            first[2] + second[2],
        ]);
        assert!(midpoint[2] > first[2]);
        let detectors = [detector([0.0, 0.0, 0.0])];
        let groups = [group];
        let sequences = vec![vec![0u32]];
        let group_triangles = vec![vec![0u32]];
        let triangles = [triangle];
        let input = CullInput {
            detectors: &detectors,
            suns: &[first, second, midpoint],
            groups: &groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &triangles,
            options: CullOptions::default(),
        };
        let candidates = cull_targets(&input);
        assert_eq!(candidates.len(), 3);
        assert_eq!(
            candidates.iter().map(|c| c.time_index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn point_triangle_distance_covers_face_edge_and_vertex() {
        let a = [0.0, 0.0, 0.0];
        let b = [2.0, 0.0, 0.0];
        let c = [0.0, 2.0, 0.0];
        // Straight above the interior: the distance is the plane offset.
        assert!((point_triangle_distance([0.5, 0.5, 3.0], a, b, c) - 3.0).abs() < 1.0e-12);
        // Beyond vertex A in the plane: distance to the vertex.
        assert!((point_triangle_distance([-3.0, 0.0, 0.0], a, b, c) - 3.0).abs() < 1.0e-12);
        // Outside edge AB: distance to the edge midpoint is 1.
        assert!((point_triangle_distance([1.0, -1.0, 0.0], a, b, c) - 1.0).abs() < 1.0e-12);
    }
}
