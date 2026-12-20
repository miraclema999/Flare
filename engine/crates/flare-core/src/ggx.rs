//! Rough-surface GGX physics for 1.0.0 (10_01 spec).
//!
//! This is the single source of truth shared by the Rust CPU reference, the
//! CPU Monte-Carlo oracle and the GLSL compute kernels:
//!
//! - the anisotropic GGX normal distribution, Schlick-Fresnel and the
//!   height-correlated Smith visibility (Heitz 2014);
//! - the deterministic panel tangent frame (no Rhino UV pins);
//! - the 19-point Vogel solar-disk kernel that removes the low-roughness
//!   singularity without a random sampler;
//! - the CIE 146 four linear moments, which make `age_` / `pigmentation_`
//!   read-time parameters even for rough surfaces (exact, no approximation);
//! - a seeded 10,000-sample uniform Monte-Carlo reference used by the
//!   acceptance gate G-02.
//!
//! Every reference value in 10_01 §6 is asserted in the unit tests below with
//! the spec's 1e-5 tolerance.

use std::f64::consts::PI;

/// Golden angle in radians (Vogel spiral).
pub const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;
/// Samples of the fixed solar-disk kernel.
pub const VOGEL_SAMPLES: usize = 19;
/// Below this cosine the micro-BRDF is considered degenerate.
pub const MIN_COSINE: f64 = 1.0e-6;
/// Range of the roughness parameters (10_01 §1).
pub const MIN_ROUGHNESS: f64 = 0.005;
pub const MAX_ROUGHNESS: f64 = 1.0;

pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn normalize(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], factor: f64) -> [f64; 3] {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

/// One rough-surface material: `ggx|F0|alpha[|rho_d]` or
/// `ggx_aniso|F0|ax|ay|angle_deg[|rho_d]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoughMaterial {
    pub f0: f64,
    pub alpha_x: f64,
    pub alpha_y: f64,
    /// Brush direction in degrees around the panel normal (0 = horizontal).
    pub angle_deg: f64,
    /// Optional diffuse residue.
    pub rho_d: f64,
}

impl RoughMaterial {
    pub fn isotropic(f0: f64, alpha: f64, rho_d: f64) -> crate::Result<Self> {
        Self::anisotropic(f0, alpha, alpha, 0.0, rho_d)
    }

    pub fn anisotropic(
        f0: f64,
        alpha_x: f64,
        alpha_y: f64,
        angle_deg: f64,
        rho_d: f64,
    ) -> crate::Result<Self> {
        let material = Self {
            f0,
            alpha_x,
            alpha_y,
            angle_deg,
            rho_d,
        };
        material.validate()?;
        Ok(material)
    }

    pub fn validate(&self) -> crate::Result<()> {
        for (name, value) in [
            ("f0", self.f0),
            ("alpha_x", self.alpha_x),
            ("alpha_y", self.alpha_y),
            ("angle_deg", self.angle_deg),
            ("rho_d", self.rho_d),
        ] {
            if !value.is_finite() {
                return Err(crate::Error::invalid(name, "must be a finite number"));
            }
        }
        if !(0.0..=1.0).contains(&self.f0) {
            return Err(crate::Error::invalid("f0", "must be within [0, 1]"));
        }
        for (name, value) in [
            ("alpha_x", self.alpha_x),
            ("alpha_y", self.alpha_y),
        ] {
            if !(MIN_ROUGHNESS..=MAX_ROUGHNESS).contains(&value) {
                return Err(crate::Error::invalid(
                    name,
                    "must be within [0.005, 1.0]",
                ));
            }
        }
        if !(0.0..=1.0).contains(&self.rho_d) {
            return Err(crate::Error::invalid("rho_d", "must be within [0, 1]"));
        }
        // Energy conservation: the specular base plus the diffuse residue.
        if self.f0 + self.rho_d > 1.0 + 1.0e-12 {
            return Err(crate::Error::invalid(
                "f0 + rho_d",
                "must not exceed 1.0 (energy conservation)",
            ));
        }
        Ok(())
    }

    pub fn is_anisotropic(&self) -> bool {
        (self.alpha_x - self.alpha_y).abs() > 1.0e-12
    }
}

/// Deterministic panel frame `(t, b)` for a normal and brush angle (10_01 §2).
///
/// The normal is expected to face the receiving side; the frame only depends on
/// the normal and the angle, so every consumer (CPU, GPU, B battery) builds the
/// same anisotropy orientation without Rhino UVs.
pub fn tangent_basis(normal: [f64; 3], angle_deg: f64) -> Option<([f64; 3], [f64; 3])> {
    let n = normalize(normal)?;
    let t0 = if n[2].abs() < 0.999 {
        normalize(cross([0.0, 0.0, 1.0], n))?
    } else {
        normalize([
            1.0 - n[0] * n[0],
            -n[0] * n[1],
            -n[0] * n[2],
        ])?
    };
    let b0 = cross(n, t0);
    let psi = angle_deg.to_radians();
    let t = add(scale(t0, psi.cos()), scale(b0, psi.sin()));
    let b = add(scale(t0, -psi.sin()), scale(b0, psi.cos()));
    Some((t, b))
}

/// Anisotropic GGX normal distribution `D(h)`.
pub fn distribution(h: [f64; 3], t: [f64; 3], b: [f64; 3], n: [f64; 3],
                    material: &RoughMaterial) -> f64 {
    let ax = material.alpha_x;
    let ay = material.alpha_y;
    let term = (dot(h, t) / ax).powi(2) + (dot(h, b) / ay).powi(2) + dot(h, n).powi(2);
    let denominator = PI * ax * ay * term * term;
    if !(denominator > 0.0) || !denominator.is_finite() {
        return 0.0;
    }
    1.0 / denominator
}

/// Schlick-Fresnel on the half vector.
pub fn fresnel(v: [f64; 3], h: [f64; 3], f0: f64) -> f64 {
    let cosine = dot(v, h).max(0.0);
    f0 + (1.0 - f0) * (1.0 - cosine).powi(5)
}

/// Height-correlated Smith `Lambda(w)` (Heitz 2014).
pub fn smith_lambda(w: [f64; 3], t: [f64; 3], b: [f64; 3], n: [f64; 3],
                    material: &RoughMaterial) -> f64 {
    let cosine = dot(w, n);
    if cosine.abs() <= MIN_COSINE {
        return f64::INFINITY;
    }
    let ax = material.alpha_x;
    let ay = material.alpha_y;
    let numerator = ax * ax * dot(w, t).powi(2) + ay * ay * dot(w, b).powi(2);
    (-1.0 + (1.0 + numerator / (cosine * cosine)).sqrt()) / 2.0
}

/// Micro-facet BRDF `f_r(v, s)` including the optional diffuse residue.
pub fn micro_brdf(
    v: [f64; 3],
    s: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    b: [f64; 3],
    material: &RoughMaterial,
) -> f64 {
    let cosine_v = dot(n, v);
    let cosine_s = dot(n, s);
    if cosine_v <= MIN_COSINE || cosine_s <= MIN_COSINE {
        return 0.0;
    }
    let Some(h) = normalize(add(v, s)) else {
        return 0.0;
    };
    let distribution = distribution(h, t, b, n, material);
    let fresnel = fresnel(v, h, material.f0);
    let lambda_v = smith_lambda(v, t, b, n, material);
    let lambda_s = smith_lambda(s, t, b, n, material);
    if !lambda_v.is_finite() || !lambda_s.is_finite() {
        return 0.0;
    }
    let g2 = 1.0 / (1.0 + lambda_v + lambda_s);
    let specular = distribution * fresnel * g2 / (4.0 * cosine_v * cosine_s);
    if !specular.is_finite() {
        return material.rho_d / PI;
    }
    specular + material.rho_d / PI
}

/// The 19 Vogel directions inside a solar disk of `radius_radians` around `s0`.
pub fn vogel_directions(s0: [f64; 3], radius_radians: f64) -> Option<[[f64; 3]; VOGEL_SAMPLES]> {
    vogel_directions_n::<VOGEL_SAMPLES>(s0, radius_radians)
}

/// `N` Vogel directions inside a solar disk (1.0.1 adaptive kernel).
fn vogel_directions_n<const N: usize>(
    s0: [f64; 3],
    radius_radians: f64,
) -> Option<[[f64; 3]; N]> {
    let sun = normalize(s0)?;
    let up = if sun[2].abs() < 0.99 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = normalize(cross(up, sun))?;
    let w = cross(sun, u);
    let mut directions = [[0.0_f64; 3]; N];
    for (index, slot) in directions.iter_mut().enumerate() {
        let fraction = (index as f64 + 0.5) / N as f64;
        let rho = radius_radians * fraction.sqrt();
        let phi = index as f64 * GOLDEN_ANGLE;
        let direction = add(
            scale(sun, rho.cos()),
            add(scale(u, rho.sin() * phi.cos()), scale(w, rho.sin() * phi.sin())),
        );
        *slot = normalize(direction).unwrap_or(sun);
    }
    Some(directions)
}

/// Mean effective BRDF over the 19-point solar disk:
/// `(1/19) sum f_r(v, s_k) * max(0, n . s_k)`.
pub fn vogel_mean_brdf(
    v: [f64; 3],
    s0: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    b: [f64; 3],
    material: &RoughMaterial,
    radius_radians: f64,
) -> f64 {
    let Some(directions) = vogel_directions(s0, radius_radians) else {
        return 0.0;
    };
    vogel_mean_brdf_directions(v, &directions, n, t, b, material)
}

/// Same mean BRDF with the 19 disk directions precomputed once per query.
/// The directions depend only on the sun and the solar disk, so a per-face
/// battery-B sweep (900+ triangles) must not rebuild them per triangle.
pub fn vogel_mean_brdf_directions(
    v: [f64; 3],
    directions: &[[f64; 3]; VOGEL_SAMPLES],
    n: [f64; 3],
    t: [f64; 3],
    b: [f64; 3],
    material: &RoughMaterial,
) -> f64 {
    let mut total = 0.0;
    for direction in directions {
        total += micro_brdf(v, *direction, n, t, b, material)
            * dot(n, *direction).max(0.0);
    }
    total / VOGEL_SAMPLES as f64
}

// ---------------------------------------------------------------------------
// 1.0.1 adaptive solar-disk kernel (OPT-1)

/// Seven-point Vogel kernel size.
pub const VOGEL_SAMPLES_SMALL: usize = 7;
/// `min(ax, ay) >= this` -> one centre-sun sample (10_04 §2.1).
pub const ADAPTIVE_ONE_POINT_ALPHA: f64 = 0.04;
/// `0.015 <= min(ax, ay) < 0.04` -> seven-point kernel.
pub const ADAPTIVE_SEVEN_POINT_ALPHA: f64 = 0.015;

/// Solar-disk samples used for this material: 1, 7 or 19.
///
/// The thresholds are the measured accuracy table of the 1.0.1 spec:
/// `a_min >= 0.04` stays within +0.4% of the 19-point kernel (sand 0.013%,
/// brushed 0.076%), `0.015..0.04` within +0.03%, and below 0.015 the full
/// 19-point kernel is kept for near-mirror surfaces.
pub fn adaptive_sample_count(material: &RoughMaterial) -> usize {
    let a_min = material.alpha_x.min(material.alpha_y);
    if a_min >= ADAPTIVE_ONE_POINT_ALPHA {
        1
    } else if a_min >= ADAPTIVE_SEVEN_POINT_ALPHA {
        VOGEL_SAMPLES_SMALL
    } else {
        VOGEL_SAMPLES
    }
}

/// Adaptive mean BRDF: the same estimator as `vogel_mean_brdf` with the
/// per-material sample count. Used by the battery-B CPU kernel so it stays
/// bit-for-bit aligned with the GPU kernel.
pub fn adaptive_mean_brdf(
    v: [f64; 3],
    s0: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    b: [f64; 3],
    material: &RoughMaterial,
    radius_radians: f64,
) -> f64 {
    match adaptive_sample_count(material) {
        1 => {
            let Some(sun) = normalize(s0) else {
                return 0.0;
            };
            micro_brdf(v, sun, n, t, b, material) * dot(n, sun).max(0.0)
        }
        VOGEL_SAMPLES_SMALL => {
            let Some(directions) = vogel_directions_n::<VOGEL_SAMPLES_SMALL>(
                s0, radius_radians) else {
                return 0.0;
            };
            let mut total = 0.0;
            for direction in directions {
                total += micro_brdf(v, direction, n, t, b, material)
                    * dot(n, direction).max(0.0);
            }
            total / VOGEL_SAMPLES_SMALL as f64
        }
        _ => vogel_mean_brdf(v, s0, n, t, b, material, radius_radians),
    }
}

/// CIE 146 four linear moments of one rough triangle (10_01 §5).
///
/// Weights are `(10/θ³, 5/θ², 0.1/θ, 0.0025)` with `θ` clamped to 0.1°; a
/// triangle beyond 100° contributes nothing.
pub fn cie146_weights(theta_degrees: f64) -> [f64; 4] {
    if !theta_degrees.is_finite() || theta_degrees >= 100.0 {
        return [0.0; 4];
    }
    let theta = theta_degrees.max(0.1);
    [
        10.0 / theta.powi(3),
        5.0 / theta.powi(2),
        0.1 / theta,
        0.0025,
    ]
}

/// Add one triangle's corneal illuminance to the four moments.
pub fn add_cie146_moment(moments: &mut [f64; 4], corneal_illuminance: f64,
                         theta_degrees: f64) {
    if !(corneal_illuminance > 0.0) {
        return;
    }
    let weights = cie146_weights(theta_degrees);
    for slot in 0..4 {
        moments[slot] += corneal_illuminance * weights[slot];
    }
}

/// Rebuild the CIE 146 veiling luminance from the four moments.
///
/// `Lv = M0 + (M1 + p M2) (1 + (A/62.5)^4) + p M3`; exact, no approximation.
pub fn lv_from_moments(moments: [f64; 4], age: f64, pigmentation_p: f64) -> f64 {
    let age = if age.is_finite() { age.clamp(1.0, 120.0) } else { 60.0 };
    let p = if pigmentation_p.is_finite() {
        pigmentation_p.clamp(0.0, 1.2)
    } else {
        0.5
    };
    let ageing = 1.0 + (age / 62.5).powi(4);
    moments[0] + (moments[1] + p * moments[2]) * ageing + p * moments[3]
}

/// SplitMix64: the tiny deterministic generator behind the Monte-Carlo oracle.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    fn next_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// CPU Monte-Carlo oracle for G-02: average `f_r(v, s) * max(0, n . s)` over
/// uniformly distributed directions inside the solar disk.
///
/// Uniform in the disk area means `rho = R sqrt(u)`; with 10,000 samples this
/// estimates the same integral as the 19-point kernel (used by G-02 to prove
/// the fixed kernel is not biased). Deterministic for a given seed.
pub fn monte_carlo_mean_brdf(
    v: [f64; 3],
    s0: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    b: [f64; 3],
    material: &RoughMaterial,
    radius_radians: f64,
    samples: usize,
    seed: u64,
) -> f64 {
    let Some(sun) = normalize(s0) else {
        return 0.0;
    };
    let up = if sun[2].abs() < 0.99 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let Some(u) = normalize(cross(up, sun)) else {
        return 0.0;
    };
    let w = cross(sun, u);
    let mut rng = SplitMix64::new(seed);
    let mut total = 0.0;
    for _ in 0..samples {
        let rho = radius_radians * rng.next_unit().sqrt();
        let phi = 2.0 * PI * rng.next_unit();
        let direction = add(
            scale(sun, rho.cos()),
            add(scale(u, rho.sin() * phi.cos()), scale(w, rho.sin() * phi.sin())),
        );
        if let Some(direction) = normalize(direction) {
            total += micro_brdf(v, direction, n, t, b, material)
                * dot(n, direction).max(0.0);
        }
    }
    if samples == 0 {
        0.0
    } else {
        total / samples as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry() -> ([f64; 3], [f64; 3], [f64; 3], [f64; 3], [f64; 3], [f64; 3]) {
        let n = [0.0, 0.0, 1.0];
        let t = [1.0, 0.0, 0.0];
        let b = [0.0, 1.0, 0.0];
        let thirty = 30.0_f64.to_radians();
        let forty = 40.0_f64.to_radians();
        let ten = 10.0_f64.to_radians();
        let v = [thirty.sin(), 0.0, thirty.cos()];
        let mirror = [-thirty.sin(), 0.0, thirty.cos()];
        let off_x = [-forty.sin(), 0.0, forty.cos()];
        let off_y = normalize([-thirty.sin(), ten.sin(), thirty.cos()]).unwrap();
        (v, mirror, off_x, off_y, n, t)
    }

    fn sandblasted() -> RoughMaterial {
        RoughMaterial::isotropic(0.60, 0.22, 0.08).unwrap()
    }

    fn brushed() -> RoughMaterial {
        RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.05).unwrap()
    }

    /// 10_01 §6: the five micro-BRDF reference values (tolerance 1e-5).
    #[test]
    fn ggx_reference_table_matches() {
        let (v, mirror, off_x, off_y, n, t) = geometry();
        let b = cross(n, t);
        let cases = [
            ("sand mirror", sandblasted(), mirror, 1.330349_f64),
            ("sand offX", sandblasted(), off_x, 1.137411),
            ("brushed mirror", brushed(), mirror, 4.257625),
            ("brushed offX", brushed(), off_x, 0.514008),
            ("brushed offY", brushed(), off_y, 3.257278),
        ];
        for (label, material, sun, expected) in cases {
            let got = micro_brdf(v, sun, n, t, b, &material);
            assert!(
                (got - expected).abs() < 1.0e-5,
                "{label}: {got} vs {expected}"
            );
            assert!(got.is_finite());
        }
    }

    /// 10_01 §6: the three 19-point Vogel kernel reference values.
    #[test]
    fn vogel_kernel_reference_table_matches() {
        let (v, mirror, _, _, n, t) = geometry();
        let b = cross(n, t);
        let radius = 0.266_f64.to_radians();
        for (alpha, expected) in [
            (0.005_f64, 1760.675995_f64),
            (0.06, 15.279158),
            (0.22, 1.129919),
        ] {
            let material = RoughMaterial::isotropic(0.60, alpha, 0.0).unwrap();
            let got = vogel_mean_brdf(v, mirror, n, t, b, &material, radius);
            assert!(
                (got - expected).abs() < 1.0e-5,
                "alpha {alpha}: {got} vs {expected}"
            );
            assert!(got.is_finite(), "alpha {alpha} produced {got}");
        }
    }

    #[test]
    fn low_roughness_kernel_stays_finite() {
        // A point-like sun against alpha = 0.005 would be Inf without the kernel.
        let (v, mirror, _, _, n, t) = geometry();
        let b = cross(n, t);
        let material = RoughMaterial::isotropic(0.60, 0.005, 0.0).unwrap();
        let radius = 0.266_f64.to_radians();
        let kernel = vogel_mean_brdf(v, mirror, n, t, b, &material, radius);
        assert!(kernel.is_finite() && kernel > 0.0, "kernel {kernel}");
    }

    /// G-03 physics: rotating the brush by 90 degrees (ax <-> ay) must swap the
    /// along-brush and across-brush lobes, so the two off-axis directions
    /// exchange their brightness.
    #[test]
    fn brush_rotation_swaps_the_two_off_axis_lobes() {
        let (v, _, off_x, off_y, n, t) = geometry();
        let b = cross(n, t);
        let along = RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.05).unwrap();
        let rotated = RoughMaterial::anisotropic(0.60, 0.25, 0.06, 0.0, 0.05).unwrap();
        let along_x = micro_brdf(v, off_x, n, t, b, &along);
        let along_y = micro_brdf(v, off_y, n, t, b, &along);
        let rotated_x = micro_brdf(v, off_x, n, t, b, &rotated);
        let rotated_y = micro_brdf(v, off_y, n, t, b, &rotated);
        assert!(
            along_y > along_x * 2.0,
            "across the brush stays bright: {along_y} vs {along_x}"
        );
        assert!(
            rotated_x > rotated_y * 2.0,
            "a 90 degree rotation reverses the lobes: {rotated_x} vs {rotated_y}"
        );
        // The 10-degree offsets are not exact mirror images (offY also picks up
        // a y component), so the swap is asserted through the ratio ordering
        // rather than bit equality: both directions must flip by a wide margin.
        assert!(
            rotated_x / rotated_y > 5.0,
            "rotated ratio {rotated_x} / {rotated_y}"
        );
        assert!(along_y / along_x > 5.0, "along ratio {along_y} / {along_x}");
    }

    #[test]
    fn tangent_basis_is_deterministic_and_orthonormal() {
        // A vertical wall (normal +X) at angle 0 gives a horizontal tangent.
        let (t, b) = tangent_basis([1.0, 0.0, 0.0], 0.0).unwrap();
        assert!(t[2].abs() < 1.0e-12, "t must be horizontal: {t:?}");
        assert!((t[1].abs() - 1.0).abs() < 1.0e-12, "t {t:?}");
        assert!((dot(t, b)).abs() < 1.0e-12);
        assert!((dot(t, t) - 1.0).abs() < 1.0e-12);
        // 90 degrees rotates the brush into the vertical direction.
        let (t90, _) = tangent_basis([1.0, 0.0, 0.0], 90.0).unwrap();
        assert!(t90[2].abs() > 0.999, "t90 {t90:?}");
        // A horizontal ceiling uses the fallback branch and stays orthonormal.
        let (tc, bc) = tangent_basis([0.0, 0.0, 1.0], 30.0).unwrap();
        assert!((dot(tc, bc)).abs() < 1.0e-12);
        assert!(dot(tc, [0.0, 0.0, 1.0]).abs() < 1.0e-12);
        assert!(tangent_basis([0.0, 0.0, 0.0], 0.0).is_none());
    }

    #[test]
    fn material_validation_covers_the_spec_ranges() {
        assert!(RoughMaterial::isotropic(0.60, 0.22, 0.08).is_ok());
        assert!(RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.05).is_ok());
        // Energy conservation.
        assert!(RoughMaterial::isotropic(0.60, 0.22, 0.45).is_err());
        // Roughness range.
        assert!(RoughMaterial::isotropic(0.60, 0.001, 0.0).is_err());
        assert!(RoughMaterial::isotropic(0.60, 1.2, 0.0).is_err());
        // F0 range and finite values.
        assert!(RoughMaterial::isotropic(1.2, 0.2, 0.0).is_err());
        assert!(RoughMaterial::isotropic(f64::NAN, 0.2, 0.0).is_err());
        assert!(RoughMaterial::isotropic(0.6, 0.2, 0.0)
            .unwrap()
            .is_anisotropic()
            == false);
    }

    #[test]
    fn cie146_moments_reproduce_the_formula_exactly() {
        let (illuminance, theta) = (1234.5_f64, 12.5_f64);
        let mut moments = [0.0; 4];
        add_cie146_moment(&mut moments, illuminance, theta);
        for (age, p) in [(20.0, 0.5), (60.0, 0.5), (60.0, 1.0), (35.0, 0.2)] {
            let from_moments = lv_from_moments(moments, age, p);
            let expected = veil_reference(illuminance, theta, age, p);
            assert!(
                (from_moments - expected).abs() < 1.0e-9,
                "age {age} p {p}: {from_moments} vs {expected}"
            );
        }
        // Two triangles are additive in the moments and in Lv.
        let mut two = moments;
        add_cie146_moment(&mut two, 500.0, 30.0);
        let summed = lv_from_moments(two, 60.0, 0.5);
        let separate = lv_from_moments(moments, 60.0, 0.5)
            + veil_reference(500.0, 30.0, 60.0, 0.5);
        assert!((summed - separate).abs() < 1.0e-9);
        // Out-of-domain angles contribute nothing.
        let mut zero = [0.0; 4];
        add_cie146_moment(&mut zero, 1000.0, 105.0);
        assert_eq!(zero, [0.0; 4]);
        // theta = 0 clamps to 0.1 degrees instead of exploding.
        assert_eq!(cie146_weights(0.0), cie146_weights(0.1));
        assert!(lv_from_moments(cie146_weights(0.0), 60.0, 0.5).is_finite());
    }

    fn veil_reference(illuminance: f64, theta: f64, age: f64, p: f64) -> f64 {
        let theta = theta.clamp(0.1, 100.0);
        illuminance
            * (10.0 / theta.powi(3)
                + (5.0 / theta.powi(2) + 0.1 * p / theta) * (1.0 + (age / 62.5).powi(4))
                + 0.0025 * p)
    }

    /// G-02 (CPU side): the fixed kernel must agree with 10,000 uniform samples.
    #[test]
    fn kernel_agrees_with_ten_thousand_monte_carlo_samples() {
        let (v, mirror, _, _, n, t) = geometry();
        let b = cross(n, t);
        let radius = 0.266_f64.to_radians();
        for alpha in [0.06_f64, 0.22] {
            let material = RoughMaterial::isotropic(0.60, alpha, 0.0).unwrap();
            let kernel = vogel_mean_brdf(v, mirror, n, t, b, &material, radius);
            let monte_carlo =
                monte_carlo_mean_brdf(v, mirror, n, t, b, &material, radius, 10_000, 20261127);
            let relative = (kernel - monte_carlo).abs() / kernel.abs().max(1.0e-12);
            assert!(
                relative < 0.02,
                "alpha {alpha}: kernel {kernel} vs MC {monte_carlo} ({:.4}%)",
                relative * 100.0
            );
        }
        // The sampler is deterministic for a fixed seed.
        let material = sandblasted();
        let first = monte_carlo_mean_brdf(v, mirror, n, t, b, &material, radius, 1000, 7);
        let second = monte_carlo_mean_brdf(v, mirror, n, t, b, &material, radius, 1000, 7);
        assert_eq!(first, second);
    }

    #[test]
    fn monte_carlo_and_kernel_stay_zero_behind_the_surface() {
        let (v, mirror, _, _, n, t) = geometry();
        let b = cross(n, t);
        let material = sandblasted();
        // Sun behind the panel: n.s < 0 everywhere close to the disk centre.
        let behind = [-mirror[0], -mirror[1], -mirror[2]];
        let kernel = vogel_mean_brdf(v, behind, n, t, b, &material, 0.01);
        let monte_carlo =
            monte_carlo_mean_brdf(v, behind, n, t, b, &material, 0.01, 1000, 3);
        assert_eq!(kernel, 0.0);
        assert_eq!(monte_carlo, 0.0);
    }

    #[test]
    fn adaptive_kernel_selects_one_seven_or_nineteen_samples() {
        assert_eq!(adaptive_sample_count(
            &RoughMaterial::isotropic(0.60, 0.04, 0.0).unwrap()), 1);
        assert_eq!(adaptive_sample_count(
            &RoughMaterial::isotropic(0.60, 0.0399, 0.0).unwrap()), 7);
        assert_eq!(adaptive_sample_count(
            &RoughMaterial::isotropic(0.60, 0.015, 0.0).unwrap()), 7);
        assert_eq!(adaptive_sample_count(
            &RoughMaterial::isotropic(0.60, 0.0149, 0.0).unwrap()), 19);
        // Anisotropy uses min(ax, ay).
        assert_eq!(adaptive_sample_count(
            &RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.0).unwrap()), 1);
    }

    #[test]
    fn adaptive_kernel_stays_within_the_measured_accuracy() {
        let (v, mirror, _, _, n, t) = geometry();
        let b = cross(n, t);
        let radius = 0.266_f64.to_radians();
        for (label, material, bound) in [
            ("sand", sandblasted(), 0.004),
            ("brushed", RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.05).unwrap(), 0.004),
            ("alpha 0.04", RoughMaterial::isotropic(0.60, 0.04, 0.0).unwrap(), 0.006),
            ("alpha 0.02", RoughMaterial::isotropic(0.60, 0.02, 0.0).unwrap(), 0.001),
        ] {
            let reference = vogel_mean_brdf(v, mirror, n, t, b, &material, radius);
            let adaptive = adaptive_mean_brdf(v, mirror, n, t, b, &material, radius);
            let relative = (adaptive - reference).abs() / reference.abs().max(1.0e-12);
            assert!(
                relative < bound,
                "{label}: adaptive {adaptive} vs 19-point {reference} ({:.4}%)",
                relative * 100.0
            );
        }
    }
}
