//! 1.9.0 fine-facet solid-angle conservation for curved curtain walls.
//!
//! A curved facade is triangulated into many small planar facets. A facet whose
//! centre reflection misses the solar disk can still have a corner (or an edge
//! patch) inside it. The 1.8.0 candidate path only accepted the centre ray, so
//! those facets disappeared from the event store and `f_fill` collapsed on
//! fine meshes. This module evaluates one triangle exactly:
//!
//! * `triangle_solid_angle` is the Oosterom-Strackee solid angle from the
//!   observer (unsigned, `atan2`, no `acos` domain trap);
//! * the three vertex rays classify the triangle against the solar disk;
//! * when the disk crosses an edge, a 7-point Dunavant rule estimates the
//!   fraction `c` of the triangle inside the disk;
//! * the conserved fill is `min(1, c * Omega / Omega_sun)`.
//!
//! The caller decides whether the triangle is `is_unmerged_tri` and whether the
//! automatic `Omega <= ratio * Omega_sun` path applies. The maths here is
//! deliberately independent of the GPU so the same function serves Stage 3,
//! the CPU cull path and the unit tests.

use crate::disability_glare::solar_disk_solid_angle;

/// 1.9.0 kernel modes. `Legacy18` must reproduce 1.8.0 exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FineFacetMode {
    /// 1.8.0 centroid-only acceptance and `patch_fill_ratio`.
    #[default]
    Legacy18,
    /// Fine-facet conservation only when `Omega <= ratio * Omega_sun`.
    Auto,
    /// Fine-facet conservation for every unmerged triangle (tests/diagnostics).
    AlwaysUnmerged,
}

impl FineFacetMode {
    pub fn from_code(code: u32) -> Self {
        match code {
            2 => Self::AlwaysUnmerged,
            1 => Self::Auto,
            _ => Self::Legacy18,
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::Legacy18 => 0,
            Self::Auto => 1,
            Self::AlwaysUnmerged => 2,
        }
    }
}

/// One triangle's fine-facet result. `q_occ` is the weighted centre of the lit
/// sub-region (for a future exact exemption/occlusion ray; the 1.9.0 first
/// release keeps the existing centre-path occlusion).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FineFacetCoverage {
    pub fill: f64,
    pub coverage: f64,
    pub solid_angle: f64,
    pub q_occ: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FineFacetDecision {
    /// Use the 1.8.0 `patch_fill_ratio` path.
    Legacy,
    /// The widened candidate is a false positive; drop it.
    Reject,
    /// Use the conserving fine-facet fill.
    Fill(FineFacetCoverage),
}

#[inline]
fn sub(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[0] - second[0],
        first[1] - second[1],
        first[2] - second[2],
    ]
}

#[inline]
fn dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

#[inline]
fn cross(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

#[inline]
fn unit(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

/// Unit normal of the triangle (orientation-independent for reflection).
pub fn triangle_normal(v0: [f64; 3], v1: [f64; 3], v2: [f64; 3]) -> Option<[f64; 3]> {
    unit(cross(sub(v1, v0), sub(v2, v0)))
}

/// Exact unsigned solid angle of the triangle as seen from `p`.
///
/// Oosterom-Strackee: `Omega = 2 atan2(|a.(b x c)|, 1 + a.b + b.c + c.a)`.
/// The returned value is in `[0, 2 pi]`; a vertex within 1e-6 m or a
/// non-finite input returns 0.0 instead of producing `NaN`.
pub fn triangle_solid_angle(
    p: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
) -> f64 {
    let a = sub(v0, p);
    let b = sub(v1, p);
    let c = sub(v2, p);
    if dot(a, a).sqrt() < 1.0e-6
        || dot(b, b).sqrt() < 1.0e-6
        || dot(c, c).sqrt() < 1.0e-6
    {
        return 0.0;
    }
    let Some(a) = unit(a) else { return 0.0; };
    let Some(b) = unit(b) else { return 0.0; };
    let Some(c) = unit(c) else { return 0.0; };
    let numerator = dot(a, cross(b, c)).abs();
    let denominator = 1.0 + dot(a, b) + dot(b, c) + dot(c, a);
    let angle = 2.0 * numerator.atan2(denominator);
    if angle.is_finite() && angle > 0.0 { angle } else { 0.0 }
}

/// Angular radius `beta = asin(min(1, R/d))` of the triangle's circumscribed
/// sphere around its centroid. The diameter of the sphere subtends `2 beta`,
/// which is the exact conservative bound for the direction change over a
/// planar triangle (a reflection is an isometry of view directions).
pub fn triangle_angular_radius(
    p: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
) -> f64 {
    let centroid = [
        (v0[0] + v1[0] + v2[0]) / 3.0,
        (v0[1] + v1[1] + v2[1]) / 3.0,
        (v0[2] + v1[2] + v2[2]) / 3.0,
    ];
    let distance = dot(sub(centroid, p), sub(centroid, p)).sqrt();
    if !(distance > 1.0e-9) || !distance.is_finite() {
        return 0.0;
    }
    let radius = dot(sub(v0, centroid), sub(v0, centroid))
        .sqrt()
        .max(dot(sub(v1, centroid), sub(v1, centroid)).sqrt())
        .max(dot(sub(v2, centroid), sub(v2, centroid)).sqrt());
    let ratio = (radius / distance).clamp(0.0, 1.0);
    ratio.asin()
}

/// GPU/CPU wide-in limit: `solar_half + 2 beta + 1e-4 rad`, in degrees.
pub fn fine_facet_accept_limit_deg(
    p: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
    solar_half_angle_deg: f64,
) -> f64 {
    let beta = triangle_angular_radius(p, v0, v1, v2);
    solar_half_angle_deg + 2.0 * beta.to_degrees() + 1.0e-4_f64.to_degrees()
}

/// Dunavant 7-point, degree-5 rule. Weights sum to 1.
const DUNAVANT7: [(f64, f64, f64, f64); 7] = [
    (1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 0.225_000_000_0),
    (0.797_426_985_4, 0.101_286_507_3, 0.101_286_507_3, 0.125_939_180_5),
    (0.101_286_507_3, 0.797_426_985_4, 0.101_286_507_3, 0.125_939_180_5),
    (0.101_286_507_3, 0.101_286_507_3, 0.797_426_985_4, 0.125_939_180_5),
    (0.059_715_871_8, 0.470_142_064_1, 0.470_142_064_1, 0.132_394_152_8),
    (0.470_142_064_1, 0.059_715_871_8, 0.470_142_064_1, 0.132_394_152_8),
    (0.470_142_064_1, 0.470_142_064_1, 0.059_715_871_8, 0.132_394_152_8),
];

fn reflection_about(value: [f64; 3], normal: [f64; 3]) -> Option<[f64; 3]> {
    let direction = unit(value)?;
    let projection = 2.0 * dot(direction, normal);
    unit([
        direction[0] - projection * normal[0],
        direction[1] - projection * normal[1],
        direction[2] - projection * normal[2],
    ])
}

/// Coverage of one leaf small enough for the 7-point rule.
fn leaf_coverage(
    p: [f64; 3],
    sun: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
    normal: [f64; 3],
    cos_solar: f64,
) -> (f64, [f64; 3]) {
    let hits = [
        vertex_hits(p, sun, v0, normal, cos_solar),
        vertex_hits(p, sun, v1, normal, cos_solar),
        vertex_hits(p, sun, v2, normal, cos_solar),
    ];
    if hits.iter().all(|value| *value) {
        return (
            1.0,
            [
                (v0[0] + v1[0] + v2[0]) / 3.0,
                (v0[1] + v1[1] + v2[1]) / 3.0,
                (v0[2] + v1[2] + v2[2]) / 3.0,
            ],
        );
    }
    if hits.iter().all(|value| !*value) {
        // A very small leaf can still contain the solar image even when all
        // three corners miss; fall through to the quadrature instead of
        // returning a hard zero.
    }
    let mut coverage = 0.0;
    let mut weighted = [0.0_f64; 3];
    for (l0, l1, l2, weight) in DUNAVANT7 {
        let q = [
            l0 * v0[0] + l1 * v1[0] + l2 * v2[0],
            l0 * v0[1] + l1 * v1[1] + l2 * v2[1],
            l0 * v0[2] + l1 * v1[2] + l2 * v2[2],
        ];
        if vertex_hits(p, sun, q, normal, cos_solar) {
            coverage += weight;
            weighted[0] += weight * q[0];
            weighted[1] += weight * q[1];
            weighted[2] += weight * q[2];
        }
    }
    if coverage <= 0.0 {
        return (0.0, [0.0; 3]);
    }
    (
        coverage,
        [
            weighted[0] / coverage,
            weighted[1] / coverage,
            weighted[2] / coverage,
        ],
    )
}

/// Adaptive refinement of the binary solar-disk indicator. A 7-point rule on a
/// triangle comparable to the sun image has a several-percent area error; the
/// G190-02b conservation gate needs the leaf solid angle below Omega_sun/16.
#[allow(clippy::too_many_arguments)]
fn accumulate_leaf(
    p: [f64; 3],
    sun: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
    normal: [f64; 3],
    cos_solar: f64,
    omega_sun: f64,
    depth: u32,
    covered: &mut f64,
    weighted: &mut [f64; 3],
) {
    let omega = triangle_solid_angle(p, v0, v1, v2);
    if !(omega > 0.0) || !omega.is_finite() {
        return;
    }
    if depth >= 7 || omega <= omega_sun / 16.0 {
        let (coverage, q) = leaf_coverage(p, sun, v0, v1, v2, normal, cos_solar);
        if coverage > 0.0 {
            *covered += omega * coverage;
            for axis in 0..3 {
                weighted[axis] += omega * coverage * q[axis];
            }
        }
        return;
    }
    let mid = |first: [f64; 3], second: [f64; 3]| {
        [
            (first[0] + second[0]) * 0.5,
            (first[1] + second[1]) * 0.5,
            (first[2] + second[2]) * 0.5,
        ]
    };
    let m01 = mid(v0, v1);
    let m12 = mid(v1, v2);
    let m20 = mid(v2, v0);
    for (a, b, c) in [
        (v0, m01, m20),
        (m01, v1, m12),
        (m20, m12, v2),
        (m01, m12, m20),
    ] {
        accumulate_leaf(
            p, sun, a, b, c, normal, cos_solar, omega_sun, depth + 1, covered, weighted,
        );
    }
}

fn vertex_hits(
    p: [f64; 3],
    sun: [f64; 3],
    vertex: [f64; 3],
    normal: [f64; 3],
    cos_solar: f64,
) -> bool {
    let Some(direction) = reflection_about(sub(vertex, p), normal) else {
        return false;
    };
    dot(direction, sun) >= cos_solar
}

/// 1.12.1: sun-independent fine-facet geometry prepared once per
/// (detector, triangle). `evaluate` performs the exact same hit/coverage/fill
/// arithmetic as `fine_facet_decision`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FineFacetFillPrepared {
    normal: [f64; 3],
    solid_angle: f64,
    centroid: [f64; 3],
    omega_sun: f64,
    cos_solar: f64,
    accept_limit_deg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FineFacetPrepared {
    Legacy,
    Reject,
    Fill(FineFacetFillPrepared),
}

impl FineFacetPrepared {
    pub fn accept_limit_deg(&self) -> Option<f64> {
        match self {
            Self::Fill(prepared) => Some(prepared.accept_limit_deg),
            _ => None,
        }
    }

    pub fn evaluate(
        &self,
        p: [f64; 3],
        sun: [f64; 3],
        v0: [f64; 3],
        v1: [f64; 3],
        v2: [f64; 3],
    ) -> FineFacetDecision {
        match self {
            Self::Legacy => FineFacetDecision::Legacy,
            Self::Reject => FineFacetDecision::Reject,
            Self::Fill(prepared) => prepared.evaluate(p, sun, v0, v1, v2),
        }
    }
}

impl FineFacetFillPrepared {
    pub fn accept_limit_deg(&self) -> f64 {
        self.accept_limit_deg
    }

    pub fn evaluate(
        &self,
        p: [f64; 3],
        sun: [f64; 3],
        v0: [f64; 3],
        v1: [f64; 3],
        v2: [f64; 3],
    ) -> FineFacetDecision {
        let hits = [
            vertex_hits(p, sun, v0, self.normal, self.cos_solar),
            vertex_hits(p, sun, v1, self.normal, self.cos_solar),
            vertex_hits(p, sun, v2, self.normal, self.cos_solar),
        ];
        let count = hits.iter().filter(|value| **value).count();
        let (coverage, q_occ) = if count == 3 {
            (1.0, self.centroid)
        } else {
            let mut covered = 0.0;
            let mut weighted = [0.0_f64; 3];
            accumulate_leaf(
                p,
                sun,
                v0,
                v1,
                v2,
                self.normal,
                self.cos_solar,
                self.omega_sun,
                0,
                &mut covered,
                &mut weighted,
            );
            if covered <= 1.0e-15 {
                return FineFacetDecision::Reject;
            }
            let coverage = (covered / self.solid_angle).min(1.0);
            let q_occ = [
                weighted[0] / covered,
                weighted[1] / covered,
                weighted[2] / covered,
            ];
            (coverage, q_occ)
        };
        let fill = (coverage * self.solid_angle / self.omega_sun).min(1.0);
        FineFacetDecision::Fill(FineFacetCoverage {
            fill,
            coverage,
            solid_angle: self.solid_angle,
            q_occ,
        })
    }
}

/// Prepare the sun-independent geometry of one fine-facet triangle.
pub fn prepare_fine_facet(
    p: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
    solar_half_angle_deg: f64,
    omega_ratio: f64,
    mode: FineFacetMode,
) -> FineFacetPrepared {
    if mode == FineFacetMode::Legacy18 {
        return FineFacetPrepared::Legacy;
    }
    if !(solar_half_angle_deg > 0.0) || !(omega_ratio > 0.0) {
        return FineFacetPrepared::Legacy;
    }
    let Some(normal) = triangle_normal(v0, v1, v2) else {
        return FineFacetPrepared::Reject;
    };
    let solid_angle = triangle_solid_angle(p, v0, v1, v2);
    if solid_angle <= 0.0 {
        return FineFacetPrepared::Reject;
    }
    let omega_sun = solar_disk_solid_angle(solar_half_angle_deg);
    if omega_sun <= 0.0 {
        return FineFacetPrepared::Legacy;
    }
    if mode == FineFacetMode::Auto && solid_angle > omega_ratio * omega_sun {
        return FineFacetPrepared::Legacy;
    }
    let cos_solar = solar_half_angle_deg.to_radians().cos();
    let centroid = [
        (v0[0] + v1[0] + v2[0]) / 3.0,
        (v0[1] + v1[1] + v2[1]) / 3.0,
        (v0[2] + v1[2] + v2[2]) / 3.0,
    ];
    let beta = triangle_angular_radius(p, v0, v1, v2);
    let accept_limit_deg = solar_half_angle_deg
        + 2.0 * beta.to_degrees()
        + 1.0e-4_f64.to_degrees();
    FineFacetPrepared::Fill(FineFacetFillPrepared {
        normal,
        solid_angle,
        centroid,
        omega_sun,
        cos_solar,
        accept_limit_deg,
    })
}

/// Evaluate one triangle. Returns `Legacy` when the triangle is too large for
/// the automatic fine branch, `Reject` when the widened centre candidate is a
/// false positive, and `Fill` otherwise.
pub fn fine_facet_decision(
    p: [f64; 3],
    sun: [f64; 3],
    v0: [f64; 3],
    v1: [f64; 3],
    v2: [f64; 3],
    solar_half_angle_deg: f64,
    omega_ratio: f64,
    mode: FineFacetMode,
) -> FineFacetDecision {
    if mode == FineFacetMode::Legacy18 {
        return FineFacetDecision::Legacy;
    }
    if !(solar_half_angle_deg > 0.0) || !(omega_ratio > 0.0) {
        return FineFacetDecision::Legacy;
    }
    let Some(normal) = triangle_normal(v0, v1, v2) else {
        return FineFacetDecision::Reject;
    };
    let solid_angle = triangle_solid_angle(p, v0, v1, v2);
    if solid_angle <= 0.0 {
        return FineFacetDecision::Reject;
    }
    let omega_sun = solar_disk_solid_angle(solar_half_angle_deg);
    if omega_sun <= 0.0 {
        return FineFacetDecision::Legacy;
    }
    if mode == FineFacetMode::Auto && solid_angle > omega_ratio * omega_sun {
        return FineFacetDecision::Legacy;
    }
    let cos_solar = solar_half_angle_deg.to_radians().cos();
    let centroid = [
        (v0[0] + v1[0] + v2[0]) / 3.0,
        (v0[1] + v1[1] + v2[1]) / 3.0,
        (v0[2] + v1[2] + v2[2]) / 3.0,
    ];
    let hits = [
        vertex_hits(p, sun, v0, normal, cos_solar),
        vertex_hits(p, sun, v1, normal, cos_solar),
        vertex_hits(p, sun, v2, normal, cos_solar),
    ];
    let count = hits.iter().filter(|value| **value).count();
    let (coverage, q_occ) = if count == 3 {
        (1.0, centroid)
    } else {
        let mut covered = 0.0;
        let mut weighted = [0.0_f64; 3];
        accumulate_leaf(
            p,
            sun,
            v0,
            v1,
            v2,
            normal,
            cos_solar,
            omega_sun,
            0,
            &mut covered,
            &mut weighted,
        );
        if covered <= 1.0e-15 {
            return FineFacetDecision::Reject;
        }
        let coverage = (covered / solid_angle).min(1.0);
        let q_occ = [
            weighted[0] / covered,
            weighted[1] / covered,
            weighted[2] / covered,
        ];
        (coverage, q_occ)
    };
    let fill = (coverage * solid_angle / omega_sun).min(1.0);
    FineFacetDecision::Fill(FineFacetCoverage {
        fill,
        coverage,
        solid_angle,
        q_occ,
    })
}

// 1.9.0 evaluates only a single unmerged triangle here; merged groups stay
// on the legacy path in the pipeline.

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(first: f64, second: f64, tolerance: f64) {
        assert!(
            (first - second).abs() <= tolerance,
            "{first} vs {second} (tol {tolerance})"
        );
    }

    #[test]
    fn solid_angle_of_an_octant_is_half_pi() {
        let omega = triangle_solid_angle(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        assert_close(omega, std::f64::consts::FRAC_PI_2, 1.0e-12);
    }

    #[test]
    fn degenerate_vertices_return_zero_or_non_finite_free() {
        for triangle in [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            ([1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]),
        ] {
            let omega = triangle_solid_angle([0.0, 0.0, 1.0], triangle.0, triangle.1, triangle.2);
            assert!(omega.is_finite() && omega >= 0.0);
        }
    }

    /// G190-02b core check: 50 x 50 m plane at 400 m, detector on the axis,
    /// sun at the specular direction. Triangles keep Omega <= 4 Omega_sun, and
    /// the sum of the conserving fills over the lit triangles must be 1.
    #[test]
    fn fine_facet_sum_conserves_a_plane() {
        let p = [0.0, 0.0, 400.0];
        let sun = [0.0, 0.0, 1.0];
        for (nu, nv) in [(5_u32, 5_u32), (8, 8), (10, 10), (20_u32, 20_u32), (50, 50), (100, 100)] {
            let mut total = 0.0;
            let mut panels = 0;
            for iv in 0..nv {
                for iu in 0..nu {
                    let x0 = -25.0 + 50.0 * f64::from(iu) / f64::from(nu);
                    let x1 = -25.0 + 50.0 * f64::from(iu + 1) / f64::from(nu);
                    let y0 = -25.0 + 50.0 * f64::from(iv) / f64::from(nv);
                    let y1 = -25.0 + 50.0 * f64::from(iv + 1) / f64::from(nv);
                    let triangles = [
                        ([x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0]),
                        ([x0, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]),
                    ];
                    for (v0, v1, v2) in triangles {
                        if let FineFacetDecision::Fill(result) = fine_facet_decision(
                            p,
                            sun,
                            v0,
                            v1,
                            v2,
                            0.2665,
                            4.0,
                            FineFacetMode::AlwaysUnmerged,
                        ) {
                            assert!(result.fill.is_finite());
                            assert!((0.0..=1.0).contains(&result.fill));
                            total += result.fill;
                            panels += 1;
                        }
                    }
                }
            }
            assert!(panels > 0);
            println!("grid {nu}x{nv}: panels={panels} total={total}");
            assert_close(total, 1.0, 0.02);
        }
    }

    /// G190-05: 10,000 random 100:1 slivers under an 89 degree grazing sun.
    /// No `NaN`/`Inf`, and every conserving fill stays inside `[0, 1]`.
    #[test]
    fn g190_05_ten_thousand_grazing_slivers() {
        // 89 degree grazing angle measured from the surface: 1 degree altitude.
        let sun = [1.0_f64.to_radians().cos(), 0.0, 1.0_f64.to_radians().sin()];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut filled = 0_u32;
        for _ in 0..10_000 {
            let center = [next() * 40.0 - 20.0, next() * 40.0 - 20.0, next() * 0.2];
            let angle = next() * std::f64::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            // 1.0 m long, 0.01 m wide (100:1), random in-plane rotation.
            let half_long = [cos * 0.5, sin * 0.5, 0.0];
            let half_short = [-sin * 0.005, cos * 0.005, 0.0];
            let v0 = [
                center[0] - half_long[0] - half_short[0],
                center[1] - half_long[1] - half_short[1],
                center[2],
            ];
            let v1 = [
                center[0] + half_long[0] - half_short[0],
                center[1] + half_long[1] - half_short[1],
                center[2],
            ];
            let v2 = [
                center[0] + half_short[0],
                center[1] + half_short[1],
                center[2],
            ];
            let p = [
                next() * 40.0 - 20.0,
                next() * 40.0 - 20.0,
                0.05 + next() * 0.25,
            ];
            match fine_facet_decision(
                p,
                sun,
                v0,
                v1,
                v2,
                0.2665,
                4.0,
                FineFacetMode::Auto,
            ) {
                FineFacetDecision::Fill(result) => {
                    filled += 1;
                    assert!(result.fill.is_finite(), "fill not finite");
                    assert!(result.coverage.is_finite(), "coverage not finite");
                    assert!(result.solid_angle.is_finite(), "omega not finite");
                    assert!((0.0..=1.0).contains(&result.fill), "fill {}", result.fill);
                    assert!((0.0..=1.0).contains(&result.coverage));
                    assert!(
                        result.q_occ.iter().all(|value| value.is_finite()),
                        "q_occ not finite"
                    );
                }
                FineFacetDecision::Reject => {}
                FineFacetDecision::Legacy => {}
            }
        }
        println!("G190-05 slivers: {filled} conserving fills, 0 non-finite");
    }

    #[test]
    fn sliver_triangles_never_produce_nan() {
        let p = [0.0, 0.0, 10.0];
        let sun = [0.0, 0.0, 1.0];
        for index in 0..1000 {
            let offset = f64::from(index) * 1.0e-4;
            let v0 = [-1.0, offset, 0.0];
            let v1 = [1.0, offset, 0.0];
            let v2 = [0.0, offset + 1.0e-3, 0.0];
            match fine_facet_decision(
                p,
                sun,
                v0,
                v1,
                v2,
                0.2665,
                4.0,
                FineFacetMode::AlwaysUnmerged,
            ) {
                FineFacetDecision::Fill(result) => {
                    assert!(result.fill.is_finite());
                    assert!((0.0..=1.0).contains(&result.fill));
                    assert!(result.solid_angle.is_finite());
                    assert!(result.q_occ.iter().all(|value| value.is_finite()));
                }
                FineFacetDecision::Reject | FineFacetDecision::Legacy => {}
            }
        }
    }
}


#[cfg(test)]
mod prepared_parity_tests {
    use super::*;

    fn same_decision(first: FineFacetDecision, second: FineFacetDecision) -> bool {
        match (first, second) {
            (FineFacetDecision::Legacy, FineFacetDecision::Legacy) => true,
            (FineFacetDecision::Reject, FineFacetDecision::Reject) => true,
            (FineFacetDecision::Fill(a), FineFacetDecision::Fill(b)) => {
                a.fill.to_bits() == b.fill.to_bits()
                    && a.coverage.to_bits() == b.coverage.to_bits()
                    && a.solid_angle.to_bits() == b.solid_angle.to_bits()
                    && a.q_occ.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                        == b.q_occ.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            }
            _ => false,
        }
    }

    #[test]
    fn prepared_fine_facet_matches_direct_calculation_bits() {
        let triangles = [
            ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]),
            ([-2.0, -2.0, 0.0], [2.0, -2.0, 0.0], [2.0, 2.0, 0.0]),
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        let points = [
            [0.5, 0.5, 10.0],
            [0.0, 0.0, 400.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.05],
            [0.3, -0.2, 50.0],
        ];
        let suns = [
            [0.0, 0.0, 1.0],
            [0.5, 0.5, 0.7071067811865476],
            [1.0, 0.0, 0.0],
            [-0.2, 0.3, -0.1],
        ];
        for (v0, v1, v2) in triangles {
            for p in points {
                for solar in [0.266, 0.2665, 0.0] {
                    for ratio in [2.0, 1.0e9, 0.0] {
                        for mode in [
                            FineFacetMode::Legacy18,
                            FineFacetMode::Auto,
                            FineFacetMode::AlwaysUnmerged,
                        ] {
                            let prepared = prepare_fine_facet(
                                p, v0, v1, v2, solar, ratio, mode,
                            );
                            for sun in suns {
                                let expected = fine_facet_decision(
                                    p, sun, v0, v1, v2, solar, ratio, mode,
                                );
                                let actual = prepared.evaluate(p, sun, v0, v1, v2);
                                assert!(
                                    same_decision(expected, actual),
                                    "prepared parity mismatch: p={p:?} sun={sun:?} \
                                     v={v0:?}/{v1:?}/{v2:?} solar={solar} ratio={ratio} \
                                     mode={mode:?}: {expected:?} vs {actual:?}"
                                );
                            }
                            let expected_limit = fine_facet_accept_limit_deg(
                                p, v0, v1, v2, solar,
                            );
                            if let Some(limit) = prepared.accept_limit_deg() {
                                // The direct helper computes beta even for
                                // legacy fallbacks; when Fill is possible the
                                // values must match bit for bit.
                                if !matches!(prepared, FineFacetPrepared::Legacy)
                                    && !matches!(prepared, FineFacetPrepared::Reject)
                                {
                                    assert_eq!(limit.to_bits(), expected_limit.to_bits());
                                }
                            }
                            // Fill prepared always carries the direct limit
                            // value; verify independently.
                            if let FineFacetPrepared::Fill(fill) = prepared {
                                assert_eq!(
                                    fill.accept_limit_deg.to_bits(),
                                    expected_limit.to_bits(),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
