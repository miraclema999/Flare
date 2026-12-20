//! Rough-surface (GGX) GPU pipeline: Pass A visibility, Pass B sun shadow and
//! Pass C 19-point kernel reduction (10_02).
//!
//! The three compute shaders only share the committed BLAS/TLAS with the
//! specular pipeline; nothing per triangle ever leaves the GPU. The host reads
//! one 32 B record per active `(detector, instant)` and merges it into
//! `RoughMomentStore`.

use std::mem::size_of;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ash::vk;
use bytemuck::{Pod, Zeroable};
use flare_core::{
    check_cancelled, tangent_basis, RoughMaterial, Result, SceneData, SceneHandle,
};

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize3(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot3(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

use crate::runtime::Buffer;
use crate::{backend as backend_fn, VulkanBackend};

/// One detector as the rough passes see it (units are metres, f32 for the GPU).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RoughDetector {
    pub position: [f32; 3],
    pub eye: [f32; 3],
    pub axis: [f32; 3],
    pub padding: u32,
}

/// One rough triangle (64 B, matches `RoughTri` in rough_common.glsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RoughTri {
    pub centroid_area: [f32; 4],
    pub normal: [f32; 3],
    pub face: u32,
    pub tangent: [f32; 3],
    pub material: u32,
    pub bitangent: [f32; 3],
    pub triangle: u32,
}

/// One rough material (32 B, matches `RoughMat`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RoughMat {
    pub params0: [f32; 4],
    pub params1: [f32; 4],
}

/// One sun direction with both radiometric weights (32 B, matches `RoughSun`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RoughSun {
    pub direction: [f32; 3],
    pub dni_lux: f32,
    pub dni_w_m2: f32,
    pub padding: [f32; 3],
}

/// One reduced (detector, instant) record (32 B, matches `RoughMoment`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct RoughMoment {
    pub slot: [u32; 2],
    pub moments: [f32; 4],
    pub irradiance: f32,
    /// Independent 10E/theta^2 moment over 1.5..60 degrees (32 B total).
    pub holladay: f32,
}

impl RoughMoment {
    pub fn detector(&self) -> u32 {
        self.slot[0]
    }

    pub fn time(&self) -> u32 {
        self.slot[1]
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct VisUniforms {
    detector_count: u32,
    tri_count: u32,
    tri_words: u32,
    epsilon: f32,
    padding: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ShadowUniforms {
    tri_count: u32,
    tri_words: u32,
    time_count: u32,
    time_offset: u32,
    chunk_times: u32,
    epsilon: f32,
    padding: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ReduceUniforms {
    detector_count: u32,
    detector_offset: u32,
    chunk_detectors: u32,
    tri_count: u32,
    tri_words: u32,
    time_offset: u32,
    chunk_times: u32,
    capacity: u32,
    face_count: u32,
    sun_radius: f32,
    min_irradiance: f32,
    min_lv: f32,
    epsilon: f32,
    padding: [u32; 3],
}

pub struct RoughOptions {
    /// Maximum rough triangles per tile (host iterates tiles).
    pub tri_tile: usize,
    /// Detectors per Pass C dispatch.
    pub chunk_detectors: usize,
    /// Instants per Pass C dispatch.
    pub chunk_times: usize,
    /// Instants per Pass B dispatch.
    pub time_tile: usize,
    /// Solar disk angular radius in radians (0.266 degrees by default).
    pub sun_radius_radians: f32,
    /// Sparse filter thresholds (10_02 §3.3).
    pub min_irradiance: f32,
    pub min_lv: f32,
    /// Initial Pass C record pool; grows automatically on overflow.
    pub capacity: usize,
}

impl Default for RoughOptions {
    fn default() -> Self {
        // 1.0.1 OPT-2: 15 cd/m2 is 33x below the 500 cd/m2 rule threshold and
        // only drops near-black rows. FLARE_ROUGH_MIN_LV=5.0 reproduces the
        // 1.0.0 A/B baseline.
        let min_lv = std::env::var("FLARE_ROUGH_MIN_LV")
            .ok()
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(15.0);
        let min_irradiance = std::env::var("FLARE_ROUGH_MIN_IRRAD")
            .ok()
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(1.0);
        Self {
            tri_tile: 4096,
            chunk_detectors: 64,
            chunk_times: 65_536,
            time_tile: 32_768,
            sun_radius_radians: 0.266_f32.to_radians(),
            min_irradiance,
            min_lv,
            capacity: 1 << 22,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RoughTimings {
    pub visibility_seconds: f64,
    pub shadow_seconds: f64,
    pub reduce_seconds: f64,
    pub readback_seconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct RoughOutput {
    pub moments: Vec<RoughMoment>,
    /// Worst severity code per (detector, original face), u8, 0..=3.
    pub face_severity: Vec<u8>,
    pub face_count: usize,
    pub detector_count: usize,
    /// Distinct rough faces in the scene (the scheme-A report counter).
    pub rough_face_count: usize,
    pub rough_triangle_count: usize,
    pub overflow_retries: u32,
    /// 1.0.1: exact per-detector maximum of the rough reflected irradiance.
    pub peak_irradiance: Vec<f32>,
    pub timings: RoughTimings,
}

/// Build the GPU-facing rough geometry from a committed scene description.
///
/// `materials[m]` is `Some` for the `ggx`/`ggx_aniso` material slots; triangles
/// using those slots are the rough triangles. The specular BVH still sees them
/// as reflectance-0 blockers (the FFI stores them that way), so light never
/// passes through a panel and mirror paths cannot leak through it.
pub fn build_rough_geometry(
    scene: &SceneData,
    materials: &[Option<RoughMaterial>],
) -> (Vec<RoughTri>, Vec<RoughMat>, usize, usize) {
    let mut gpu_materials = Vec::new();
    let mut material_slot = vec![u32::MAX; materials.len()];
    for (index, material) in materials.iter().enumerate() {
        if let Some(rough) = material {
            material_slot[index] = gpu_materials.len() as u32;
            gpu_materials.push(RoughMat {
                params0: [
                    rough.f0 as f32,
                    rough.alpha_x as f32,
                    rough.alpha_y as f32,
                    rough.rho_d as f32,
                ],
                params1: [
                    f32::from(u8::from(rough.is_anisotropic())),
                    flare_core::adaptive_sample_count(rough) as f32,
                    0.0,
                    0.0,
                ],
            });
        }
    }
    let mut triangles = Vec::new();
    let mut faces: Vec<u32> = Vec::new();
    let mut face_count = 0_usize;
    if scene.triangles.len() == scene.triangle_materials.len() {
        for (index, triangle) in scene.triangles.iter().enumerate() {
            let slot = scene.triangle_materials[index] as usize;
            if slot >= material_slot.len() || material_slot[slot] == u32::MAX {
                continue;
            }
            let point = |vertex: u32| {
                let value = scene.vertices[vertex as usize];
                [f64::from(value.x), f64::from(value.y), f64::from(value.z)]
            };
            let a = point(triangle[0]);
            let b = point(triangle[1]);
            let c = point(triangle[2]);
            let one = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let two = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [
                one[1] * two[2] - one[2] * two[1],
                one[2] * two[0] - one[0] * two[2],
                one[0] * two[1] - one[1] * two[0],
            ];
            let area = 0.5 * dot3(cross, cross).sqrt();
            let Some(normal) = normalize3(cross) else {
                continue;
            };
            let Some((tangent, bitangent)) = tangent_basis(normal, materials[slot]
                .map(|rough| rough.angle_deg)
                .unwrap_or(0.0))
            else {
                continue;
            };
            // Battery B/C and the scheme-A counters address the original
            // source face, not the triangulated index: a 900-quad wall has
            // 1,800 triangles but 900 faces. `SceneData::triangle_faces` is
            // the C ABI's identity table, so derive the flat face id from
            // `(mesh, face)` exactly like the solve context does.
            let face = scene
                .source_faces
                .get(index)
                .map(|[mesh, face]| {
                    scene.face_offsets.get(*mesh as usize).copied().unwrap_or(0) + *face
                })
                .unwrap_or(index as u32);
            face_count = face_count.max(face as usize + 1);
            faces.push(face);
            triangles.push(RoughTri {
                centroid_area: [
                    ((a[0] + b[0] + c[0]) / 3.0) as f32,
                    ((a[1] + b[1] + c[1]) / 3.0) as f32,
                    ((a[2] + b[2] + c[2]) / 3.0) as f32,
                    area as f32,
                ],
                normal: [normal[0] as f32, normal[1] as f32, normal[2] as f32],
                face,
                tangent: [tangent[0] as f32, tangent[1] as f32, tangent[2] as f32],
                material: material_slot[slot],
                bitangent: [
                    bitangent[0] as f32,
                    bitangent[1] as f32,
                    bitangent[2] as f32,
                ],
                triangle: index as u32,
            });
        }
    }
    let rough_face_count = {
        faces.sort_unstable();
        faces.dedup();
        faces.len()
    };
    (triangles, gpu_materials, face_count, rough_face_count)
}

/// Detector-independent GGX state: one tile buffer plus the sun bitset
/// (Pass B) per triangle tile. Prepared once per solve and reused by every
/// detector chunk, so a 50,000-detector summary run does not re-trace the sun
/// visibility 780 times.
pub struct RoughPrepared {
    tiles: Vec<RoughTile>,
    face_count: usize,
    sun_count: usize,
    rough_triangle_count: usize,
    epsilon: f32,
}

struct RoughTile {
    tri_count: usize,
    tri_words: usize,
    tile_buffer: Buffer,
    sun_bits_buffer: Buffer,
    /// Pass C record pool, allocated once per tile and reused by every
    /// detector chunk (1.6.0 G16-04: a per-chunk pool showed up as a
    /// ~134 MB external VRAM spike on the 512 MB tier).
    moments_buffer: Buffer,
    capacity: usize,
}

/// One detector chunk's Pass A + Pass C output (detector indices are local).
pub struct RoughChunkOutput {
    pub moments: Vec<RoughMoment>,
    pub peak_irradiance: Vec<f32>,
    /// `chunk_len * face_count`, local detector indices.
    pub face_severity: Vec<u32>,
    pub overflow_retries: u32,
    pub visibility_seconds: f64,
    pub reduce_seconds: f64,
    pub readback_seconds: f64,
}

impl VulkanBackend {
    /// Compute the detector-independent Pass B (triangle -> sun visibility) for
    /// every triangle tile. Pass A and Pass C then run per detector chunk in
    /// `reduce_rough_chunk`.
    pub fn prepare_rough(
        &self,
        handle: &SceneHandle,
        suns: &[RoughSun],
        triangles: &[RoughTri],
        face_count: usize,
        options: &RoughOptions,
        cancelled: &AtomicBool,
    ) -> Result<RoughPrepared> {
        let resident = self.resident(handle)?;
        let acceleration = resident
            .acceleration
            .as_ref()
            .ok_or_else(|| backend_fn("rough GGX requires a committed triangle scene"))?;
        let tile_size = options.tri_tile.clamp(1, 4096);
        let sun_buffer = Buffer::from_data(
            &self.context, suns, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        let mut tiles = Vec::new();
        for tile in triangles.chunks(tile_size) {
            check_cancelled(cancelled)?;
            let tri_count = tile.len();
            let tri_words = tri_count.div_ceil(32);
            let tile_buffer = Buffer::from_data(
                &self.context, tile, vk::BufferUsageFlags::STORAGE_BUFFER)?;
            let sun_bits_buffer = Buffer::zeroed(
                &self.context,
                suns.len() * tri_words * size_of::<u32>(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?;
            let time_tile = options.time_tile.max(1);
            for time_offset in (0..suns.len()).step_by(time_tile) {
                check_cancelled(cancelled)?;
                let chunk_times = time_tile.min(suns.len() - time_offset);
                let uniforms = ShadowUniforms {
                    tri_count: tri_count as u32,
                    tri_words: tri_words as u32,
                    time_count: suns.len() as u32,
                    time_offset: time_offset as u32,
                    chunk_times: chunk_times as u32,
                    epsilon: resident.epsilon,
                    padding: [0; 2],
                };
                self.rough_shadow.dispatch(
                    &self.context,
                    &[&tile_buffer, &sun_buffer, &sun_bits_buffer],
                    Some(acceleration.handle),
                    bytemuck::bytes_of(&uniforms),
                    [((chunk_times * tri_count) as u32).div_ceil(64), 1, 1],
                )?;
            }
            let capacity = options.capacity.max(1024);
            let moments_buffer = Buffer::zeroed(
                &self.context,
                capacity * size_of::<RoughMoment>(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?;
            tiles.push(RoughTile {
                tri_count,
                tri_words,
                tile_buffer,
                sun_bits_buffer,
                moments_buffer,
                capacity,
            });
        }
        Ok(RoughPrepared {
            tiles,
            face_count,
            sun_count: suns.len(),
            rough_triangle_count: triangles.len(),
            epsilon: resident.epsilon,
        })
    }

    /// Pass A (detector -> triangle visibility) + Pass C (moments) for one
    /// detector chunk, reusing the prepared sun bitsets.
    pub fn reduce_rough_chunk(
        &self,
        handle: &SceneHandle,
        prepared: &RoughPrepared,
        detectors: &[RoughDetector],
        materials: &[RoughMat],
        face_count: usize,
        suns: &[RoughSun],
        options: &RoughOptions,
        cancelled: &AtomicBool,
    ) -> Result<RoughChunkOutput> {
        let mut output = RoughChunkOutput {
            moments: Vec::new(),
            peak_irradiance: vec![0.0; detectors.len()],
            face_severity: vec![0; detectors.len().saturating_mul(face_count)],
            overflow_retries: 0,
            visibility_seconds: 0.0,
            reduce_seconds: 0.0,
            readback_seconds: 0.0,
        };
        if detectors.is_empty() || prepared.tiles.is_empty() || suns.is_empty() {
            return Ok(output);
        }
        let resident = self.resident(handle)?;
        let acceleration = resident
            .acceleration
            .as_ref()
            .ok_or_else(|| backend_fn("rough GGX requires a committed triangle scene"))?;
        let detector_buffer = Buffer::from_data(
            &self.context, detectors, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        let material_buffer = if materials.is_empty() {
            Buffer::from_data(&self.context, &[RoughMat::zeroed()],
                vk::BufferUsageFlags::STORAGE_BUFFER)?
        } else {
            Buffer::from_data(&self.context, materials, vk::BufferUsageFlags::STORAGE_BUFFER)?
        };
        let sun_buffer = Buffer::from_data(
            &self.context, suns, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        let peak_buffer = Buffer::zeroed(
            &self.context,
            detectors.len() * size_of::<u32>(),
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        let reduce_pipeline = if self.context.subgroup_ballot {
            &self.rough_reduce_ballot
        } else {
            &self.rough_reduce
        };
        let mut face_dense: Vec<u32> = output.face_severity.clone();
        let counter_buffer = Buffer::zeroed(
            &self.context,
            size_of::<u32>(),
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        for tile in &prepared.tiles {
            check_cancelled(cancelled)?;
            let mut capacity = tile.capacity;
            // Grown pool for the rare chunk that exceeds the resident tile
            // pool; kept per tile so the steady state stays one allocation.
            let mut grown: Option<Buffer> = None;
            let tri_count = tile.tri_count;
            let tri_words = tile.tri_words;
            let visibility_buffer = Buffer::zeroed(
                &self.context,
                detectors.len() * tri_words * size_of::<u32>(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?;
            let started = Instant::now();
            let uniforms = VisUniforms {
                detector_count: detectors.len() as u32,
                tri_count: tri_count as u32,
                tri_words: tri_words as u32,
                epsilon: prepared.epsilon,
                padding: [0; 4],
            };
            self.rough_visibility.dispatch(
                &self.context,
                &[&detector_buffer, &tile.tile_buffer, &visibility_buffer],
                Some(acceleration.handle),
                bytemuck::bytes_of(&uniforms),
                [((detectors.len() * tri_count) as u32).div_ceil(64), 1, 1],
            )?;
            output.visibility_seconds += started.elapsed().as_secs_f64();
            let reduce_started = Instant::now();
            let face_buffer = Buffer::from_data(
                &self.context, &face_dense, vk::BufferUsageFlags::STORAGE_BUFFER)?;
            let mut retries = 0_u32;
            let mut detector_offset = 0_usize;
            while detector_offset < detectors.len() {
                check_cancelled(cancelled)?;
                let chunk_detectors =
                    options.chunk_detectors.max(1).min(detectors.len() - detector_offset);
                let mut time_offset = 0_usize;
                while time_offset < suns.len() {
                    check_cancelled(cancelled)?;
                    let chunk_times =
                        options.chunk_times.max(1).min(suns.len() - time_offset);
                    loop {
                        counter_buffer.write(&self.context, &[0_u32])?;
                        let uniforms = ReduceUniforms {
                            detector_count: detectors.len() as u32,
                            detector_offset: detector_offset as u32,
                            chunk_detectors: chunk_detectors as u32,
                            tri_count: tri_count as u32,
                            tri_words: tri_words as u32,
                            time_offset: time_offset as u32,
                            chunk_times: chunk_times as u32,
                            capacity: capacity as u32,
                            face_count: face_count as u32,
                            sun_radius: options.sun_radius_radians,
                            min_irradiance: options.min_irradiance,
                            min_lv: options.min_lv,
                            epsilon: prepared.epsilon,
                            padding: [0; 3],
                        };
                        let moments_buffer: &Buffer = match grown.as_ref() {
                            Some(buffer) => buffer,
                            None => &tile.moments_buffer,
                        };
                        reduce_pipeline.dispatch(
                            &self.context,
                            &[
                                &detector_buffer,
                                &tile.tile_buffer,
                                &material_buffer,
                                &visibility_buffer,
                                &tile.sun_bits_buffer,
                                &sun_buffer,
                                moments_buffer,
                                &counter_buffer,
                                &face_buffer,
                                &peak_buffer,
                            ],
                            None,
                            bytemuck::bytes_of(&uniforms),
                            [
                                (chunk_detectors.div_ceil(8)) as u32,
                                (chunk_times.div_ceil(8)) as u32,
                                1,
                            ],
                        )?;
                        let readback_started = Instant::now();
                        let counters = counter_buffer.read::<u32>(&self.context, 1)?;
                        let count = counters[0] as usize;
                        output.readback_seconds +=
                            readback_started.elapsed().as_secs_f64();
                        if count > capacity {
                            retries += 1;
                            output.overflow_retries += 1;
                            capacity = capacity.saturating_mul(2);
                            if retries > 4 || capacity > (1 << 26) {
                                return Err(backend_fn(
                                    "rough moment pool overflowed after four retries"));
                            }
                            grown = Some(Buffer::zeroed(
                                &self.context,
                                capacity * size_of::<RoughMoment>(),
                                vk::BufferUsageFlags::STORAGE_BUFFER,
                            )?);
                            continue;
                        }
                        if count > 0 {
                            let mut records = match grown.as_ref() {
                                Some(buffer) => buffer,
                                None => &tile.moments_buffer,
                            }
                            .read::<RoughMoment>(&self.context, count)?;
                            output.moments.append(&mut records);
                        }
                        break;
                    }
                    time_offset += chunk_times;
                }
                detector_offset += chunk_detectors;
            }
            face_dense = face_buffer.read::<u32>(&self.context, face_dense.len())?;
            output.reduce_seconds += reduce_started.elapsed().as_secs_f64();
        }
        output.face_severity = face_dense
            .into_iter()
            .map(|value| value.min(3) as u32)
            .collect();
        output.peak_irradiance = peak_buffer
            .read::<u32>(&self.context, detectors.len())?
            .into_iter()
            .map(f32::from_bits)
            .collect();
        output
            .moments
            .sort_unstable_by_key(|moment| (moment.detector(), moment.time()));
        Ok(output)
    }

    /// Run the three GGX passes for a chunk of rough triangles and return the
    /// reduced `(detector, instant)` moments plus the C-battery face map.
    /// Kept as the full-scene convenience wrapper; the summary path calls
    /// `prepare_rough` + `reduce_rough_chunk` instead.
    pub fn trace_rough(
        &self,
        handle: &SceneHandle,
        detectors: &[RoughDetector],
        suns: &[RoughSun],
        triangles: &[RoughTri],
        materials: &[RoughMat],
        face_count: usize,
        options: &RoughOptions,
        cancelled: &AtomicBool,
    ) -> Result<RoughOutput> {
        if triangles.is_empty() || detectors.is_empty() || suns.is_empty() {
            return Ok(RoughOutput {
                face_count,
                detector_count: detectors.len(),
                ..RoughOutput::default()
            });
        }
        let prepared =
            self.prepare_rough(handle, suns, triangles, face_count, options, cancelled)?;
        let mut output = RoughOutput {
            face_count,
            detector_count: detectors.len(),
            rough_triangle_count: triangles.len(),
            rough_face_count: face_count,
            ..RoughOutput::default()
        };
        let chunk = options.chunk_detectors.max(1);
        let mut face_severity = vec![0_u32; detectors.len() * face_count];
        let mut peaks = vec![0.0_f32; detectors.len()];
        let mut base = 0_usize;
        while base < detectors.len() {
            let end = (base + chunk).min(detectors.len());
            let part = self.reduce_rough_chunk(
                handle,
                &prepared,
                &detectors[base..end],
                materials,
                face_count,
                suns,
                options,
                cancelled,
            )?;
            output.timings.visibility_seconds += part.visibility_seconds;
            output.timings.reduce_seconds += part.reduce_seconds;
            output.timings.readback_seconds += part.readback_seconds;
            output.overflow_retries += part.overflow_retries;
            for record in part.moments {
                let mut record = record;
                record.slot[0] += base as u32;
                output.moments.push(record);
            }
            for local in 0..(end - base) {
                if part.peak_irradiance[local] > peaks[base + local] {
                    peaks[base + local] = part.peak_irradiance[local];
                }
                for face in 0..face_count {
                    let value = part.face_severity[local * face_count + face];
                    let slot = (base + local) * face_count + face;
                    if value > face_severity[slot] {
                        face_severity[slot] = value;
                    }
                }
            }
            base = end;
        }
        output.face_severity = face_severity
            .into_iter()
            .map(|value| value.min(3) as u8)
            .collect();
        output.peak_irradiance = peaks;
        output
            .moments
            .sort_unstable_by_key(|moment| (moment.detector(), moment.time()));
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flare_core::{Instance, Material, MeshRange, Vec3, RoughMaterial};

    fn wall_scene() -> SceneData {
        let mut vertices = Vec::new();
        for (x, z) in [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)] {
            vertices.push(Vec3::new(0.0, x as f32, z as f32));
        }
        SceneData {
            vertices,
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            triangle_materials: vec![1, 1],
            triangle_faces: vec![0, 0],
            source_faces: vec![[0, 0], [0, 0]],
            mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
            face_offsets: vec![0],
            instances: vec![Instance::identity(0)],
            materials: vec![
                Material::constant(0.5).expect("mirror"),
                Material::constant(0.0).expect("blocker"),
            ],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        }
    }

    #[test]
    fn brush_angle_rotates_the_stored_frame() {
        let scene = wall_scene();
        let mut frames = Vec::new();
        for angle in [0.0_f64, 90.0] {
            let material = RoughMaterial::anisotropic(0.6, 0.06, 0.25, angle, 0.0)
                .expect("material");
            let slots = vec![None, Some(material)];
            let (tris, _mats, _faces, _rough) = build_rough_geometry(&scene, &slots);
            assert_eq!(tris.len(), 2);
            frames.push((tris[0].tangent, tris[0].bitangent));
        }
        let (t0, b0) = frames[0];
        println!("angle 0 : t = {:?} b = {:?}", t0, b0);
        println!("angle 90: t = {:?} b = {:?}", frames[1].0, frames[1].1);
        // A 90 degree brush rotation must swap tangent and bitangent.
        assert!((t0[1].abs() - 1.0).abs() < 1.0e-6, "angle 0 t horizontal: {t0:?}");
        assert!((frames[1].0[2].abs() - 1.0).abs() < 1.0e-6,
                "angle 90 t vertical: {:?}", frames[1].0);
    }
}
