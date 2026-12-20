use crate::{Detector, Error, Result, Vec3};

pub const TWO_POW_32: f64 = 4_294_967_296.0;

pub fn mix32(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7FEB352D);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846CA68B);
    value ^ (value >> 16)
}

fn unit_interval(value: u32) -> f64 {
    (f64::from(value) + 0.5) / TWO_POW_32
}

pub fn local_frame(axis: Vec3) -> Result<(Vec3, Vec3, Vec3)> {
    let normal = axis.normalized()?;
    let helper = if normal.z.abs() < 0.999 { Vec3::new(0.0, 0.0, 1.0) }
        else { Vec3::new(1.0, 0.0, 0.0) };
    let tangent = helper.cross(normal).normalized()?;
    let bitangent = normal.cross(tangent);
    Ok((tangent, bitangent, normal))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaySample {
    pub ray_id: u32,
    pub detector_index: u32,
    pub detector_id: u32,
    pub sample_index: u32,
    pub origin: Vec3,
    pub direction: Vec3,
    pub solid_angle_weight: f64,
    pub pdf: f64,
    pub axis_cosine: f64,
}

#[derive(Clone, Debug)]
pub struct HemisphereSampler {
    detectors: Vec<Detector>,
    samples_per_point: u32,
    seed: u64,
    total_ray_count: u32,
}

impl HemisphereSampler {
    pub fn new(detectors: &[Detector], samples_per_point: u32, seed: u64) -> Result<Self> {
        crate::SceneData::validate_detectors(detectors)?;
        if samples_per_point == 0 {
            return Err(Error::invalid("samples_per_point", "value must be positive"));
        }
        let total = (detectors.len() as u64) * u64::from(samples_per_point);
        if total > u64::from(u32::MAX) {
            return Err(Error::invalid("rays", "total ray count exceeds the 32-bit contract"));
        }
        Ok(Self {
            detectors: detectors.to_vec(),
            samples_per_point,
            seed,
            total_ray_count: total as u32,
        })
    }

    pub fn total_ray_count(&self) -> u32 {
        self.total_ray_count
    }

    pub fn samples_per_point(&self) -> u32 {
        self.samples_per_point
    }

    pub fn sample(&self, detector_index: u32, sample_index: u32) -> Result<RaySample> {
        let detector = *self.detectors.get(detector_index as usize)
            .ok_or_else(|| Error::invalid("detector_index", "out of range"))?;
        if sample_index >= self.samples_per_point {
            return Err(Error::invalid("sample_index", "out of range"));
        }
        let seed_low = self.seed as u32;
        let seed_high = (self.seed >> 32) as u32;
        let detector_seed = mix32(seed_low ^ seed_high ^ detector.detector_id);
        let jitter_z = unit_interval(mix32(detector_seed ^ 0xA511E9B3));
        let jitter_phi = unit_interval(mix32(detector_seed ^ 0x63D83595));
        let z = ((f64::from(sample_index) + 0.5) / f64::from(self.samples_per_point)
            + jitter_z).fract();
        let azimuth_unit = (unit_interval(sample_index.reverse_bits()) + jitter_phi).fract();
        let azimuth = 2.0 * std::f64::consts::PI * azimuth_unit;
        let radius = (1.0 - z * z).max(0.0).sqrt();
        let local = (radius * azimuth.cos(), radius * azimuth.sin(), z);
        let (tangent, bitangent, normal) = local_frame(detector.axis)?;
        let direction = tangent.scale(local.0 as f32)
            .add(bitangent.scale(local.1 as f32))
            .add(normal.scale(local.2 as f32))
            .normalized()?;
        Ok(RaySample {
            ray_id: detector_index * self.samples_per_point + sample_index,
            detector_index,
            detector_id: detector.detector_id,
            sample_index,
            origin: detector.position,
            direction,
            solid_angle_weight: 2.0 * std::f64::consts::PI / f64::from(self.samples_per_point),
            pdf: 1.0 / (2.0 * std::f64::consts::PI),
            axis_cosine: z,
        })
    }

    pub fn sample_from_ray_id(&self, ray_id: u32) -> Result<RaySample> {
        if ray_id >= self.total_ray_count {
            return Err(Error::invalid("ray_id", "out of range"));
        }
        self.sample(ray_id / self.samples_per_point, ray_id % self.samples_per_point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detectors() -> Vec<Detector> {
        vec![
            Detector::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0).unwrap(),
            Detector::new(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 3.0), 1).unwrap(),
        ]
    }

    #[test]
    fn sampling_is_deterministic_and_weighted() {
        let sampler = HemisphereSampler::new(&detectors(), 32, 123456789).unwrap();
        let mut weight = 0.0;
        for detector in 0..2 {
            for index in 0..32 {
                let sample = sampler.sample(detector, index).unwrap();
                assert_eq!(sample, sampler.sample(detector, index).unwrap());
                assert_eq!(sample.ray_id, detector * 32 + index);
                assert!((sample.direction.length() - 1.0).abs() < 1.0e-5);
                weight += sample.solid_angle_weight;
            }
        }
        assert!((weight - 4.0 * std::f64::consts::PI).abs() < 1.0e-12);
    }

    #[test]
    fn frames_are_orthonormal() {
        for axis in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0),
                     Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.0, -1.0)] {
            let (tangent, bitangent, normal) = local_frame(axis).unwrap();
            assert!(tangent.dot(normal).abs() < 1.0e-5);
            assert!(bitangent.dot(normal).abs() < 1.0e-5);
            assert!(tangent.dot(bitangent).abs() < 1.0e-5);
        }
    }

    #[test]
    fn integer_sequence_matches_gray_code_bit_reversal() {
        assert_eq!((0_u32..4).map(u32::reverse_bits).collect::<Vec<_>>(),
                   vec![0, 0x80000000, 0x40000000, 0xC0000000]);
        assert_eq!(mix32(42), mix32(42));
        assert_ne!(mix32(42), mix32(43));
    }
}
