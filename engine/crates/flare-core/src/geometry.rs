use std::collections::HashSet;

use bytemuck::{Pod, Zeroable};

use crate::{Error, Material, Result};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }

    pub fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }

    pub fn scale(self, value: f32) -> Self {
        Self::new(self.x * value, self.y * value, self.z * value)
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalized(self) -> Result<Self> {
        let length = self.length();
        if !length.is_finite() || length <= f32::EPSILON {
            return Err(Error::invalid("vector", "expected a finite non-zero vector"));
        }
        Ok(self.scale(length.recip()))
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct MeshRange {
    pub first_triangle: u32,
    pub triangle_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Instance {
    pub transform: [f32; 16],
    pub mesh_index: u32,
    pub category_mask: u32,
    pub padding: [u32; 2],
}

impl Instance {
    pub fn identity(mesh_index: u32) -> Self {
        Self {
            transform: [1.0, 0.0, 0.0, 0.0,
                        0.0, 1.0, 0.0, 0.0,
                        0.0, 0.0, 1.0, 0.0,
                        0.0, 0.0, 0.0, 1.0],
            mesh_index,
            category_mask: u32::MAX,
            padding: [0; 2],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Detector {
    pub position: Vec3,
    pub axis: Vec3,
    pub detector_id: u32,
    pub padding: u32,
}

impl Detector {
    pub fn new(position: Vec3, axis: Vec3, detector_id: u32) -> Result<Self> {
        if !position.is_finite() {
            return Err(Error::invalid("detector.position", "position must be finite"));
        }
        Ok(Self { position, axis: axis.normalized()?, detector_id, padding: 0 })
    }
}

#[derive(Clone, Debug, Default)]
pub struct SceneData {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub triangle_materials: Vec<u32>,
    pub triangle_faces: Vec<u32>,
    pub source_faces: Vec<[u32; 2]>,
    pub mesh_ranges: Vec<MeshRange>,
    pub face_offsets: Vec<u32>,
    pub instances: Vec<Instance>,
    pub materials: Vec<Material>,
    pub tolerance: f32,
    pub epsilon: f32,
}

impl SceneData {
    pub fn validate(&mut self) -> Result<()> {
        if self.vertices.is_empty() != self.triangles.is_empty() {
            return Err(Error::shape("geometry", "vertices and triangles must be empty together"));
        }
        if self.triangles.len() != self.triangle_materials.len()
            || self.triangles.len() != self.triangle_faces.len()
            || self.triangles.len() != self.source_faces.len()
        {
            return Err(Error::shape("triangles", "per-triangle arrays must have equal lengths"));
        }
        if !self.triangles.is_empty() && self.materials.is_empty() {
            return Err(Error::shape("materials", "geometry requires at least one material"));
        }
        if self.face_offsets.len() != self.mesh_ranges.len() {
            return Err(Error::shape("face_offsets", "one offset per mesh range is required"));
        }
        if !self.tolerance.is_finite() || self.tolerance <= 0.0
            || !self.epsilon.is_finite() || self.epsilon <= 0.0
        {
            return Err(Error::invalid("scene tolerance", "tolerance and epsilon must be positive"));
        }
        for vertex in &self.vertices {
            if !vertex.is_finite() {
                return Err(Error::invalid("vertices", "vertex must be finite"));
            }
        }
        for (index, triangle) in self.triangles.iter().enumerate() {
            if triangle.iter().any(|vertex| *vertex as usize >= self.vertices.len()) {
                return Err(Error::invalid("triangles", format!("triangle {index} index out of range")));
            }
            let material = self.triangle_materials[index] as usize;
            if material >= self.materials.len() {
                return Err(Error::invalid("triangle_materials", "material index out of range"));
            }
        }
        for material in &self.materials {
            material.validate()?;
        }
        for range in &self.mesh_ranges {
            let end = range.first_triangle as usize + range.triangle_count as usize;
            if range.triangle_count == 0 || end > self.triangles.len() {
                return Err(Error::invalid("mesh_ranges", "empty or out-of-range triangle range"));
            }
        }
        if !self.triangles.is_empty() && self.instances.is_empty() {
            return Err(Error::shape("instances", "non-empty geometry requires an instance"));
        }
        for instance in &self.instances {
            if instance.mesh_index as usize >= self.mesh_ranges.len()
                || instance.transform.iter().any(|value| !value.is_finite())
            {
                return Err(Error::invalid("instances", "invalid mesh index or transform"));
            }
        }
        Ok(())
    }

    pub fn validate_detectors(detectors: &[Detector]) -> Result<()> {
        if detectors.is_empty() {
            return Err(Error::shape("detectors", "at least one detector is required"));
        }
        let mut ids = HashSet::new();
        for detector in detectors {
            Detector::new(detector.position, detector.axis, detector.detector_id)?;
            if !ids.insert(detector.detector_id) {
                return Err(Error::invalid("detectors", "duplicate stable detector ID"));
            }
        }
        Ok(())
    }
}
