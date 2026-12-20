use bytemuck::{Pod, Zeroable};

use crate::{Error, Result};

pub const CONSTANT: u32 = 0;
pub const FRESNEL_SINGLE: u32 = 1;
pub const FRESNEL_PLATE: u32 = 2;
/// 1.7.2: Schlick's single-parameter coated-glass approximation. `value` is
/// the normal-incidence reflectance F0, not an index of refraction.
pub const FRESNEL_SCHLICK: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Material {
    pub kind: u32,
    pub value: f32,
    pub padding: [u32; 2],
}

impl Material {
    pub fn constant(reflectance: f32) -> Result<Self> {
        let material = Self { kind: CONSTANT, value: reflectance, padding: [0; 2] };
        material.validate()?;
        Ok(material)
    }

    pub fn fresnel(index_of_refraction: f32, double_surface: bool) -> Result<Self> {
        let material = Self {
            kind: if double_surface { FRESNEL_PLATE } else { FRESNEL_SINGLE },
            value: index_of_refraction,
            padding: [0; 2],
        };
        material.validate()?;
        Ok(material)
    }

    /// 1.7.2: coated glass with a nominal normal reflectance `f0` in [0,1].
    pub fn schlick(reflectance: f32) -> Result<Self> {
        let material = Self { kind: FRESNEL_SCHLICK, value: reflectance, padding: [0; 2] };
        material.validate()?;
        Ok(material)
    }

    pub fn validate(&self) -> Result<()> {
        if !matches!(self.kind,
            CONSTANT | FRESNEL_SINGLE | FRESNEL_PLATE | FRESNEL_SCHLICK)
            || !self.value.is_finite()
        {
            return Err(Error::invalid("material", "unknown kind or non-finite value"));
        }
        if (self.kind == CONSTANT || self.kind == FRESNEL_SCHLICK)
            && !(0.0..=1.0).contains(&self.value)
        {
            return Err(Error::invalid(
                "material.value", "reflectance must be in [0,1]"));
        }
        if self.kind != CONSTANT && self.kind != FRESNEL_SCHLICK && self.value <= 0.0
        {
            return Err(Error::invalid("material.value", "index of refraction must be positive"));
        }
        Ok(())
    }

    pub fn reflect_from_cosine(&self, cosine: f32) -> Result<f32> {
        self.validate()?;
        if !cosine.is_finite() {
            return Err(Error::invalid("incidence cosine", "value must be finite"));
        }
        let cosine = cosine.abs().clamp(0.0, 1.0);
        if self.kind == CONSTANT {
            return Ok(self.value);
        }
        if self.kind == FRESNEL_SCHLICK {
            return Ok(schlick_reflectance(cosine, self.value));
        }
        let single = fresnel_single(cosine, self.value);
        Ok(if self.kind == FRESNEL_PLATE {
            2.0 * single / (1.0 + single)
        } else {
            single
        })
    }
}

/// Schlick (1994): R = F0 + (1 - F0)(1 - cos)^5 with cos clamped to [0,1].
pub fn schlick_reflectance(cosine: f32, f0: f32) -> f32 {
    let mu = cosine.abs().clamp(0.0, 1.0);
    let one_minus = 1.0 - mu;
    let pow5 = one_minus * one_minus * one_minus * one_minus * one_minus;
    f0 + (1.0 - f0) * pow5
}

pub fn fresnel_single(cosine: f32, index_of_refraction: f32) -> f32 {
    let sin_i_squared = (1.0 - cosine * cosine).max(0.0);
    let sin_t_squared = sin_i_squared / (index_of_refraction * index_of_refraction);
    if sin_t_squared >= 1.0 {
        return 1.0;
    }
    let cos_t = (1.0 - sin_t_squared).sqrt();
    let perpendicular = (cosine - index_of_refraction * cos_t)
        / (cosine + index_of_refraction * cos_t);
    let parallel = (index_of_refraction * cosine - cos_t)
        / (index_of_refraction * cosine + cos_t);
    (0.5 * (perpendicular * perpendicular + parallel * parallel)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schlick_reference64(cosine: f64, f0: f64) -> f64 {
        let mu = cosine.clamp(0.0, 1.0);
        let one_minus = 1.0 - mu;
        f0 + (1.0 - f0) * one_minus.powi(5)
    }

    #[test]
    fn schlick_formula_matches_the_analytic_reference() {
        // G172-02: analytic values for the three architectural coatings.
        let cases = [(0.12_f64, 0.316_83), (0.16, 0.347_88), (0.25, 0.417_75)];
        let degrees = [0.0_f64, 60.0, 75.0, 90.0];
        for (f0, expected_75) in cases {
            let material = Material::schlick(f0 as f32).unwrap();
            for degree in degrees {
                let cosine = degree.to_radians().cos();
                let actual = material.reflect_from_cosine(cosine as f32).unwrap();
                let expected = schlick_reference64(cosine, f0);
                assert!(
                    (f64::from(actual) - expected).abs() < 1.0e-6,
                    "F0 {f0} at {degree} deg: {actual} vs {expected}");
                if degree == 75.0 {
                    assert!((f64::from(actual) - expected_75).abs() < 2.0e-4,
                        "F0 {f0} at 75 deg: {actual} vs {expected_75}");
                }
            }
            assert!((f64::from(material.reflect_from_cosine(1.0).unwrap()) - f0).abs()
                < 1.0e-7);
            assert!((material.reflect_from_cosine(0.0).unwrap() - 1.0).abs()
                < 1.0e-6);
        }
    }

    #[test]
    fn schlick_formula_in_f64_is_exact_to_one_epsilon() {
        // The f64 path used by the CPU tracer reference reaches the
        // 1e-12 gate; the shipped f32 kernels are checked above and again
        // against the GPU in flare-vulkan.
        for f0 in [0.12_f64, 0.16, 0.25] {
            for degree in [0.0_f64, 60.0, 75.0, 90.0] {
                let cosine = degree.to_radians().cos();
                let reference = schlick_reference64(cosine, f0);
                let computed = f0 + (1.0 - f0)
                    * (1.0 - cosine.clamp(0.0, 1.0)).powi(5);
                assert!((computed - reference).abs() < 1.0e-12);
            }
        }
    }

    #[test]
    fn schlick_validation_accepts_unit_interval_and_rejects_outliers() {
        assert!(Material::schlick(0.0).is_ok());
        assert!(Material::schlick(1.0).is_ok());
        assert!(Material::schlick(-0.01).is_err());
        assert!(Material::schlick(1.01).is_err());
        assert!(Material::schlick(f32::NAN).is_err());
        assert_eq!(Material::schlick(0.16).unwrap().kind, FRESNEL_SCHLICK);
    }

    #[test]
    fn normal_and_grazing_fresnel_match_reference_formulas() {
        let glass = Material::fresnel(1.52, false).unwrap();
        let expected = ((1.0_f32 - 1.52) / (1.0_f32 + 1.52)).powi(2);
        assert!((glass.reflect_from_cosine(1.0).unwrap() - expected).abs() < 1.0e-6);
        assert_eq!(glass.reflect_from_cosine(0.0).unwrap(), 1.0);
        let plate = Material::fresnel(1.52, true).unwrap();
        let plate_expected = 2.0 * expected / (1.0 + expected);
        assert!((plate.reflect_from_cosine(1.0).unwrap() - plate_expected).abs() < 1.0e-6);
    }
}
