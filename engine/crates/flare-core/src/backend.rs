use bytemuck::{Pod, Zeroable};
use std::sync::{Arc, RwLock, atomic::{AtomicBool, AtomicU64, Ordering}};

use crate::{Detector, Error, Result, SceneData, Vec3};

pub const ESCAPED: u32 = 0;
pub const MAX_BOUNCES: u32 = 1;
pub const BELOW_THRESHOLD: u32 = 2;
pub const INVALID_REFLECTION: u32 = 3;

pub fn status_name(status: u32) -> &'static str {
    match status {
        ESCAPED => "escaped",
        MAX_BOUNCES => "max_bounces",
        BELOW_THRESHOLD => "below_threshold",
        INVALID_REFLECTION => "invalid_reflection",
        _ => "unknown",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceOptions {
    pub max_bounces: u32,
    pub min_throughput: f32,
    pub batch_rays: u32,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self { max_bounces: 3, min_throughput: 0.001, batch_rays: 500_000 }
    }
}

impl TraceOptions {
    pub fn validate(&self) -> Result<()> {
        if !self.min_throughput.is_finite() || !(0.0..=1.0).contains(&self.min_throughput) {
            return Err(Error::invalid("min_throughput", "value must be in [0,1]"));
        }
        if self.batch_rays == 0 {
            return Err(Error::invalid("batch_rays", "value must be positive"));
        }
        let stride = u64::from(self.max_bounces) + 1;
        if stride.checked_mul(u64::from(self.batch_rays)).is_none() {
            return Err(Error::invalid("trace options", "face buffer size overflow"));
        }
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TargetRay {
    pub origin: Vec3,
    pub direction: Vec3,
    pub ray_id: u32,
    pub detector_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathRecord {
    pub ray_id: u32,
    pub escape_direction: Vec3,
    pub throughput: f32,
    pub status: u32,
    pub hit_faces: Vec<u32>,
    pub visible_distance: Option<f32>,
}

impl PathRecord {
    pub fn valid_escape(&self) -> bool {
        self.status == ESCAPED && self.throughput > 0.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timings {
    pub upload_seconds: f64,
    pub acceleration_seconds: f64,
    /// Dispatch call wall time: descriptor setup, submit and fence wait.
    pub tracing_seconds: f64,
    pub readback_seconds: f64,
    /// Per-batch input buffer uploads and output buffer allocation.
    pub buffer_seconds: f64,
    /// Host-side record assembly after the readback.
    pub assemble_seconds: f64,
    /// GPU submissions (queue_submit plus fence wait) of this trace.
    pub submit_count: u64,
    /// Time spent waiting on those fences; the rest was CPU-side work.
    pub submit_wait_seconds: f64,
}

/// Native-side acceptance counts for a targeted trace. `accepted` counts the
/// records that survived native filtering; `sequence_rejected` counts records
/// the native side dropped for a face-sequence mismatch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AcceptanceCounts {
    pub accepted: u64,
    pub sequence_rejected: u64,
}

#[derive(Clone, Debug)]
pub struct TraceOutput {
    pub records: Vec<PathRecord>,
    pub batches: u32,
    pub timings: Timings,
    pub backend: String,
    /// Full status counts over every traced record, computed before any
    /// filtering, so compaction and native acceptance never lose statistics.
    pub status_counts: [u64; 4],
    pub acceptance: AcceptanceCounts,
    /// 1.4.3: compact accepted-only flat face storage, parallel to `records`.
    /// `flat_stride > 0` means `records[i].hit_faces` is empty and the hit
    /// faces live in `flat_faces[i * flat_stride .. + flat_counts[i]]`.
    pub flat_faces: Vec<u32>,
    pub flat_counts: Vec<u32>,
    pub flat_stride: u32,
}

impl TraceOutput {
    pub fn compact_valid(self) -> Self {
        Self {
            records: self.records.into_iter().filter(|record| record.valid_escape()).collect(),
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub name: String,
    pub hardware_acceleration: bool,
    pub supports_ray_tracing: bool,
}

static NEXT_SCENE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct SceneHandle {
    id: u64,
    revision: Arc<AtomicU64>,
    data: Arc<RwLock<SceneData>>,
}

impl SceneHandle {
    pub fn new(mut scene: SceneData) -> Result<Self> {
        scene.validate()?;
        Ok(Self {
            id: NEXT_SCENE_ID.fetch_add(1, Ordering::Relaxed),
            revision: Arc::new(AtomicU64::new(1)),
            data: Arc::new(RwLock::new(scene)),
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> Result<SceneData> {
        self.data.read().map(|scene| scene.clone())
            .map_err(|_| Error::backend("scene lock is poisoned"))
    }

    /// Borrow the committed scene without cloning it. The C ABI front-end
    /// builds culling tables from a multi-million-triangle scene, so a
    /// snapshot per solve would double its peak memory.
    pub fn with_scene<R>(&self, reader: impl FnOnce(&SceneData) -> R) -> Result<R> {
        self.data.read().map(|scene| reader(&scene))
            .map_err(|_| Error::backend("scene lock is poisoned"))
    }

    pub fn update_materials(&self, materials: &[crate::Material], triangle_materials: &[u32]) -> Result<u64> {
        let mut guard = self.data.write().map_err(|_| Error::backend("scene lock is poisoned"))?;
        let mut updated = guard.clone();
        updated.materials = materials.to_vec();
        updated.triangle_materials = triangle_materials.to_vec();
        updated.validate()?;
        *guard = updated;
        Ok(self.revision.fetch_add(1, Ordering::AcqRel) + 1)
    }
}

pub trait Backend: Send + Sync + 'static {
    fn capabilities(&self) -> BackendCapabilities;

    fn commit_scene(&self, scene: SceneData) -> Result<SceneHandle> {
        SceneHandle::new(scene)
    }

    fn trace_committed(
        &self,
        handle: &SceneHandle,
        detectors: &[Detector],
        samples_per_point: u32,
        seed: u64,
        options: TraceOptions,
        cancelled: &AtomicBool,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<TraceOutput>;
}

pub fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Acquire) { Err(Error::Cancelled) } else { Ok(()) }
}
