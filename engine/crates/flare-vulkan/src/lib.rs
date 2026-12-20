// Vulkan device and scene-resident patterns adapted from Foton (MIT).
// Copyright (c) 2026 The Foton contributors; see licenses/Foton-MIT.txt.

use std::{
    collections::HashMap,
    mem::size_of,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Instant,
};

use ash::{Entry, vk};
use bytemuck::{Pod, Zeroable};
use flare_core::{
    AcceptanceCounts, Backend, BackendCapabilities, CullDetector, Detector, ESCAPED, Error,
    HemisphereSampler, PathRecord, Result, SceneData, SceneHandle, TargetRay, Timings,
    TraceOptions, TraceOutput, Vec3, check_cancelled,
};

mod gpu_cull;
pub use gpu_cull::GpuLoadPlan;
mod solar_tree;
mod rough;
mod runtime;
pub use gpu_cull::{mixed_cull_active, GpuCullEvent, GpuCullOutput, GpuCullRange, GpuCullStatic, GpuPoolCaps, GPU_CHUNK_DETECTORS};
pub use rough::*;
use runtime::{Acceleration, Buffer, Context, Pipeline, backend, build_acceleration, vk_error};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpecularUniforms {
    ray_count: u32,
    first_ray: u32,
    samples_per_point: u32,
    max_bounces: u32,
    face_stride: u32,
    seed_low: u32,
    seed_high: u32,
    active_mask: u32,
    min_throughput: f32,
    epsilon: f32,
    padding: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TargetUniforms {
    ray_count: u32,
    face_stride: u32,
    max_bounces: u32,
    active_mask: u32,
    accept: u32,
    min_throughput: f32,
    epsilon: f32,
    padding: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuPathRecord {
    escape_direction: Vec3,
    throughput: f32,
    ray_id: u32,
    status: u32,
    hit_count: u32,
    first_hit_distance: f32,
    /// 1 = native acceptance passed; 0 = non-escaped; 2 = sequence mismatch.
    accepted: u32,
    padding: u32,
}

/// 1.0.1 OPT-5: accepted-only compact record (32 B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuCompactRecord {
    escape_direction: Vec3,
    throughput: f32,
    ray_id: u32,
    hit_count: u32,
    first_hit_distance: f32,
    padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InstanceMetadata {
    material_offset: u32,
    mesh_id: u32,
    padding: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct NormalTransform {
    row_zero: [f32; 4],
    row_one: [f32; 4],
    row_two: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanDevice {
    pub vendor_id: u32,
    pub name: String,
    pub device_type: vk::PhysicalDeviceType,
}

pub fn compatible_devices() -> Result<Vec<VulkanDevice>> {
    let entry = unsafe { Entry::load() }.map_err(|error| backend(error.to_string()))?;
    let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
    let instance = unsafe {
        entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&application), None)
    }.map_err(|error| backend(format!("unable to create Vulkan instance: {error}")))?;
    let result = (|| {
        let devices = unsafe { instance.enumerate_physical_devices() }
            .map_err(vk_error("enumerate Vulkan devices"))?;
        let mut compatible = Vec::new();
        for device in devices {
            let properties = unsafe { instance.get_physical_device_properties(device) };
            if !matches!(properties.device_type,
                         vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU)
                || !has_required_extensions(&instance, device)?
                || !has_required_features(&instance, device)
                || !has_compute_queue(&instance, device)
            {
                continue;
            }
            compatible.push(VulkanDevice {
                vendor_id: properties.vendor_id,
                name: unsafe { CStr::from_ptr(properties.device_name.as_ptr()) }
                    .to_string_lossy().into_owned(),
                device_type: properties.device_type,
            });
        }
        compatible.sort_by_key(|device| match device.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 0,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            _ => 2,
        });
        Ok(compatible)
    })();
    unsafe { instance.destroy_instance(None) };
    result
}

use std::ffi::CStr;

fn has_compute_queue(instance: &ash::Instance, device: vk::PhysicalDevice) -> bool {
    unsafe { instance.get_physical_device_queue_family_properties(device) }
        .iter().any(|family| family.queue_flags.contains(vk::QueueFlags::COMPUTE))
}

fn has_required_features(instance: &ash::Instance, device: vk::PhysicalDevice) -> bool {
    let mut buffer_address = vk::PhysicalDeviceBufferDeviceAddressFeatures::default();
    let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut ray_query = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
    let mut scalar = vk::PhysicalDeviceScalarBlockLayoutFeatures::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut buffer_address)
        .push_next(&mut acceleration)
        .push_next(&mut ray_query)
        .push_next(&mut scalar);
    unsafe { instance.get_physical_device_features2(device, &mut features) };
    buffer_address.buffer_device_address == vk::TRUE
        && acceleration.acceleration_structure == vk::TRUE
        && ray_query.ray_query == vk::TRUE
        && scalar.scalar_block_layout == vk::TRUE
}

fn has_required_extensions(instance: &ash::Instance, device: vk::PhysicalDevice) -> Result<bool> {
    let extensions = unsafe { instance.enumerate_device_extension_properties(device) }
        .map_err(|error| backend(format!("unable to enumerate device extensions: {error}")))?;
    let names = extensions.iter().map(|extension| unsafe {
        CStr::from_ptr(extension.extension_name.as_ptr())
    }).collect::<Vec<_>>();
    Ok([
        ash::khr::acceleration_structure::NAME,
        ash::khr::ray_query::NAME,
        ash::khr::buffer_device_address::NAME,
        ash::khr::deferred_host_operations::NAME,
    ].iter().all(|required| names.iter().any(|name| *name == *required)))
}

pub(crate) struct SceneBuffers {
    pub(crate) metadata: Buffer,
    pub(crate) triangle_materials: Buffer,
    pub(crate) triangle_faces: Buffer,
    pub(crate) materials: Buffer,
    pub(crate) triangle_normals: Buffer,
    pub(crate) normal_transforms: Buffer,
}

struct ResidentScene {
    revision: u64,
    acceleration: Option<Arc<Acceleration>>,
    buffers: SceneBuffers,
    acceleration_seconds: f64,
    upload_seconds: f64,
    epsilon: f32,
    triangle_faces_identity: bool,
    reported: AtomicBool,
}

pub struct VulkanBackend {
    device: VulkanDevice,
    resident_scenes: Mutex<HashMap<u64, Arc<ResidentScene>>>,
    /// 1.4.1 S1.4: the solve's triangle→plane-group map, uploaded once per
    /// scene revision instead of once per detector chunk.
    face_groups: Mutex<Option<FaceGroupCache>>,
    /// 1.4.1 S1.4: reusable device buffers for the per-batch target/meta/flat
    /// uploads. The GPU is fence-idle before a buffer is returned, so reuse is
    /// safe; the pool caps itself to keep memory bounded.
    input_buffers: Mutex<Vec<Buffer>>,
    /// 1.5.0: the fused cull pipelines and the per-solve resident buffers.
    gpu_cull_worklist: Pipeline,
    gpu_cull_mixed: Pipeline,
    gpu_cull_plan: Pipeline,
    gpu_cull_c2_worklist: Pipeline,
    gpu_cull_prep: Pipeline,
    gpu_cull_trace: Pipeline,
    gpu_cull: Mutex<Option<gpu_cull::GpuCullBuffers>>,
    pipeline: Pipeline,
    target: Pipeline,
    target_compact: Pipeline,
    rough_visibility: Pipeline,
    rough_shadow: Pipeline,
    rough_reduce: Pipeline,
    /// 1.0.1 OPT-2: ballot variant, used when the device supports it.
    rough_reduce_ballot: Pipeline,
    context: Arc<Context>,
}

struct FaceGroupCache {
    scene_id: u64,
    revision: u64,
    len: usize,
    buffer: Arc<Buffer>,
}

fn target_face_stride(accept_sequences: bool, max_bounces: u32) -> Result<u32> {
    let stride = max_bounces
        .checked_add(1)
        .ok_or_else(|| Error::invalid("max_bounces", "value is too large"))?;
    if accept_sequences && stride > 16 {
        return Err(Error::invalid(
            "max_bounces",
            format!(
                "compact targeted tracing stores at most 16 hits, requested stride {stride}"
            ),
        ));
    }
    Ok(stride)
}

impl VulkanBackend {
    pub fn new() -> Result<Self> {
        let device = compatible_devices()?.into_iter().next()
            .ok_or_else(|| backend("no compatible Vulkan ray-query device is available"))?;
        let context = Context::new(&device)?;
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let pipeline = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/specular_paths.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<SpecularUniforms>() as u32,
        )?;
        let target = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/target_paths.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage,
              vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<TargetUniforms>() as u32,
        )?;
        let target_compact = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/target_paths_compact.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage,
              storage, storage,
              vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<TargetUniforms>() as u32,
        )?;
        // 1.0.0 rough passes (10_02): A/B take the shared BLAS/TLAS, C is a pure
        // reduction over the two bitmaps (no rays).
        let rough_visibility = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/rough_vis_det_tri.spv")),
            &[storage, storage, storage, vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<rough::VisUniforms>() as u32,
        )?;
        let rough_shadow = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/rough_sun_shadow.spv")),
            &[storage, storage, storage, vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<rough::ShadowUniforms>() as u32,
        )?;
        let rough_reduce = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/rough_ggx_reduce.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage],
            size_of::<rough::ReduceUniforms>() as u32,
        )?;
        let rough_reduce_ballot = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/rough_ggx_reduce_ballot.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage],
            size_of::<rough::ReduceUniforms>() as u32,
        )?;
        // 1.5.0 GPU fused cull: Stage 1 (14 storage), indirect prep (1 storage)
        // and the fused trace (19 storage + TLAS).
        let gpu_cull_worklist = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_cull_worklist.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage, storage, storage,
              storage],
            size_of::<gpu_cull::WorklistUniforms>() as u32,
        )?;
        let gpu_cull_mixed = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_cull_mixed.spv")),
            &[storage; 16],
            size_of::<gpu_cull::WorklistUniforms>() as u32,
        )?;
        let gpu_cull_plan = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_cull_plan.spv")),
            &[storage; 15],
            size_of::<gpu_cull::WorklistUniforms>() as u32,
        )?;
        let gpu_cull_c2_worklist = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_cull_c2_worklist.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage, storage, storage,
              storage, storage],
            size_of::<gpu_cull::WorklistUniforms>() as u32,
        )?;
        let gpu_cull_prep = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_prep_indirect.spv")),
            &[storage],
            size_of::<gpu_cull::PrepUniforms>() as u32,
        )?;
        let gpu_cull_trace = Pipeline::new(
            &context,
            include_bytes!(concat!(env!("OUT_DIR"), "/gpu_fused_cull_trace.spv")),
            &[storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage, storage, storage,
              storage, storage, storage, storage, storage,
              vk::DescriptorType::ACCELERATION_STRUCTURE_KHR],
            size_of::<gpu_cull::TraceUniforms>() as u32,
        )?;
        Ok(Self {
            device,
            resident_scenes: Mutex::new(HashMap::new()),
            face_groups: Mutex::new(None),
            input_buffers: Mutex::new(Vec::new()),
            gpu_cull_worklist,
            gpu_cull_mixed,
            gpu_cull_plan,
            gpu_cull_c2_worklist,
            gpu_cull_prep,
            gpu_cull_trace,
            gpu_cull: Mutex::new(None),
            pipeline,
            target,
            target_compact,
            rough_visibility,
            rough_shadow,
            rough_reduce,
            rough_reduce_ballot,
            context,
        })
    }

    pub fn device(&self) -> &VulkanDevice {
        &self.device
    }

    fn build_resident(&self, scene: &SceneData, revision: u64) -> Result<Arc<ResidentScene>> {
        let acceleration_started = Instant::now();
        let acceleration = if scene.triangles.is_empty() {
            None
        } else {
            Some(build_acceleration(&self.context, scene)?)
        };
        let acceleration_seconds = acceleration_started.elapsed().as_secs_f64();
        let upload_started = Instant::now();
        let buffers = upload_scene(&self.context, scene)?;
        let upload_seconds = upload_started.elapsed().as_secs_f64();
        let triangle_faces_identity = scene
            .triangle_faces
            .iter()
            .enumerate()
            .all(|(index, face)| *face as usize == index);
        Ok(Arc::new(ResidentScene {
            revision,
            acceleration,
            buffers,
            acceleration_seconds,
            upload_seconds,
            epsilon: scene.epsilon,
            triangle_faces_identity,
            reported: AtomicBool::new(false),
        }))
    }

    fn resident(&self, handle: &SceneHandle) -> Result<Arc<ResidentScene>> {
        if let Some(resident) = self.resident_scenes.lock()
                .map_err(|_| backend("resident scene cache is poisoned"))?
                .get(&handle.id()).filter(|entry| entry.revision == handle.revision()).cloned() {
            return Ok(resident);
        }
        let scene = handle.snapshot()?;
        let resident = self.build_resident(&scene, handle.revision())?;
        self.resident_scenes.lock().map_err(|_| backend("resident scene cache is poisoned"))?
            .insert(handle.id(), Arc::clone(&resident));
        Ok(resident)
    }

    /// Drop the resident GPU copy of a committed scene. The C ABI front-end
    /// releases a scene handle when the C# side disposes it; without this the
    /// cache keeps every committed scene's buffers alive for the process.
    pub fn release_scene(&self, handle: &SceneHandle) {
        if let Ok(mut cache) = self.resident_scenes.lock() {
            cache.remove(&handle.id());
        }
        if let Ok(mut cache) = self.face_groups.lock() {
            if cache.as_ref().map(|entry| entry.scene_id) == Some(handle.id()) {
                *cache = None;
            }
        }
    }

    /// 1.4.1 S1.4: upload the triangle→group map once per scene revision.
    ///
    /// `trace_targets` falls back to a per-call upload when this was never
    /// called (coarse traces and tests), so the public trace contract is
    /// unchanged.
    pub fn prepare_face_groups(
        &self,
        handle: &SceneHandle,
        groups: &[u32],
    ) -> Result<()> {
        let mut cache = self.face_groups.lock()
            .map_err(|_| backend("face-group cache is poisoned"))?;
        if let Some(entry) = cache.as_ref() {
            if entry.scene_id == handle.id()
                && entry.revision == handle.revision()
                && entry.len == groups.len()
            {
                return Ok(());
            }
        }
        let buffer = Buffer::from_data(
            &self.context, groups, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        *cache = Some(FaceGroupCache {
            scene_id: handle.id(),
            revision: handle.revision(),
            len: groups.len(),
            buffer: Arc::new(buffer),
        });
        Ok(())
    }

    /// Cached face-group buffer for this scene, if it matches the slice.
    fn cached_face_groups(
        &self,
        handle: &SceneHandle,
        len: usize,
    ) -> Result<Option<Arc<Buffer>>> {
        let cache = self.face_groups.lock()
            .map_err(|_| backend("face-group cache is poisoned"))?;
        Ok(cache.as_ref().and_then(|entry| {
            (entry.scene_id == handle.id()
                && entry.revision == handle.revision()
                && entry.len == len)
                .then(|| Arc::clone(&entry.buffer))
        }))
    }

    /// 1.5.0: upload the per-solve inputs of the fused cull (sun catalog, sky
    /// grid CSR, group planes/bounds, sequences, group triangles) and allocate
    /// the per-chunk worklist/event buffers.
    pub fn prepare_gpu_cull(&self, input: &gpu_cull::GpuCullStatic<'_>) -> Result<()> {
        let prepared = gpu_cull::prepare(&self.context, input)?;
        let mut state = self
            .gpu_cull
            .lock()
            .map_err(|_| backend("GPU cull state is poisoned"))?;
        *state = Some(prepared);
        Ok(())
    }

    /// 1.6.0: the pools the last `prepare_gpu_cull` resolved (budget -> caps).
    pub fn gpu_cull_pool(&self) -> Option<gpu_cull::GpuPoolCaps> {
        self.gpu_cull
            .lock()
            .ok()
            .and_then(|state| state.as_ref().map(|buffers| buffers.pool()))
    }

    /// Whether the committed scene's `SceneData.triangle_faces` is the
    /// identity map. Scheme C2 relies on this for exact legacy hit-face
    /// matching; non-identity scenes keep the legacy GPU worklist.
    pub fn scene_triangle_faces_identity(
        &self,
        handle: &SceneHandle,
    ) -> Result<bool> {
        Ok(self.resident(handle)?.triangle_faces_identity)
    }

    /// True once `prepare_gpu_cull` has uploaded this solve's inputs.
    pub fn gpu_cull_ready(&self) -> bool {
        self.gpu_cull
            .lock()
            .map(|state| state.is_some())
            .unwrap_or(false)
    }

    /// One fused-cull chunk: Stage 1 -> prep -> indirect Stage 2 in a single
    /// submission. An overflow is reported to the caller, which halves the
    /// detector chunk and retries.
    #[allow(clippy::too_many_arguments)]
    pub fn gpu_cull_chunk(
        &self,
        handle: &SceneHandle,
        triangle_groups: &[u32],
        detectors: &[CullDetector],
        options: TraceOptions,
        solar_disk_degrees: f64,
        fine_mode: u32,
        fine_ratio: f32,
        range: gpu_cull::GpuCullRange,
        cancelled: &AtomicBool,
    ) -> Result<GpuCullOutput> {
        check_cancelled(cancelled)?;
        options.validate()?;
        let resident = self.resident(handle)?;
        let acceleration = resident.acceleration.as_ref().ok_or_else(|| {
            backend("the fused cull requires non-empty geometry")
        })?;
        let groups = self
            .cached_face_groups(handle, triangle_groups.len())?
            .ok_or_else(|| backend("prepare_face_groups must run before the fused cull"))?;
        let mut state = self
            .gpu_cull
            .lock()
            .map_err(|_| backend("GPU cull state is poisoned"))?;
        let buffers = state
            .as_mut()
            .ok_or_else(|| backend("prepare_gpu_cull must run before the fused cull"))?;
        gpu_cull::run_chunk(
            &self.context,
            &self.gpu_cull_worklist,
            &self.gpu_cull_mixed,
            &self.gpu_cull_c2_worklist,
            &self.gpu_cull_prep,
            &self.gpu_cull_trace,
            buffers,
            acceleration.handle,
            &groups,
            &resident.buffers,
            detectors,
            &options,
            solar_disk_degrees,
            resident.epsilon,
            fine_mode,
            fine_ratio,
            range,
            cancelled,
        )
    }

    /// Read only workload counts, never candidates. A missing plan leaves
    /// the ordinary overflow splitter in charge of the entire range.
    pub fn gpu_load_plan(
        &self, handle: &SceneHandle, detectors: &[CullDetector], solar_disk_degrees: f64,
        fine_mode: u32, fine_ratio: f32,
    ) -> Result<Option<GpuLoadPlan>> {
        let resident = self.resident(handle)?;
        let mut state = self.gpu_cull.lock().map_err(|_| backend("GPU cull state is poisoned"))?;
        let buffers = state.as_mut().ok_or_else(|| backend("GPU cull is not prepared"))?;
        gpu_cull::plan(&self.context, &self.gpu_cull_plan, buffers, detectors,
            resident.epsilon, solar_disk_degrees, fine_mode, fine_ratio)
    }

    /// Device max compute workgroup counts (X/Y/Z).
    pub fn max_workgroup_count(&self) -> [u32; 3] {
        self.context.max_workgroup_count
    }

    /// Current fused-cull C2 block count (0 when C2 is ineligible).
    pub fn gpu_cull_block_count(&self) -> u32 {
        self.gpu_cull
            .lock()
            .ok()
            .and_then(|state| state.as_ref().map(|buffers| buffers.block_count))
            .unwrap_or(0)
    }

    /// Exact C2-vs-Legacy decision for a prospective submission range. Used by
    /// the pipeline preflight so dispatch/counter splitting mirrors the path
    /// `gpu_cull_chunk` will actually dispatch.
    pub fn gpu_cull_uses_c2(
        &self,
        detector_count: usize,
        sequence_count: usize,
        fine_mode: u32,
    ) -> bool {
        let Ok(state) = self.gpu_cull.lock() else {
            return false;
        };
        let Some(buffers) = state.as_ref() else {
            return false;
        };
        let sequence_count = u32::try_from(sequence_count).unwrap_or(u32::MAX);
        gpu_cull::c2_selected(
            gpu_cull::force_legacy_cull(),
            buffers.c2_eligible,
            buffers.block_count,
            buffers.max_groups_x,
            detector_count,
            sequence_count,
            fine_mode,
        )
    }

    /// Take a pooled device buffer of at least `bytes` and copy `values` in.
    fn input_buffer<T: bytemuck::Pod>(&self, values: &[T]) -> Result<Buffer> {
        let bytes = std::mem::size_of_val(values) as u64;
        let buffer = {
            let mut pool = self.input_buffers.lock()
                .map_err(|_| backend("input buffer pool is poisoned"))?;
            match pool.iter().position(|buffer| buffer.size >= bytes) {
                Some(index) => pool.swap_remove(index),
                None => Buffer::uninitialized(
                    &self.context,
                    bytes.max(1) as usize,
                    vk::BufferUsageFlags::STORAGE_BUFFER,
                )?,
            }
        };
        buffer.write(&self.context, values)?;
        Ok(buffer)
    }

    /// Return an input buffer to the pool after the fence wait.
    fn recycle_input_buffer(&self, buffer: Buffer) {
        if let Ok(mut pool) = self.input_buffers.lock() {
            if pool.len() < 16 {
                pool.push(buffer);
            }
        }
    }

    fn empty_output(&self, sampler: &HemisphereSampler, options: TraceOptions,
                    cancelled: &AtomicBool, progress: &(dyn Fn(f32) + Send + Sync))
                    -> Result<TraceOutput> {
        let mut records = Vec::with_capacity(sampler.total_ray_count() as usize);
        let mut batches = 0;
        let mut first = 0_u32;
        while first < sampler.total_ray_count() {
            check_cancelled(cancelled)?;
            let count = options.batch_rays.min(sampler.total_ray_count() - first);
            for ray_id in first..first + count {
                let sample = sampler.sample_from_ray_id(ray_id)?;
                records.push(PathRecord {
                    ray_id,
                    escape_direction: sample.direction,
                    throughput: 1.0,
                    status: ESCAPED,
                    hit_faces: Vec::new(),
                    visible_distance: None,
                });
            }
            first += count;
            batches += 1;
            progress(first as f32 / sampler.total_ray_count() as f32);
        }
        Ok(TraceOutput {
            records,
            batches,
            timings: Timings::default(),
            backend: "vulkan-empty-escape".into(),
            status_counts: [0; 4],
            acceptance: AcceptanceCounts::default(),
            flat_faces: Vec::new(),
            flat_counts: Vec::new(),
            flat_stride: 0,
        })
    }

    /// Trace explicit target rays and, when `accept_sequences` is set, drop
    /// non-escaped records and face-sequence mismatches on the device side.
    /// `expected_meta`/`expected_flat` carry each target's expected face-group
    /// sequence (one (offset, length) pair per target into `expected_flat`);
    /// `face_groups` maps every flattened source face to its plane group
    /// (u32::MAX for faces outside any group).
    #[allow(clippy::too_many_arguments)]
    pub fn trace_targets(
        &self,
        handle: &SceneHandle,
        targets: &[TargetRay],
        expected_meta: &[u32],
        expected_flat: &[u32],
        face_groups: &[u32],
        accept_sequences: bool,
        options: TraceOptions,
        cancelled: &AtomicBool,
        progress: &(dyn Fn(f32) + Send + Sync),
        flat_faces: bool,
    ) -> Result<TraceOutput> {
        check_cancelled(cancelled)?;
        options.validate()?;
        let face_stride = target_face_stride(accept_sequences, options.max_bounces)?;
        if expected_meta.len() != targets.len() * 2 {
            return Err(Error::shape(
                "expected_meta",
                format!(
                    "one (offset, length) pair per target is required: {} pairs for {} targets",
                    expected_meta.len() / 2,
                    targets.len()
                ),
            ));
        }
        if accept_sequences && face_groups.is_empty() {
            return Err(Error::shape(
                "face_groups",
                "face_groups must be provided when accept_sequences is set",
            ));
        }
        let resident = self.resident(handle)?;
        let cold = !resident.reported.swap(true, Ordering::AcqRel);
        let mut timings = Timings {
            upload_seconds: if cold { resident.upload_seconds } else { 0.0 },
            acceleration_seconds: if cold { resident.acceleration_seconds } else { 0.0 },
            ..Timings::default()
        };
        if targets.is_empty() {
            return Ok(TraceOutput {
                records: Vec::new(),
                batches: 0,
                timings,
                backend: "vulkan-targeted".into(),
                status_counts: [0; 4],
                acceptance: AcceptanceCounts::default(),
                flat_faces: Vec::new(),
                flat_counts: Vec::new(),
                flat_stride: 0,
            });
        }
        let acceleration = resident.acceleration.as_ref().ok_or_else(|| backend(
            "targeted reflection paths require non-empty geometry"))?;
        // Adaptive batch budget: a batch whose record+face buffers would
        // exceed this many bytes is halved until it fits, so a large
        // batch_rays request degrades into more, smaller submissions instead
        // of failing an allocation. Tests set a tiny budget to exercise the
        // halving path (T-EDGE-7).
        let bytes_per_ray = size_of::<GpuPathRecord>()
            + face_stride as usize * size_of::<u32>();
        let batch_budget = std::env::var("FLARE_GPU_BATCH_BYTES")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|value| *value > 0);
        let submits_before = self.context.submit_count.load(Ordering::Relaxed);
        let wait_before = self.context.submit_wait_nanos.load(Ordering::Relaxed);
        let groups_started = Instant::now();
        // 1.4.1 S1.4: the solve uploads this map once per scene revision; the
        // per-call path stays for coarse traces and tests that never call
        // `prepare_face_groups`.
        let cached_groups = if accept_sequences && !face_groups.is_empty() {
            self.cached_face_groups(handle, face_groups.len())?
        } else {
            None
        };
        let uploaded_groups;
        let face_groups_buffer: &Buffer = match cached_groups.as_deref() {
            Some(buffer) => buffer,
            None => {
                uploaded_groups = Buffer::from_data(
                    &self.context, face_groups,
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                &uploaded_groups
            }
        };
        timings.buffer_seconds = groups_started.elapsed().as_secs_f64();
        let mut records = Vec::with_capacity(targets.len());
        let mut status_counts = [0_u64; 4];
        let mut acceptance = AcceptanceCounts::default();
        let mut batches = 0_u32;
        let mut first = 0_usize;
        // 1.4.3: accepted-only flat face storage for the solve hot path.
        let mut flat_faces_out: Vec<u32> = Vec::new();
        let mut flat_counts: Vec<u32> = Vec::new();
        let mut flat_stride_out = 0_u32;
        // 1.0.1 B1 diagnostics: split the compact readback into its four reads.
        let mut diag_wait = 0.0_f64;
        let mut diag_counter = 0.0_f64;
        let mut diag_status = 0.0_f64;
        let mut diag_records = 0.0_f64;
        let mut diag_faces = 0.0_f64;
        while first < targets.len() {
            check_cancelled(cancelled)?;
            let mut ray_count = options.batch_rays.min((targets.len() - first) as u32) as usize;
            if let Some(budget) = batch_budget {
                while ray_count > 1
                    && ray_count.saturating_mul(bytes_per_ray) > budget
                {
                    ray_count /= 2;
                }
            }
            let buffer_started = Instant::now();
            let target_buffer = self.input_buffer(&targets[first..first + ray_count])?;
            // The shader indexes the flattened sequences with the offsets in
            // `expected_meta`, which count from the first target of the whole
            // call, while this batch only carries its own slice: rebase them.
            let slice_start = expected_meta[first * 2] as usize;
            let meta_slice: Vec<u32> = expected_meta[first * 2..(first + ray_count) * 2]
                .chunks_exact(2)
                .flat_map(|pair| [pair[0] - slice_start as u32, pair[1]])
                .collect();
            let flat_slice = {
                let start = slice_start;
                let last = first + ray_count - 1;
                let end = (expected_meta[last * 2] as usize)
                    + (expected_meta[last * 2 + 1] as usize);
                &expected_flat[start..end]
            };
            let meta_buffer = self.input_buffer(&meta_slice)?;
            let flat_buffer = self.input_buffer(flat_slice)?;
            let uniforms = TargetUniforms {
                ray_count: ray_count as u32,
                face_stride,
                max_bounces: options.max_bounces,
                active_mask: u32::MAX,
                accept: u32::from(accept_sequences),
                min_throughput: options.min_throughput,
                epsilon: resident.epsilon,
                padding: [0; 1],
            };
            if accept_sequences {
                // 1.0.1 OPT-5: only the accepted paths leave the GPU.
                let record_buffer = Buffer::uninitialized(
                    &self.context, ray_count * size_of::<GpuCompactRecord>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                let face_buffer = Buffer::uninitialized(
                    &self.context,
                    ray_count * face_stride as usize * size_of::<u32>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                let counter_buffer = Buffer::zeroed(
                    &self.context, size_of::<u32>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                let status_buffer = Buffer::zeroed(
                    &self.context, 5 * size_of::<u32>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                timings.buffer_seconds += buffer_started.elapsed().as_secs_f64();
                let buffers: Vec<&Buffer> = vec![
                    &target_buffer,
                    &resident.buffers.metadata,
                    &resident.buffers.triangle_materials,
                    &resident.buffers.triangle_faces,
                    &resident.buffers.materials,
                    &resident.buffers.triangle_normals,
                    &resident.buffers.normal_transforms,
                    &record_buffer,
                    &face_buffer,
                    &meta_buffer,
                    &flat_buffer,
                    &face_groups_buffer,
                    &counter_buffer,
                    &status_buffer,
                ];
                let trace_started = Instant::now();
                self.target_compact.dispatch(
                    &self.context,
                    &buffers,
                    Some(acceleration.handle),
                    bytemuck::bytes_of(&uniforms),
                    [(ray_count as u32).div_ceil(64), 1, 1],
                )?;
                timings.tracing_seconds += trace_started.elapsed().as_secs_f64();
                // `Pipeline::dispatch` already waits on the submit fence;
                // 1.4.1 S1.4 removes the redundant device-wide idle wait.
                let readback_started = Instant::now();
                // 1.4.1 S1.4: two staged copies instead of four. The counter
                // and status share one submit; records and faces share the
                // second (the record count is known only after the counter).
                let count_started = Instant::now();
                let (counter_values, counters) = counter_buffer
                    .read_pair::<u32, u32>(&self.context, &status_buffer, 1, 5)?;
                let count = counter_values[0] as usize;
                diag_counter += count_started.elapsed().as_secs_f64();
                let records_started = Instant::now();
                let (gpu_records, gpu_faces) = record_buffer
                    .read_pair::<GpuCompactRecord, u32>(
                        &self.context,
                        &face_buffer,
                        count,
                        count * face_stride as usize,
                    )?;
                diag_records += records_started.elapsed().as_secs_f64();
                timings.readback_seconds += readback_started.elapsed().as_secs_f64();
                let assemble_started = Instant::now();
                if flat_faces {
                    flat_stride_out = face_stride;
                    flat_counts.extend(
                        gpu_records.iter().map(|record| record.hit_count),
                    );
                }
                for (slot, record) in gpu_records.into_iter().enumerate() {
                    if record.hit_count > face_stride {
                        return Err(backend(
                            "GPU returned an inconsistent compact target record"));
                    }
                    let start = slot * face_stride as usize;
                    let end = start + record.hit_count as usize;
                    records.push(PathRecord {
                        ray_id: record.ray_id,
                        escape_direction: record.escape_direction,
                        throughput: record.throughput,
                        status: ESCAPED,
                        // 1.4.3: the solve path keeps the flat face block and
                        // avoids one heap Vec per accepted record.
                        hit_faces: if flat_faces {
                            Vec::new()
                        } else {
                            gpu_faces[start..end].to_vec()
                        },
                        visible_distance: (record.hit_count > 0)
                            .then_some(record.first_hit_distance),
                    });
                }
                if flat_faces {
                    flat_faces_out.extend_from_slice(&gpu_faces);
                }
                for (slot, value) in counters.iter().enumerate().take(4) {
                    status_counts[slot] += u64::from(*value);
                }
                acceptance.sequence_rejected += u64::from(counters[4]);
                acceptance.accepted += count as u64;
                timings.assemble_seconds += assemble_started.elapsed().as_secs_f64();
            } else {
                let record_buffer = Buffer::uninitialized(
                    &self.context, ray_count * size_of::<GpuPathRecord>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                let face_buffer = Buffer::uninitialized(
                    &self.context,
                    ray_count * face_stride as usize * size_of::<u32>(),
                    vk::BufferUsageFlags::STORAGE_BUFFER)?;
                timings.buffer_seconds += buffer_started.elapsed().as_secs_f64();
                let buffers: Vec<&Buffer> = vec![
                    &target_buffer,
                    &resident.buffers.metadata,
                    &resident.buffers.triangle_materials,
                    &resident.buffers.triangle_faces,
                    &resident.buffers.materials,
                    &resident.buffers.triangle_normals,
                    &resident.buffers.normal_transforms,
                    &record_buffer,
                    &face_buffer,
                    &meta_buffer,
                    &flat_buffer,
                    &face_groups_buffer,
                ];
                let trace_started = Instant::now();
                self.target.dispatch(
                    &self.context,
                    &buffers,
                    Some(acceleration.handle),
                    bytemuck::bytes_of(&uniforms),
                    [(ray_count as u32).div_ceil(64), 1, 1],
                )?;
                timings.tracing_seconds += trace_started.elapsed().as_secs_f64();
                let readback_started = Instant::now();
                let (gpu_records, gpu_faces) = record_buffer.read_pair::<GpuPathRecord, u32>(
                    &self.context,
                    &face_buffer,
                    ray_count,
                    ray_count * face_stride as usize,
                )?;
                timings.readback_seconds += readback_started.elapsed().as_secs_f64();
                let assemble_started = Instant::now();
                for (local_ray, record) in gpu_records.into_iter().enumerate() {
                    if record.ray_id != targets[first + local_ray].ray_id
                        || record.hit_count > face_stride
                    {
                        return Err(backend("GPU returned an inconsistent target path record"));
                    }
                    if let Some(count) = status_counts.get_mut(record.status as usize) {
                        *count += 1;
                    }
                    if record.accepted != 1 {
                        if record.accepted == 2 {
                            acceptance.sequence_rejected += 1;
                        }
                        continue;
                    }
                    acceptance.accepted += 1;
                    let start = local_ray * face_stride as usize;
                    let end = start + record.hit_count as usize;
                    records.push(PathRecord {
                        ray_id: record.ray_id,
                        escape_direction: record.escape_direction,
                        throughput: record.throughput,
                        status: record.status,
                        hit_faces: gpu_faces[start..end].to_vec(),
                        visible_distance: (record.hit_count > 0)
                            .then_some(record.first_hit_distance),
                    });
                }
                timings.assemble_seconds += assemble_started.elapsed().as_secs_f64();
            }
            // All submits for this batch are fence-complete; the inputs can be
            // reused by the next batch without another copy allocation.
            self.recycle_input_buffer(target_buffer);
            self.recycle_input_buffer(meta_buffer);
            self.recycle_input_buffer(flat_buffer);
            first += ray_count;
            batches += 1;
            progress(first as f32 / targets.len() as f32);
        }
        timings.submit_count =
            self.context.submit_count.load(Ordering::Relaxed) - submits_before;
        timings.submit_wait_seconds = (self.context.submit_wait_nanos.load(Ordering::Relaxed)
            - wait_before) as f64 / 1.0e9;
        if std::env::var_os("FLARE_TRACE_TIMING").is_some() {
            use std::io::Write as _;
            let text = format!(
                "batches={batches} records={} accepted={} wait={diag_wait:.3} \
                 counter={diag_counter:.3} status={diag_status:.3} \
                 records_read={diag_records:.3} faces={diag_faces:.3} \
                 readback={:.3} assemble={:.3} trace={:.3}\n",
                records.len(), acceptance.accepted,
                timings.readback_seconds, timings.assemble_seconds,
                timings.tracing_seconds
            );
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true).append(true)
                .open(r"D:\Flare\.tmp\trace_timing.txt")
            {
                let _ = file.write_all(text.as_bytes());
            }
        }
        Ok(TraceOutput {
            records,
            batches,
            timings,
            backend: "vulkan-targeted".into(),
            status_counts,
            acceptance,
            flat_faces: flat_faces_out,
            flat_counts,
            flat_stride: flat_stride_out,
        })
    }
}

impl Backend for VulkanBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            name: format!("Flare Vulkan device: {}", self.device.name),
            hardware_acceleration: true,
            supports_ray_tracing: true,
        }
    }

    fn commit_scene(&self, scene: SceneData) -> Result<SceneHandle> {
        let handle = SceneHandle::new(scene)?;
        self.resident(&handle)?;
        Ok(handle)
    }

    fn trace_committed(&self, handle: &SceneHandle, detectors: &[Detector],
                       samples_per_point: u32, seed: u64, options: TraceOptions,
                       cancelled: &AtomicBool, progress: &(dyn Fn(f32) + Send + Sync))
                       -> Result<TraceOutput> {
        check_cancelled(cancelled)?;
        options.validate()?;
        if options.max_bounces == u32::MAX {
            return Err(Error::invalid("max_bounces", "value is too large"));
        }
        let sampler = HemisphereSampler::new(detectors, samples_per_point, seed)?;
        let resident = self.resident(handle)?;
        let cold = !resident.reported.swap(true, Ordering::AcqRel);
        let mut timings = Timings {
            upload_seconds: if cold { resident.upload_seconds } else { 0.0 },
            acceleration_seconds: if cold { resident.acceleration_seconds } else { 0.0 },
            ..Timings::default()
        };
        if resident.acceleration.is_none() {
            let mut output = self.empty_output(&sampler, options, cancelled, progress)?;
            output.timings = timings;
            return Ok(output);
        }

        let upload_started = Instant::now();
        let detector_buffer = Buffer::from_data(
            &self.context, detectors, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        timings.upload_seconds += upload_started.elapsed().as_secs_f64();
        let acceleration = resident.acceleration.as_ref().unwrap();
        let face_stride = options.max_bounces + 1;
        let mut records = Vec::with_capacity(sampler.total_ray_count() as usize);
        let mut batches = 0_u32;
        let mut first_ray = 0_u32;
        let submits_before = self.context.submit_count.load(Ordering::Relaxed);
        let wait_before = self.context.submit_wait_nanos.load(Ordering::Relaxed);
        while first_ray < sampler.total_ray_count() {
            check_cancelled(cancelled)?;
            let ray_count = options.batch_rays.min(sampler.total_ray_count() - first_ray);
            let buffer_started = Instant::now();
            let record_buffer = Buffer::uninitialized(
                &self.context, ray_count as usize * size_of::<GpuPathRecord>(),
                vk::BufferUsageFlags::STORAGE_BUFFER)?;
            let face_buffer = Buffer::uninitialized(
                &self.context,
                ray_count as usize * face_stride as usize * size_of::<u32>(),
                vk::BufferUsageFlags::STORAGE_BUFFER)?;
            timings.buffer_seconds += buffer_started.elapsed().as_secs_f64();
            let uniforms = SpecularUniforms {
                ray_count,
                first_ray,
                samples_per_point,
                max_bounces: options.max_bounces,
                face_stride,
                seed_low: seed as u32,
                seed_high: (seed >> 32) as u32,
                active_mask: u32::MAX,
                min_throughput: options.min_throughput,
                epsilon: resident.epsilon,
                padding: [0; 2],
            };
            let trace_started = Instant::now();
            self.pipeline.dispatch(
                &self.context,
                &[
                    &detector_buffer,
                    &resident.buffers.metadata,
                    &resident.buffers.triangle_materials,
                    &resident.buffers.triangle_faces,
                    &resident.buffers.materials,
                    &resident.buffers.triangle_normals,
                    &resident.buffers.normal_transforms,
                    &record_buffer,
                    &face_buffer,
                ],
                Some(acceleration.handle),
                bytemuck::bytes_of(&uniforms),
                [ray_count.div_ceil(64), 1, 1],
            )?;
            timings.tracing_seconds += trace_started.elapsed().as_secs_f64();
            let readback_started = Instant::now();
            let gpu_records = record_buffer.read::<GpuPathRecord>(&self.context, ray_count as usize)?;
            let gpu_faces = face_buffer.read::<u32>(
                &self.context, ray_count as usize * face_stride as usize)?;
            timings.readback_seconds += readback_started.elapsed().as_secs_f64();
            let assemble_started = Instant::now();
            for (local_ray, record) in gpu_records.into_iter().enumerate() {
                if record.ray_id != first_ray + local_ray as u32
                    || record.hit_count > face_stride
                {
                    return Err(backend("GPU returned an inconsistent path record"));
                }
                let start = local_ray * face_stride as usize;
                let end = start + record.hit_count as usize;
                records.push(PathRecord {
                    ray_id: record.ray_id,
                    escape_direction: record.escape_direction,
                    throughput: record.throughput,
                    status: record.status,
                    hit_faces: gpu_faces[start..end].to_vec(),
                    visible_distance: (record.hit_count > 0).then_some(record.first_hit_distance),
                });
            }
            timings.assemble_seconds += assemble_started.elapsed().as_secs_f64();
            first_ray += ray_count;
            batches += 1;
            progress(first_ray as f32 / sampler.total_ray_count() as f32);
        }
        timings.submit_count =
            self.context.submit_count.load(Ordering::Relaxed) - submits_before;
        timings.submit_wait_seconds = (self.context.submit_wait_nanos.load(Ordering::Relaxed)
            - wait_before) as f64 / 1.0e9;
        let mut status_counts = [0_u64; 4];
        for record in &records {
            if let Some(count) = status_counts.get_mut(record.status as usize) {
                *count += 1;
            }
        }
        Ok(TraceOutput {
            records,
            batches,
            timings,
            backend: "vulkan".into(),
            status_counts,
            acceptance: AcceptanceCounts::default(),
            flat_faces: Vec::new(),
            flat_counts: Vec::new(),
            flat_stride: 0,
        })
    }
}

struct SceneArrays {
    metadata: Vec<InstanceMetadata>,
    normals: Vec<Vec3>,
    transforms: Vec<NormalTransform>,
}

fn scene_arrays(scene: &SceneData) -> Result<SceneArrays> {
    let metadata = scene.instances.iter().enumerate().map(|(index, instance)| {
        InstanceMetadata {
            material_offset: scene.mesh_ranges[instance.mesh_index as usize].first_triangle,
            mesh_id: index as u32,
            padding: [0; 2],
        }
    }).collect();
    let normals = scene.triangles.iter().enumerate().map(|(index, triangle)| {
        let first = scene.vertices[triangle[0] as usize];
        let second = scene.vertices[triangle[1] as usize];
        let third = scene.vertices[triangle[2] as usize];
        second.sub(first).cross(third.sub(first)).normalized()
            .map_err(|_| Error::invalid("triangles", format!("triangle {index} is degenerate")))
    }).collect::<Result<Vec<_>>>()?;
    let transforms = scene.instances.iter()
        .map(|instance| normal_transform(instance.transform))
        .collect::<Result<Vec<_>>>()?;
    Ok(SceneArrays { metadata, normals, transforms })
}

fn upload_scene(context: &Arc<Context>, scene: &SceneData) -> Result<SceneBuffers> {
    let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
    let arrays = scene_arrays(scene)?;
    Ok(SceneBuffers {
        metadata: Buffer::from_data(context, &arrays.metadata, usage)?,
        triangle_materials: Buffer::from_data(context, &scene.triangle_materials, usage)?,
        triangle_faces: Buffer::from_data(context, &scene.triangle_faces, usage)?,
        materials: Buffer::from_data(context, &scene.materials, usage)?,
        triangle_normals: Buffer::from_data(context, &arrays.normals, usage)?,
        normal_transforms: Buffer::from_data(context, &arrays.transforms, usage)?,
    })
}

fn normal_transform(matrix: [f32; 16]) -> Result<NormalTransform> {
    let (a, b, c) = (matrix[0], matrix[1], matrix[2]);
    let (d, e, f) = (matrix[4], matrix[5], matrix[6]);
    let (g, h, i) = (matrix[8], matrix[9], matrix[10]);
    let first = [e * i - f * h, f * g - d * i, d * h - e * g];
    let second = [c * h - b * i, a * i - c * g, b * g - a * h];
    let third = [b * f - c * e, c * d - a * f, a * e - b * d];
    let determinant = a * first[0] + b * first[1] + c * first[2];
    if !determinant.is_finite() || determinant.abs() <= 1.0e-10 {
        return Err(Error::invalid("instances.transform", "transform must be invertible"));
    }
    let inverse = determinant.recip();
    Ok(NormalTransform {
        row_zero: [first[0] * inverse, first[1] * inverse, first[2] * inverse, 0.0],
        row_one: [second[0] * inverse, second[1] * inverse, second[2] * inverse, 0.0],
        row_two: [third[0] * inverse, third[1] * inverse, third[2] * inverse, 0.0],
    })
}

#[cfg(test)]
mod host_contract_tests {
    use super::target_face_stride;
    use crate::runtime::validate_dispatch_groups;

    #[test]
    fn dispatch_groups_are_checked_against_device_limits() {
        assert!(validate_dispatch_groups([64, 32, 16], [64, 32, 16]).is_ok());
        assert!(validate_dispatch_groups([64, 32, 16], [65, 1, 1]).is_err());
        assert!(validate_dispatch_groups([64, 32, 16], [1, 33, 1]).is_err());
        assert!(validate_dispatch_groups([64, 32, 16], [1, 1, 17]).is_err());
    }

    #[test]
    fn compact_target_stride_has_an_explicit_sixteen_hit_limit() {
        assert_eq!(target_face_stride(true, 15).expect("16 hits"), 16);
        assert!(target_face_stride(true, 16).is_err());
        assert_eq!(target_face_stride(false, 16).expect("noncompact"), 17);
        assert!(target_face_stride(false, u32::MAX).is_err());
    }
}
