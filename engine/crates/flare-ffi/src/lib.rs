//! C ABI façade over `flare-core`, `flare-pipeline` and `flare-vulkan` for the
//! 0.7 C# front-end.
//!
//! Contract (see `include/flare_ffi.h`):
//! - ABI version 2 (0.9.0): `flare_ffi_abi()` returns it. ABI 1 callers must be
//!   rebuilt because `flare_annual` gained the `_target_ids` group arguments and
//!   `flare_disability_glare` is new; the C# front end asserts the version at
//!   load time instead of risking a silent struct mismatch.
//! - Every function returns an `i32` status: 0 = OK, 1 = rejected input or
//!   engine error, 2 = Rust panic caught at the boundary. Non-zero statuses
//!   are described by the thread-local `flare_last_error()` string.
//! - Handles are opaque heap pointers; the caller owns them and must call the
//!   matching `flare_*_release` exactly once. No Rust panics cross the ABI.
//! - Flat arrays cross as `(pointer, length)` pairs with `#[repr(C)]` scalars,
//!   so C# can pin a `Span<T>`/array without copying.
//! - The Vulkan device and its compute pipelines are process-wide singletons:
//!   a C# solver that commits many scenes reuses one device, exactly like the
//!   Python `GpuAnalysisSession`.
//! - Two-stage readers (`flare_annual`, `flare_hoy`): pass `out = NULL` to get
//!   the required element count, then call again with sized buffers.

use std::cell::RefCell;
use std::ffi::{c_char, CString};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::raw::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::slice;
use std::sync::{Arc, OnceLock};

mod group_minutes;
pub use group_minutes::*;
mod annual_assessment;
pub use annual_assessment::*;
mod diagnostics;
pub use diagnostics::*;

/// 1.7.0: solver-side solar-disk footprint painting (off by default).
static DISK_INTEGRATION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 1.9.0: fine-facet conservation mode (0 legacy, 1 auto, 2 always) and the
/// automatic `Omega <= ratio * Omega_sun` cutoff. Process-global, like the
/// disk-integration switch, so the ABI-4 `FlareSolveParams` layout is unchanged.
static FINE_FACET_MODE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
static FINE_FACET_RATIO_BITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1.0_f64.to_bits());

use flare_core::{
    accept_candidates, annual_analysis_grouped,
    annual_analysis_standard_strided, apply_exemptions,
    disability_scan_with_rough_model_strided,
    hoy_analysis, shadow_candidates,
    shadow_candidates_model, Backend, CandidateColumns, CullDetector, CullGroup, CullTriangle,
    DisabilityParams, EventStore, Instance, Material, MeshRange, RoughMaterial, SceneData,
    SceneHandle, SolarCatalog, SolarOptions, TargetRay, TraceOptions, Vec3,
};
use flare_pipeline::{
    prepare_scene, prepare_scene_adaptive, solve_glare, trace_detector_time_paths, SolveInput, SolveOptions,
};
use flare_vulkan::VulkanBackend;

pub const FLARE_FFI_ABI: u32 = 4;

#[cfg(test)]
thread_local! {
    static ANNUAL_SWEEP_COUNTER: std::cell::Cell<u64> = std::cell::Cell::new(0);
}

#[cfg(test)]
pub(crate) fn reset_annual_sweep_counter() {
    ANNUAL_SWEEP_COUNTER.with(|counter| counter.set(0));
}

#[cfg(test)]
pub(crate) fn annual_sweep_counter() -> u64 {
    ANNUAL_SWEEP_COUNTER.with(|counter| counter.get())
}

#[allow(clippy::too_many_arguments)]
fn counted_annual_analysis_standard_strided(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector_group_indices: &[u32],
    group_target_types: &[u8],
    standard: u8,
    include_segments: bool,
    time_stride: u32,
) -> flare_core::Result<(flare_core::AnnualAnalysis, flare_core::AnnualStandardExtras)> {
    #[cfg(test)]
    ANNUAL_SWEEP_COUNTER.with(|counter| counter.set(counter.get() + 1));
    annual_analysis_standard_strided(
        store, catalog, detector_group_indices, group_target_types,
        standard, include_segments, time_stride,
    )
}
/// 1.12.1 `flare_events_stats_availability_v1` mask bits: which fields of the
/// solve statistics are actually collected on this solve. A zero bit means
/// the corresponding FlareSolveStats field is a placeholder, not a measured
/// zero. GPU fused culling cannot observe exact status counts or
/// sequence_rejected without per-lane atomics; max_angle_error is collected on
/// both tracks after 1.12.1.
pub const FLARE_STAT_STATUS_COUNTS: u32 = 1 << 0;
pub const FLARE_STAT_SEQUENCE_REJECTED: u32 = 1 << 1;
pub const FLARE_STAT_MAX_ANGLE_ERROR: u32 = 1 << 2;
/// Returned by HOY / minute-series / face-luminance / detail readers when
/// the handle was produced by a `summary_only` solve.
pub const FLARE_ERR_SUMMARY_ONLY_MODE: i32 = 3;
const SUMMARY_ONLY_PREFIX: &str = "summary_only:";

thread_local! {
    static LAST_ERROR: RefCell<CString> =
        RefCell::new(CString::new("").expect("empty CString"));
}

fn set_error(message: impl AsRef<str>) {
    let text = message.as_ref().replace('\0', " ");
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = CString::new(text).unwrap_or_else(|_| {
            CString::new("error").expect("fallback CString")
        });
    });
}

fn status(run: impl FnOnce() -> Result<(), String>) -> i32 {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            let code = if message.starts_with(SUMMARY_ONLY_PREFIX) {
                FLARE_ERR_SUMMARY_ONLY_MODE
            } else {
                1
            };
            set_error(message);
            code
        }
        Err(_) => {
            set_error("panic caught at the flare-ffi boundary");
            2
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_ffi_abi() -> u32 {
    FLARE_FFI_ABI
}

/// Thread-local last error; valid until the next failing call on this thread.
#[no_mangle]
pub extern "C" fn flare_last_error() -> *const c_char {
    LAST_ERROR.with(|cell| cell.borrow().as_ptr())
}

fn read_u32_array(pointer: *const u32, length: usize, name: &str)
    -> Result<Vec<u32>, String>
{
    if length == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("{name} is null with length {length}"));
    }
    let values = unsafe { slice::from_raw_parts(pointer, length) };
    Ok(values.to_vec())
}

fn read_f32_array(pointer: *const f32, length: usize, name: &str)
    -> Result<Vec<f32>, String>
{
    if length == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("{name} is null with length {length}"));
    }
    let values = unsafe { slice::from_raw_parts(pointer, length) };
    Ok(values.to_vec())
}

fn read_f64_array(pointer: *const f64, length: usize, name: &str)
    -> Result<Vec<f64>, String>
{
    if length == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("{name} is null with length {length}"));
    }
    let values = unsafe { slice::from_raw_parts(pointer, length) };
    Ok(values.to_vec())
}

// ---------------------------------------------------------------------------
// Solar catalog handles

/// Catalog plus the solar parameters it was generated from. The HOY reader
/// needs them for the geometric `sun_up` flag (`night` vs `not_computed`).
struct FfiCatalog {
    catalog: SolarCatalog,
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
}

#[no_mangle]
pub extern "C" fn flare_catalog_create(
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
    months: *const u32,
    months_len: usize,
    days: *const u32,
    days_len: usize,
    hours: *const u32,
    hours_len: usize,
    min_altitude: f64,
    time_step_minutes: f64,
    out_handle: *mut *mut c_void,
) -> i32 {
    status(|| {
        if out_handle.is_null() {
            return Err("out_handle is null".into());
        }
        let months = read_u32_array(months, months_len, "months")?;
        let days = read_u32_array(days, days_len, "days")?;
        let hours = read_u32_array(hours, hours_len, "hours")?;
        let options = SolarOptions {
            year,
            latitude,
            longitude,
            timezone,
            months,
            days,
            dates: Vec::new(),
            hours,
            minutes: Vec::new(),
            min_altitude,
            time_step_minutes: Some(time_step_minutes),
        };
        let catalog = flare_core::generate(&options).map_err(|error| error.to_string())?;
        let boxed = Box::new(FfiCatalog {
            catalog,
            year,
            latitude,
            longitude,
            timezone,
        });
        unsafe {
            *out_handle = Box::into_raw(boxed).cast::<c_void>();
        }
        Ok(())
    })
}

/// 1.7.1: catalog from an explicit `(month, day)` list.
///
/// `months` and `days` are two parallel arrays of `dates_len` entries; the
/// caller passes the exact national typical-day list (for example the 24 solar
/// terms of 2001) instead of a months x days product. `hours` and the time step
/// apply as usual.
#[no_mangle]
pub extern "C" fn flare_catalog_create_with_dates(
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
    months: *const u32,
    days: *const u32,
    dates_len: usize,
    hours: *const u32,
    hours_len: usize,
    min_altitude: f64,
    time_step_minutes: f64,
    out_handle: *mut *mut c_void,
) -> i32 {
    status(|| {
        if out_handle.is_null() {
            return Err("out_handle is null".into());
        }
        if dates_len == 0 {
            return Err("dates_len must be positive".into());
        }
        let months = read_u32_array(months, dates_len, "dates.months")?;
        let days = read_u32_array(days, dates_len, "dates.days")?;
        let dates: Vec<(u32, u32)> = months.into_iter().zip(days).collect();
        let hours = read_u32_array(hours, hours_len, "hours")?;
        let options = SolarOptions {
            year,
            latitude,
            longitude,
            timezone,
            months: Vec::new(),
            days: Vec::new(),
            dates,
            hours,
            minutes: Vec::new(),
            min_altitude,
            time_step_minutes: Some(time_step_minutes),
        };
        let catalog = flare_core::generate(&options).map_err(|error| error.to_string())?;
        let boxed = Box::new(FfiCatalog {
            catalog,
            year,
            latitude,
            longitude,
            timezone,
        });
        unsafe {
            *out_handle = Box::into_raw(boxed).cast::<c_void>();
        }
        Ok(())
    })
}

/// Apparent-solar-time catalog sub-interface ABI, version 1.
#[no_mangle]
pub extern "C" fn flare_apparent_catalog_abi() -> u32 {
    1
}

/// Generate directly on an AT grid with the same explicit-date contract as
/// `flare_catalog_create_with_dates`; local timestamps are derived metadata.
#[no_mangle]
pub extern "C" fn flare_catalog_create_apparent_v1(
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
    months: *const u32,
    days: *const u32,
    dates_len: usize,
    hours: *const u32,
    hours_len: usize,
    min_altitude: f64,
    time_step_minutes: f64,
    out_handle: *mut *mut c_void,
) -> i32 {
    status(|| {
        if out_handle.is_null() {
            return Err("out_handle is null".into());
        }
        if dates_len == 0 {
            return Err("dates_len must be positive".into());
        }
        let months = read_u32_array(months, dates_len, "dates.months")?;
        let days = read_u32_array(days, dates_len, "dates.days")?;
        let dates: Vec<(u32, u32)> = months.into_iter().zip(days).collect();
        let hours = read_u32_array(hours, hours_len, "hours")?;
        let options = SolarOptions {
            year,
            latitude,
            longitude,
            timezone,
            months: Vec::new(),
            days: Vec::new(),
            dates,
            hours,
            minutes: Vec::new(),
            min_altitude,
            time_step_minutes: Some(time_step_minutes),
        };
        let catalog = flare_core::generate_apparent(&options)
            .map_err(|error| error.to_string())?;
        let boxed = Box::new(FfiCatalog {
            catalog,
            year,
            latitude,
            longitude,
            timezone,
        });
        unsafe {
            *out_handle = Box::into_raw(boxed).cast::<c_void>();
        }
        Ok(())
    })
}

/// 1.7.1: true solar time (AT) of one catalog sample, in hours within [0, 24).
#[no_mangle]
pub extern "C" fn flare_catalog_true_solar_hour(
    handle: *const c_void,
    index: u32,
    out_hour: *mut f64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_hour.is_null() {
            return Err("handle or out_hour is null".into());
        }
        let catalog = unsafe { &*handle.cast::<FfiCatalog>() };
        let sample = catalog
            .catalog
            .samples
            .get(index as usize)
            .ok_or_else(|| format!("sample {index} is outside {} samples",
                                   catalog.catalog.samples.len()))?;
        let hour = flare_core::true_solar_hour_of_sample(
            sample, catalog.longitude, catalog.timezone)
            .map_err(|error| error.to_string())?;
        unsafe {
            *out_hour = hour;
        }
        Ok(())
    })
}

/// 1.7.1: true solar time (AT) of an arbitrary local standard instant.
#[no_mangle]
pub extern "C" fn flare_true_solar_hour(
    year: i32,
    month: u32,
    day: u32,
    seconds_of_day: f64,
    longitude: f64,
    timezone: f64,
    out_hour: *mut f64,
) -> i32 {
    status(|| {
        if out_hour.is_null() {
            return Err("out_hour is null".into());
        }
        if !seconds_of_day.is_finite()
            || !(0.0..=90_000.0).contains(&seconds_of_day)
        {
            return Err("seconds_of_day must be finite and within [0, 90000]".into());
        }
        let hour = flare_core::true_solar_hour_of(
            year, month, day, seconds_of_day / 3600.0, longitude, timezone)
            .map_err(|error| error.to_string())?;
        unsafe {
            *out_hour = hour;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_catalog_count(
    handle: *const c_void,
    out_count: *mut u32,
) -> i32 {
    status(|| {
        if handle.is_null() || out_count.is_null() {
            return Err("handle or out_count is null".into());
        }
        let catalog = unsafe { &*handle.cast::<FfiCatalog>() }.catalog.samples.len();
        unsafe {
            *out_count = catalog as u32;
        }
        Ok(())
    })
}

/// Samples as a flat `[year, month, day, hour] u32 + 8 f64` record per sample.
/// `out_bytes` must have room for `count * 80` bytes; `out_written` receives
/// the byte count actually written.
#[no_mangle]
pub extern "C" fn flare_catalog_samples(
    handle: *const c_void,
    out_bytes: *mut u8,
    out_capacity: usize,
    out_written: *mut usize,
) -> i32 {
    status(|| {
        if handle.is_null() || out_bytes.is_null() || out_written.is_null() {
            return Err("handle, out_bytes or out_written is null".into());
        }
        let catalog = &unsafe { &*handle.cast::<FfiCatalog>() }.catalog;
        let needed = catalog.samples.len() * 80;
        if out_capacity < needed {
            return Err(format!(
                "sample buffer is {out_capacity} bytes, {needed} required"));
        }
        let buffer = unsafe { slice::from_raw_parts_mut(out_bytes, needed) };
        for (index, sample) in catalog.samples.iter().enumerate() {
            let offset = index * 80;
            for (slot, value) in [sample.year, sample.month, sample.day, sample.hour]
                .iter().enumerate()
            {
                buffer[offset + slot * 4..offset + slot * 4 + 4]
                    .copy_from_slice(&value.to_le_bytes());
            }
            for (slot, value) in [
                sample.minute,
                sample.altitude_degrees,
                sample.azimuth_degrees,
                sample.direction[0],
                sample.direction[1],
                sample.direction[2],
                sample.illuminance,
                sample.hoy,
            ].iter().enumerate()
            {
                let start = offset + 16 + slot * 8;
                buffer[start..start + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        unsafe {
            *out_written = needed;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_catalog_release(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(handle.cast::<FfiCatalog>()));
    }
}

/// Approximate resident bytes of the catalog (samples + sky grid).
#[no_mangle]
pub extern "C" fn flare_catalog_memory_bytes(
    handle: *const c_void,
    out_bytes: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_bytes.is_null() {
            return Err("catalog handle or out_bytes is null".into());
        }
        let catalog = unsafe { &*handle.cast::<FfiCatalog>() };
        let bytes = catalog.catalog.samples.len() * 80
            + catalog.catalog.grid.cell_start.len() * 4
            + catalog.catalog.grid.cell_times.len() * 4;
        unsafe {
            *out_bytes = bytes as u64;
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Scene handles

/// ABI 3 material: models 0..=2 keep the 0.9.0 meaning, 3/4 are rough and
/// 5 (1.7.2) is the Schlick coated-glass approximation.
///
/// `ggx` uses `roughness_x` as alpha and leaves `roughness_y` at 0;
/// `ggx_aniso` fills both plus `aniso_angle_deg`. Rough triangles are committed
/// to the specular BVH as reflectance-0 blockers, so light never passes through
/// a panel and the mirror track cannot leak through it.
pub const MATERIAL_CONSTANT: u32 = 0;
pub const MATERIAL_FRESNEL_SINGLE: u32 = 1;
pub const MATERIAL_FRESNEL_PLATE: u32 = 2;
pub const MATERIAL_GGX: u32 = 3;
pub const MATERIAL_GGX_ANISO: u32 = 4;
/// 1.7.2: `value` is the normal-incidence reflectance F0 in [0,1].
pub const MATERIAL_FRESNEL_SCHLICK: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareMaterialV3 {
    pub model: u32,
    pub _pad: u32,
    pub value: f64,
    pub roughness_x: f64,
    pub roughness_y: f64,
    pub aniso_angle_deg: f64,
    pub diffuse_rho: f64,
}

/// Flat `SceneData` uploaded by the C# front-end.
///
/// The C ABI owns the two derived tables Python's `pack_scene` also builds:
/// `triangle_faces` is the identity (a hit reports its triangle index) and one
/// identity instance per mesh range is generated from `mesh_count`. That keeps
/// the front-end from re-deriving them and keeps both paths identical.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareSceneDesc {
    /// 3 f32 per vertex.
    pub vertices: *const f32,
    pub vertex_count: usize,
    /// 3 u32 per triangle.
    pub triangles: *const u32,
    pub triangle_count: usize,
    /// One material index per triangle.
    pub triangle_materials: *const u32,
    /// `(mesh_index, face_index)` per triangle.
    pub source_faces: *const u32,
    /// `(first_triangle, triangle_count)` per mesh.
    pub mesh_ranges: *const u32,
    pub mesh_count: usize,
    /// One first-face offset per mesh.
    pub face_offsets: *const u32,
    /// `kind` + `value` per material.
    pub materials: *const FlareMaterialV3,
    pub material_count: usize,
    pub tolerance: f32,
    pub epsilon: f32,
}

struct FfiScene {
    backend: Arc<VulkanBackend>,
    handle: SceneHandle,
    rough_materials: Vec<Option<RoughMaterial>>,
}

static ENGINE: OnceLock<Result<Arc<VulkanBackend>, String>> = OnceLock::new();

/// Process-wide Vulkan device and pipelines: committing or solving never
/// rebuilds the instance (same cold/warm semantics as the Python session).
fn engine() -> Result<Arc<VulkanBackend>, String> {
    ENGINE
        .get_or_init(|| VulkanBackend::new().map(Arc::new).map_err(|error| error.to_string()))
        .clone()
        .map_err(|message| format!("Vulkan engine unavailable: {message}"))
}

fn build_scene_data(
    desc: &FlareSceneDesc,
) -> Result<(SceneData, Vec<Option<RoughMaterial>>), String> {
    let vertex_values = read_f32_array(desc.vertices, desc.vertex_count * 3, "vertices")?;
    let triangle_values = read_u32_array(desc.triangles, desc.triangle_count * 3, "triangles")?;
    let triangle_materials = read_u32_array(
        desc.triangle_materials, desc.triangle_count, "triangle_materials")?;
    let source_faces = read_u32_array(
        desc.source_faces, desc.triangle_count * 2, "source_faces")?;
    let mesh_ranges = read_u32_array(desc.mesh_ranges, desc.mesh_count * 2, "mesh_ranges")?;
    let face_offsets = read_u32_array(desc.face_offsets, desc.mesh_count, "face_offsets")?;
    let material_values = if desc.material_count == 0 {
        Vec::new()
    } else {
        if desc.materials.is_null() {
            return Err(format!(
                "materials is null with length {}", desc.material_count));
        }
        unsafe { slice::from_raw_parts(desc.materials, desc.material_count) }.to_vec()
    };
    // Models 0..=2 and 5 become specular materials; 3/4 also register a rough
    // slot and are committed as reflectance-0 blockers (opaque panels).
    let mut materials: Vec<Material> = Vec::with_capacity(material_values.len());
    let mut rough_materials: Vec<Option<RoughMaterial>> =
        Vec::with_capacity(material_values.len());
    for (index, entry) in material_values.iter().enumerate() {
        match entry.model {
            MATERIAL_CONSTANT | MATERIAL_FRESNEL_SINGLE | MATERIAL_FRESNEL_PLATE
            | MATERIAL_FRESNEL_SCHLICK => {
                materials.push(Material {
                    kind: entry.model,
                    value: entry.value as f32,
                    padding: [0; 2],
                });
                rough_materials.push(None);
            }
            MATERIAL_GGX => {
                let rough = RoughMaterial::isotropic(
                    entry.value, entry.roughness_x, entry.diffuse_rho)
                    .map_err(|error| format!("material {index}: {error}"))?;
                materials.push(Material::constant(0.0).map_err(|e| e.to_string())?);
                rough_materials.push(Some(rough));
            }
            MATERIAL_GGX_ANISO => {
                let rough = RoughMaterial::anisotropic(
                    entry.value, entry.roughness_x, entry.roughness_y,
                    entry.aniso_angle_deg, entry.diffuse_rho)
                    .map_err(|error| format!("material {index}: {error}"))?;
                materials.push(Material::constant(0.0).map_err(|e| e.to_string())?);
                rough_materials.push(Some(rough));
            }
            other => return Err(format!("unknown material model {other}")),
        }
    }
    let mut scene = SceneData {
        vertices: vertex_values
            .chunks_exact(3)
            .map(|value| Vec3::new(value[0], value[1], value[2]))
            .collect(),
        triangles: triangle_values
            .chunks_exact(3)
            .map(|value| [value[0], value[1], value[2]])
            .collect(),
        triangle_materials,
        triangle_faces: (0..desc.triangle_count as u32).collect(),
        source_faces: source_faces
            .chunks_exact(2)
            .map(|value| [value[0], value[1]])
            .collect(),
        mesh_ranges: mesh_ranges
            .chunks_exact(2)
            .map(|value| MeshRange {
                first_triangle: value[0],
                triangle_count: value[1],
            })
            .collect(),
        face_offsets,
        instances: (0..desc.mesh_count as u32)
            .map(|mesh_index| Instance::identity(mesh_index))
            .collect(),
        materials: materials.clone(),
        tolerance: desc.tolerance,
        epsilon: desc.epsilon,
    };
    scene.validate().map_err(|error| error.to_string())?;
    Ok((scene, rough_materials))
}

#[no_mangle]
pub extern "C" fn flare_scene_create(
    desc: *const FlareSceneDesc,
    out_handle: *mut *mut c_void,
) -> i32 {
    status(|| {
        if desc.is_null() || out_handle.is_null() {
            return Err("scene desc or out_handle is null".into());
        }
        unsafe {
            *out_handle = ptr::null_mut();
        }
        let (scene, rough_materials) = build_scene_data(unsafe { &*desc })?;
        let backend = engine()?;
        let handle = backend.commit_scene(scene).map_err(|error| error.to_string())?;
        let boxed = Box::new(FfiScene { backend, handle, rough_materials });
        unsafe {
            *out_handle = Box::into_raw(boxed).cast::<c_void>();
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_scene_release(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let scene = unsafe { Box::from_raw(handle.cast::<FfiScene>()) };
    scene.backend.release_scene(&scene.handle);
    drop(scene);
}

/// Committed scene counters: `[vertices, triangles, mesh_ranges, materials]`.
#[no_mangle]
pub extern "C" fn flare_scene_counts(
    handle: *const c_void,
    out_vertices: *mut u64,
    out_triangles: *mut u64,
    out_meshes: *mut u64,
    out_materials: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() {
            return Err("scene handle is null".into());
        }
        let scene = unsafe { &*handle.cast::<FfiScene>() };
        let (vertices, triangles, meshes, materials) = scene
            .handle
            .with_scene(|data| {
                (
                    data.vertices.len() as u64,
                    data.triangles.len() as u64,
                    data.mesh_ranges.len() as u64,
                    data.materials.len() as u64,
                )
            })
            .map_err(|error| error.to_string())?;
        unsafe {
            if !out_vertices.is_null() {
                *out_vertices = vertices;
            }
            if !out_triangles.is_null() {
                *out_triangles = triangles;
            }
            if !out_meshes.is_null() {
                *out_meshes = meshes;
            }
            if !out_materials.is_null() {
                *out_materials = materials;
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Solve

/// `0` continues, non-zero cancels. C# throttles its own stopwatch; the C ABI
/// calls the callback once per detector chunk (and at coarse-trace boundaries).
pub type FlareCancelFn = Option<unsafe extern "C" fn(user: *mut c_void) -> i32>;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareDetector {
    /// Detection point.
    pub position: [f64; 3],
    /// Hemisphere normal: coarse sampling and the reflected-view hemisphere
    /// filter use it.
    pub axis: [f64; 3],
    /// Gaze forward used for theta and the driver view angles.
    pub eye: [f64; 3],
    pub detector_id: u32,
    /// 0 = window, 1 = driver.
    pub target_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FlareSolveParams {
    pub solar_disk_degrees: f64,
    pub time_step_minutes: f64,
    /// 0 disables the detector-to-mesh distance cutoff.
    pub max_distance: f64,
    /// 0 = stream, 1 = retain every candidate, 2 = retain up to 10M rows.
    pub retain_candidates: u32,
    pub chunk_detectors: u32,
    pub max_bounces: u32,
    pub min_throughput: f32,
    pub batch_rays: u32,
    /// Coarse-samples per detector used by `prepare_scene` (Python default 64).
    pub coarse_samples: u32,
    pub coarse_seed: u64,
    /// 0 = 0.9.0 pure specular mode (default), 1 = mixed GGX mode.
    pub enable_ggx: u8,
    pub _pad_ggx: [u8; 7],
    pub cancel: FlareCancelFn,
    pub cancel_user: *mut c_void,
    /// 1.6.0 ABI 4: GPU fused-cull VRAM budget in MB (0 = auto tier).
    pub vram_budget_mb: u32,
    /// 1.6.0 ABI 4: 0 = full EventStore (default), 1 = O(D) streaming summary.
    pub summary_only: u8,
    pub _pad_v4: [u8; 3],
}

impl Default for FlareSolveParams {
    fn default() -> Self {
        Self {
            solar_disk_degrees: 0.266,
            time_step_minutes: 1.0,
            max_distance: 0.0,
            retain_candidates: 2,
            chunk_detectors: 128,
            max_bounces: 3,
            min_throughput: 0.001,
            batch_rays: 500_000,
            coarse_samples: 64,
            coarse_seed: 0,
            enable_ggx: 0,
            _pad_ggx: [0; 7],
            cancel: None,
            cancel_user: ptr::null_mut(),
            vram_budget_mb: 0,
            summary_only: 0,
            _pad_v4: [0; 3],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAdaptiveOptionsV1 {
    pub struct_size: u32,
    pub max_rounds: u32,
    pub max_supplemental_rays: u64,
    pub max_sequences: u64,
    pub small_face_omega_ratio: f64,
}

impl Default for FlareAdaptiveOptionsV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            max_rounds: 0,
            max_supplemental_rays: 16_000_000,
            max_sequences: 100_000,
            small_face_omega_ratio: 4.0,
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_adaptive_sampling_abi() -> u32 {
    1
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareSolveStats {
    pub candidates: u64,
    pub accepted: u64,
    pub sequence_rejected: u64,
    pub status_counts: [u64; 4],
    pub chunks: u64,
    pub detectors: u64,
    pub detectors_skipped: u64,
    pub max_angle_error: f64,
    pub cull_seconds: f64,
    pub build_seconds: f64,
    pub upload_seconds: f64,
    pub acceleration_seconds: f64,
    pub tracing_seconds: f64,
    pub readback_seconds: f64,
    pub assemble_seconds: f64,
    pub total_seconds: f64,
    pub group_count: u64,
    pub sequence_count: u64,
    pub prepare_seconds: f64,
    /// 1.0.0 rough-surface counters and stage timings.
    pub rough_face_count: u32,
    pub _rough_pad: u32,
    pub rough_moment_count: u64,
    pub rough_vis_seconds: f64,
    pub rough_shadow_seconds: f64,
    pub rough_reduce_seconds: f64,
}

/// Extra per-solve timings added in 1.4.1 without changing `FlareSolveStats`
/// or the ABI version. `flare_events_timing` fills it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareSolveTimingDetail {
    pub target_build_seconds: f64,
    pub ingest_seconds: f64,
    pub accept_seconds: f64,
}

/// 1.5.0 cull-track diagnostics, filled by `flare_events_cull_info`.
///
/// Additive: `FlareSolveStats` and `flare_ffi_abi()` stay unchanged, so a
/// front-end that does not know this symbol keeps working.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareCullInfo {
    /// 0 = 1.4.3 CPU sky-grid, 1 = GPU fused.
    pub active: u32,
    pub overflow_retries: u32,
    pub worklist_items: u64,
    pub worklist_times: u64,
    pub traced_events: u64,
    /// Events dropped by the Stage 3 (det, seq, time) dedupe.
    pub duplicates: u64,
    pub chain_seconds: f64,
    pub readback_seconds: f64,
    pub verify_seconds: f64,
    /// Null-terminated UTF-8 routing reason ("auto", "cpu (fallback: ...)").
    pub reason: [u8; 128],
}

impl Default for FlareCullInfo {
    fn default() -> Self {
        Self {
            active: 0,
            overflow_retries: 0,
            worklist_items: 0,
            worklist_times: 0,
            traced_events: 0,
            duplicates: 0,
            chain_seconds: 0.0,
            readback_seconds: 0.0,
            verify_seconds: 0.0,
            reason: [0; 128],
        }
    }
}

/// 1.12.5 additive cull diagnostics: stage-1/prep/stage-2 GPU timestamps,
/// actual Stage 2 trace/ray counts, attempt totals and Scheme C2 status.
/// Kept separate from `FlareCullInfo` so old front-ends keep the original
/// struct layout and ABI.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareCullInfoV2 {
    pub active: u32,
    pub c2_active: u32,
    pub overflow_retries: u32,
    pub _pad: u32,
    pub worklist_items: u64,
    pub worklist_times: u64,
    pub worklist_item_attempts: u64,
    pub worklist_time_attempts: u64,
    pub trace_candidates: u64,
    pub ray_queries: u64,
    pub traced_events: u64,
    pub duplicates: u64,
    pub c2_blocks_tested: u64,
    pub chain_seconds: f64,
    pub stage1_gpu_seconds: f64,
    pub prep_gpu_seconds: f64,
    pub stage2_gpu_seconds: f64,
    pub readback_seconds: f64,
    pub verify_seconds: f64,
    pub reason: [u8; 128],
}

impl Default for FlareCullInfoV2 {
    fn default() -> Self {
        Self {
            active: 0,
            c2_active: 0,
            overflow_retries: 0,
            _pad: 0,
            worklist_items: 0,
            worklist_times: 0,
            worklist_item_attempts: 0,
            worklist_time_attempts: 0,
            trace_candidates: 0,
            ray_queries: 0,
            traced_events: 0,
            duplicates: 0,
            c2_blocks_tested: 0,
            chain_seconds: 0.0,
            stage1_gpu_seconds: 0.0,
            prep_gpu_seconds: 0.0,
            stage2_gpu_seconds: 0.0,
            readback_seconds: 0.0,
            verify_seconds: 0.0,
            reason: [0; 128],
        }
    }
}

/// Per-solve state the readers need after the scene handle is gone: detector
/// axes, plane groups, sequences and the triangle→face map. Shared (Arc) by
/// every store derived from the same solve, including disk re-accepts.
struct SolveContext {
    detectors: Vec<([f64; 3], [f64; 3])>,
    eyes: Vec<[f64; 3]>,
    groups: Vec<CullGroup>,
    sequences: Vec<Vec<u32>>,
    triangle_groups: Vec<u32>,
    triangle_faces: Vec<u32>,
    face_offsets: Vec<u32>,
    face_count: usize,
    solar_disk: f64,
    trace: TraceOptions,
    /// 1.0.0 rough track: the reduced moments live with the context so a
    /// re-accepted event store (same candidates, other solar disk) keeps them.
    rough: Option<flare_core::RoughMomentStore>,
    rough_face_count: u32,
    rough_triangles: Vec<flare_vulkan::RoughTri>,
    rough_materials: Vec<flare_vulkan::RoughMat>,
    /// Battery-B visibility cache, one slot per detector. The detector ->
    /// centroid gates depend only on the scene and the detector position, so
    /// consecutive single-instant queries reuse them; the sun-shadow rays are
    /// still re-traced for every instant.
    rough_visibility: std::sync::Mutex<Vec<Option<std::sync::Arc<Vec<bool>>>>>,
    /// 1.12.1 Scheme A: receiver projection data was available for this solve
    /// (true for every pipeline solve, which materializes the axis fallback).
    receiver_projection_available: bool,
    /// 1.12.1: bitmask of FlareSolveStats fields actually collected on this
    /// solve (see FLARE_STAT_*). GPU fused currently cannot observe status
    /// counts or sequence_rejected exactly; max_angle_error is collected on
    /// both tracks.
    stats_availability: u32,
}

struct FfiCandidates {
    columns: CandidateColumns,
    retained: bool,
    detector_count: u32,
    time_count: u32,
    time_step_minutes: f64,
    catalog_fingerprint: u64,
    adaptive: flare_pipeline::AdaptiveSamplingReport,
    context: Arc<SolveContext>,
}

fn catalog_fingerprint(catalog: &FfiCatalog) -> u64 {
    let mut hash = DefaultHasher::new();
    catalog.year.hash(&mut hash);
    catalog.latitude.to_bits().hash(&mut hash);
    catalog.longitude.to_bits().hash(&mut hash);
    catalog.timezone.to_bits().hash(&mut hash);
    catalog.catalog.samples.len().hash(&mut hash);
    for sample in &catalog.catalog.samples {
        sample.year.hash(&mut hash);
        sample.month.hash(&mut hash);
        sample.day.hash(&mut hash);
        sample.hour.hash(&mut hash);
        sample.minute.to_bits().hash(&mut hash);
        sample.altitude_degrees.to_bits().hash(&mut hash);
        sample.azimuth_degrees.to_bits().hash(&mut hash);
        for value in sample.direction {
            value.to_bits().hash(&mut hash);
        }
        sample.illuminance.to_bits().hash(&mut hash);
        sample.dni_w_m2.to_bits().hash(&mut hash);
        sample.hoy.to_bits().hash(&mut hash);
    }
    hash.finish()
}

struct FfiEvents {
    store: EventStore,
    context: Arc<SolveContext>,
    /// detector_count * face_count: 0 none, 1..=3 worst severity code.
    face_severity: Vec<u8>,
    face_severity_skipped: bool,
    /// 1.4.1 Step 0: separated target-build / ingest / accept seconds.
    timing: FlareSolveTimingDetail,
    /// 1.5.0: cull track, stage timings and overflow retries.
    cull: FlareCullInfo,
    /// 1.12.5: additive GPU stage timing / trace count / C2 diagnostics.
    cull_v2: FlareCullInfoV2,
    /// 1.6.0: Some(..) when the solve ran in `summary_only` mode. Annual,
    /// Disability Glare and the C battery read it directly; the minute-level
    /// readers reject it with `FLARE_ERR_SUMMARY_ONLY_MODE`.
    summary: Option<flare_core::SummaryStore>,
    /// 1.6.0: the resolved VRAM budget / stream pools.
    pool: FlarePoolCaps,
    /// 1.6.2: 0 off, 1 per-detector map, 2 face-only aggregate.
    face_mode: u8,
    /// 1.11.0: optional bounded path samples and stage-accounting counters.
    diagnostics: flare_pipeline::SolveDiagnostics,
}

fn summary_only_error<T>(what: &str) -> Result<T, String> {
    Err(format!(
        "{SUMMARY_ONLY_PREFIX} {what} needs the raw minute rows, which a \
         summary_only solve does not keep. Turn summary_only_ off and re-run \
         for the highlighted buildings."
    ))
}

fn cull_triangle(scene: &SceneData, index: usize) -> CullTriangle {
    let triangle = scene.triangles[index];
    let point = |slot: u32| {
        let vertex = scene.vertices[slot as usize];
        [f64::from(vertex.x), f64::from(vertex.y), f64::from(vertex.z)]
    };
    CullTriangle {
        a: point(triangle[0]),
        b: point(triangle[1]),
        c: point(triangle[2]),
    }
}

#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_prepare_and_solve(
    scene: *const c_void,
    catalog: *const c_void,
    detectors: *const FlareDetector,
    detector_count: usize,
    params: *const FlareSolveParams,
    out_candidates: *mut *mut c_void,
    out_events: *mut *mut c_void,
    out_stats: *mut FlareSolveStats,
) -> i32 {
    flare_prepare_and_solve_impl(
        scene, catalog, detectors, detector_count, params,
        ptr::null(), 0, ptr::null(), false,
        out_candidates, out_events, out_stats,
    )
}

/// 1.10.0: receiver-normal-aware solve; legacy ABI 4 entry remains unchanged.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_prepare_and_solve_v2(
    scene: *const c_void,
    catalog: *const c_void,
    detectors: *const FlareDetector,
    detector_count: usize,
    receiver_normals: *const f64,
    receiver_normal_count: usize,
    params: *const FlareSolveParams,
    out_candidates: *mut *mut c_void,
    out_events: *mut *mut c_void,
    out_stats: *mut FlareSolveStats,
) -> i32 {
    flare_prepare_and_solve_impl(
        scene, catalog, detectors, detector_count, params,
        receiver_normals, receiver_normal_count, ptr::null(), false,
        out_candidates, out_events, out_stats,
    )
}

/// 1.11.0: bounded adaptive sequence discovery; old entries remain disabled.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_prepare_and_solve_v3(
    scene: *const c_void,
    catalog: *const c_void,
    detectors: *const FlareDetector,
    detector_count: usize,
    receiver_normals: *const f64,
    receiver_normal_count: usize,
    params: *const FlareSolveParams,
    adaptive: *const FlareAdaptiveOptionsV1,
    out_candidates: *mut *mut c_void,
    out_events: *mut *mut c_void,
    out_stats: *mut FlareSolveStats,
) -> i32 {
    flare_prepare_and_solve_impl(
        scene, catalog, detectors, detector_count, params,
        receiver_normals, receiver_normal_count, adaptive, false,
        out_candidates, out_events, out_stats,
    )
}

/// 1.12.4 supplement six: per-solve mixed-cull switch. Additive; old entries
/// keep their exact behavior and remain controlled by FLARE_GPU_CULL_ALGO.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_prepare_and_solve_v4(
    scene: *const c_void,
    catalog: *const c_void,
    detectors: *const FlareDetector,
    detector_count: usize,
    receiver_normals: *const f64,
    receiver_normal_count: usize,
    params: *const FlareSolveParams,
    adaptive: *const FlareAdaptiveOptionsV1,
    mixed_cull: u32,
    out_candidates: *mut *mut c_void,
    out_events: *mut *mut c_void,
    out_stats: *mut FlareSolveStats,
) -> i32 {
    flare_prepare_and_solve_impl(
        scene, catalog, detectors, detector_count, params,
        receiver_normals, receiver_normal_count, adaptive, mixed_cull != 0,
        out_candidates, out_events, out_stats,
    )
}

#[allow(clippy::too_many_arguments)]
fn flare_prepare_and_solve_impl(
    scene: *const c_void,
    catalog: *const c_void,
    detectors: *const FlareDetector,
    detector_count: usize,
    params: *const FlareSolveParams,
    receiver_normals: *const f64,
    receiver_normal_count: usize,
    adaptive: *const FlareAdaptiveOptionsV1,
    mixed_cull: bool,
    out_candidates: *mut *mut c_void,
    out_events: *mut *mut c_void,
    out_stats: *mut FlareSolveStats,
) -> i32 {
    status(|| {
        if scene.is_null() || catalog.is_null() || params.is_null()
            || out_candidates.is_null() || out_events.is_null()
            || out_stats.is_null()
        {
            return Err("scene, catalog, params or output pointer is null".into());
        }
        if detector_count == 0 || detectors.is_null() {
            return Err("at least one detector is required".into());
        }
        unsafe {
            *out_candidates = ptr::null_mut();
            *out_events = ptr::null_mut();
            *out_stats = FlareSolveStats::default();
        }
        let params = unsafe { &*params };
        let adaptive = if adaptive.is_null() {
            FlareAdaptiveOptionsV1::default()
        } else {
            let value = unsafe { &*adaptive };
            if value.struct_size < std::mem::size_of::<FlareAdaptiveOptionsV1>() as u32 {
                return Err("FlareAdaptiveOptionsV1.struct_size is too small".into());
            }
            *value
        };
        if adaptive.max_rounds > 4 || adaptive.max_sequences > usize::MAX as u64
            || !adaptive.small_face_omega_ratio.is_finite()
            || adaptive.small_face_omega_ratio <= 0.0
        {
            return Err("invalid adaptive rounds, sequence budget or small-face ratio".into());
        }
        if !params.solar_disk_degrees.is_finite()
            || !(0.0..=1.0).contains(&params.solar_disk_degrees)
        {
            return Err("solar_disk_degrees must be within (0, 1]".into());
        }
        if !params.time_step_minutes.is_finite() || params.time_step_minutes <= 0.0 {
            return Err("time_step_minutes must be a finite positive number".into());
        }
        if !params.max_distance.is_finite() || params.max_distance < 0.0 {
            return Err("max_distance must be a finite non-negative number".into());
        }
        if params.retain_candidates > 2 {
            return Err("retain_candidates must be 0, 1 or 2".into());
        }
        if params.chunk_detectors == 0 {
            return Err("chunk_detectors must be positive".into());
        }
        let scene_ref = unsafe { &*scene.cast::<FfiScene>() };
        let catalog_handle = unsafe { &*catalog.cast::<FfiCatalog>() };
        let catalog_fingerprint = catalog_fingerprint(catalog_handle);
        let catalog_ref = &catalog_handle.catalog;
        let detector_values = unsafe { slice::from_raw_parts(detectors, detector_count) };
        for (index, detector) in detector_values.iter().enumerate() {
            if !detector.position.iter().all(|value| value.is_finite())
                || !detector.axis.iter().all(|value| value.is_finite())
                || !detector.eye.iter().all(|value| value.is_finite())
            {
                return Err(format!("detector {index} has a non-finite value"));
            }
            if detector.target_type > 1 {
                return Err(format!(
                    "detector {index} target_type must be 0 (window) or 1 (driver)"));
            }
            let length = (detector.axis[0] * detector.axis[0]
                + detector.axis[1] * detector.axis[1]
                + detector.axis[2] * detector.axis[2]).sqrt();
            if !(length > 1.0e-15) || !length.is_finite() {
                return Err(format!("detector {index} axis is degenerate"));
            }
        }
        let cancel = || match params.cancel {
            Some(callback) => unsafe { callback(params.cancel_user) != 0 },
            None => false,
        };
        let trace = TraceOptions {
            max_bounces: params.max_bounces,
            min_throughput: params.min_throughput,
            batch_rays: params.batch_rays,
        };
        let prepare_detectors: Vec<([f64; 3], [f64; 3], u32)> = detector_values
            .iter()
            .map(|detector| (detector.position, detector.axis, detector.detector_id))
            .collect();
        let cull_detectors: Vec<CullDetector> = detector_values
            .iter()
            .map(|detector| CullDetector {
                position: detector.position,
                axis: detector.axis,
            })
            .collect();
        let eyes: Vec<[f64; 3]> = detector_values
            .iter()
            .map(|detector| detector.eye)
            .collect();
        let target_types: Vec<u8> = detector_values
            .iter()
            .map(|detector| detector.target_type as u8)
            .collect();
        let suns: Vec<[f64; 3]> = catalog_ref
            .samples
            .iter()
            .map(|sample| sample.direction)
            .collect();
        let illuminances: Vec<f64> = catalog_ref
            .samples
            .iter()
            .map(|sample| sample.illuminance)
            .collect();
        let dni_w_m2: Vec<f64> = catalog_ref
            .samples
            .iter()
            .map(|sample| sample.dni_w_m2)
            .collect();
        let enable_ggx = params.enable_ggx != 0;
        if !enable_ggx && scene_ref.rough_materials.iter().any(|slot| slot.is_some()) {
            return Err(
                "scene has rough GGX material(s) but enable_ggx is false; set \
                 enable_ggx_ = True on the Solver (never silently degrade)"
                    .into(),
            );
        }
        let time_count = catalog_ref.samples.len();

        let prepare_started = std::time::Instant::now();
        let solved = scene_ref
            .handle
            .with_scene(|data| {
                let prepared = if adaptive.max_rounds == 0 {
                    prepare_scene(
                        &scene_ref.backend,
                        &scene_ref.handle,
                        data,
                        &prepare_detectors,
                        params.coarse_samples,
                        params.coarse_seed,
                        trace,
                        &cancel,
                    )
                } else {
                    prepare_scene_adaptive(
                        &scene_ref.backend,
                        &scene_ref.handle,
                        data,
                        &prepare_detectors,
                        params.coarse_samples,
                        params.coarse_seed,
                        trace,
                        flare_pipeline::AdaptiveSamplingOptions {
                            max_rounds: adaptive.max_rounds,
                            max_supplemental_rays: adaptive.max_supplemental_rays,
                            max_sequences: adaptive.max_sequences as usize,
                            small_face_omega_ratio: adaptive.small_face_omega_ratio,
                            solar_disk_degrees: params.solar_disk_degrees,
                        },
                        &cancel,
                    )
                }.map_err(|error| error.to_string())?;
                let prepare_seconds = prepare_started.elapsed().as_secs_f64();
                let groups: Vec<CullGroup> = (0..prepared.group_normals.len())
                    .map(|index| CullGroup {
                        normal: prepared.group_normals[index],
                        point: prepared.group_points[index],
                    })
                    .collect();
                let triangles: Vec<CullTriangle> =
                    (0..data.triangles.len()).map(|index| cull_triangle(data, index)).collect();
                // 1.4.1 S1.3: per-plane-group AABB for the exact hemisphere
                // pre-rejection in `cull_targets_skygrid`.
                let group_bounds: Vec<[f64; 6]> = prepared
                    .group_triangles
                    .iter()
                    .map(|ids| {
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
                        if ids.is_empty() {
                            [0.0; 6]
                        } else {
                            bounds
                        }
                    })
                    .collect();
                // Connected coplanar patch area per triangle: the grid-independent
                // solar-disk fill ratio of the CIE 146 reader.
                let patch_areas = flare_pipeline::compute_coplanar_patch_areas(
                    &triangles, &prepared.group_of_triangle);
                // Flat original-face id per triangle (mesh face offsets applied).
                let triangle_faces: Vec<u32> = (0..data.triangles.len())
                    .map(|index| {
                        let [mesh, face] = data.source_faces[index];
                        data.face_offsets[mesh as usize] + face
                    })
                    .collect();
                let face_count = triangle_faces
                    .iter()
                    .copied()
                    .max()
                    .map(|value| value as usize + 1)
                    .unwrap_or(0);
                let (rough_triangles, rough_materials_gpu, rough_face_count) =
                    if enable_ggx {
                        let (tris, mats, _face_total, rough_faces) =
                            flare_vulkan::build_rough_geometry(
                                data, &scene_ref.rough_materials);
                        (tris, mats, rough_faces)
                    } else {
                        (Vec::new(), Vec::new(), 0)
                    };
                let solve_rough = flare_pipeline::SolveRough {
                    triangles: &rough_triangles,
                    materials: &rough_materials_gpu,
                    face_count,
                    rough_face_count,
                };
                let options = SolveOptions {
                    solar_disk_degrees: params.solar_disk_degrees,
                    time_step_minutes: params.time_step_minutes,
                    max_distance: params.max_distance,
                    retain_candidates: params.retain_candidates as u8,
                    chunk_detectors: params.chunk_detectors as usize,
                    trace,
                    enable_ggx,
                    // 1.5.0: production default follows FLARE_GPU_CULL/auto.
                    cull_backend: 0,
                    // 1.6.0 ABI 4.
                    vram_budget_mb: params.vram_budget_mb,
                    summary_only: params.summary_only != 0,
                    // 1.7.0: process-global display switch.
                    disk_integration: DISK_INTEGRATION
                        .load(std::sync::atomic::Ordering::Relaxed),
                    // 1.9.0: process-global fine-facet switch (ABI 4 unchanged).
                    fine_facet_mode: FINE_FACET_MODE
                        .load(std::sync::atomic::Ordering::Relaxed) as u8,
                    fine_facet_omega_ratio: f64::from_bits(
                        FINE_FACET_RATIO_BITS.load(std::sync::atomic::Ordering::Relaxed)),
                    mixed_cull,
                };
                let receiver_normal_values = if receiver_normal_count == 0 {
                    Vec::new()
                } else {
                    if receiver_normal_count != detector_count {
                        return Err(format!(
                            "receiver_normal_count must be 0 or {detector_count}, got {receiver_normal_count}"
                        ));
                    }
                    let flat = read_f64_array(
                        receiver_normals, receiver_normal_count * 3, "receiver_normals")?;
                    flat.chunks_exact(3)
                        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
                        .collect::<Vec<[f64; 3]>>()
                };
                let input = SolveInput {
                    detectors: &cull_detectors,
                    groups: &groups,
                    sequences: &prepared.sequences,
                    group_triangles: &prepared.group_triangles,
                    group_bounds: &group_bounds,
                    triangles: &triangles,
                    triangle_groups: &prepared.group_of_triangle,
                    suns: &suns,
                    illuminances: &illuminances,
                    grid: &catalog_ref.grid,
                    eyes: &eyes,
                    target_types: &target_types,
                    triangle_faces: &triangle_faces,
                    face_count,
                    patch_areas: &patch_areas,
                    dni_w_m2: &dni_w_m2,
                    receiver_normals: &receiver_normal_values,
                    rough: if enable_ggx && !rough_triangles.is_empty() {
                        Some(&solve_rough)
                    } else {
                        None
                    },
                    catalog: Some(catalog_ref),
                };
                let mut context = SolveContext {
                    detectors: detector_values
                        .iter()
                        .map(|detector| (detector.position, detector.axis))
                        .collect(),
                    eyes: eyes.clone(),
                    groups: groups.clone(),
                    sequences: prepared.sequences.clone(),
                    triangle_groups: prepared.group_of_triangle.clone(),
                    triangle_faces: triangle_faces.clone(),
                    face_offsets: data.face_offsets.clone(),
                    face_count,
                    solar_disk: params.solar_disk_degrees,
                    trace,
                    rough: None,
                    rough_face_count: rough_face_count as u32,
                    rough_triangles: rough_triangles.clone(),
                    rough_materials: rough_materials_gpu.clone(),
                    rough_visibility: std::sync::Mutex::new(
                        vec![None; detector_values.len()]),
                    receiver_projection_available: false,
                    stats_availability: 0,
                };
                solve_glare(
                    &scene_ref.backend,
                    &scene_ref.handle,
                    &input,
                    &options,
                    &cancel,
                    &|_, _| {},
                )
                .map_err(|error| error.to_string())
                .map(|mut output| {
                    context.rough = output.rough.take();
                    context.receiver_projection_available = true;
                    context.stats_availability = FLARE_STAT_MAX_ANGLE_ERROR
                        | if output.gpu_cull.active {
                            0
                        } else {
                            FLARE_STAT_STATUS_COUNTS | FLARE_STAT_SEQUENCE_REJECTED
                        };
                    output.diagnostics.adaptive = prepared.adaptive.clone();
                    let solved = (output, prepared.group_normals.len(),
                                  prepared.sequences.len(), prepare_seconds,
                                  Arc::new(context), rough_face_count);
                    solved
                })
            })
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let (output, group_count, sequence_count, prepare_seconds, context,
             rough_face_count) = solved;

        let stats = FlareSolveStats {
            candidates: output.counters.candidates,
            accepted: output.counters.accepted,
            sequence_rejected: output.counters.sequence_rejected,
            status_counts: output.counters.status_counts,
            chunks: u64::from(output.counters.chunks),
            detectors: output.counters.detectors as u64,
            detectors_skipped: output.counters.detectors_skipped as u64,
            max_angle_error: output.counters.max_angle_error,
            cull_seconds: output.timings.cull_seconds,
            build_seconds: output.timings.build_seconds,
            upload_seconds: output.timings.upload_seconds,
            acceleration_seconds: output.timings.acceleration_seconds,
            tracing_seconds: output.timings.tracing_seconds,
            readback_seconds: output.timings.readback_seconds,
            assemble_seconds: output.timings.assemble_seconds,
            total_seconds: output.timings.total_seconds,
            group_count: group_count as u64,
            sequence_count: sequence_count as u64,
            prepare_seconds,
            rough_face_count: rough_face_count as u32,
            _rough_pad: 0,
            rough_moment_count: context
                .rough
                .as_ref()
                .map_or(0, |store| store.len() as u64),
            rough_vis_seconds: output.rough_timings.visibility_seconds,
            rough_shadow_seconds: output.rough_timings.shadow_seconds,
            rough_reduce_seconds: output.rough_timings.reduce_seconds,
        };
        let candidates = Box::new(FfiCandidates {
            retained: output.retained,
            columns: output.candidates,
            detector_count: detector_count as u32,
            time_count: time_count as u32,
            time_step_minutes: params.time_step_minutes,
            catalog_fingerprint,
            adaptive: output.diagnostics.adaptive.clone(),
            context: Arc::clone(&context),
        });
        let solve_timing = FlareSolveTimingDetail {
            target_build_seconds: output.timings.target_build_seconds,
            ingest_seconds: output.timings.ingest_seconds,
            accept_seconds: output.timings.accept_seconds,
        };
        let mut cull_info = FlareCullInfo {
            active: u32::from(output.gpu_cull.active),
            overflow_retries: output.gpu_cull.overflow_retries,
            worklist_items: output.gpu_cull.worklist_items,
            worklist_times: output.gpu_cull.worklist_times,
            traced_events: output.gpu_cull.traced_events,
            duplicates: output.gpu_cull.duplicates,
            chain_seconds: output.gpu_cull.chain_seconds,
            readback_seconds: output.gpu_cull.readback_seconds,
            verify_seconds: output.gpu_cull.verify_seconds,
            reason: [0; 128],
        };
        {
            let reason = output.gpu_cull.reason.as_bytes();
            let length = reason.len().min(cull_info.reason.len() - 1);
            cull_info.reason[..length].copy_from_slice(&reason[..length]);
        }
        let mut cull_info_v2 = FlareCullInfoV2 {
            active: u32::from(output.gpu_cull.active),
            c2_active: u32::from(output.gpu_cull.c2_active),
            overflow_retries: output.gpu_cull.overflow_retries,
            worklist_items: output.gpu_cull.worklist_items,
            worklist_times: output.gpu_cull.worklist_times,
            worklist_item_attempts: output.gpu_cull.worklist_item_attempts,
            worklist_time_attempts: output.gpu_cull.worklist_time_attempts,
            trace_candidates: output.gpu_cull.trace_candidates,
            ray_queries: output.gpu_cull.ray_queries,
            traced_events: output.gpu_cull.traced_events,
            duplicates: output.gpu_cull.duplicates,
            c2_blocks_tested: output.gpu_cull.c2_blocks_tested,
            chain_seconds: output.gpu_cull.chain_seconds,
            stage1_gpu_seconds: output.gpu_cull.stage1_gpu_seconds,
            prep_gpu_seconds: output.gpu_cull.prep_gpu_seconds,
            stage2_gpu_seconds: output.gpu_cull.stage2_gpu_seconds,
            readback_seconds: output.gpu_cull.readback_seconds,
            verify_seconds: output.gpu_cull.verify_seconds,
            ..FlareCullInfoV2::default()
        };
        {
            let reason = output.gpu_cull.reason.as_bytes();
            let length = reason.len().min(cull_info_v2.reason.len() - 1);
            cull_info_v2.reason[..length].copy_from_slice(&reason[..length]);
        }
        let events = Box::new(FfiEvents {
            store: output.store,
            summary: output.summary,
            pool: FlarePoolCaps {
                budget_mb: output.gpu_cull.vram_budget_mb,
                worklist_cap: output.gpu_cull.worklist_cap,
                out_cap: output.gpu_cull.out_cap,
            },
            face_mode: output.face_mode,
            context,
            face_severity: output.face_severity,
            face_severity_skipped: output.face_severity_skipped,
            timing: solve_timing,
            cull: cull_info,
            cull_v2: cull_info_v2,
            diagnostics: output.diagnostics,
        });
        unsafe {
            *out_candidates = Box::into_raw(candidates).cast::<c_void>();
            *out_events = Box::into_raw(events).cast::<c_void>();
            *out_stats = stats;
        }
        Ok(())
    })
}

/// 1 = the handle is an O(D) summary (no raw minute rows).
/// 1.6.0: the VRAM budget and stream pools the GPU cull actually allocated.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlarePoolCaps {
    pub budget_mb: u32,
    pub worklist_cap: u32,
    pub out_cap: u32,
}

#[no_mangle]
pub extern "C" fn flare_events_pool_caps(
    handle: *const c_void,
    out: *mut FlarePoolCaps,
) -> i32 {
    status(|| {
        if handle.is_null() || out.is_null() {
            return Err("event handle or output pointer is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out = events.pool;
        }
        Ok(())
    })
}

/// 1.6.2: 0 off, 1 per-detector map, 2 face-only aggregate.
#[no_mangle]
pub extern "C" fn flare_events_face_mode(handle: *const c_void) -> u8 {
    if handle.is_null() {
        return 0;
    }
    let events = unsafe { &*handle.cast::<FfiEvents>() };
    events.face_mode
}

/// 1.6.2: global face-map memory budget in MB (0 restores the 128 MB default).
/// 1 MB == 1 M cells. The C# front end calls this before a solve.
#[no_mangle]
pub extern "C" fn flare_set_face_map_budget_mb(budget_mb: u32) -> i32 {
    flare_pipeline::set_face_map_budget_mb(budget_mb);
    0
}

/// 1.7.0: paint every face touched by the solar-disk image of each event,
/// instead of only the hit triangle's face. Off by default.
#[no_mangle]
pub extern "C" fn flare_set_disk_integration(enabled: u32) -> i32 {
    DISK_INTEGRATION.store(enabled != 0, std::sync::atomic::Ordering::Relaxed);
    0
}

/// 1.9.0: fine-facet conservation switch. `mode`: 0 legacy, 1 auto, 2 always.
/// `omega_ratio` defaults to 4.0 and must be finite and positive.
#[no_mangle]
pub extern "C" fn flare_set_fine_facet_mode(mode: u32, omega_ratio: f64) -> i32 {
    status(|| {
        if mode > 2 {
            return Err(format!("fine_facet_mode {mode} is not supported (0..2)"));
        }
        if !omega_ratio.is_finite() || omega_ratio <= 0.0 {
            return Err("fine_facet_omega_ratio must be finite and positive".into());
        }
        FINE_FACET_MODE.store(mode, std::sync::atomic::Ordering::Relaxed);
        FINE_FACET_RATIO_BITS.store(
            omega_ratio.to_bits(), std::sync::atomic::Ordering::Relaxed);
        Ok(())
    })
}

/// 1.12.1 additive observability: bitmask of FlareSolveStats fields that were
/// actually collected for this solve. The struct layout and ABI stay at 4.
#[no_mangle]
pub extern "C" fn flare_events_stats_availability_v1(
    handle: *const c_void,
    out_mask: *mut u32,
) -> i32 {
    status(|| {
        if handle.is_null() || out_mask.is_null() {
            return Err("event handle or stats availability output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_mask = events.context.stats_availability;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_events_is_summary_only(handle: *const c_void) -> u8 {
    if handle.is_null() {
        return 0;
    }
    let events = unsafe { &*handle.cast::<FfiEvents>() };
    u8::from(events.summary.is_some())
}

// 1.9.0 exposes the fine-facet mode switch above, but no experimental
// per-group diagnostic count export.

#[no_mangle]
pub extern "C" fn flare_candidate_count(
    handle: *const c_void,
    out_count: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_count.is_null() {
            return Err("candidate handle or out_count is null".into());
        }
        let candidates = unsafe { &*handle.cast::<FfiCandidates>() };
        unsafe {
            *out_count = candidates.columns.len() as u64;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_candidate_retained(
    handle: *const c_void,
    out_retained: *mut u32,
) -> i32 {
    status(|| {
        if handle.is_null() || out_retained.is_null() {
            return Err("candidate handle or out_retained is null".into());
        }
        let candidates = unsafe { &*handle.cast::<FfiCandidates>() };
        unsafe {
            *out_retained = u32::from(candidates.retained);
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_candidate_release(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(handle.cast::<FfiCandidates>()));
    }
}

#[no_mangle]
pub extern "C" fn flare_event_count(
    handle: *const c_void,
    out_count: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_count.is_null() {
            return Err("event handle or out_count is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_count = events.store.events.len() as u64;
        }
        Ok(())
    })
}

/// 1.4.1 Step 0: target-build / ingest / accept seconds for this solve.
///
/// This is an additive symbol; `FlareSolveStats` and the ABI version are
/// unchanged, so older front-ends keep working.
#[no_mangle]
pub extern "C" fn flare_events_timing(
    handle: *const c_void,
    out_timing: *mut FlareSolveTimingDetail,
) -> i32 {
    status(|| {
        if handle.is_null() || out_timing.is_null() {
            return Err("event handle or timing output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_timing = events.timing;
        }
        Ok(())
    })
}

/// 1.5.0: which cull track ran, its stage timings and the fallback reason.
///
/// Additive symbol; `FlareSolveStats` and the ABI version are unchanged.
#[no_mangle]
pub extern "C" fn flare_events_cull_info(
    handle: *const c_void,
    out_info: *mut FlareCullInfo,
) -> i32 {
    status(|| {
        if handle.is_null() || out_info.is_null() {
            return Err("event handle or cull info output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_info = events.cull;
        }
        Ok(())
    })
}

/// 1.12.5 additive: GPU stage timestamps, actual Stage 2 trace/ray counts,
/// attempt totals and Scheme C2 diagnostics.
#[no_mangle]
pub extern "C" fn flare_events_cull_info_v2(
    handle: *const c_void,
    out_info: *mut FlareCullInfoV2,
) -> i32 {
    status(|| {
        if handle.is_null() || out_info.is_null() {
            return Err("event handle or cull info v2 output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_info = events.cull_v2;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_event_info(
    handle: *const c_void,
    out_detectors: *mut u32,
    out_times: *mut u32,
    out_time_step_minutes: *mut f64,
) -> i32 {
    status(|| {
        if handle.is_null() {
            return Err("event handle is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            if !out_detectors.is_null() {
                *out_detectors = events.store.detector_count;
            }
            if !out_times.is_null() {
                *out_times = events.store.time_count;
            }
            if !out_time_step_minutes.is_null() {
                *out_time_step_minutes = events.store.time_step_minutes;
            }
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_event_release(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(handle.cast::<FfiEvents>()));
    }
}

/// Resident bytes of the event store (rows + both counting-sort indexes).
#[no_mangle]
pub extern "C" fn flare_event_memory_bytes(
    handle: *const c_void,
    out_bytes: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_bytes.is_null() {
            return Err("event handle or out_bytes is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        unsafe {
            *out_bytes = (events.store.memory_bytes()
                + events.face_severity.len()
                + events.summary.as_ref().map_or(0, |summary| summary.memory_bytes()))
                as u64;
        }
        Ok(())
    })
}

/// Resident bytes of the retained candidate columns.
#[no_mangle]
pub extern "C" fn flare_candidate_memory_bytes(
    handle: *const c_void,
    out_bytes: *mut u64,
) -> i32 {
    status(|| {
        if handle.is_null() || out_bytes.is_null() {
            return Err("candidate handle or out_bytes is null".into());
        }
        let candidates = unsafe { &*handle.cast::<FfiCandidates>() };
        unsafe {
            *out_bytes = candidates.columns.memory_bytes() as u64;
        }
        Ok(())
    })
}

/// One active minute of one detector (A battery).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareMinuteRow {
    pub time: u32,
    pub count: u32,
    pub max_b: f32,
    pub severity: u32,
    pub theta: f32,
}

/// Per-minute series for one detector; `dense = 0` skips minutes without
/// events. Two stage: `out = NULL` reports the row count.
#[no_mangle]
pub extern "C" fn flare_minute_series(
    events: *const c_void,
    catalog: *const c_void,
    detector: u32,
    dense: u32,
    out: *mut FlareMinuteRow,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || out_count.is_null() {
            return Err("event handle or out_count is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("Minute Series");
        }
        if catalog.is_null() {
            return Err("catalog handle is null".into());
        }
        let store = &events.store;
        let detector_count = store.detector_count;
        if detector >= detector_count {
            return Err(format!(
                "detector {detector} is outside {detector_count} detectors"));
        }
        let columns = &store.events;
        let mut rows: Vec<FlareMinuteRow> = Vec::new();
        for time in 0..store.time_count {
            let mut count = 0u32;
            let mut best: Option<u32> = None;
            for &id in store.events_at_time(time) {
                if columns.detector_index[id as usize] != detector {
                    continue;
                }
                count += 1;
                let slot = id as usize;
                let replace = match best {
                    None => true,
                    Some(current) => {
                        let current = current as usize;
                        columns.severity[slot] > columns.severity[current]
                            || (columns.severity[slot] == columns.severity[current]
                                && (columns.luminance[slot] > columns.luminance[current]
                                    || (columns.luminance[slot] == columns.luminance[current]
                                        && slot < current)))
                    }
                };
                if replace {
                    best = Some(id);
                }
            }
            if count == 0 && dense == 0 {
                continue;
            }
            let row = match best {
                Some(id) => {
                    let slot = id as usize;
                    FlareMinuteRow {
                        time,
                        count,
                        max_b: columns.luminance[slot],
                        severity: u32::from(columns.severity[slot]),
                        theta: columns.theta[slot],
                    }
                }
                None => FlareMinuteRow { time, ..FlareMinuteRow::default() },
            };
            rows.push(row);
        }
        unsafe {
            *out_count = rows.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if rows.len() > capacity {
            return Err(format!(
                "minute buffer holds {capacity} rows, {} required", rows.len()));
        }
        for (index, row) in rows.iter().enumerate() {
            unsafe {
                *out.add(index) = *row;
            }
        }
        Ok(())
    })
}

/// One per-minute window-standard row (1.12.4 supplement). `value` carries
/// the S4 per-minute veiling luminance (cd/m2); S1-S3 leave it 0.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareMinuteStandardRow {
    pub time: u32,
    pub code: u32,
    pub flags: u32,
    pub reserved: u32,
    pub value: f64,
}

/// Per-minute S1/S2/S3/S4 Window standard series for one detector.
/// `standard`: 1 = S1 Window, 2 = S2 Window, 3 = S3 Window, 4 = S4 Window.
/// `params`/`model` are required for standard 4; `scene` is required only when
/// `params.exempt_direct_sun` is set. Read-time only; never changes solve data.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_minute_standard_series(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector: u32,
    standard: u32,
    params: *const FlareDisabilityParams,
    model: u32,
    out: *mut FlareMinuteStandardRow,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || out_count.is_null() {
            return Err("event handle, catalog or out_count is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("Minute Standard Series");
        }
        if detector >= events.store.detector_count {
            return Err(format!(
                "detector {detector} is outside {} detectors",
                events.store.detector_count
            ));
        }
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let mut rows: Vec<FlareMinuteStandardRow> = Vec::new();
        match standard {
            1..=3 => {
                let core_rows = flare_core::window_minute_series(
                    &events.store, catalog, detector, standard as u8,
                )
                .map_err(|error| error.to_string())?;
                rows.extend(core_rows.into_iter().map(|row| FlareMinuteStandardRow {
                    time: row.time,
                    code: row.code,
                    flags: row.flags,
                    reserved: 0,
                    value: row.value,
                }));
            }
            4 => {
                if params.is_null() {
                    return Err("standard 4 requires FlareDisabilityParams".into());
                }
                let values = unsafe { *params };
                let params = DisabilityParams {
                    age: values.age,
                    pigmentation_p: values.pigmentation_p,
                    lv_threshold: values.lv_threshold,
                    adaptation_lb: values.adaptation_lb,
                    exempt_direct_sun: values.exempt_direct_sun != 0,
                };
                params.validate().map_err(|error| error.to_string())?;
                let raw_rows = flare_core::s4_minute_raw_series(
                    &events.store,
                    catalog,
                    detector,
                    &params,
                    model,
                    events.context.rough.as_ref(),
                )
                .map_err(|error| error.to_string())?;
                let mut exempt_times = std::collections::HashSet::<u32>::new();
                if params.exempt_direct_sun {
                    if scene.is_null() {
                        return Err(
                            "scene is required when exempt_direct_sun is set".into(),
                        );
                    }
                    let exceedances: Vec<flare_core::Exceedance> = raw_rows
                        .iter()
                        .filter(|row| row.raw_exceeded)
                        .map(|row| flare_core::Exceedance {
                            detector,
                            time: row.time,
                            veiling: row.veiling,
                        })
                        .collect();
                    if !exceedances.is_empty() {
                        let fake = flare_core::DisabilityScan {
                            detectors: Vec::new(),
                            exceedances,
                            catalog_minutes: 0.0,
                            coverage: Vec::new(),
                        };
                        let candidates = flare_core::shadow_candidates_model(
                            &fake, catalog, &events.context.eyes, &params, model,
                        );
                        if !candidates.is_empty() {
                            let positions: Vec<[f64; 3]> = events
                                .context
                                .detectors
                                .iter()
                                .map(|entry| entry.0)
                                .collect();
                            let scene = unsafe { &*scene.cast::<FfiScene>() };
                            let visible = flare_pipeline::sun_visibility(
                                &scene.backend,
                                &scene.handle,
                                catalog,
                                &positions,
                                &candidates,
                                events.context.trace,
                            )
                            .map_err(|error| error.to_string())?;
                            for (candidate, is_visible) in
                                candidates.iter().zip(visible.iter())
                            {
                                if *is_visible {
                                    exempt_times.insert(candidate.time);
                                }
                            }
                        }
                    }
                }
                rows.extend(raw_rows.into_iter().map(|row| {
                    let (code, flags) = if row.raw_exceeded {
                        if exempt_times.contains(&row.time) {
                            (
                                3,
                                flare_core::MINUTE_FLAG_RAW_EXCEEDED
                                    | flare_core::MINUTE_FLAG_EXEMPTED,
                            )
                        } else {
                            (2, flare_core::MINUTE_FLAG_RAW_EXCEEDED)
                        }
                    } else {
                        (1, 0)
                    };
                    FlareMinuteStandardRow {
                        time: row.time,
                        code,
                        flags,
                        reserved: 0,
                        value: row.veiling,
                    }
                }));
            }
            other => {
                return Err(format!(
                    "minute standard {other} is not supported (1=S1, 2=S2, 3=S3, 4=S4 Window)"
                ));
            }
        }
        rows.sort_unstable_by_key(|row| row.time);
        unsafe {
            *out_count = rows.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if rows.len() > capacity {
            return Err(format!(
                "minute-standard buffer holds {capacity} rows, {} required",
                rows.len()
            ));
        }
        for (index, row) in rows.iter().enumerate() {
            unsafe {
                *out.add(index) = *row;
            }
        }
        Ok(())
    })
}

/// One original face (or triangle) with its peak reflected luminance (B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareFaceValue {
    pub face: u32,
    pub max_b: f32,
}

/// Face luminance for one detector at one catalog instant (B battery).
/// `per_triangle = 0` reports original faces, 1 reports triangle ids.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_face_luminance(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector: u32,
    time_index: u32,
    per_triangle: u32,
    out: *mut FlareFaceValue,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || scene.is_null()
            || out_count.is_null()
        {
            return Err("event, catalog, scene or out_count is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("Face Luminance");
        }
        let catalog = &unsafe { &*catalog.cast::<FfiCatalog>() }.catalog;
        let scene_ref = unsafe { &*scene.cast::<FfiScene>() };
        let context = &events.context;
        let detector_count = events.store.detector_count;
        if detector >= detector_count {
            return Err(format!(
                "detector {detector} is outside {detector_count} detectors"));
        }
        if time_index as usize >= catalog.samples.len() {
            return Err(format!(
                "time_index {time_index} is outside {} catalog samples",
                catalog.samples.len()));
        }
        let sun = catalog.samples[time_index as usize].direction;
        let illuminance = catalog.samples[time_index as usize].illuminance;
        let (origin, axis) = context.detectors[detector as usize];
        let paths = scene_ref
            .handle
            .with_scene(|data| {
                trace_detector_time_paths(
                    &scene_ref.backend,
                    &scene_ref.handle,
                    data,
                    origin,
                    axis,
                    &context.groups,
                    &context.sequences,
                    &context.triangle_groups,
                    sun,
                    context.trace,
                    context.solar_disk,
                    false,
                )
            })
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let mut best: std::collections::HashMap<u32, f32> =
            std::collections::HashMap::new();
        for path in &paths.paths {
            let Some(&triangle) = path.hit_triangles.first() else {
                continue;
            };
            let face = if per_triangle != 0 {
                triangle
            } else {
                context.triangle_faces[triangle as usize]
            };
            let value = (path.throughput * illuminance
                / std::f64::consts::PI) as f32;
            best.entry(face)
                .and_modify(|current| {
                    if value > *current {
                        *current = value;
                    }
                })
                .or_insert(value);
        }
        // 1.0.0 rough faces: visibility (detector -> centroid), sun shadow
        // (centroid -> sun) and the same-side test, then the CPU 19-point
        // kernel for the surface luminance (10_03 §3.1).
        if !context.rough_triangles.is_empty() {
            if let Some((position, _axis)) = context.detectors.get(detector as usize) {
                let sample = &catalog.samples[time_index as usize];
                let sun = sample.direction;
                let dni_lux = sample.illuminance;
                if dni_lux > 0.0 && sample.dni_w_m2 > 0.0 {
                    let epsilon = scene_ref
                        .handle
                        .with_scene(|data| f64::from(data.epsilon))
                        .map_err(|error| error.to_string())?;
                    let surface = block_on_rough_faces(
                        scene_ref,
                        context,
                        detector,
                        *position,
                        sun,
                        dni_lux,
                        epsilon,
                        per_triangle != 0,
                    )?;
                    for (face, value) in surface {
                        best.entry(face)
                            .and_modify(|current| {
                                if value > *current {
                                    *current = value;
                                }
                            })
                            .or_insert(value);
                    }
                }
            }
        }
        let mut rows: Vec<FlareFaceValue> = best
            .into_iter()
            .map(|(face, max_b)| FlareFaceValue { face, max_b })
            .collect();
        rows.sort_unstable_by_key(|row| row.face);
        unsafe {
            *out_count = rows.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if rows.len() > capacity {
            return Err(format!(
                "face buffer holds {capacity} rows, {} required", rows.len()));
        }
        for (index, row) in rows.iter().enumerate() {
            unsafe {
                *out.add(index) = *row;
            }
        }
        Ok(())
    })
}


/// Rough-face surface luminance for one detector at one instant.
///
/// Three gates before the kernel: the detector must see the triangle centroid,
/// the centroid must see the sun, and the sun must be on the viewer's side
/// (opaque panel, no light through). It shares the shader's geometry rules so
/// the B battery and the GGX track cannot disagree.
fn block_on_rough_faces(
    scene_ref: &FfiScene,
    context: &SolveContext,
    detector: u32,
    position: [f64; 3],
    sun: [f64; 3],
    dni_lux: f64,
    epsilon: f64,
    per_triangle: bool,
) -> Result<std::collections::HashMap<u32, f32>, String> {
    let triangles = &context.rough_triangles;
    let mut visible = vec![false; triangles.len()];
    let mut lit = vec![false; triangles.len()];
    if triangles.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let trace = TraceOptions {
        max_bounces: 0,
        ..context.trace
    };
    // The detector -> centroid gates only depend on the scene and the detector
    // position, so the first query of a detector caches them and later instants
    // of the same detector only re-trace the sun-shadow family.
    let cached = context
        .rough_visibility
        .lock()
        .ok()
        .and_then(|cache| cache.get(detector as usize).and_then(|slot| slot.clone()))
        .filter(|flags| flags.len() == triangles.len());
    if let Some(flags) = &cached {
        visible.copy_from_slice(flags);
    }
    // One GPU submission carries both ray families: the visibility rays keep
    // their triangle index as ray_id, the shadow rays are offset by
    // `triangles.len()`. This halves the round trips (buffer allocation +
    // submit + readback) of a single-instant battery-B query.
    let shadow_base = triangles.len() as u32;
    let mut rays = Vec::with_capacity(triangles.len() * 2);
    // Visibility: detector -> centroid, a hit closer than the centroid blocks.
    if cached.is_none() {
        for (index, triangle) in triangles.iter().enumerate() {
            let centroid = [
                f64::from(triangle.centroid_area[0]),
                f64::from(triangle.centroid_area[1]),
                f64::from(triangle.centroid_area[2]),
            ];
            let delta = [
                centroid[0] - position[0],
                centroid[1] - position[1],
                centroid[2] - position[2],
            ];
            let distance = (delta[0] * delta[0] + delta[1] * delta[1]
                + delta[2] * delta[2]).sqrt();
            if distance <= epsilon * 2.0 {
                continue;
            }
            rays.push(TargetRay {
                origin: Vec3::new(
                    (position[0] + delta[0] / distance * epsilon) as f32,
                    (position[1] + delta[1] / distance * epsilon) as f32,
                    (position[2] + delta[2] / distance * epsilon) as f32,
                ),
                direction: Vec3::new(
                    (delta[0] / distance) as f32,
                    (delta[1] / distance) as f32,
                    (delta[2] / distance) as f32,
                ),
                ray_id: index as u32,
                detector_index: 0,
            });
        }
    }
    // Sun shadow: centroid -> sun from the sun-facing side. Whether the
    // detector sees the triangle is decided afterwards by the visibility
    // record, so both families can share one submission.
    let mut shadow_index = Vec::new();
    for (index, triangle) in triangles.iter().enumerate() {
        let normal = [
            f64::from(triangle.normal[0]),
            f64::from(triangle.normal[1]),
            f64::from(triangle.normal[2]),
        ];
        let alignment = normal[0] * sun[0] + normal[1] * sun[1] + normal[2] * sun[2];
        if alignment.abs() <= 1.0e-4 {
            continue;
        }
        let facing = if alignment >= 0.0 { normal } else { [-normal[0], -normal[1], -normal[2]] };
        let centroid = [
            f64::from(triangle.centroid_area[0]),
            f64::from(triangle.centroid_area[1]),
            f64::from(triangle.centroid_area[2]),
        ];
        let offset = epsilon.max(1.0e-3);
        rays.push(TargetRay {
            origin: Vec3::new(
                (centroid[0] + facing[0] * offset) as f32,
                (centroid[1] + facing[1] * offset) as f32,
                (centroid[2] + facing[2] * offset) as f32,
            ),
            direction: Vec3::new(sun[0] as f32, sun[1] as f32, sun[2] as f32),
            ray_id: shadow_base + shadow_index.len() as u32,
            detector_index: 0,
        });
        shadow_index.push(index);
    }
    let meta = vec![0_u32; rays.len() * 2];
    let output = scene_ref.backend.trace_targets(
        &scene_ref.handle,
        &rays,
        &meta,
        &[],
        &[],
        false,
        trace,
        &std::sync::atomic::AtomicBool::new(false),
        &|_| {},
        false,
    )
    .map_err(|error| error.to_string())?;
    for record in &output.records {
        let ray_id = record.ray_id as usize;
        if ray_id < triangles.len() {
            let triangle = &triangles[ray_id];
            let centroid = [
                f64::from(triangle.centroid_area[0]),
                f64::from(triangle.centroid_area[1]),
                f64::from(triangle.centroid_area[2]),
            ];
            let delta = [
                centroid[0] - position[0],
                centroid[1] - position[1],
                centroid[2] - position[2],
            ];
            let distance = (delta[0] * delta[0] + delta[1] * delta[1]
                + delta[2] * delta[2]).sqrt();
            let first = record
                .visible_distance
                .map_or(f64::INFINITY, f64::from);
            visible[ray_id] = first > distance - epsilon * 2.0;
        } else {
            let index = shadow_index[ray_id - triangles.len()];
            lit[index] = record.valid_escape() && record.hit_faces.is_empty();
        }
    }
    if cached.is_none() {
        let flags = std::sync::Arc::new(visible.clone());
        if let Ok(mut cache) = context.rough_visibility.lock() {
            if let Some(slot) = cache.get_mut(detector as usize) {
                *slot = Some(flags);
            }
        }
    }
    let disk = flare_core::solar_disk_solid_angle(context.solar_disk).sqrt()
        * 0.0
        + context.solar_disk.to_radians();
    let mut surface: std::collections::HashMap<u32, f32> = std::collections::HashMap::new();
    for (index, triangle) in triangles.iter().enumerate() {
        if !visible[index] || !lit[index] {
            continue;
        }
        let centroid = [
            f64::from(triangle.centroid_area[0]),
            f64::from(triangle.centroid_area[1]),
            f64::from(triangle.centroid_area[2]),
        ];
        let delta = [
            centroid[0] - position[0],
            centroid[1] - position[1],
            centroid[2] - position[2],
        ];
        let distance = (delta[0] * delta[0] + delta[1] * delta[1]
            + delta[2] * delta[2]).sqrt();
        if distance <= epsilon * 2.0 {
            continue;
        }
        let v = [delta[0] / distance, delta[1] / distance, delta[2] / distance];
        let normal = [
            f64::from(triangle.normal[0]),
            f64::from(triangle.normal[1]),
            f64::from(triangle.normal[2]),
        ];
        let facing = normal[0] * v[0] + normal[1] * v[1] + normal[2] * v[2];
        if facing.abs() <= 1.0e-6 {
            continue;
        }
        // The side facing the viewer has dot(normal, v) < 0 (shader rule).
        let n = if facing < 0.0 { normal } else { [-normal[0], -normal[1], -normal[2]] };
        let cosine_s = n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2];
        if cosine_s <= 1.0e-6 {
            continue;
        }
        let t = [
            f64::from(triangle.tangent[0]),
            f64::from(triangle.tangent[1]),
            f64::from(triangle.tangent[2]),
        ];
        let sign = if facing < 0.0 { 1.0 } else { -1.0 };
        let b = [
            f64::from(triangle.bitangent[0]) * sign,
            f64::from(triangle.bitangent[1]) * sign,
            f64::from(triangle.bitangent[2]) * sign,
        ];
        let Some(params) = context.rough_materials.get(triangle.material as usize) else {
            continue;
        };
        let Some(material) = flare_core::RoughMaterial::anisotropic(
            f64::from(params.params0[0]),
            f64::from(params.params0[1]),
            f64::from(params.params0[2]),
            0.0,
            f64::from(params.params0[3]),
        )
        .ok()
        else {
            continue;
        };
        // 1.0.1 OPT-1: the same 1/7/19 sample count as the GPU kernel.
        let f_bar = flare_core::adaptive_mean_brdf(
            [-v[0], -v[1], -v[2]], sun, n, t, b, &material, disk);
        let luminance = f_bar * dni_lux;
        if !(luminance > 0.0) {
            continue;
        }
        let face = if per_triangle { triangle.triangle } else { triangle.face };
        surface
            .entry(face)
            .and_modify(|current| {
                if luminance as f32 > *current {
                    *current = luminance as f32;
                }
            })
            .or_insert(luminance as f32);
    }
    Ok(surface)
}

/// One reflected path of a detector/time query (1.7.0): the hit points from
/// the detector to the last reflecting face, the first hit triangle, the
/// cumulative throughput and the detector-to-first-hit distance. `points` is
/// filled up to `point_count` (<= 4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareFacePath {
    pub triangle: u32,
    pub point_count: u32,
    pub throughput: f32,
    pub distance: f32,
    pub points: [[f32; 3]; 4],
}

/// 1.7.0: full reflected paths of one detector at one catalog instant. The
/// Face Luminance battery uses it for the disk-integrated per-vertex map and
/// for the sun-tracking ray preview. Pass `out = NULL` for the count.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_face_paths(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector: u32,
    time_index: u32,
    out: *mut FlareFacePath,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || scene.is_null()
            || out_count.is_null()
        {
            return Err("event, catalog, scene or out_count is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("Face Paths");
        }
        let catalog = &unsafe { &*catalog.cast::<FfiCatalog>() }.catalog;
        let scene_ref = unsafe { &*scene.cast::<FfiScene>() };
        let context = &events.context;
        if detector as usize >= context.detectors.len() {
            return Err(format!(
                "detector {detector} is outside {} detectors",
                context.detectors.len()));
        }
        if time_index as usize >= catalog.samples.len() {
            return Err(format!(
                "time_index {time_index} is outside {} catalog samples",
                catalog.samples.len()));
        }
        let sun = catalog.samples[time_index as usize].direction;
        let (origin, axis) = context.detectors[detector as usize];
        let paths = scene_ref
            .handle
            .with_scene(|data| {
                trace_detector_time_paths(
                    &scene_ref.backend,
                    &scene_ref.handle,
                    data,
                    origin,
                    axis,
                    &context.groups,
                    &context.sequences,
                    &context.triangle_groups,
                    sun,
                    context.trace,
                    context.solar_disk,
                    true,
                )
            })
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        unsafe {
            *out_count = paths.paths.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if paths.paths.len() > capacity {
            return Err(format!(
                "path buffer holds {capacity} rows, {} required",
                paths.paths.len()));
        }
        for (index, path) in paths.paths.iter().enumerate() {
            let mut entry = FlareFacePath {
                triangle: path.hit_triangles.first().copied().unwrap_or(u32::MAX),
                point_count: 0,
                throughput: path.throughput as f32,
                distance: path.distance as f32,
                points: [[0.0; 3]; 4],
            };
            entry.point_count = path.points.len().min(entry.points.len()) as u32;
            for (slot, point) in path.points.iter().take(entry.points.len()).enumerate() {
                entry.points[slot] = [
                    point[0] as f32, point[1] as f32, point[2] as f32,
                ];
            }
            unsafe {
                *out.add(index) = entry;
            }
        }
        Ok(())
    })
}

/// Dense per-original-face worst severity from the solve-time acceptance
/// (C battery): 0 none, 1 acceptable, 2 slight, 3 strong.
/// `detector = u32::MAX` takes the worst over every detector; `mode` 0 keeps
/// every code, 1 keeps slight+strong, 2 keeps strong only.
#[no_mangle]
pub extern "C" fn flare_face_severity(
    events: *const c_void,
    detector: u32,
    mode: u32,
    out: *mut u8,
    capacity: usize,
    out_faces: *mut usize,
    out_face_count: *mut u32,
) -> i32 {
    status(|| {
        if events.is_null() || out_faces.is_null() || out_face_count.is_null() {
            return Err("event handle or output pointer is null".into());
        }
        if mode > 2 {
            return Err("mode must be 0 (all), 1 (slight+strong) or 2 (strong)".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let context = &events.context;
        let face_count = context.face_count;
        let detector_count = events.store.detector_count as usize;
        unsafe {
            *out_face_count = face_count as u32;
        }
        let aggregate = events.face_mode == 2;
        if events.face_severity_skipped {
            return Err(
                "face severity is incomplete for this store (rough or specular face map \
                 exceeded its budget); no partial map is returned"
                    .into(),
            );
        }
        let expected = if aggregate { face_count } else { detector_count * face_count };
        if events.face_severity.len() != expected {
            return Err(
                "face severity is unavailable for this store (streamed rebuild or \
                 oversized face map); run the Solver for face colours"
                    .into(),
            );
        }
        if aggregate && detector != u32::MAX {
            return Err(
                "per-detector face colours are unavailable at this scene scale \
                 (D x faces exceeds the face-map budget); use detector_ = -1 for the \
                 all-detector map or raise face_map_budget_mb_"
                    .into(),
            );
        }
        let keep = |code: u8| match mode {
            0 => code > 0,
            1 => code >= 2,
            _ => code >= 3,
        };
        let mut dense = vec![0_u8; face_count];
        if detector == u32::MAX || aggregate {
            for (slot, value) in events.face_severity.iter().enumerate() {
                let face = if aggregate { slot } else { slot % face_count.max(1) };
                if keep(*value) && *value > dense[face] {
                    dense[face] = *value;
                }
            }
        } else {
            if detector as usize >= detector_count {
                return Err(format!(
                    "detector {detector} is outside {detector_count} detectors"));
            }
            let start = detector as usize * face_count;
            for face in 0..face_count {
                let value = events.face_severity[start + face];
                if keep(value) {
                    dense[face] = value;
                }
            }
        }
        let contributing = dense.iter().filter(|value| **value > 0).count();
        unsafe {
            *out_faces = contributing;
        }
        if out.is_null() {
            return Ok(());
        }
        if capacity < face_count {
            return Err(format!(
                "face buffer holds {capacity} bytes, {face_count} required"));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(dense.as_ptr(), out, face_count);
        }
        Ok(())
    })
}

/// One detail row with its hit faces and (for preview rows) hit points.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareDetailPathRow {
    pub time: u32,
    pub sequence: u32,
    pub severity: u32,
    pub luminance: f32,
    pub theta: f32,
    pub distance: f32,
    pub face_offset: u32,
    pub face_count: u32,
    pub point_offset: u32,
    pub point_count: u32,
}

/// HOY detail paths: the same top rows as `flare_event_details`, re-traced on
/// the host so faces, visible distances and preview points are available.
/// Two stage on all three outputs (`rows`, `out_face_total`, `out_point_total`).
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn flare_event_detail_paths(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector: u32,
    hoys: *const f64,
    hoy_count: usize,
    top_n: usize,
    preview_limit: usize,
    rows: *mut FlareDetailPathRow,
    row_capacity: usize,
    faces: *mut u32,
    face_capacity: usize,
    points: *mut f64,
    point_capacity: usize,
    out_rows: *mut usize,
    out_face_total: *mut usize,
    out_point_total: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || scene.is_null()
            || out_rows.is_null() || out_face_total.is_null()
            || out_point_total.is_null()
        {
            return Err("event, catalog, scene or output pointer is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("event detail paths");
        }
        let catalog = &unsafe { &*catalog.cast::<FfiCatalog>() }.catalog;
        let scene_ref = unsafe { &*scene.cast::<FfiScene>() };
        let context = &events.context;
        let detector_count = events.store.detector_count;
        if detector >= detector_count {
            return Err(format!(
                "detector {detector} is outside {detector_count} detectors"));
        }
        let hoys = read_f64_array(hoys, hoy_count, "hoys")?;
        let native = flare_core::event_details(
            &events.store, catalog, detector, &hoys, top_n,
        )
        .map_err(|error| error.to_string())?;
        let (origin, axis) = context.detectors[detector as usize];
        // The store's theta comes from flare_core::candidate_fields, which
        // normalizes both vectors; the raw eye is not a unit vector.
        let raw_eye = context.eyes[detector as usize];
        let eye_length = (raw_eye[0] * raw_eye[0] + raw_eye[1] * raw_eye[1]
            + raw_eye[2] * raw_eye[2])
            .sqrt();
        let eye = if eye_length > 0.0 && eye_length.is_finite() {
            [raw_eye[0] / eye_length, raw_eye[1] / eye_length,
             raw_eye[2] / eye_length]
        } else {
            raw_eye
        };
        struct Candidate {
            time: u32,
            ray_id: u32,
            sequence_index: u32,
            luminance: f64,
            theta: f64,
            path: flare_pipeline::DetailPath,
        }
        impl Clone for Candidate {
            fn clone(&self) -> Self {
                Self {
                    time: self.time,
                    ray_id: self.ray_id,
                    sequence_index: self.sequence_index,
                    luminance: self.luminance,
                    theta: self.theta,
                    path: self.path.clone(),
                }
            }
        }
        struct Selected {
            severity: u32,
            time: u32,
            ray_id: u32,
            candidate: Candidate,
        }
        let mut selected: Vec<Selected> = Vec::new();
        let mut by_time: std::collections::BTreeMap<u32, Vec<&flare_core::DetailEvent>> =
            std::collections::BTreeMap::new();
        for row in &native {
            by_time.entry(row.time_index).or_default().push(row);
        }
        for (time, time_rows) in &by_time {
            let sun = catalog.samples[*time as usize].direction;
            let illuminance = catalog.samples[*time as usize].illuminance;
            let trace = scene_ref
                .handle
                .with_scene(|data| {
                    trace_detector_time_paths(
                        &scene_ref.backend,
                        &scene_ref.handle,
                        data,
                        origin,
                        axis,
                        &context.groups,
                        &context.sequences,
                        &context.triangle_groups,
                        sun,
                        context.trace,
                        context.solar_disk,
                        true,
                    )
                })
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
            let mut candidates: Vec<Candidate> = Vec::new();
            for path in trace.paths {
                let luminance = path.throughput * illuminance
                    / std::f64::consts::PI;
                let cosine = (path.direction[0] * eye[0]
                    + path.direction[1] * eye[1]
                    + path.direction[2] * eye[2]).clamp(-1.0, 1.0);
                candidates.push(Candidate {
                    time: *time,
                    ray_id: candidates.len() as u32,
                    sequence_index: path.sequence_index,
                    luminance,
                    theta: cosine.acos().to_degrees(),
                    path,
                });
            }
            let mut used = vec![false; candidates.len()];
            for row in time_rows {
                let wanted = &context.sequences[row.sequence_index as usize];
                let mut best: Option<((f64, f64), usize)> = None;
                for (index, candidate) in candidates.iter().enumerate() {
                    if used[index] {
                        continue;
                    }
                    if &context.sequences[candidate.sequence_index as usize] != wanted {
                        continue;
                    }
                    let score = (
                        (candidate.luminance - f64::from(row.luminance)).abs(),
                        (candidate.theta - f64::from(row.theta)).abs(),
                    );
                    if best.is_none_or(|(current, _)| score < current) {
                        best = Some((score, index));
                    }
                }
                let Some((_, index)) = best else {
                    continue;
                };
                used[index] = true;
                selected.push(Selected {
                    severity: u32::from(row.severity),
                    time: *time,
                    ray_id: candidates[index].ray_id,
                    candidate: candidates[index].clone(),
                });
            }
        }
        selected.sort_by(|first, second| {
            second.severity.cmp(&first.severity)
                .then_with(|| second.candidate.luminance
                    .total_cmp(&first.candidate.luminance))
                .then_with(|| first.time.cmp(&second.time))
                .then_with(|| first.ray_id.cmp(&second.ray_id))
        });
        selected.truncate(top_n);
        // Preview rows: the brightest `preview_limit` by (-illuminance, time,
        // first hit faces, ray id); Python's preview_selection order.
        let mut preview_order: Vec<usize> = (0..selected.len()).collect();
        preview_order.sort_by(|first, second| {
            let a = &selected[*first];
            let b = &selected[*second];
            b.candidate.luminance.total_cmp(&a.candidate.luminance)
                .then_with(|| a.time.cmp(&b.time))
                .then_with(|| a.candidate.path.hit_triangles
                    .cmp(&b.candidate.path.hit_triangles))
                .then_with(|| a.ray_id.cmp(&b.ray_id))
        });
        let mut preview = vec![false; selected.len()];
        for index in preview_order.into_iter().take(preview_limit) {
            preview[index] = true;
        }
        let mut face_values: Vec<u32> = Vec::new();
        let mut point_values: Vec<f64> = Vec::new();
        let mut encoded: Vec<FlareDetailPathRow> = Vec::new();
        for (index, row) in selected.iter().enumerate() {
            let face_offset = face_values.len() as u32;
            for triangle in &row.candidate.path.hit_triangles {
                let flat = *context
                    .triangle_faces
                    .get(*triangle as usize)
                    .unwrap_or(&0);
                let mesh = context
                    .face_offsets
                    .partition_point(|offset| *offset <= flat)
                    .saturating_sub(1);
                let base = context.face_offsets.get(mesh).copied().unwrap_or(0);
                face_values.push(mesh as u32);
                face_values.push(flat - base);
            }
            let point_offset = (point_values.len() / 3) as u32;
            let mut point_count = 0u32;
            if preview[index] && !row.candidate.path.points.is_empty() {
                for point in &row.candidate.path.points {
                    point_values.extend_from_slice(point);
                    point_count += 1;
                }
                let last = *row.candidate.path.points.last().expect("non-empty");
                for axis in 0..3 {
                    point_values.push(last[axis]
                        + row.candidate.path.escape[axis] * 1.0);
                }
                point_count += 1;
            }
            encoded.push(FlareDetailPathRow {
                time: row.time,
                sequence: row.candidate.sequence_index,
                severity: row.severity,
                luminance: row.candidate.luminance as f32,
                theta: row.candidate.theta as f32,
                distance: row.candidate.path.distance as f32,
                face_offset,
                face_count: (face_values.len() as u32 - face_offset) / 2,
                point_offset,
                point_count,
            });
        }
        unsafe {
            *out_rows = encoded.len();
            *out_face_total = face_values.len();
            *out_point_total = point_values.len();
        }
        if rows.is_null() {
            return Ok(());
        }
        if encoded.len() > row_capacity
            || face_values.len() > face_capacity
            || point_values.len() > point_capacity
        {
            return Err("detail path buffers are too small; query the sizes first".into());
        }
        for (index, row) in encoded.iter().enumerate() {
            unsafe {
                *rows.add(index) = *row;
            }
        }
        unsafe {
            std::ptr::copy_nonoverlapping(face_values.as_ptr(), faces, face_values.len());
            std::ptr::copy_nonoverlapping(point_values.as_ptr(), points, point_values.len());
        }
        Ok(())
    })
}

/// Face-offset table for mapping a flat face id back to (mesh, face). Derived
/// from `triangle_faces` order: a face id at or above an offset belongs to a
/// later mesh; the solve context keeps the offsets implicitly.


#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareDetailEvent {
    pub detector: u32,
    pub sequence: u32,
    pub time: u32,
    pub severity: u32,
    pub luminance: f32,
    pub theta: f32,
}

/// Top detail events for one detector at the requested HOYs. Two stage:
/// `out = NULL` writes the required row count to `out_count`.
#[no_mangle]
pub extern "C" fn flare_event_details(
    events: *const c_void,
    catalog: *const c_void,
    detector: u32,
    hoys: *const f64,
    hoy_count: usize,
    top_n: usize,
    out: *mut FlareDetailEvent,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || out_count.is_null() {
            return Err("event handle, catalog or out_count is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let hoys = read_f64_array(hoys, hoy_count, "hoys")?;
        let details = flare_core::event_details(
            &events.store, catalog, detector, &hoys, top_n,
        )
        .map_err(|error| error.to_string())?;
        unsafe {
            *out_count = details.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if details.len() > capacity {
            return Err(format!(
                "detail buffer holds {capacity} rows, {} required",
                details.len()
            ));
        }
        for (index, detail) in details.iter().enumerate() {
            unsafe {
                *out.add(index) = FlareDetailEvent {
                    detector: detail.detector_index,
                    sequence: detail.sequence_index,
                    time: detail.time_index,
                    severity: u32::from(detail.severity),
                    luminance: detail.luminance,
                    theta: detail.theta,
                };
            }
        }
        Ok(())
    })
}

/// Re-accept retained candidates for another solar disk (no trace).
#[no_mangle]
pub extern "C" fn flare_build_event_store(
    candidates: *const c_void,
    catalog: *const c_void,
    solar_disk_degrees: f64,
    out_handle: *mut *mut c_void,
) -> i32 {
    status(|| {
        if candidates.is_null() || catalog.is_null() || out_handle.is_null() {
            return Err("candidate handle, catalog or out_handle is null".into());
        }
        unsafe {
            *out_handle = ptr::null_mut();
        }
        let candidates = unsafe { &*candidates.cast::<FfiCandidates>() };
        if !candidates.retained {
            return Err(
                "candidates were streamed (retain_candidates=0); a new solar disk needs a trace"
                    .into(),
            );
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        if catalog_fingerprint(catalog) != candidates.catalog_fingerprint {
            return Err(
                "catalog content differs from the solve; Reaccept requires the original \
                 samples, location and time basis"
                    .into(),
            );
        }
        let events = accept_candidates(&candidates.columns, solar_disk_degrees)
            .map_err(|error| error.to_string())?;
        let store = EventStore::new(
            events,
            candidates.detector_count,
            candidates.time_count,
            candidates.time_step_minutes,
        )
        .map_err(|error| error.to_string())?;
        let accepted_total = store.events.len() as u64;
        let boxed = Box::new(FfiEvents {
            store,
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            context: Arc::clone(&candidates.context),
            // The disk changed, so the solve-time face severity no longer
            // matches the accepted events; a fresh solve rebuilds it.
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            // A re-accept reuses CPU candidates, so the cull track is CPU.
            cull: FlareCullInfo::default(),
            cull_v2: FlareCullInfoV2::default(),
            diagnostics: flare_pipeline::SolveDiagnostics {
                counters: flare_pipeline::SolveCoverageCounters {
                    disk_accepted: Some(accepted_total),
                    stored: Some(accepted_total),
                    summarized: Some(0),
                    ..flare_pipeline::SolveCoverageCounters::default()
                },
                adaptive: candidates.adaptive.clone(),
                ..flare_pipeline::SolveDiagnostics::default()
            },
        });
        unsafe {
            *out_handle = Box::into_raw(boxed).cast::<c_void>();
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 1.7.3 geometry metrics (read-only, full event stores only)

/// One detector's native 100% geometry aggregate. Floats are NaN when the
/// selected stride leaves no event; counts and `max_n_panels` are then 0.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlareDetectorGeomMetricsV1 {
    pub event_count: u64,
    pub two_bounce_event_count: u64,
    pub neg_elev_event_count: u64,
    pub min_dist_m: f64,
    pub mean_f_fill: f64,
    pub mean_log10_omega_ratio: f64,
    pub min_theta_view_deg: f64,
    pub mean_theta_elev_deg: f64,
    pub min_theta_elev_deg: f64,
    pub min_theta_sun_deg: f64,
    pub max_n_panels: u32,
    pub _pad0: u32,
    pub s3_max_lspec_cdm2: f64,
    pub s3_noexempt_max_daily_min: f64,
    pub s3_noexempt_annual_hr: f64,
    pub s3_road_fail: u8,
    pub s3_noexempt_pass: u8,
    pub _pad1: [u8; 6],
}

fn flare_geom_metrics_row(
    row: &flare_core::DetectorGeomMetrics,
) -> FlareDetectorGeomMetricsV1 {
    FlareDetectorGeomMetricsV1 {
        event_count: row.event_count,
        two_bounce_event_count: row.two_bounce_event_count,
        neg_elev_event_count: row.neg_elev_event_count,
        min_dist_m: row.min_dist_m,
        mean_f_fill: row.mean_f_fill,
        mean_log10_omega_ratio: row.mean_log10_omega_ratio,
        min_theta_view_deg: row.min_theta_view_deg,
        mean_theta_elev_deg: row.mean_theta_elev_deg,
        min_theta_elev_deg: row.min_theta_elev_deg,
        min_theta_sun_deg: row.min_theta_sun_deg,
        max_n_panels: row.max_n_panels,
        _pad0: 0,
        s3_max_lspec_cdm2: row.s3_max_lspec_cdm2,
        s3_noexempt_max_daily_min: row.s3_noexempt_max_daily_min,
        s3_noexempt_annual_hr: row.s3_noexempt_annual_hr,
        s3_road_fail: row.s3_road_fail,
        s3_noexempt_pass: row.s3_noexempt_pass,
        _pad1: [0; 6],
    }
}

/// Native geometry summary. `target_types` is `detector_count` window/driver
/// bytes (the road-fail bit is only set for driver targets). `out == NULL`
/// returns the row count without computing the metrics.
#[no_mangle]
pub extern "C" fn flare_read_detector_geometry_metrics(
    events: *const c_void,
    catalog: *const c_void,
    target_types: *const u8,
    time_stride: u32,
    out: *mut FlareDetectorGeomMetricsV1,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || target_types.is_null()
            || out_count.is_null()
        {
            return Err(
                "event handle, catalog, target_types or out_count is null".into(),
            );
        }
        if time_stride == 0 {
            return Err("time_stride must be at least 1".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if let Some(summary) = events.summary.as_ref() {
            // 1.8.0: the O(D) stream now keeps the same 16-column geometry
            // aggregate the full-store reader computes, but only at stride 1.
            if time_stride != 1 {
                return Err(
                    "summary_only stores geometry aggregates at stride 1 only; \
                     turn summary_only_ off for a down-sampled read."
                        .into(),
                );
            }
            let detector_count = summary.len();
            unsafe {
                *out_count = detector_count;
            }
            if out.is_null() {
                return Ok(());
            }
            if capacity < detector_count {
                return Err(format!(
                    "geometry buffer holds {capacity} rows, {detector_count} required"
                ));
            }
            for (index, row) in summary.geom_rows.iter().take(detector_count).enumerate() {
                unsafe {
                    *out.add(index) = flare_geom_metrics_row(row);
                }
            }
            return Ok(());
        }
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let detector_count = events.store.detector_count as usize;
        let types = read_u8_array(target_types, detector_count, "target_types")?;
        unsafe {
            *out_count = detector_count;
        }
        if out.is_null() {
            return Ok(());
        }
        if capacity < detector_count {
            return Err(format!(
                "geometry buffer holds {capacity} rows, {detector_count} required"
            ));
        }
        let rows = flare_core::detector_geometry_metrics(
            &events.store,
            catalog,
            &types,
            time_stride,
        )
        .map_err(|error| error.to_string())?;
        for (index, row) in rows.iter().enumerate() {
            unsafe {
                *out.add(index) = FlareDetectorGeomMetricsV1 {
                    event_count: row.event_count,
                    two_bounce_event_count: row.two_bounce_event_count,
                    neg_elev_event_count: row.neg_elev_event_count,
                    min_dist_m: row.min_dist_m,
                    mean_f_fill: row.mean_f_fill,
                    mean_log10_omega_ratio: row.mean_log10_omega_ratio,
                    min_theta_view_deg: row.min_theta_view_deg,
                    mean_theta_elev_deg: row.mean_theta_elev_deg,
                    min_theta_elev_deg: row.min_theta_elev_deg,
                    min_theta_sun_deg: row.min_theta_sun_deg,
                    max_n_panels: row.max_n_panels,
                    _pad0: 0,
                    s3_max_lspec_cdm2: row.s3_max_lspec_cdm2,
                    s3_noexempt_max_daily_min: row.s3_noexempt_max_daily_min,
                    s3_noexempt_annual_hr: row.s3_noexempt_annual_hr,
                    s3_road_fail: row.s3_road_fail,
                    s3_noexempt_pass: row.s3_noexempt_pass,
                    _pad1: [0; 6],
                };
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Annual / HOY readers (two stage: out = NULL returns the required count)

/// Detector arrays are `detector_count` long, in detector order. Segment rows
/// are flattened detector by detector; `segment_capacity` bounds them.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAnnualBuffers {
    pub total_minutes: *mut f64,
    pub slight_minutes: *mut f64,
    pub strong_minutes: *mut f64,
    pub rule_qualified_minutes: *mut f64,
    pub max_b: *mut f32,
    pub target_types: *mut u32,
    pub over30_counts: *mut u32,
    pub max_continuous_minutes: *mut f64,
    pub prohibited: *mut u8,
    pub segment_targets: *mut u32,
    pub segment_starts: *mut i64,
    pub segment_ends: *mut i64,
    pub segment_minutes: *mut f64,
}

impl Default for FlareAnnualBuffers {
    fn default() -> Self {
        Self {
            total_minutes: ptr::null_mut(),
            slight_minutes: ptr::null_mut(),
            strong_minutes: ptr::null_mut(),
            rule_qualified_minutes: ptr::null_mut(),
            max_b: ptr::null_mut(),
            target_types: ptr::null_mut(),
            over30_counts: ptr::null_mut(),
            max_continuous_minutes: ptr::null_mut(),
            prohibited: ptr::null_mut(),
            segment_targets: ptr::null_mut(),
            segment_starts: ptr::null_mut(),
            segment_ends: ptr::null_mut(),
            segment_minutes: ptr::null_mut(),
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_annual(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    include_segments: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || out_segments.is_null() {
            return Err("event handle, catalog or out_segments is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let detector_count = events.store.detector_count as usize;
        // NULL group array means one target group per detector, i.e. the
        // pre-0.9 behaviour with `detector_<i>` ids.
        let groups: Vec<u32> = if detector_group_indices.is_null() {
            let count = if group_count == 0 {
                detector_count as u32
            } else {
                group_count
            };
            if count as usize != detector_count {
                return Err(format!(
                    "{count} groups for {detector_count} detectors without a group map"
                ));
            }
            (0..detector_count as u32).collect()
        } else {
            if group_count == 0 {
                return Err("group_count must be positive with a group map".into());
            }
            read_u32_array(detector_group_indices, detector_count, "detector_group_indices")?
        };
        let groups_len = if group_count == 0 {
            detector_count
        } else {
            group_count as usize
        };
        let types = read_u8_array(group_target_types, groups_len, "group_target_types")?;
        if let Some(summary) = events.summary.as_ref() {
            // Summary mode keeps exactly one row per detector. The front end
            // sorts the target ids, so its group map is a bijection but not the
            // identity (detector_10 sorts before detector_2); a real
            // cross-detector merge cannot be reconstructed and is rejected.
            if groups_len != detector_count || groups.len() != detector_count {
                return Err(
                    "summary_only: Annual target grouping is not available in summary \
                     mode; use one target per detector or turn summary_only_ off."
                        .into(),
                );
            }
            {
                let mut seen_groups = vec![false; detector_count];
                for &group in &groups {
                    let slot = group as usize;
                    if slot >= detector_count || seen_groups[slot] {
                        return Err(
                            "summary_only: target ids that merge several detectors are \
                             not supported in summary mode; turn summary_only_ off."
                                .into(),
                        );
                    }
                    seen_groups[slot] = true;
                }
            }
            if detector_count != summary.len() {
                return Err(format!(
                    "summary handle covers {} detectors, {detector_count} requested",
                    summary.len()
                ));
            }
            unsafe {
                *out_segments = 0;
            }
            let out_ref = if out.is_null() { None } else { Some(unsafe { &*out }) };
            if let Some(out) = out_ref {
                for index in 0..detector_count {
                    unsafe {
                        if !out.total_minutes.is_null() {
                            *out.total_minutes.add(index) = summary.annual_total_minutes[index];
                        }
                        if !out.slight_minutes.is_null() {
                            *out.slight_minutes.add(index) =
                                summary.annual_slight_minutes[index];
                        }
                        if !out.strong_minutes.is_null() {
                            *out.strong_minutes.add(index) =
                                summary.annual_strong_minutes[index];
                        }
                        if !out.rule_qualified_minutes.is_null() {
                            *out.rule_qualified_minutes.add(index) =
                                summary.annual_rule_qualified_minutes[index];
                        }
                        if !out.max_b.is_null() {
                            *out.max_b.add(index) = summary.annual_max_b[index];
                        }
                        // Target rows are one per detector; scatter them through
                        // the (bijective) group map.
                        let group = groups[index] as usize;
                        if !out.target_types.is_null() {
                            *out.target_types.add(group) =
                                u32::from(types.get(group).copied().unwrap_or(0));
                        }
                        if !out.over30_counts.is_null() {
                            *out.over30_counts.add(group) =
                                summary.annual_over30_days[index];
                        }
                        if !out.max_continuous_minutes.is_null() {
                            *out.max_continuous_minutes.add(group) =
                                summary.annual_max_continuous[index];
                        }
                        if !out.prohibited.is_null() {
                            *out.prohibited.add(group) =
                                summary.annual_driver_prohibited[index];
                        }
                    }
                }
            }
            return Ok(());
        }
        let analysis = annual_analysis_grouped(
            &events.store,
            catalog,
            &groups,
            &types,
            include_segments != 0,
        )
        .map_err(|error| error.to_string())?;
        let required: usize = analysis.targets.iter().map(|target| target.segments.len()).sum();
        unsafe {
            *out_segments = required;
        }
        if out.is_null() {
            return Ok(());
        }
        if required > segment_capacity {
            return Err(format!(
                "segment buffer holds {segment_capacity} rows, {required} required"
            ));
        }
        let out = unsafe { &*out };
        for index in 0..detector_count {
            let detector = &analysis.detectors[index];
            unsafe {
                if !out.total_minutes.is_null() {
                    *out.total_minutes.add(index) = detector.total_minutes;
                }
                if !out.slight_minutes.is_null() {
                    *out.slight_minutes.add(index) = detector.slight_minutes;
                }
                if !out.strong_minutes.is_null() {
                    *out.strong_minutes.add(index) = detector.strong_minutes;
                }
                if !out.rule_qualified_minutes.is_null() {
                    *out.rule_qualified_minutes.add(index) = detector.rule_qualified_minutes;
                }
                if !out.max_b.is_null() {
                    *out.max_b.add(index) = detector.max_b;
                }
            }
        }
        for (index, target) in analysis.targets.iter().enumerate() {
            unsafe {
                if !out.target_types.is_null() {
                    *out.target_types.add(index) = u32::from(target.target_type);
                }
                if !out.over30_counts.is_null() {
                    *out.over30_counts.add(index) = target.over30_count;
                }
                if !out.max_continuous_minutes.is_null() {
                    *out.max_continuous_minutes.add(index) = target.max_continuous_minutes;
                }
                if !out.prohibited.is_null() {
                    *out.prohibited.add(index) = u8::from(target.prohibited);
                }
            }
        }
        let mut slot = 0_usize;
        for (index, target) in analysis.targets.iter().enumerate() {
            for segment in &target.segments {
                unsafe {
                    if !out.segment_targets.is_null() {
                        *out.segment_targets.add(slot) = index as u32;
                    }
                    if !out.segment_starts.is_null() {
                        *out.segment_starts.add(slot) = segment.start_microseconds;
                    }
                    if !out.segment_ends.is_null() {
                        *out.segment_ends.add(slot) = segment.end_microseconds;
                    }
                    if !out.segment_minutes.is_null() {
                        *out.segment_minutes.add(slot) = segment.minutes();
                    }
                }
                slot += 1;
            }
        }
        Ok(())
    })
}

fn read_u8_array(pointer: *const u8, length: usize, name: &str) -> Result<Vec<u8>, String> {
    if length == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("{name} is null with length {length}"));
    }
    Ok(unsafe { slice::from_raw_parts(pointer, length) }.to_vec())
}

/// 1.7.1 per-target extras returned next to the legacy Annual buffers.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAnnualStandardBuffers {
    /// Largest cumulative qualified minutes in one calendar day (window groups).
    pub max_daily_minutes: *mut f64,
    /// Qualified minutes over the year / 60 (window groups).
    pub annual_hours: *mut f64,
}

impl Default for FlareAnnualStandardBuffers {
    fn default() -> Self {
        Self {
            max_daily_minutes: ptr::null_mut(),
            annual_hours: ptr::null_mut(),
        }
    }
}

/// 1.9.8: independent S2 subcondition channels. This is a new buffer type,
/// so the legacy FlareAnnualStandardBuffers layout is untouched.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAnnualS2BuffersV1 {
    pub struct_size: u32,
    pub group_count: u32,
    pub time_fail: *mut u8,
    pub luminance_fail: *mut u8,
    pub pass: *mut u8,
    pub time_max_cont_min: *mut f64,
    pub peak_b_applicable: *mut f32,
    pub peak_b_violation: *mut f32,
}

impl Default for FlareAnnualS2BuffersV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            group_count: 0,
            time_fail: ptr::null_mut(),
            luminance_fail: ptr::null_mut(),
            pass: ptr::null_mut(),
            time_max_cont_min: ptr::null_mut(),
            peak_b_applicable: ptr::null_mut(),
            peak_b_violation: ptr::null_mut(),
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_annual_s2_abi() -> u32 {
    1
}

/// Corrected Shanghai S2 channels, using the 1.9.8 OR rule. `time_fail` is
/// strictly over 30 min; `luminance_fail` is any event reaching its tier;
/// `pass = !(time_fail || luminance_fail)` for sensitive windows. Drivers keep
/// their existing prohibition semantics and do not use the window table.
#[no_mangle]
pub extern "C" fn flare_annual_s2_v1(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    time_stride: u32,
    buffers: *mut FlareAnnualS2BuffersV1,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || buffers.is_null() {
            return Err("event/catalog handle or S2 buffers is null".into());
        }
        if time_stride == 0 {
            return Err("time_stride must be at least 1".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let buffers = unsafe { &mut *buffers };
        if buffers.struct_size < std::mem::size_of::<FlareAnnualS2BuffersV1>() as u32 {
            return Err(format!(
                "FlareAnnualS2BuffersV1.struct_size is {}, expected {}",
                buffers.struct_size, std::mem::size_of::<FlareAnnualS2BuffersV1>()));
        }
        let detector_count = events.summary.as_ref()
            .map_or(events.store.detector_count as usize, |summary| summary.len());
        let groups: Vec<u32> = if detector_group_indices.is_null() {
            if group_count as usize != detector_count {
                return Err(format!(
                    "{group_count} groups for {detector_count} detectors without a group map"));
            }
            (0..detector_count as u32).collect()
        } else {
            read_u32_array(detector_group_indices, detector_count,
                           "detector_group_indices")?
        };
        let types = read_u8_array(group_target_types, group_count as usize,
                                  "group_target_types")?;
        buffers.group_count = group_count;
        if let Some(summary) = events.summary.as_ref() {
            if time_stride != 1 {
                return Err("summary S2 always uses the full catalog (stride 1)".into());
            }
            if group_count as usize != detector_count
                || groups.iter().enumerate().any(|(index, group)| *group as usize != index)
            {
                return Err(
                    "summary S2 requires one detector per physical receptor; shared targets \
                     need Full or a pre-solve Full fallback"
                        .into(),
                );
            }
            for group in 0..group_count as usize {
                let row = summary.s2_rows[group];
                unsafe {
                    if !buffers.time_fail.is_null() {
                        *buffers.time_fail.add(group) = row.time_fail;
                    }
                    if !buffers.luminance_fail.is_null() {
                        *buffers.luminance_fail.add(group) = row.luminance_fail;
                    }
                    if !buffers.pass.is_null() {
                        *buffers.pass.add(group) = row.pass;
                    }
                    if !buffers.time_max_cont_min.is_null() {
                        *buffers.time_max_cont_min.add(group) = row.time_max_cont_min;
                    }
                    if !buffers.peak_b_applicable.is_null() {
                        *buffers.peak_b_applicable.add(group) = row.peak_b_applicable;
                    }
                    if !buffers.peak_b_violation.is_null() {
                        *buffers.peak_b_violation.add(group) = row.peak_b_violation;
                    }
                }
            }
            return Ok(());
        }
        let (_analysis, extras) = counted_annual_analysis_standard_strided(
            &events.store,
            catalog,
            &groups,
            &types,
            flare_core::STANDARD_CN_SHANGHAI,
            false,
            time_stride,
        )
        .map_err(|error| error.to_string())?;
        if extras.s2_pass.len() != group_count as usize {
            return Err("S2 extras were not produced".into());
        }
        for group in 0..group_count as usize {
            unsafe {
                if !buffers.time_fail.is_null() {
                    *buffers.time_fail.add(group) = extras.s2_time_fail[group];
                }
                if !buffers.luminance_fail.is_null() {
                    *buffers.luminance_fail.add(group) = extras.s2_luminance_fail[group];
                }
                if !buffers.pass.is_null() {
                    *buffers.pass.add(group) = extras.s2_pass[group];
                }
                if !buffers.time_max_cont_min.is_null() {
                    *buffers.time_max_cont_min.add(group) =
                        extras.s2_time_max_cont_min[group];
                }
                if !buffers.peak_b_applicable.is_null() {
                    *buffers.peak_b_applicable.add(group) =
                        extras.s2_peak_b_applicable[group];
                }
                if !buffers.peak_b_violation.is_null() {
                    *buffers.peak_b_violation.add(group) =
                        extras.s2_peak_b_violation[group];
                }
            }
        }
        Ok(())
    })
}

/// 1.7.1: Annual projection with a compliance standard (0 legacy, 1 CN,
/// 2 Shanghai 2024, 3 German LAI).
///
/// Summary-only stores keep the legacy aggregates only; asking for a
/// non-default standard there is an explicit error instead of silently
/// returning 1.7.0 numbers under a new label.
#[no_mangle]
pub extern "C" fn flare_annual_with_standard(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    standard: u32,
    include_segments: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
) -> i32 {
    annual_with_standard_impl(
        events, catalog, detector_group_indices, group_count,
        group_target_types, standard, include_segments, out,
        segment_capacity, out_segments, extras, 1,
    )
}

/// 1.7.3: the same Annual reader over catalog indices divisible by
/// `time_stride`, with durations folded by `step * stride`.
#[no_mangle]
pub extern "C" fn flare_annual_with_standard_strided(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    standard: u32,
    include_segments: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
    time_stride: u32,
) -> i32 {
    annual_with_standard_impl(
        events, catalog, detector_group_indices, group_count,
        group_target_types, standard, include_segments, out,
        segment_capacity, out_segments, extras, time_stride,
    )
}

#[allow(clippy::too_many_arguments)]
fn annual_with_standard_impl(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    standard: u32,
    include_segments: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
    time_stride: u32,
) -> i32 {
    status(|| {
        if time_stride == 0 {
            return Err("time_stride must be at least 1".into());
        }
        if events.is_null() || catalog.is_null() || out_segments.is_null() {
            return Err("event handle, catalog or out_segments is null".into());
        }
        if standard > 3 {
            return Err(format!(
                "standard {standard} is not a supported code (0..3)"));
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let detector_count = events.store.detector_count as usize;
        let groups: Vec<u32> = if detector_group_indices.is_null() {
            let count = if group_count == 0 {
                detector_count as u32
            } else {
                group_count
            };
            if count as usize != detector_count {
                return Err(format!(
                    "{count} groups for {detector_count} detectors without a group map"
                ));
            }
            (0..detector_count as u32).collect()
        } else {
            if group_count == 0 {
                return Err("group_count must be positive with a group map".into());
            }
            read_u32_array(detector_group_indices, detector_count,
                           "detector_group_indices")?
        };
        let groups_len = if group_count == 0 {
            detector_count
        } else {
            group_count as usize
        };
        let types = read_u8_array(group_target_types, groups_len,
                                  "group_target_types")?;
        if let Some(summary) = events.summary.as_ref() {
            // 1.8.0: all four standards are aggregated inside the O(D) stream.
            // The target map must still be one target per detector; the front
            // end sorts ids, so it is a bijection but not the identity.
            if time_stride != 1 {
                return Err(
                    "summary_only stores Annual aggregates at stride 1 only; \
                     turn summary_only_ off for a down-sampled read."
                        .into(),
                );
            }
            if groups_len != detector_count || groups.len() != detector_count {
                return Err(
                    "summary_only: Annual target grouping is not available in summary \
                     mode; use one target per detector or turn summary_only_ off."
                        .into(),
                );
            }
            {
                let mut seen_groups = vec![false; detector_count];
                for &group in &groups {
                    let slot = group as usize;
                    if slot >= detector_count || seen_groups[slot] {
                        return Err(
                            "summary_only: target ids that merge several detectors are \
                             not supported in summary mode; turn summary_only_ off."
                                .into(),
                        );
                    }
                    seen_groups[slot] = true;
                }
            }
            if detector_count != summary.len() {
                return Err(format!(
                    "summary handle covers {} detectors, {detector_count} requested",
                    summary.len()
                ));
            }
            unsafe {
                *out_segments = 0;
            }
            let rows = summary
                .annual_by_std
                .get(standard as usize)
                .filter(|rows| !rows.is_empty());
            let legacy = standard == 0
                && summary.annual_total_minutes.len() == detector_count;
            if rows.is_none() && !legacy {
                return Err(format!(
                    "summary handle has no Annual standard {standard} rows; \
                     rerun the Solver with 1.8.0 or newer."
                ));
            }
            let out_ref = if out.is_null() { None } else { Some(unsafe { &*out }) };
            if let Some(out) = out_ref {
                for index in 0..detector_count {
                    let group = groups[index] as usize;
                    unsafe {
                        let (total, slight, strong, qualified, max_b, over30,
                             continuous, prohibited, daily, hours) =
                            if let Some(rows) = rows {
                                let row = &rows[index];
                                (row.total_minutes, row.slight_minutes,
                                 row.strong_minutes, row.rule_qualified_minutes,
                                 row.max_b, row.over30_days,
                                 row.max_continuous_minutes, row.prohibited,
                                 row.max_daily_minutes, row.annual_hours)
                            } else {
                                (summary.annual_total_minutes[index],
                                 summary.annual_slight_minutes[index],
                                 summary.annual_strong_minutes[index],
                                 summary.annual_rule_qualified_minutes[index],
                                 summary.annual_max_b[index],
                                 summary.annual_over30_days[index],
                                 summary.annual_max_continuous[index],
                                 summary.annual_driver_prohibited[index],
                                 0.0, 0.0)
                            };
                        if !out.total_minutes.is_null() {
                            *out.total_minutes.add(index) = total;
                        }
                        if !out.slight_minutes.is_null() {
                            *out.slight_minutes.add(index) = slight;
                        }
                        if !out.strong_minutes.is_null() {
                            *out.strong_minutes.add(index) = strong;
                        }
                        if !out.rule_qualified_minutes.is_null() {
                            *out.rule_qualified_minutes.add(index) = qualified;
                        }
                        if !out.max_b.is_null() {
                            *out.max_b.add(index) = max_b;
                        }
                        if !out.target_types.is_null() {
                            *out.target_types.add(group) =
                                u32::from(types.get(group).copied().unwrap_or(0));
                        }
                        if !out.over30_counts.is_null() {
                            *out.over30_counts.add(group) = over30;
                        }
                        if !out.max_continuous_minutes.is_null() {
                            *out.max_continuous_minutes.add(group) = continuous;
                        }
                        if !out.prohibited.is_null() {
                            *out.prohibited.add(group) = prohibited;
                        }
                        if !extras.is_null() {
                            let extras = &*extras;
                            if !extras.max_daily_minutes.is_null() {
                                *extras.max_daily_minutes.add(group) = daily;
                            }
                            if !extras.annual_hours.is_null() {
                                *extras.annual_hours.add(group) = hours;
                            }
                        }
                    }
                }
            }
            return Ok(());
        }
        let (analysis, standard_extras) = counted_annual_analysis_standard_strided(
            &events.store,
            catalog,
            &groups,
            &types,
            standard as u8,
            include_segments != 0,
            time_stride,
        )
        .map_err(|error| error.to_string())?;
        write_annual_analysis_outputs(
            detector_count,
            &analysis,
            &standard_extras,
            out,
            segment_capacity,
            out_segments,
            extras,
        )
    })
}

/// 1.12.2: shared writer for an Annual analysis. The legacy reader and the
/// new one-call bundle use the exact same copy order so every field stays
/// bit-identical; `out_segments` may be null only for the bundle's
/// assessment-only path, while `out == null` keeps the old count-query path.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_annual_analysis_outputs(
    detector_count: usize,
    analysis: &flare_core::AnnualAnalysis,
    standard_extras: &flare_core::AnnualStandardExtras,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
) -> Result<(), String> {
    let required: usize = analysis.targets.iter()
        .map(|target| target.segments.len()).sum();
    if !out_segments.is_null() {
        unsafe {
            *out_segments = required;
        }
    }
    if !extras.is_null() {
        let extras = unsafe { &*extras };
        for index in 0..analysis.targets.len() {
            unsafe {
                if !extras.max_daily_minutes.is_null() {
                    *extras.max_daily_minutes.add(index) =
                        standard_extras.max_daily_minutes[index];
                }
                if !extras.annual_hours.is_null() {
                    *extras.annual_hours.add(index) =
                        standard_extras.annual_hours[index];
                }
            }
        }
    }
    if out.is_null() {
        return Ok(());
    }
    if required > segment_capacity {
        return Err(format!(
            "segment buffer holds {segment_capacity} rows, {required} required"
        ));
    }
    let out = unsafe { &*out };
    for index in 0..detector_count {
        let detector = &analysis.detectors[index];
        unsafe {
            if !out.total_minutes.is_null() {
                *out.total_minutes.add(index) = detector.total_minutes;
            }
            if !out.slight_minutes.is_null() {
                *out.slight_minutes.add(index) = detector.slight_minutes;
            }
            if !out.strong_minutes.is_null() {
                *out.strong_minutes.add(index) = detector.strong_minutes;
            }
            if !out.rule_qualified_minutes.is_null() {
                *out.rule_qualified_minutes.add(index) = detector.rule_qualified_minutes;
            }
            if !out.max_b.is_null() {
                *out.max_b.add(index) = detector.max_b;
            }
        }
    }
    for (index, target) in analysis.targets.iter().enumerate() {
        unsafe {
            if !out.target_types.is_null() {
                *out.target_types.add(index) = u32::from(target.target_type);
            }
            if !out.over30_counts.is_null() {
                *out.over30_counts.add(index) = target.over30_count;
            }
            if !out.max_continuous_minutes.is_null() {
                *out.max_continuous_minutes.add(index) = target.max_continuous_minutes;
            }
            if !out.prohibited.is_null() {
                *out.prohibited.add(index) = u8::from(target.prohibited);
            }
        }
    }
    let mut slot = 0_usize;
    for (index, target) in analysis.targets.iter().enumerate() {
        for segment in &target.segments {
            unsafe {
                if !out.segment_targets.is_null() {
                    *out.segment_targets.add(slot) = index as u32;
                }
                if !out.segment_starts.is_null() {
                    *out.segment_starts.add(slot) = segment.start_microseconds;
                }
                if !out.segment_ends.is_null() {
                    *out.segment_ends.add(slot) = segment.end_microseconds;
                }
                if !out.segment_minutes.is_null() {
                    *out.segment_minutes.add(slot) = segment.minutes();
                }
            }
            slot += 1;
        }
    }
    Ok(())
}

/// Row-major `[hoy][detector]` arrays; `row_capacity` bounds the rows.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareHoyBuffers {
    pub values: *mut f32,
    pub severities: *mut u32,
    pub thetas: *mut f32,
    pub event_counts: *mut u32,
    /// 1 when the catalog has a sample at this HOY.
    pub computed: *mut u8,
    /// 1 when the geometric sun is above the horizon at this HOY.
    pub sun_up: *mut u8,
}

impl Default for FlareHoyBuffers {
    fn default() -> Self {
        Self {
            values: ptr::null_mut(),
            severities: ptr::null_mut(),
            thetas: ptr::null_mut(),
            event_counts: ptr::null_mut(),
            computed: ptr::null_mut(),
            sun_up: ptr::null_mut(),
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_hoy(
    events: *const c_void,
    catalog: *const c_void,
    hoys: *const f64,
    hoy_count: usize,
    out: *mut FlareHoyBuffers,
    row_capacity: usize,
    out_rows: *mut usize,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || out_rows.is_null() {
            return Err("event handle, catalog or out_rows is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return summary_only_error("HOY");
        }
        let catalog_handle = unsafe { &*catalog.cast::<FfiCatalog>() };
        let catalog = &catalog_handle.catalog;
        let hoys = read_f64_array(hoys, hoy_count, "hoys")?;
        let rows = hoy_analysis(&events.store, catalog, &hoys)
            .map_err(|error| error.to_string())?;
        let sun_up: Vec<u8> = rows
            .iter()
            .map(|row| {
                flare_core::altitude_at_hoy(
                    catalog_handle.year,
                    catalog_handle.latitude,
                    catalog_handle.longitude,
                    catalog_handle.timezone,
                    row.hoy,
                )
                .map(|altitude| u8::from(altitude > 0.0))
                .unwrap_or(0)
            })
            .collect();
        unsafe {
            *out_rows = rows.len();
        }
        if out.is_null() {
            return Ok(());
        }
        if rows.len() > row_capacity {
            return Err(format!(
                "HOY buffer holds {row_capacity} rows, {} required",
                rows.len()
            ));
        }
        let out = unsafe { &*out };
        let detector_count = events.store.detector_count as usize;
        for (row_index, row) in rows.iter().enumerate() {
            for detector in 0..detector_count {
                let slot = row_index * detector_count + detector;
                unsafe {
                    if !out.values.is_null() {
                        *out.values.add(slot) = row.values[detector];
                    }
                    if !out.severities.is_null() {
                        *out.severities.add(slot) = u32::from(row.severities[detector]);
                    }
                    if !out.thetas.is_null() {
                        *out.thetas.add(slot) = row.thetas[detector];
                    }
                    if !out.event_counts.is_null() {
                        *out.event_counts.add(slot) = row.event_counts[detector];
                    }
                }
            }
            if !out.computed.is_null() {
                unsafe {
                    *out.computed.add(row_index) = u8::from(row.computed);
                }
            }
            if !out.sun_up.is_null() {
                unsafe {
                    *out.sun_up.add(row_index) = sun_up[row_index];
                }
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// CIE 146:2002 disability glare (ABI 2)

/// Read-time CIE 146 parameters. `adaptation_lb` is the already resolved
/// background luminance (the C# front end turns `adaptation_mode_` into it).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareDisabilityParams {
    pub age: f64,
    pub pigmentation_p: f64,
    pub lv_threshold: f64,
    pub adaptation_lb: f64,
    pub exempt_direct_sun: u8,
    pub _pad: [u8; 7],
}

impl Default for FlareDisabilityParams {
    fn default() -> Self {
        Self {
            age: flare_core::DEFAULT_AGE,
            pigmentation_p: flare_core::DEFAULT_PIGMENTATION,
            lv_threshold: flare_core::DEFAULT_LV_THRESHOLD,
            adaptation_lb: flare_core::ADAPTATION_URBAN_DAYTIME,
            exempt_direct_sun: 0,
            _pad: [0; 7],
        }
    }
}

/// One `f64` per detector and metric, in detector order.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareDisabilityBuffers {
    pub max_lv: *mut f64,
    pub max_ti: *mut f64,
    pub peak_irradiance: *mut f64,
    pub exceeded_minutes: *mut f64,
    pub exceeded_pct: *mut f64,
    pub exempted_minutes: *mut f64,
}

impl Default for FlareDisabilityBuffers {
    fn default() -> Self {
        Self {
            max_lv: ptr::null_mut(),
            max_ti: ptr::null_mut(),
            peak_irradiance: ptr::null_mut(),
            exceeded_minutes: ptr::null_mut(),
            exceeded_pct: ptr::null_mut(),
            exempted_minutes: ptr::null_mut(),
        }
    }
}

/// Additive S4 evidence; legacy FlareDisabilityBuffers is unchanged.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareDisabilityExtendedBuffersV1 {
    pub struct_size: u32,
    pub raw_exceeded_minutes: *mut f64,
    pub max_daily_raw_exceeded_minutes: *mut f64,
    pub max_daily_exempted_minutes: *mut f64,
    pub peak_projected_irradiance: *mut f64,
    /// 0 = complete, 1 = receiver projection unavailable.
    pub projection_status: *mut u8,
}

impl Default for FlareDisabilityExtendedBuffersV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<FlareDisabilityExtendedBuffersV1>() as u32,
            raw_exceeded_minutes: ptr::null_mut(),
            max_daily_raw_exceeded_minutes: ptr::null_mut(),
            max_daily_exempted_minutes: ptr::null_mut(),
            peak_projected_irradiance: ptr::null_mut(),
            projection_status: ptr::null_mut(),
        }
    }
}

/// CIE 146:2002 general disability glare over the stored event store.
///
/// `scene` may be null unless `params->exempt_direct_sun` is set; the exemption
/// path also needs `detector_positions` and `eye_directions` (flat `3 * n`).
#[no_mangle]
pub extern "C" fn flare_disability_glare(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector_positions: *const f64,
    eye_directions: *const f64,
    params: *const FlareDisabilityParams,
    buffers: *mut FlareDisabilityBuffers,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || params.is_null() || buffers.is_null() {
            return Err("event handle, catalog, params or buffers is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let values = unsafe { *params };
        let params = DisabilityParams {
            age: values.age,
            pigmentation_p: values.pigmentation_p,
            lv_threshold: values.lv_threshold,
            adaptation_lb: values.adaptation_lb,
            exempt_direct_sun: values.exempt_direct_sun != 0,
        };
        params.validate().map_err(|error| error.to_string())?;
        if let Some(summary) = events.summary.as_ref() {
            if params != summary.params {
                return Err(
                    "legacy Disability v1 supports only the stored default parameters; \
                     custom values or exemptions require the versioned reader"
                        .into(),
                );
            }
            // Stored with the documented international defaults; the C#
            // component warns when the user asks for other parameters.
            let out = unsafe { &*buffers };
            for index in 0..summary.len() {
                unsafe {
                    if !out.max_lv.is_null() {
                        *out.max_lv.add(index) = summary.dg_max_lv[index];
                    }
                    if !out.max_ti.is_null() {
                        *out.max_ti.add(index) = summary.dg_max_ti[index];
                    }
                    if !out.peak_irradiance.is_null() {
                        *out.peak_irradiance.add(index) = summary.dg_peak_irradiance[index];
                    }
                    if !out.exceeded_minutes.is_null() {
                        *out.exceeded_minutes.add(index) = summary.dg_exceeded_minutes[index];
                    }
                    if !out.exceeded_pct.is_null() {
                        *out.exceeded_pct.add(index) = summary.dg_exceeded_pct[index];
                    }
                    if !out.exempted_minutes.is_null() {
                        *out.exempted_minutes.add(index) = 0.0;
                    }
                }
            }
            return Ok(());
        }
        let detector_count = events.store.detector_count as usize;
        let mut scan = flare_core::disability_scan_with_rough(
            &events.store,
            catalog,
            &params,
            events.context.rough.as_ref(),
            params.exempt_direct_sun,
        )
        .map_err(|error| error.to_string())?;
        if params.exempt_direct_sun {
            if scene.is_null() {
                return Err("scene is required when exempt_direct_sun is set".into());
            }
            let flat_positions = read_f64_array(
                detector_positions, detector_count * 3, "detector_positions")?;
            let flat_eyes = read_f64_array(
                eye_directions, detector_count * 3, "eye_directions")?;
            let positions: Vec<[f64; 3]> = flat_positions
                .chunks_exact(3)
                .map(|chunk| [chunk[0], chunk[1], chunk[2]])
                .collect();
            let eyes: Vec<[f64; 3]> = flat_eyes
                .chunks_exact(3)
                .map(|chunk| [chunk[0], chunk[1], chunk[2]])
                .collect();
            let candidates = shadow_candidates(&scan, catalog, &eyes, &params);
            if !candidates.is_empty() {
                let scene = unsafe { &*scene.cast::<FfiScene>() };
                let visible = flare_pipeline::sun_visibility(
                    &scene.backend, &scene.handle, catalog, &positions,
                    &candidates, events.context.trace,
                )
                .map_err(|error| error.to_string())?;
                let minutes = scan.catalog_minutes;
                apply_exemptions(
                    &mut scan,
                    &candidates,
                    &visible,
                    events.store.time_step_minutes,
                    minutes,
                );
            }
        }
        let out = unsafe { &*buffers };
        for (index, row) in scan.detectors.iter().enumerate() {
            unsafe {
                if !out.max_lv.is_null() {
                    *out.max_lv.add(index) = row.max_lv;
                }
                if !out.max_ti.is_null() {
                    *out.max_ti.add(index) = row.max_ti;
                }
                if !out.peak_irradiance.is_null() {
                    *out.peak_irradiance.add(index) = row.peak_irradiance;
                }
                if !out.exceeded_minutes.is_null() {
                    *out.exceeded_minutes.add(index) = row.exceeded_minutes;
                }
                if !out.exceeded_pct.is_null() {
                    *out.exceeded_pct.add(index) = row.exceeded_pct;
                }
                if !out.exempted_minutes.is_null() {
                    *out.exempted_minutes.add(index) = row.exempted_minutes;
                }
            }
        }
        Ok(())
    })
}

/// 1.7.1: model-aware disability glare plus the per-day peak.
///
/// `model` is 0 for CIE 146:2002 and 1 for Holladay (1927) / Hassall (1991).
/// `max_daily_exceeded_minutes` may be null; otherwise it receives one value
/// per detector, in detector order.
#[no_mangle]
pub extern "C" fn flare_disability_glare_v2(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector_positions: *const f64,
    eye_directions: *const f64,
    params: *const FlareDisabilityParams,
    buffers: *mut FlareDisabilityBuffers,
    model: u32,
    max_daily_exceeded_minutes: *mut f64,
) -> i32 {
    disability_glare_v2_impl(
        events, catalog, scene, detector_positions, eye_directions,
        params, buffers, model, max_daily_exceeded_minutes, 1, ptr::null_mut(),
    )
}

/// 1.7.3: the model-aware Disability reader over catalog indices divisible by
/// `time_stride`; exceeded minutes use `catalog_step * stride`.
#[no_mangle]
pub extern "C" fn flare_disability_glare_v2_strided(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector_positions: *const f64,
    eye_directions: *const f64,
    params: *const FlareDisabilityParams,
    buffers: *mut FlareDisabilityBuffers,
    model: u32,
    max_daily_exceeded_minutes: *mut f64,
    time_stride: u32,
) -> i32 {
    disability_glare_v2_impl(
        events, catalog, scene, detector_positions, eye_directions,
        params, buffers, model, max_daily_exceeded_minutes, time_stride, ptr::null_mut(),
    )
}

#[no_mangle]
pub extern "C" fn flare_disability_extended_abi() -> u32 {
    1
}

/// Versioned S4 reader with raw/net/exempt and receiver-projection evidence.
#[no_mangle]
pub extern "C" fn flare_disability_glare_extended_v1(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector_positions: *const f64,
    eye_directions: *const f64,
    params: *const FlareDisabilityParams,
    buffers: *mut FlareDisabilityBuffers,
    model: u32,
    max_daily_exceeded_minutes: *mut f64,
    time_stride: u32,
    extended: *mut FlareDisabilityExtendedBuffersV1,
) -> i32 {
    disability_glare_v2_impl(
        events, catalog, scene, detector_positions, eye_directions,
        params, buffers, model, max_daily_exceeded_minutes, time_stride, extended,
    )
}

#[allow(clippy::too_many_arguments)]
fn disability_glare_v2_impl(
    events: *const c_void,
    catalog: *const c_void,
    scene: *const c_void,
    detector_positions: *const f64,
    eye_directions: *const f64,
    params: *const FlareDisabilityParams,
    buffers: *mut FlareDisabilityBuffers,
    model: u32,
    max_daily_exceeded_minutes: *mut f64,
    time_stride: u32,
    extended: *mut FlareDisabilityExtendedBuffersV1,
) -> i32 {
    status(|| {
        if time_stride == 0 {
            return Err("time_stride must be at least 1".into());
        }
        if events.is_null() || catalog.is_null() || params.is_null() || buffers.is_null() {
            return Err("event handle, catalog, params or buffers is null".into());
        }
        if model > 1 {
            return Err(format!(
                "disability model {model} is not supported (0 = CIE 146, 1 = Holladay)"));
        }
        if !extended.is_null() {
            let size = unsafe { (*extended).struct_size };
            if size < std::mem::size_of::<FlareDisabilityExtendedBuffersV1>() as u32 {
                return Err(format!(
                    "FlareDisabilityExtendedBuffersV1.struct_size is {size}, expected {}",
                    std::mem::size_of::<FlareDisabilityExtendedBuffersV1>()));
            }
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        let catalog = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
        let values = unsafe { *params };
        let params = DisabilityParams {
            age: values.age,
            pigmentation_p: values.pigmentation_p,
            lv_threshold: values.lv_threshold,
            adaptation_lb: values.adaptation_lb,
            exempt_direct_sun: values.exempt_direct_sun != 0,
        };
        params.validate().map_err(|error| error.to_string())?;
        if let Some(summary) = events.summary.as_ref() {
            if time_stride != 1 {
                return Err(
                    "summary_only stores O(D) aggregates and cannot apply a \
                     time stride; turn summary_only_ off and re-run."
                        .into(),
                );
            }
            let preset_index = flare_core::SummaryStore::preset_index(model, &params)
                .ok_or_else(|| {
                    let labels = flare_core::DISABILITY_PRESETS
                        .iter()
                        .map(|preset| preset.label)
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!(
                        "summary_only stores fixed Disability presets only: {labels}. \
                         Turn summary_only_ off for custom age / pigmentation / \
                         threshold / adaptation values."
                    )
                })?;
            let rows = summary
                .disability_by_preset
                .get(preset_index)
                .filter(|rows| rows.len() == summary.len())
                .ok_or_else(|| {
                    "summary handle has no Disability preset rows; rerun the \
                     Solver with 1.8.0 or newer."
                        .to_string()
                })?;
            let out = unsafe { &*buffers };
            for (index, row) in rows.iter().enumerate() {
                unsafe {
                    if !out.max_lv.is_null() {
                        *out.max_lv.add(index) = row.max_lv;
                    }
                    if !out.max_ti.is_null() {
                        *out.max_ti.add(index) = row.max_ti;
                    }
                    if !out.peak_irradiance.is_null() {
                        *out.peak_irradiance.add(index) = row.peak_irradiance;
                    }
                    if !out.exceeded_minutes.is_null() {
                        *out.exceeded_minutes.add(index) = row.exceeded_minutes;
                    }
                    if !out.exceeded_pct.is_null() {
                        *out.exceeded_pct.add(index) = row.exceeded_pct;
                    }
                    if !out.exempted_minutes.is_null() {
                        *out.exempted_minutes.add(index) = row.exempted_minutes;
                    }
                    if !max_daily_exceeded_minutes.is_null() {
                        *max_daily_exceeded_minutes.add(index) =
                            row.max_daily_exceeded_minutes;
                    }
                }
            }
            if !extended.is_null() {
                let out = unsafe { &mut *extended };
                for (index, row) in rows.iter().enumerate() {
                    unsafe {
                        if !out.raw_exceeded_minutes.is_null() {
                            *out.raw_exceeded_minutes.add(index) = row.raw_exceeded_minutes;
                        }
                        if !out.max_daily_raw_exceeded_minutes.is_null() {
                            *out.max_daily_raw_exceeded_minutes.add(index) =
                                row.max_daily_raw_exceeded_minutes;
                        }
                        if !out.max_daily_exempted_minutes.is_null() {
                            *out.max_daily_exempted_minutes.add(index) =
                                row.max_daily_exempted_minutes;
                        }
                        if !out.peak_projected_irradiance.is_null() {
                            *out.peak_projected_irradiance.add(index) =
                                if summary.receiver_projection_available {
                                    row.peak_projected_irradiance
                                } else {
                                    f64::NAN
                                };
                        }
                        if !out.projection_status.is_null() {
                            *out.projection_status.add(index) =
                                u8::from(!summary.receiver_projection_available);
                        }
                    }
                }
            }
            return Ok(());
        }
        let detector_count = events.store.detector_count as usize;
        let mut scan = disability_scan_with_rough_model_strided(
            &events.store,
            catalog,
            &params,
            events.context.rough.as_ref(),
            model,
            params.exempt_direct_sun,
            time_stride,
        )
        .map_err(|error| error.to_string())?;
        if params.exempt_direct_sun {
            if scene.is_null() {
                return Err("scene is required when exempt_direct_sun is set".into());
            }
            let flat_positions = read_f64_array(
                detector_positions, detector_count * 3, "detector_positions")?;
            let flat_eyes = read_f64_array(
                eye_directions, detector_count * 3, "eye_directions")?;
            let positions: Vec<[f64; 3]> = flat_positions
                .chunks_exact(3)
                .map(|chunk| [chunk[0], chunk[1], chunk[2]])
                .collect();
            let eyes: Vec<[f64; 3]> = flat_eyes
                .chunks_exact(3)
                .map(|chunk| [chunk[0], chunk[1], chunk[2]])
                .collect();
            let candidates =
                shadow_candidates_model(&scan, catalog, &eyes, &params, model);
            if !candidates.is_empty() {
                let scene = unsafe { &*scene.cast::<FfiScene>() };
                let visible = flare_pipeline::sun_visibility(
                    &scene.backend, &scene.handle, catalog, &positions,
                    &candidates, events.context.trace,
                )
                .map_err(|error| error.to_string())?;
                let minutes = scan.catalog_minutes;
                apply_exemptions(
                    &mut scan,
                    &candidates,
                    &visible,
                    events.store.time_step_minutes * f64::from(time_stride),
                    minutes,
                );
            }
        }
        let out = unsafe { &*buffers };
        for (index, row) in scan.detectors.iter().enumerate() {
            unsafe {
                if !out.max_lv.is_null() { *out.max_lv.add(index) = row.max_lv; }
                if !out.max_ti.is_null() { *out.max_ti.add(index) = row.max_ti; }
                if !out.peak_irradiance.is_null() {
                    *out.peak_irradiance.add(index) = row.peak_irradiance;
                }
                if !out.exceeded_minutes.is_null() {
                    *out.exceeded_minutes.add(index) = row.exceeded_minutes;
                }
                if !out.exceeded_pct.is_null() {
                    *out.exceeded_pct.add(index) = row.exceeded_pct;
                }
                if !out.exempted_minutes.is_null() {
                    *out.exempted_minutes.add(index) = row.exempted_minutes;
                }
                if !max_daily_exceeded_minutes.is_null() {
                    *max_daily_exceeded_minutes.add(index) =
                        row.max_daily_exceeded_minutes;
                }
            }
        }
        if !extended.is_null() {
            let out = unsafe { &mut *extended };
            let has_projection = !events.store.events.receiver_cosine.is_empty()
                || events.context.receiver_projection_available;
            for (index, row) in scan.detectors.iter().enumerate() {
                unsafe {
                    if !out.raw_exceeded_minutes.is_null() {
                        *out.raw_exceeded_minutes.add(index) = row.raw_exceeded_minutes;
                    }
                    if !out.max_daily_raw_exceeded_minutes.is_null() {
                        *out.max_daily_raw_exceeded_minutes.add(index) =
                            row.max_daily_raw_exceeded_minutes;
                    }
                    if !out.max_daily_exempted_minutes.is_null() {
                        *out.max_daily_exempted_minutes.add(index) =
                            row.max_daily_exempted_minutes;
                    }
                    if !out.peak_projected_irradiance.is_null() {
                        *out.peak_projected_irradiance.add(index) =
                            if has_projection {
                                row.peak_projected_irradiance
                            } else {
                                f64::NAN
                            };
                    }
                    if !out.projection_status.is_null() {
                        *out.projection_status.add(index) = u8::from(!has_projection);
                    }
                }
            }
        }
        Ok(())
    })
}

/// Fill a caller buffer with a fixed diagnostic string (used by the smoke
/// test to prove both directions of the ABI work).
#[no_mangle]
pub extern "C" fn flare_version_string(
    out_bytes: *mut u8,
    out_capacity: usize,
    out_written: *mut usize,
) -> i32 {
    status(|| {
        if out_bytes.is_null() || out_written.is_null() {
            return Err("out_bytes or out_written is null".into());
        }
        let text = b"flare-ffi 1.12.6 (ABI 4, annual-assessment, adaptive-sampling, catalog-coverage, fine-facet, summary-fine, group-minutes-v2, apparent-catalog, receiver-projection, streaming-standards, stride-fix, metrics-stride, schlick, standards, ggx, gpu-cull, disk)";
        if out_capacity < text.len() {
            return Err(format!(
                "version buffer is {out_capacity} bytes, {} required", text.len()));
        }
        unsafe {
            ptr::copy_nonoverlapping(text.as_ptr(), out_bytes, text.len());
            *out_written = text.len();
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> String {
        unsafe {
            std::ffi::CStr::from_ptr(flare_last_error())
                .to_string_lossy()
                .into_owned()
        }
    }

    fn t0_catalog() -> Box<FfiCatalog> {
        let options = SolarOptions {
            year: 2026,
            latitude: 32.0,
            longitude: 113.0,
            timezone: 8.0,
            months: vec![9],
            days: vec![25, 26, 27, 28, 29],
            dates: Vec::new(),
            hours: Vec::new(),
            minutes: Vec::new(),
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
        };
        Box::new(FfiCatalog {
            catalog: flare_core::generate(&options).expect("catalog"),
            year: options.year,
            latitude: options.latitude,
            longitude: options.longitude,
            timezone: options.timezone,
        })
    }

    #[test]
    fn abi_and_catalog_round_trip() {
        assert_eq!(flare_ffi_abi(), FLARE_FFI_ABI);
        let months = [9u32];
        let days = [25u32, 26, 27, 28, 29];
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_catalog_create(
            2026, 32.0, 113.0, 8.0,
            months.as_ptr(), months.len(),
            days.as_ptr(), days.len(),
            ptr::null(), 0,
            0.0, 1.0,
            &mut handle,
        );
        assert_eq!(status, 0);
        assert!(!handle.is_null());
        let mut count = 0u32;
        assert_eq!(flare_catalog_count(handle, &mut count), 0);
        assert_eq!(count, 3561);
        flare_catalog_release(handle);
    }

    #[test]
    fn invalid_month_sets_the_error_string() {
        let months = [13u32];
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_catalog_create(
            2026, 32.0, 113.0, 8.0,
            months.as_ptr(), months.len(),
            ptr::null(), 0,
            ptr::null(), 0,
            0.0, 1.0,
            &mut handle,
        );
        assert_eq!(status, 1);
        assert!(handle.is_null());
        let message = unsafe { std::ffi::CStr::from_ptr(flare_last_error()) };
        assert!(message.to_string_lossy().contains("months"));
    }

    #[test]
    fn scene_desc_validation_rejects_mismatched_arrays() {
        // One triangle, one mesh, but no per-triangle material array.
        let vertices = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let triangles = [0u32, 1, 2];
        let source_faces = [0u32, 0];
        let mesh_ranges = [0u32, 1];
        let face_offsets = [0u32];
        let materials = [FlareMaterialV3 {
            model: MATERIAL_FRESNEL_SINGLE,
            value: 1.52,
            ..FlareMaterialV3::default()
        }];
        let desc = FlareSceneDesc {
            vertices: vertices.as_ptr(),
            vertex_count: 3,
            triangles: triangles.as_ptr(),
            triangle_count: 1,
            triangle_materials: ptr::null(),
            source_faces: source_faces.as_ptr(),
            mesh_ranges: mesh_ranges.as_ptr(),
            mesh_count: 1,
            face_offsets: face_offsets.as_ptr(),
            materials: materials.as_ptr(),
            material_count: 1,
            tolerance: 1.0e-3,
            epsilon: 2.0e-3,
        };
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_scene_create(&desc, &mut handle);
        assert_eq!(status, 1);
        assert!(handle.is_null());
        let message = unsafe { std::ffi::CStr::from_ptr(flare_last_error()) };
        assert!(message.to_string_lossy().contains("triangle_materials"));
    }

    fn one_triangle_desc<'a>(
        triangle_materials: &'a [u32],
        materials: &'a [FlareMaterialV3],
    ) -> FlareSceneDesc {
        // Leaked per test call: the descriptor borrows arrays that outlive it.
        let vertices = Box::leak(vec![0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
            .into_boxed_slice());
        let triangles = Box::leak(vec![0u32, 1, 2].into_boxed_slice());
        let source_faces = Box::leak(vec![0u32, 0].into_boxed_slice());
        let mesh_ranges = Box::leak(vec![0u32, 1].into_boxed_slice());
        let face_offsets = Box::leak(vec![0u32].into_boxed_slice());
        FlareSceneDesc {
            vertices: vertices.as_ptr(),
            vertex_count: 3,
            triangles: triangles.as_ptr(),
            triangle_count: 1,
            triangle_materials: triangle_materials.as_ptr(),
            source_faces: source_faces.as_ptr(),
            mesh_ranges: mesh_ranges.as_ptr(),
            mesh_count: 1,
            face_offsets: face_offsets.as_ptr(),
            materials: materials.as_ptr(),
            material_count: materials.len(),
            tolerance: 1.0e-3,
            epsilon: 2.0e-3,
        }
    }

    #[test]
    fn schlick_material_round_trips_and_out_of_range_is_rejected() {
        let triangle_materials = Box::leak(vec![0u32].into_boxed_slice());
        let materials = Box::leak(vec![FlareMaterialV3 {
            model: MATERIAL_FRESNEL_SCHLICK,
            value: 0.16,
            ..FlareMaterialV3::default()
        }].into_boxed_slice());
        let desc = one_triangle_desc(triangle_materials, materials);
        let (scene, rough) = build_scene_data(&desc).expect("schlick scene");
        assert_eq!(scene.materials[0].kind, flare_core::FRESNEL_SCHLICK);
        assert!((scene.materials[0].value - 0.16).abs() < 1.0e-7);
        assert!(rough[0].is_none());

        // 1.7.1 semantics: model 0 stays constant and is not re-interpreted.
        let legacy = Box::leak(vec![FlareMaterialV3 {
            model: MATERIAL_CONSTANT,
            value: 0.5,
            ..FlareMaterialV3::default()
        }].into_boxed_slice());
        let desc = one_triangle_desc(triangle_materials, legacy);
        let (scene, _) = build_scene_data(&desc).expect("legacy scene");
        assert_eq!(scene.materials[0].kind, flare_core::CONSTANT);
        assert_eq!(scene.materials[0].value, 0.5);
    }

    #[test]
    fn schlick_f0_outside_unit_interval_and_unknown_models_fail() {
        let triangle_materials = Box::leak(vec![0u32].into_boxed_slice());
        let out_of_range = Box::leak(vec![FlareMaterialV3 {
            model: MATERIAL_FRESNEL_SCHLICK,
            value: 1.5,
            ..FlareMaterialV3::default()
        }].into_boxed_slice());
        let desc = one_triangle_desc(triangle_materials, out_of_range);
        let error = build_scene_data(&desc).unwrap_err();
        assert!(error.contains("reflectance"), "{error}");

        let unknown = Box::leak(vec![FlareMaterialV3 {
            model: 6,
            value: 0.1,
            ..FlareMaterialV3::default()
        }].into_boxed_slice());
        let desc = one_triangle_desc(triangle_materials, unknown);
        let error = build_scene_data(&desc).unwrap_err();
        assert!(error.contains("unknown material model 6"), "{error}");
    }

    fn synthetic_events() -> Box<FfiEvents> {
        let mut events = flare_core::EventColumns::default();
        events.push(0, 0, 0, flare_core::SLIGHT, true, 1200.0, 12.0);
        events.push(0, 0, 1, flare_core::STRONG, true, 3000.0, 12.0);
        events.push(1, 0, 2, flare_core::SLIGHT, false, 900.0, 20.0);
        let store = EventStore::new(events, 2, 3, 1.0).expect("store");
        Box::new(FfiEvents {
            store,
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
        })
    }

    fn assessment_events(time_count: u32) -> Box<FfiEvents> {
        let mut events = flare_core::EventColumns::default();
        for (time, sequence, elevation, luminance, face) in [
            (0_u32, 0_u32, 10.0_f64, 3000.0_f64, 11_u32),
            (1_u32, 1_u32, 20.0_f64, 5000.0_f64, 22_u32),
        ] {
            let direction = [0.0, elevation.to_radians().cos(), elevation.to_radians().sin()];
            events.push_with_standard(
                0, sequence, time, flare_core::STRONG, true,
                luminance as f32, 5.0, 1.0,
                flare_core::STANDARD_FLAG_CN_NATIONAL
                    | flare_core::STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
            );
            events.s2_evidence_available = true;
            events.s2_evidence.push(flare_core::S2EventEvidence::new(
                direction, luminance, face));
        }
        Box::new(FfiEvents {
            store: EventStore::new(events, 1, time_count, 1.0).expect("assessment store"),
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
        })
    }

    fn test_context() -> Arc<SolveContext> {
        Arc::new(SolveContext {
            detectors: vec![([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])],
            eyes: vec![[0.0, 0.0, 1.0]],
            groups: Vec::new(),
            sequences: Vec::new(),
            triangle_groups: Vec::new(),
            triangle_faces: Vec::new(),
            face_offsets: Vec::new(),
            face_count: 0,
            solar_disk: 0.266,
            trace: TraceOptions::default(),
            rough: None,
            rough_face_count: 0,
            rough_triangles: Vec::new(),
            rough_materials: Vec::new(),
            rough_visibility: std::sync::Mutex::new(vec![None; 1]),
            receiver_projection_available: false,
            stats_availability: 0,
        })
    }

    fn events_pointer(events: &FfiEvents) -> *const c_void {
        events as *const FfiEvents as *const c_void
    }

    fn catalog_pointer(catalog: &FfiCatalog) -> *const c_void {
        catalog as *const FfiCatalog as *const c_void
    }


    /// REVIEW_31c §1: lock the `dot(normal, v)` sign of the B-battery rough path.
    /// `v` is detector -> surface (the shader's convention), so a normal facing
    /// the viewer has dot(normal, v) < 0 and is kept; `vogel_mean_brdf` then gets
    /// `-v` (surface -> viewer). Front-lit must be nonzero, back-lit exactly zero.
    #[test]
    fn b_battery_rough_faces_are_lit_on_the_sun_side_only() {
        if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
            return;
        }
        let backend = engine().expect("Vulkan engine for the B-battery sign test");
        let material = RoughMaterial::isotropic(0.60, 0.22, 0.08).expect("material");
        let mut scene = SceneData {
            vertices: vec![
                Vec3::new(-2.0, -2.0, 0.0),
                Vec3::new(2.0, -2.0, 0.0),
                Vec3::new(2.0, 2.0, 0.0),
                Vec3::new(-2.0, 2.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            triangle_materials: vec![1, 1],
            triangle_faces: vec![0, 0],
            source_faces: vec![[0, 0], [0, 0]],
            mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
            face_offsets: vec![0],
            instances: vec![Instance::identity(0)],
            materials: vec![
                Material::constant(0.5).expect("mirror"),
                Material::constant(0.0).expect("rough blocker"),
            ],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        };
        scene.validate().expect("scene");
        let (tris, mats, face_count, rough_faces) =
            flare_vulkan::build_rough_geometry(&scene, &[None, Some(material)]);
        assert_eq!(tris.len(), 2);
        let handle = backend.commit_scene(scene).expect("commit");
        let scene_ref = FfiScene {
            backend,
            handle,
            rough_materials: vec![None, Some(material)],
        };
        let detector = [0.0, 0.0, 50.0];
        let context = SolveContext {
            detectors: vec![(detector, [0.0, 0.0, -1.0])],
            eyes: vec![[0.0, 0.0, -1.0]],
            groups: Vec::new(),
            sequences: Vec::new(),
            triangle_groups: Vec::new(),
            triangle_faces: vec![0, 0],
            face_offsets: vec![0],
            face_count,
            solar_disk: 0.266,
            trace: TraceOptions::default(),
            rough: None,
            rough_face_count: rough_faces as u32,
            rough_triangles: tris,
            rough_materials: mats,
            rough_visibility: std::sync::Mutex::new(vec![None; 1]),
            receiver_projection_available: false,
            stats_availability: 0,
        };
        let elevation = 40.0_f64.to_radians();
        let front = [elevation.cos(), 0.0, elevation.sin()];
        let facing = block_on_rough_faces(
            &scene_ref, &context, 0, detector, front, 100_000.0, 2.0e-6, false)
            .expect("front-lit");
        assert!(
            facing.values().any(|value| *value > 0.0),
            "a front-lit rough panel must carry luminance: {facing:?}"
        );
        // Sun on the far side of the panel: exactly zero, no light through.
        let behind = [front[0], front[1], -front[2]];
        let back = block_on_rough_faces(
            &scene_ref, &context, 0, detector, behind, 100_000.0, 2.0e-6, false)
            .expect("back-lit");
        assert!(
            back.is_empty(),
            "a back-lit rough panel must be exactly zero: {back:?}"
        );
    }

    #[test]
    fn b_battery_rough_query_900_faces() {
        if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
            return;
        }
        let backend = engine().expect("Vulkan engine for the 900-face B-battery timing");
        let material = RoughMaterial::anisotropic(0.60, 0.06, 0.25, 0.0, 0.05)
            .expect("material");
        let n = 30usize;
        let mut vertices = Vec::with_capacity((n + 1) * (n + 1));
        for iy in 0..=n {
            for iz in 0..=n {
                vertices.push(Vec3::new(
                    0.0,
                    -2.0 + 4.0 * iy as f32 / n as f32,
                    -2.0 + 4.0 * iz as f32 / n as f32,
                ));
            }
        }
        let index = |iy: usize, iz: usize| (iy * (n + 1) + iz) as u32;
        let mut triangles = Vec::with_capacity(n * n * 2);
        let mut triangle_faces = Vec::with_capacity(n * n * 2);
        let mut source_faces = Vec::with_capacity(n * n * 2);
        for iy in 0..n {
            for iz in 0..n {
                let face = (iy * n + iz) as u32;
                let a = index(iy, iz);
                let b = index(iy, iz + 1);
                let c = index(iy + 1, iz + 1);
                let d = index(iy + 1, iz);
                triangles.push([a, d, c]);
                triangles.push([a, c, b]);
                triangle_faces.push(face);
                triangle_faces.push(face);
                source_faces.push([0, face]);
                source_faces.push([0, face]);
            }
        }
        let mut scene = SceneData {
            vertices,
            triangles,
            triangle_materials: vec![1; n * n * 2],
            triangle_faces: triangle_faces.clone(),
            source_faces,
            mesh_ranges: vec![MeshRange {
                first_triangle: 0,
                triangle_count: (n * n * 2) as u32,
            }],
            face_offsets: vec![0],
            instances: vec![Instance::identity(0)],
            materials: vec![
                Material::constant(0.5).expect("mirror"),
                Material::constant(0.0).expect("rough blocker"),
            ],
            tolerance: 1.0e-6,
            epsilon: 2.0e-6,
        };
        scene.validate().expect("scene");
        let (tris, mats, face_count, rough_faces) =
            flare_vulkan::build_rough_geometry(&scene, &[None, Some(material)]);
        assert_eq!(tris.len(), n * n * 2);
        let handle = backend.commit_scene(scene).expect("commit");
        let scene_ref = FfiScene {
            backend,
            handle,
            rough_materials: vec![None, Some(material)],
        };
        let detector = [3.6, 0.0, -4.8];
        let context = SolveContext {
            detectors: vec![(detector, [-0.6, 0.0, 0.8])],
            eyes: vec![[-0.6, 0.0, 0.8]],
            groups: Vec::new(),
            sequences: Vec::new(),
            triangle_groups: Vec::new(),
            triangle_faces,
            face_offsets: vec![0],
            face_count,
            solar_disk: 0.266,
            trace: TraceOptions::default(),
            rough: None,
            rough_face_count: rough_faces as u32,
            rough_triangles: tris,
            rough_materials: mats,
            rough_visibility: std::sync::Mutex::new(vec![None; 1]),
            receiver_projection_available: false,
            stats_availability: 0,
        };
        let mut warm = Vec::new();
        for step in 0..5 {
            let azimuth = 20.0_f64.to_radians() + 0.01 * step as f64;
            let elevation = 60.0_f64.to_radians();
            let sun = [
                elevation.cos() * azimuth.cos(),
                elevation.cos() * azimuth.sin(),
                elevation.sin(),
            ];
            let started = std::time::Instant::now();
            let surface = block_on_rough_faces(
                &scene_ref, &context, 0, detector, sun, 100_000.0, 2.0e-6, false)
                .expect("900-face query");
            let elapsed = started.elapsed();
            assert!(!surface.is_empty(), "step {step} lit no face");
            if step > 0 {
                warm.push(elapsed);
            }
        }
        // G-07: a warmed 900-face battery-B query must stay under 10 ms.
        // Debug builds are ~3x slower, so the timing gate only applies to the
        // release profile that ships in flare_ffi.dll.
        if !cfg!(debug_assertions) {
            for elapsed in &warm {
                assert!(
                    elapsed.as_secs_f64() < 0.010,
                    "warm 900-face battery-B query took {elapsed:?} (gate < 10 ms)"
                );
            }
        }
        eprintln!("900-face warm battery-B queries: {warm:?}");
    }

    #[test]
    fn annual_two_stage_reader_reports_and_fills_segments() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let types = [0u8, 0u8];
        let mut required = 0usize;
        let status = flare_annual(
            events_pointer(&events), catalog_pointer(&catalog),
            ptr::null(), 0, types.as_ptr(), 1,
            ptr::null_mut(), 0, &mut required,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        assert_eq!(required, 1, "only the qualified window run forms a segment");

        let mut total = [0.0f64; 2];
        let mut slight = [0.0f64; 2];
        let mut strong = [0.0f64; 2];
        let mut qualified = [0.0f64; 2];
        let mut max_b = [0.0f32; 2];
        let mut kinds = [0u32; 2];
        let mut over30 = [0u32; 2];
        let mut continuous = [0.0f64; 2];
        let mut prohibited = [0u8; 2];
        let mut segment_targets = [0u32; 4];
        let mut segment_starts = [0i64; 4];
        let mut segment_ends = [0i64; 4];
        let mut segment_minutes = [0.0f64; 4];
        let buffers = FlareAnnualBuffers {
            total_minutes: total.as_mut_ptr(),
            slight_minutes: slight.as_mut_ptr(),
            strong_minutes: strong.as_mut_ptr(),
            rule_qualified_minutes: qualified.as_mut_ptr(),
            max_b: max_b.as_mut_ptr(),
            target_types: kinds.as_mut_ptr(),
            over30_counts: over30.as_mut_ptr(),
            max_continuous_minutes: continuous.as_mut_ptr(),
            prohibited: prohibited.as_mut_ptr(),
            segment_targets: segment_targets.as_mut_ptr(),
            segment_starts: segment_starts.as_mut_ptr(),
            segment_ends: segment_ends.as_mut_ptr(),
            segment_minutes: segment_minutes.as_mut_ptr(),
        };
        let mut written = 0usize;
        let status = flare_annual(
            events_pointer(&events), catalog_pointer(&catalog),
            ptr::null(), 0, types.as_ptr(), 1,
            &buffers as *const FlareAnnualBuffers as *mut FlareAnnualBuffers,
            4, &mut written,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        assert_eq!(written, 1);
        assert!((total[0] - 2.0).abs() < 1.0e-9, "two adjacent minutes merge");
        assert!((slight[0] - 1.0).abs() < 1.0e-9);
        assert!((strong[0] - 1.0).abs() < 1.0e-9);
        assert!((qualified[0] - 2.0).abs() < 1.0e-9);
        assert_eq!(max_b[0], 3000.0);
        assert_eq!(kinds, [0, 0]);
        // Detector 1 has one unqualified minute of its own.
        assert!((total[1] - 1.0).abs() < 1.0e-9);
        assert!((qualified[1] - 0.0).abs() < 1.0e-9);
        assert_eq!(segment_targets[0], 0);
        assert!((segment_minutes[0] - 2.0).abs() < 1.0e-9);
    }

    #[test]
    fn hoy_two_stage_reader_writes_row_major_values() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let hoy = catalog.catalog.samples[1].hoy;
        let hoys = [hoy];
        let mut rows = 0usize;
        let status = flare_hoy(
            events_pointer(&events), catalog_pointer(&catalog),
            hoys.as_ptr(), hoys.len(),
            ptr::null_mut(), 0, &mut rows,
        );
        assert_eq!(status, 0);
        assert_eq!(rows, 1);

        let mut values = [0.0f32; 2];
        let mut severities = [0u32; 2];
        let mut thetas = [0.0f32; 2];
        let mut counts = [0u32; 2];
        let mut computed = [0u8; 1];
        let mut sun_up = [0u8; 1];
        let buffers = FlareHoyBuffers {
            values: values.as_mut_ptr(),
            severities: severities.as_mut_ptr(),
            thetas: thetas.as_mut_ptr(),
            event_counts: counts.as_mut_ptr(),
            computed: computed.as_mut_ptr(),
            sun_up: sun_up.as_mut_ptr(),
        };
        let status = flare_hoy(
            events_pointer(&events), catalog_pointer(&catalog),
            hoys.as_ptr(), hoys.len(),
            &buffers as *const FlareHoyBuffers as *mut FlareHoyBuffers,
            1, &mut rows,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        assert_eq!(computed[0], 1);
        assert_eq!(sun_up[0], 1, "this catalog sample is daylight");
        assert_eq!(counts[0], 1, "event 1 lands on this catalog sample");
        assert!((values[0] - 3000.0).abs() < 1.0e-3, "the strong event wins");
        assert_eq!(severities[0], 2, "strong");
        assert_eq!(counts[1], 0);
    }

    #[test]
    fn hoy_sun_up_flags_night_rows_without_a_catalog_sample() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        // HOY 0 is 1 January midnight: no sample, sun below the horizon.
        let hoys = [0.0];
        let mut computed = [0u8; 1];
        let mut sun_up = [0u8; 1];
        let buffers = FlareHoyBuffers {
            computed: computed.as_mut_ptr(),
            sun_up: sun_up.as_mut_ptr(),
            ..FlareHoyBuffers::default()
        };
        let mut rows = 0usize;
        let status = flare_hoy(
            events_pointer(&events), catalog_pointer(&catalog),
            hoys.as_ptr(), hoys.len(),
            &buffers as *const FlareHoyBuffers as *mut FlareHoyBuffers,
            1, &mut rows,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        assert_eq!(rows, 1);
        assert_eq!(computed[0], 0);
        assert_eq!(sun_up[0], 0, "midnight must read as night");
    }

    #[test]
    fn event_details_reports_the_top_rows_for_one_detector() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let hoy = catalog.catalog.samples[1].hoy;
        let hoys = [hoy];
        let mut count = 0usize;
        assert_eq!(flare_event_details(
            events_pointer(&events), catalog_pointer(&catalog),
            0, hoys.as_ptr(), hoys.len(), 10,
            ptr::null_mut(), 0, &mut count,
        ), 0);
        assert_eq!(count, 1);
        let mut rows = [FlareDetailEvent::default(); 2];
        assert_eq!(flare_event_details(
            events_pointer(&events), catalog_pointer(&catalog),
            0, hoys.as_ptr(), hoys.len(), 10,
            rows.as_mut_ptr(), rows.len(), &mut count,
        ), 0);
        assert_eq!(rows[0].detector, 0);
        assert_eq!(rows[0].time, 1);
        assert_eq!(rows[0].severity, 2);
        assert!((rows[0].luminance - 3000.0).abs() < 1.0e-3);
    }

    #[test]
    fn memory_readers_report_positive_sizes() {
        let events = synthetic_events();
        let mut bytes = 0u64;
        assert_eq!(flare_event_memory_bytes(events_pointer(&events), &mut bytes), 0);
        assert!(bytes > 0);
        let candidates = Box::new(FfiCandidates {
            columns: CandidateColumns::default(),
            retained: false,
            detector_count: 1,
            time_count: 1,
            time_step_minutes: 1.0,
            catalog_fingerprint: 0,
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
            context: test_context(),
        });
        let mut candidate_bytes = 0u64;
        assert_eq!(flare_candidate_memory_bytes(
            candidates.as_ref() as *const FfiCandidates as *const c_void,
            &mut candidate_bytes), 0);
        assert_eq!(candidate_bytes, 0);
        let catalog = t0_catalog();
        let mut catalog_bytes = 0u64;
        assert_eq!(flare_catalog_memory_bytes(catalog_pointer(&catalog), &mut catalog_bytes), 0);
        assert!(catalog_bytes > 3_561 * 80);
    }

    #[test]
    fn build_event_store_rejects_streamed_candidates() {
        let candidates = Box::new(FfiCandidates {
            columns: CandidateColumns::default(),
            retained: false,
            detector_count: 1,
            time_count: 1,
            time_step_minutes: 1.0,
            catalog_fingerprint: 0,
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
            context: test_context(),
        });
        let catalog = t0_catalog();
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_build_event_store(
            candidates.as_ref() as *const FfiCandidates as *const c_void,
            catalog_pointer(&catalog),
            0.266,
            &mut handle,
        );
        assert_eq!(status, 1);
        assert!(handle.is_null());
        let message = unsafe { std::ffi::CStr::from_ptr(flare_last_error()) };
        assert!(message.to_string_lossy().contains("streamed"));
    }

    #[test]
    fn extended_disability_reports_raw_net_exempt_and_projection() {
        assert_eq!(flare_disability_extended_abi(), 1);
        let mut events = synthetic_events();
        let count = events.store.events.len();
        events.store.events.receiver_cosine = vec![0.5; count];
        let catalog = t0_catalog();
        let params = FlareDisabilityParams::default();
        let mut max_lv = [0.0; 2];
        let mut max_ti = [0.0; 2];
        let mut peak = [0.0; 2];
        let mut exceeded = [0.0; 2];
        let mut pct = [0.0; 2];
        let mut exempt = [0.0; 2];
        let mut daily = [0.0; 2];
        let mut buffers = FlareDisabilityBuffers {
            max_lv: max_lv.as_mut_ptr(),
            max_ti: max_ti.as_mut_ptr(),
            peak_irradiance: peak.as_mut_ptr(),
            exceeded_minutes: exceeded.as_mut_ptr(),
            exceeded_pct: pct.as_mut_ptr(),
            exempted_minutes: exempt.as_mut_ptr(),
        };
        let mut raw_annual = [0.0; 2];
        let mut raw_daily = [0.0; 2];
        let mut exempt_daily = [0.0; 2];
        let mut projected = [0.0; 2];
        let mut status = [255_u8; 2];
        let mut extended = FlareDisabilityExtendedBuffersV1 {
            raw_exceeded_minutes: raw_annual.as_mut_ptr(),
            max_daily_raw_exceeded_minutes: raw_daily.as_mut_ptr(),
            max_daily_exempted_minutes: exempt_daily.as_mut_ptr(),
            peak_projected_irradiance: projected.as_mut_ptr(),
            projection_status: status.as_mut_ptr(),
            ..FlareDisabilityExtendedBuffersV1::default()
        };
        let result = flare_disability_glare_extended_v1(
            events_pointer(&events), catalog_pointer(&catalog), ptr::null(),
            ptr::null(), ptr::null(), &params, &mut buffers, 0,
            daily.as_mut_ptr(), 1, &mut extended,
        );
        assert_eq!(result, 0, "{}", message());
        assert!(max_lv[0] > 0.0);
        for detector in 0..2 {
            assert!(raw_annual[detector] >= exceeded[detector],
                "detector {detector}: raw {} vs net {}", raw_annual[detector], exceeded[detector]);
            assert_eq!(raw_daily[detector], daily[detector]);
            assert_eq!(exempt_daily[detector], 0.0);
            assert_eq!(status[detector], 0);
            assert!(projected[detector] > 0.0);
            assert!(projected[detector] < peak[detector]);
        }
    }

    #[test]
    fn summary_s2_reads_the_six_stored_channels() {
        let mut summary = flare_core::SummaryStore::new(
            1, 0, None, flare_core::DisabilityParams::default());
        summary.set_s2_row(0, flare_core::SummaryS2Row {
            time_fail: 1,
            luminance_fail: 1,
            pass: 0,
            time_max_cont_min: 31.0,
            peak_b_applicable: 4000.0,
            peak_b_violation: 2500.0,
            peak_b_0_15: 3000.0,
            peak_b_15_30: 5000.0,
            worst_luminance: Some(flare_core::S2WorstEvent {
                detector: 0,
                time_index: 5,
                sequence_index: 2,
                first_face: 11,
                tier: flare_core::S2_TIER_NEAR,
                luminance: 3000.0,
                limit: 2000.0,
                excess_ratio: 1.5,
                elevation_deg: 10.0,
            }),
            worst_segment: Some(flare_core::Segment {
                start_microseconds: 10,
                end_microseconds: 20,
            }),
            evidence_available: true,
            ..flare_core::SummaryS2Row::default()
        });
        summary.geom_rows[0].event_count = 2;
        let events = FfiEvents {
            store: EventStore::new(flare_core::EventColumns::default(), 1, 1, 1.0)
                .expect("summary shell"),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        };
        let catalog = t0_catalog();
        let groups = [0_u32];
        let types = [0_u8];
        let mut time_fail = [0_u8];
        let mut luminance_fail = [0_u8];
        let mut pass = [1_u8];
        let mut max_cont = [0.0_f64];
        let mut applicable = [0.0_f32];
        let mut violation = [0.0_f32];
        let mut buffers = FlareAnnualS2BuffersV1 {
            group_count: 1,
            time_fail: time_fail.as_mut_ptr(),
            luminance_fail: luminance_fail.as_mut_ptr(),
            pass: pass.as_mut_ptr(),
            time_max_cont_min: max_cont.as_mut_ptr(),
            peak_b_applicable: applicable.as_mut_ptr(),
            peak_b_violation: violation.as_mut_ptr(),
            ..FlareAnnualS2BuffersV1::default()
        };
        let status = flare_annual_s2_v1(
            &events as *const FfiEvents as *const c_void,
            catalog_pointer(&catalog),
            groups.as_ptr(), 1, types.as_ptr(), 1, &mut buffers,
        );
        assert_eq!(status, 0, "{}", message());
        assert_eq!(time_fail, [1]);
        assert_eq!(luminance_fail, [1]);
        assert_eq!(pass, [0]);
        assert_eq!(max_cont, [31.0]);
        assert_eq!(applicable, [4000.0]);
        assert_eq!(violation, [2500.0]);

        let mut peak_0_15 = [0.0_f64];
        let mut peak_15_30 = [0.0_f64];
        let mut worst_b = [0.0_f64];
        let mut worst_face = [0_u32];
        let mut accepted = [0_u64];
        let mut retained = [u64::MAX];
        let mut summarized = [0_u64];
        let mut evidence_status = [0_u8];
        let mut assessment = FlareAnnualAssessmentBuffersV1 {
            peak_b_0_15: peak_0_15.as_mut_ptr(),
            peak_b_15_30: peak_15_30.as_mut_ptr(),
            worst_b: worst_b.as_mut_ptr(),
            worst_first_face: worst_face.as_mut_ptr(),
            accepted_total: accepted.as_mut_ptr(),
            retained_rows: retained.as_mut_ptr(),
            summarized_total: summarized.as_mut_ptr(),
            evidence_status: evidence_status.as_mut_ptr(),
            ..FlareAnnualAssessmentBuffersV1::default()
        };
        let mut segment_count = 0_usize;
        let status = flare_annual_assessment_v1(
            &events as *const FfiEvents as *const c_void,
            catalog_pointer(&catalog),
            groups.as_ptr(),
            1,
            types.as_ptr(),
            flare_core::STANDARD_CN_SHANGHAI as u32,
            0,
            1,
            ptr::null_mut(),
            0,
            &mut segment_count,
            ptr::null_mut(),
            &mut assessment,
        );
        assert_eq!(status, 0, "{}", message());
        assert_eq!(peak_0_15, [3000.0]);
        assert_eq!(peak_15_30, [5000.0]);
        assert_eq!(worst_b, [3000.0]);
        assert_eq!(worst_face, [11]);
        assert_eq!(accepted, [2]);
        assert_eq!(retained, [0]);
        assert_eq!(summarized, [2]);
        assert_eq!(evidence_status, [ASSESSMENT_COVERAGE_COMPLETE]);

        let mut stride_assessment = FlareAnnualAssessmentBuffersV1::default();
        let mut stride_segments = 0_usize;
        let status = flare_annual_assessment_v1(
            &events as *const FfiEvents as *const c_void,
            catalog_pointer(&catalog),
            groups.as_ptr(),
            1,
            types.as_ptr(),
            flare_core::STANDARD_CN_SHANGHAI as u32,
            0,
            5,
            ptr::null_mut(),
            0,
            &mut stride_segments,
            ptr::null_mut(),
            &mut stride_assessment,
        );
        assert_eq!(status, 1);
        assert!(message().contains("stride 1"), "{}", message());
    }

    #[test]
    fn summary_skipped_detector_s2_pass_and_coverage_contract() {
        let catalog = t0_catalog();
        let mut summary = flare_core::SummaryStore::new(
            3, 0, None, flare_core::DisabilityParams::default());
        summary.set_s2_row(0, flare_core::SummaryS2Row {
            pass: 1,
            evidence_available: true,
            ..flare_core::SummaryS2Row::default()
        });
        summary.set_s2_row(2, flare_core::SummaryS2Row {
            time_fail: 1,
            pass: 0,
            evidence_available: true,
            ..flare_core::SummaryS2Row::default()
        });
        let mut events = Box::new(FfiEvents {
            store: EventStore::new(flare_core::EventColumns::default(), 3, 1, 1.0)
                .expect("summary shell"),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        });
        let groups = [0_u32, 1, 2];
        let types = [
            flare_core::WINDOW_TYPE,
            flare_core::WINDOW_TYPE,
            flare_core::WINDOW_TYPE,
        ];
        let mut time_fail = [9_u8; 3];
        let mut luminance_fail = [9_u8; 3];
        let mut pass = [9_u8; 3];
        let mut max_cont = [0.0_f64; 3];
        let mut applicable = [0.0_f32; 3];
        let mut violation = [0.0_f32; 3];
        let mut buffers = FlareAnnualS2BuffersV1 {
            group_count: 3,
            time_fail: time_fail.as_mut_ptr(),
            luminance_fail: luminance_fail.as_mut_ptr(),
            pass: pass.as_mut_ptr(),
            time_max_cont_min: max_cont.as_mut_ptr(),
            peak_b_applicable: applicable.as_mut_ptr(),
            peak_b_violation: violation.as_mut_ptr(),
            ..FlareAnnualS2BuffersV1::default()
        };
        assert_eq!(flare_annual_s2_v1(
            events_pointer(&events),
            catalog_pointer(&catalog),
            groups.as_ptr(),
            3,
            types.as_ptr(),
            1,
            &mut buffers,
        ), 0, "{}", message());
        assert_eq!(time_fail, [0, 0, 1]);
        assert_eq!(luminance_fail, [0, 0, 0]);
        assert_eq!(pass, [1, 1, 0], "skipped detector keeps no-event pass");

        let call_assessment = |events: &FfiEvents| -> (
            Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>,
        ) {
            let mut rule = [0_u32; 3];
            let mut applicable = [9_u8; 3];
            let mut coverage = [9_u8; 3];
            let mut verdict = [9_u8; 3];
            let mut evidence_status = [9_u8; 3];
            let mut accepted = [0_u64; 3];
            let mut retained = [0_u64; 3];
            let mut summarized = [0_u64; 3];
            let mut assessment = FlareAnnualAssessmentBuffersV1 {
                rule_version: rule.as_mut_ptr(),
                applicability: applicable.as_mut_ptr(),
                coverage_status: coverage.as_mut_ptr(),
                evaluation_verdict: verdict.as_mut_ptr(),
                evidence_status: evidence_status.as_mut_ptr(),
                accepted_total: accepted.as_mut_ptr(),
                retained_rows: retained.as_mut_ptr(),
                summarized_total: summarized.as_mut_ptr(),
                ..FlareAnnualAssessmentBuffersV1::default()
            };
            let mut segment_count = 0_usize;
            assert_eq!(flare_annual_assessment_v1(
                events as *const FfiEvents as *const c_void,
                catalog_pointer(&catalog),
                groups.as_ptr(),
                3,
                types.as_ptr(),
                flare_core::STANDARD_CN_SHANGHAI as u32,
                0,
                1,
                ptr::null_mut(),
                0,
                &mut segment_count,
                ptr::null_mut(),
                &mut assessment,
            ), 0, "{}", message());
            assert_eq!(accepted, [0, 0, 0]);
            (
                applicable.to_vec(),
                coverage.to_vec(),
                verdict.to_vec(),
                evidence_status.to_vec(),
            )
        };
        let (applicable, coverage, verdict, evidence) = call_assessment(&events);
        assert_eq!(applicable, vec![1, 1, 1]);
        assert_eq!(coverage, vec![ASSESSMENT_COVERAGE_COMPLETE; 3]);
        assert_eq!(verdict, vec![
            ASSESSMENT_VERDICT_PASS,
            ASSESSMENT_VERDICT_PASS,
            ASSESSMENT_VERDICT_FAIL,
        ]);
        assert_eq!(evidence, vec![ASSESSMENT_COVERAGE_COMPLETE; 3]);

        events.diagnostics.adaptive.incomplete = true;
        let (_, coverage, verdict, evidence) = call_assessment(&events);
        assert_eq!(coverage, vec![ASSESSMENT_COVERAGE_INCOMPLETE; 3]);
        assert_eq!(verdict, vec![
            ASSESSMENT_VERDICT_UNKNOWN,
            ASSESSMENT_VERDICT_UNKNOWN,
            ASSESSMENT_VERDICT_FAIL,
        ]);
        assert_eq!(evidence, vec![ASSESSMENT_COVERAGE_COMPLETE; 3]);
    }

    #[test]
    fn stats_availability_reports_uncollected_fields() {
        let mut events = synthetic_events();
        let context = std::sync::Arc::get_mut(&mut events.context)
            .expect("synthetic context is uniquely owned");
        context.stats_availability = FLARE_STAT_MAX_ANGLE_ERROR;
        let mut mask = u32::MAX;
        assert_eq!(flare_events_stats_availability_v1(
            events_pointer(&events), &mut mask), 0, "{}", message());
        assert_eq!(mask, FLARE_STAT_MAX_ANGLE_ERROR);
        let mut empty = 0_u32;
        assert_eq!(flare_events_stats_availability_v1(
            events_pointer(&events), ptr::null_mut()), 1);
        assert_eq!(flare_events_stats_availability_v1(
            ptr::null(), &mut empty), 1);
    }

    #[test]
    fn diagnostics_abi_reports_availability_and_json_samples() {
        let mut events = synthetic_events();
        events.diagnostics = flare_pipeline::SolveDiagnostics {
            counters: flare_pipeline::SolveCoverageCounters {
                generated: Some(2),
                unique: Some(1),
                disk_accepted: Some(1),
                stored: Some(1),
                summarized: Some(0),
                ..flare_pipeline::SolveCoverageCounters::default()
            },
            samples: vec![flare_pipeline::TraceSampleRecord {
                backend: "test",
                detector: 0,
                time: 1,
                sequence: 2,
                hit_triangles: vec![3, 4],
                direction: [1.0, 0.0, 0.0],
                rule_direction: [1.0, 0.0, 0.0],
                eye: [0.0, 1.0, 0.0],
                sun: [0.0, 0.0, 1.0],
                throughput: 0.5,
                distance: 10.0,
                luminance: 2500.0,
                theta: 15.0,
                flags: 1,
                fill: 0.25,
                limit: 0.266,
                accepted: false,
                reason: "solar_disk",
            }],
            dropped_samples: 3,
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
        };
        let mut output = FlareSolveDiagnosticsV1::default();
        assert_eq!(flare_solve_diagnostics_abi(), 1);
        assert_eq!(flare_events_diagnostics_v1(events_pointer(&events), &mut output), 0);
        assert_eq!(output.generated, 2);
        assert_eq!(output.traced, 0);
        assert_eq!(output.available_mask & DIAG_GENERATED, DIAG_GENERATED);
        assert_eq!(output.available_mask & DIAG_TRACED, 0);
        assert_eq!(output.sample_count, 1);
        assert_eq!(output.dropped_samples, 3);
        let mut required = 0_usize;
        assert_eq!(flare_event_diagnostic_sample_json(
            events_pointer(&events), 0, ptr::null_mut(), 0, &mut required), 0);
        assert!(required > 20);
        let mut bytes = vec![0_u8; required];
        let mut written = 0_usize;
        assert_eq!(flare_event_diagnostic_sample_json(
            events_pointer(&events), 0, bytes.as_mut_ptr(), bytes.len(), &mut written), 0);
        assert_eq!(written, required);
        let json = String::from_utf8(bytes).expect("JSON UTF-8");
        assert!(json.contains("\"reason\":\"solar_disk\""));
        assert!(json.contains("\"hit_triangles\":[3,4]"));
    }

    #[test]
    fn annual_assessment_returns_state_evidence_and_accounting() {
        let catalog = t0_catalog();
        let events = assessment_events(catalog.catalog.samples.len() as u32);
        let groups = [0_u32];
        let types = [flare_core::WINDOW_TYPE];
        let mut s2_time = [0_u8];
        let mut s2_lum = [0_u8];
        let mut s2_pass = [0_u8];
        let mut s2_cont = [0.0_f64];
        let mut s2_applicable = [0.0_f32];
        let mut s2_violation = [0.0_f32];
        let mut rule = [0_u32];
        let mut applicable = [0_u8];
        let mut coverage = [0_u8];
        let mut verdict = [0_u8];
        let mut evidence_status = [0_u8];
        let mut accepted = [0_u64];
        let mut retained = [0_u64];
        let mut summarized = [0_u64];
        let mut peak_0_15 = [0.0_f64];
        let mut peak_15_30 = [0.0_f64];
        let mut worst_b = [0.0_f64];
        let mut worst_limit = [0.0_f64];
        let mut worst_ratio = [0.0_f64];
        let mut worst_elevation = [0.0_f64];
        let mut worst_detector = [0_u32];
        let mut worst_sequence = [0_u32];
        let mut worst_time = [0_u32];
        let mut worst_face = [0_u32];
        let mut worst_tier = [0_u8];
        let mut segment_start = [0_i64];
        let mut segment_end = [0_i64];
        let mut assessment = FlareAnnualAssessmentBuffersV1 {
            rule_version: rule.as_mut_ptr(),
            applicability: applicable.as_mut_ptr(),
            coverage_status: coverage.as_mut_ptr(),
            evaluation_verdict: verdict.as_mut_ptr(),
            evidence_status: evidence_status.as_mut_ptr(),
            accepted_total: accepted.as_mut_ptr(),
            retained_rows: retained.as_mut_ptr(),
            summarized_total: summarized.as_mut_ptr(),
            peak_b_0_15: peak_0_15.as_mut_ptr(),
            peak_b_15_30: peak_15_30.as_mut_ptr(),
            worst_b: worst_b.as_mut_ptr(),
            worst_limit: worst_limit.as_mut_ptr(),
            worst_excess_ratio: worst_ratio.as_mut_ptr(),
            worst_elevation_deg: worst_elevation.as_mut_ptr(),
            worst_detector: worst_detector.as_mut_ptr(),
            worst_sequence: worst_sequence.as_mut_ptr(),
            worst_time_index: worst_time.as_mut_ptr(),
            worst_first_face: worst_face.as_mut_ptr(),
            worst_tier: worst_tier.as_mut_ptr(),
            worst_segment_start_microseconds: segment_start.as_mut_ptr(),
            worst_segment_end_microseconds: segment_end.as_mut_ptr(),
            ..FlareAnnualAssessmentBuffersV1::default()
        };
        assessment.s2.time_fail = s2_time.as_mut_ptr();
        assessment.s2.luminance_fail = s2_lum.as_mut_ptr();
        assessment.s2.pass = s2_pass.as_mut_ptr();
        assessment.s2.time_max_cont_min = s2_cont.as_mut_ptr();
        assessment.s2.peak_b_applicable = s2_applicable.as_mut_ptr();
        assessment.s2.peak_b_violation = s2_violation.as_mut_ptr();
        let mut segments = usize::MAX;
        let status = flare_annual_assessment_v1(
            events_pointer(&events),
            catalog_pointer(&catalog),
            groups.as_ptr(),
            1,
            types.as_ptr(),
            flare_core::STANDARD_CN_SHANGHAI as u32,
            0,
            5,
            ptr::null_mut(),
            0,
            &mut segments,
            ptr::null_mut(),
            &mut assessment,
        );
        assert_eq!(status, 0, "{}", message());
        assert_eq!(assessment.requested_time_stride, 5);
        assert_eq!(assessment.effective_time_stride, 5);
        assert_eq!(s2_time, [0]);
        assert_eq!(s2_lum, [1]);
        assert_eq!(s2_pass, [0]);
        assert_eq!(s2_cont, [5.0]);
        assert_eq!(s2_applicable, [3000.0]);
        assert_eq!(s2_violation, [3000.0]);
        assert_eq!(accepted, [2]);
        assert_eq!(retained, [2]);
        assert_eq!(summarized, [0]);
        assert_eq!(coverage, [ASSESSMENT_COVERAGE_COMPLETE]);
        assert_eq!(verdict, [ASSESSMENT_VERDICT_FAIL]);
        assert_eq!(evidence_status, [ASSESSMENT_COVERAGE_COMPLETE]);
        assert!((peak_0_15[0] - 3000.0).abs() < 1.0e-9);
        assert!((peak_15_30[0] - 0.0).abs() < 1.0e-9);
        assert_eq!(worst_b, [3000.0]);
        assert_eq!(worst_limit, [2000.0]);
        assert_eq!(worst_ratio, [1.5]);
        assert_eq!(worst_face, [11]);
        assert_eq!(worst_time, [0]);
        assert_eq!(worst_tier, [flare_core::S2_TIER_NEAR]);
        assert_eq!(rule, [FLARE_RULE_VERSION_CODE]);
        assert_eq!(segment_end[0] - segment_start[0], 5 * 60_000_000);
    }

    #[test]
    fn adaptive_incomplete_never_certifies_pass_but_keeps_observed_failure() {
        fn read_verdict(events: &FfiEvents, catalog: &FfiCatalog) -> (u8, u8) {
            let groups = [0_u32];
            let types = [flare_core::WINDOW_TYPE];
            let mut coverage = [u8::MAX];
            let mut verdict = [u8::MAX];
            let mut assessment = FlareAnnualAssessmentBuffersV1 {
                coverage_status: coverage.as_mut_ptr(),
                evaluation_verdict: verdict.as_mut_ptr(),
                ..FlareAnnualAssessmentBuffersV1::default()
            };
            let mut segments = 0_usize;
            let status = flare_annual_assessment_v1(
                events_pointer(events), catalog_pointer(catalog),
                groups.as_ptr(), 1, types.as_ptr(),
                flare_core::STANDARD_CN_SHANGHAI as u32,
                0, 1, ptr::null_mut(), 0, &mut segments,
                ptr::null_mut(), &mut assessment,
            );
            assert_eq!(status, 0, "{}", message());
            (coverage[0], verdict[0])
        }
        let catalog = t0_catalog();
        let empty = flare_core::EventColumns {
            s2_evidence_available: true,
            ..flare_core::EventColumns::default()
        };
        let mut pass = Box::new(FfiEvents {
            store: EventStore::new(
                empty, 1, catalog.catalog.samples.len() as u32, 1.0).expect("empty store"),
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        });
        pass.diagnostics.adaptive.incomplete = true;
        assert_eq!(read_verdict(&pass, &catalog),
            (ASSESSMENT_COVERAGE_INCOMPLETE, ASSESSMENT_VERDICT_UNKNOWN));
        let mut fail = assessment_events(catalog.catalog.samples.len() as u32);
        fail.diagnostics.adaptive.incomplete = true;
        assert_eq!(read_verdict(&fail, &catalog),
            (ASSESSMENT_COVERAGE_INCOMPLETE, ASSESSMENT_VERDICT_FAIL));
    }

    #[test]
    fn reaccept_rejects_a_different_catalog_content() {
        let candidates = Box::new(FfiCandidates {
            columns: CandidateColumns::default(),
            retained: true,
            detector_count: 1,
            time_count: 1,
            time_step_minutes: 1.0,
            catalog_fingerprint: 0,
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
            context: test_context(),
        });
        let catalog = t0_catalog();
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_build_event_store(
            candidates.as_ref() as *const FfiCandidates as *const c_void,
            catalog_pointer(&catalog),
            0.266,
            &mut handle,
        );
        assert_eq!(status, 1);
        assert!(handle.is_null());
        let message = unsafe { std::ffi::CStr::from_ptr(flare_last_error()) };
        assert!(message.to_string_lossy().contains("catalog content differs"));

        let matching = Box::new(FfiCandidates {
            columns: CandidateColumns::default(),
            retained: true,
            detector_count: 1,
            time_count: 1,
            time_step_minutes: 1.0,
            catalog_fingerprint: catalog_fingerprint(&catalog),
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
            context: test_context(),
        });
        let status = flare_build_event_store(
            matching.as_ref() as *const FfiCandidates as *const c_void,
            catalog_pointer(&catalog),
            0.266,
            &mut handle,
        );
        assert_eq!(status, 0);
        assert!(!handle.is_null());
        flare_event_release(handle);
    }

    #[test]
    fn solve_validation_rejects_bad_parameters_without_touching_vulkan() {
        let params = FlareSolveParams {
            solar_disk_degrees: 2.0,
            ..FlareSolveParams::default()
        };
        let mut candidates: *mut c_void = ptr::null_mut();
        let mut events: *mut c_void = ptr::null_mut();
        let mut stats = FlareSolveStats::default();
        // A null scene fails before the Vulkan device is touched.
        let status = flare_prepare_and_solve(
            ptr::null(), ptr::null(), ptr::null(), 0, &params,
            &mut candidates, &mut events, &mut stats,
        );
        assert_eq!(status, 1);
        assert!(candidates.is_null() && events.is_null());
        assert_eq!(stats.group_count, 0);
    }

    #[test]
    fn minute_series_reports_sparse_and_dense_rows() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let mut count = 0usize;
        assert_eq!(flare_minute_series(
            events_pointer(&events), catalog_pointer(&catalog), 0, 0,
            ptr::null_mut(), 0, &mut count,
        ), 0);
        assert_eq!(count, 2, "detector 0 has events at times 0 and 1");
        let mut rows = [FlareMinuteRow::default(); 3];
        assert_eq!(flare_minute_series(
            events_pointer(&events), catalog_pointer(&catalog), 0, 1,
            rows.as_mut_ptr(), rows.len(), &mut count,
        ), 0);
        assert_eq!(count, 3, "dense keeps the 3 catalog times here");
        assert_eq!(rows[0].time, 0);
        assert_eq!(rows[0].count, 1);
        assert_eq!(rows[0].severity, 1);
        assert_eq!(rows[1].count, 1);
        assert_eq!(rows[1].severity, 2, "the strong event wins the minute");
        assert!((rows[1].max_b - 3000.0).abs() < 1.0e-3);
        assert_eq!(rows[2].count, 0, "detector 0 has no event at time 2");
        assert_eq!(rows[2].severity, 0);
    }

    #[test]
    fn face_severity_filters_by_mode() {
        let context = Arc::new(SolveContext {
            detectors: vec![([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])],
            eyes: vec![[0.0, 0.0, 1.0]],
            groups: Vec::new(),
            sequences: Vec::new(),
            triangle_groups: Vec::new(),
            triangle_faces: Vec::new(),
            face_offsets: Vec::new(),
            face_count: 3,
            solar_disk: 0.266,
            trace: TraceOptions::default(),
            rough: None,
            rough_face_count: 0,
            rough_triangles: Vec::new(),
            rough_materials: Vec::new(),
            rough_visibility: std::sync::Mutex::new(vec![None; 1]),
            receiver_projection_available: false,
            stats_availability: 0,
        });
        let mut events = Box::new(FfiEvents {
            store: EventStore::new(
                flare_core::EventColumns::default(), 1, 1, 1.0).expect("store"),
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 1,
            context,
            face_severity: vec![3, 0, 2],
            face_severity_skipped: false,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        });
        let mut dense = [0u8; 3];
        let mut faces = 99usize;
        let mut face_count = 0u32;
        assert_eq!(flare_face_severity(
            events_pointer(&events), u32::MAX, 0,
            dense.as_mut_ptr(), dense.len(), &mut faces, &mut face_count,
        ), 0);
        assert_eq!(face_count, 3);
        assert_eq!(faces, 2);
        assert_eq!(dense, [3, 0, 2]);
        assert_eq!(flare_face_severity(
            events_pointer(&events), u32::MAX, 1,
            dense.as_mut_ptr(), dense.len(), &mut faces, &mut face_count,
        ), 0);
        assert_eq!(dense, [3, 0, 2], "slight+strong keeps both");
        assert_eq!(flare_face_severity(
            events_pointer(&events), u32::MAX, 2,
            dense.as_mut_ptr(), dense.len(), &mut faces, &mut face_count,
        ), 0);
        assert_eq!(dense, [3, 0, 0], "strong only");
        assert_eq!(faces, 1);
        events.face_severity_skipped = true;
        assert_ne!(flare_face_severity(
            events_pointer(&events), u32::MAX, 0,
            dense.as_mut_ptr(), dense.len(), &mut faces, &mut face_count,
        ), 0, "an incomplete map must not be returned as if it were valid");
    }

    #[test]
    fn geometry_metrics_read_summary_rows_at_stride_one() {
        let catalog = t0_catalog();
        let mut summary = flare_core::SummaryStore::new(
            1, 0, None, flare_core::DisabilityParams::default());
        summary.set_geom_row(0, flare_core::DetectorGeomMetrics {
            event_count: 7,
            two_bounce_event_count: 2,
            neg_elev_event_count: 1,
            min_dist_m: 3.5,
            ..flare_core::DetectorGeomMetrics::default()
        });
        let events = FfiEvents {
            store: EventStore::default(),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        };
        let types = [0u8];
        let mut out_count = 0_usize;
        let mut row = FlareDetectorGeomMetricsV1::default();
        let status = flare_read_detector_geometry_metrics(
            &events as *const FfiEvents as *const c_void,
            catalog_pointer(&catalog),
            types.as_ptr(),
            1,
            &mut row,
            1,
            &mut out_count,
        );
        assert_eq!(status, 0, "{}", message());
        assert_eq!(out_count, 1);
        assert_eq!(row.event_count, 7);
        assert_eq!(row.two_bounce_event_count, 2);
        assert_eq!(row.neg_elev_event_count, 1);
        assert!((row.min_dist_m - 3.5).abs() < 1e-12);

        let mut out_count = 0_usize;
        let status = flare_read_detector_geometry_metrics(
            &events as *const FfiEvents as *const c_void,
            catalog_pointer(&catalog),
            types.as_ptr(),
            2,
            &mut row,
            1,
            &mut out_count,
        );
        assert_eq!(status, 1);
        assert!(message().contains("stride 1"), "{}", message());
    }

    #[test]
    fn summary_annual_and_disability_presets_round_trip() {
        let catalog = t0_catalog();
        let mut summary = flare_core::SummaryStore::new(
            1, 0, None, flare_core::DisabilityParams::default());
        summary.set_annual_row(1, 0, flare_core::SummaryAnnualRow {
            event_count: 11,
            total_minutes: 12.0,
            slight_minutes: 2.0,
            strong_minutes: 10.0,
            rule_qualified_minutes: 7.0,
            max_b: 1234.5,
            over30_days: 3,
            max_continuous_minutes: 21.0,
            prohibited: 1,
            max_daily_minutes: 9.0,
            annual_hours: 1.25,
        });
        let mut preset = flare_core::DetectorDisability::default();
        preset.max_lv = 777.0;
        preset.max_ti = 42.0;
        preset.peak_irradiance = 555.0;
        preset.exceeded_minutes = 6.0;
        preset.exceeded_pct = 1.5;
        preset.exempted_minutes = 2.0;
        preset.max_daily_exceeded_minutes = 4.0;
        summary.set_disability_row(1, 0, preset);
        let events = FfiEvents {
            store: EventStore::new(flare_core::EventColumns::default(), 1, 1, 1.0)
                .expect("store"),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        };
        let groups = [0u32];
        let types = [0u8];
        let mut total = [0.0f64];
        let mut slight = [0.0f64];
        let mut strong = [0.0f64];
        let mut qualified = [0.0f64];
        let mut max_b = [0.0f32];
        let mut kind = [0u32];
        let mut over30 = [0u32];
        let mut continuous = [0.0f64];
        let mut prohibited = [0u8];
        let mut segment_targets = [0u32];
        let mut segment_starts = [0i64];
        let mut segment_ends = [0i64];
        let mut segment_minutes = [0.0f64];
        let mut buffers = FlareAnnualBuffers {
            total_minutes: total.as_mut_ptr(),
            slight_minutes: slight.as_mut_ptr(),
            strong_minutes: strong.as_mut_ptr(),
            rule_qualified_minutes: qualified.as_mut_ptr(),
            max_b: max_b.as_mut_ptr(),
            target_types: kind.as_mut_ptr(),
            over30_counts: over30.as_mut_ptr(),
            max_continuous_minutes: continuous.as_mut_ptr(),
            prohibited: prohibited.as_mut_ptr(),
            segment_targets: segment_targets.as_mut_ptr(),
            segment_starts: segment_starts.as_mut_ptr(),
            segment_ends: segment_ends.as_mut_ptr(),
            segment_minutes: segment_minutes.as_mut_ptr(),
        };
        let mut daily = [0.0f64];
        let mut hours = [0.0f64];
        let mut extras = FlareAnnualStandardBuffers {
            max_daily_minutes: daily.as_mut_ptr(),
            annual_hours: hours.as_mut_ptr(),
        };
        let mut written = 99usize;
        let status = flare_annual_with_standard_strided(
            events_pointer(&events),
            catalog_pointer(&catalog),
            groups.as_ptr(),
            1,
            types.as_ptr(),
            1,
            0,
            &mut buffers,
            segment_targets.len(),
            &mut written,
            &mut extras,
            1,
        );
        assert_eq!(status, 0, "{}", message());
        assert_eq!(written, 0);
        assert!((total[0] - 12.0).abs() < 1e-12);
        assert!((strong[0] - 10.0).abs() < 1e-12);
        assert!((max_b[0] - 1234.5).abs() < 1e-6);
        assert_eq!(over30[0], 3);
        assert_eq!(prohibited[0], 1);
        assert!((daily[0] - 9.0).abs() < 1e-12);
        assert!((hours[0] - 1.25).abs() < 1e-12);

        // Preset 1 = CIE 146 age 40, Lb 1000, exempt.
        let params = FlareDisabilityParams {
            age: 40.0,
            pigmentation_p: 0.5,
            lv_threshold: 500.0,
            adaptation_lb: 1000.0,
            exempt_direct_sun: 1,
            _pad: [0; 7],
        };
        let mut max_lv = [0.0f64];
        let mut max_ti = [0.0f64];
        let mut peak = [0.0f64];
        let mut exceeded = [0.0f64];
        let mut percent = [0.0f64];
        let mut exempted = [0.0f64];
        let mut daily_exceeded = [0.0f64];
        let mut buffers = FlareDisabilityBuffers {
            max_lv: max_lv.as_mut_ptr(),
            max_ti: max_ti.as_mut_ptr(),
            peak_irradiance: peak.as_mut_ptr(),
            exceeded_minutes: exceeded.as_mut_ptr(),
            exceeded_pct: percent.as_mut_ptr(),
            exempted_minutes: exempted.as_mut_ptr(),
        };
        let status = flare_disability_glare_v2_strided(
            events_pointer(&events),
            catalog_pointer(&catalog),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            &params,
            &mut buffers,
            0,
            daily_exceeded.as_mut_ptr(),
            1,
        );
        assert_eq!(status, 0, "{}", message());
        assert!((max_lv[0] - 777.0).abs() < 1e-12);
        assert!((exceeded[0] - 6.0).abs() < 1e-12);
        assert!((exempted[0] - 2.0).abs() < 1e-12);
        assert!((daily_exceeded[0] - 4.0).abs() < 1e-12);

        let custom = FlareDisabilityParams {
            age: 55.0,
            ..params
        };
        let status = flare_disability_glare_v2_strided(
            events_pointer(&events),
            catalog_pointer(&catalog),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            &custom,
            &mut buffers,
            0,
            daily_exceeded.as_mut_ptr(),
            1,
        );
        assert_eq!(status, 1);
        assert!(message().contains("presets"), "{}", message());
    }

    #[test]
    fn abi_is_four_and_disability_reader_scans_without_a_scene() {
        assert_eq!(flare_ffi_abi(), 4);
        let events = synthetic_events();
        let catalog = t0_catalog();
        let params = FlareDisabilityParams::default();
        let mut max_lv = [0.0f64; 2];
        let mut max_ti = [0.0f64; 2];
        let mut peak = [0.0f64; 2];
        let mut exceeded = [0.0f64; 2];
        let mut percent = [0.0f64; 2];
        let mut exempted = [-1.0f64; 2];
        let buffers = FlareDisabilityBuffers {
            max_lv: max_lv.as_mut_ptr(),
            max_ti: max_ti.as_mut_ptr(),
            peak_irradiance: peak.as_mut_ptr(),
            exceeded_minutes: exceeded.as_mut_ptr(),
            exceeded_pct: percent.as_mut_ptr(),
            exempted_minutes: exempted.as_mut_ptr(),
        };
        let status = flare_disability_glare(
            events_pointer(&events), catalog_pointer(&catalog), ptr::null(),
            ptr::null(), ptr::null(), &params,
            &buffers as *const FlareDisabilityBuffers as *mut FlareDisabilityBuffers,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        assert!(max_lv[0] > 500.0, "synthetic strong event: {}", max_lv[0]);
        assert!(max_ti[0] > 0.0);
        assert_eq!(exempted, [0.0, 0.0]);
        // Detector 1 has one unqualified 900 cd/m^2 event: it contributes a
        // small veiling luminance but never exceeds the 500 cd/m^2 threshold.
        assert!(max_lv[1] > 0.0 && max_lv[1] < 500.0, "lv1 {}", max_lv[1]);
        assert_eq!(exceeded[1], 0.0);

        // The exemption path needs a scene: reject instead of silently ignoring.
        let exempt = FlareDisabilityParams {
            exempt_direct_sun: 1,
            ..FlareDisabilityParams::default()
        };
        assert_eq!(flare_disability_glare(
            events_pointer(&events), catalog_pointer(&catalog), ptr::null(),
            ptr::null(), ptr::null(), &exempt,
            &buffers as *const FlareDisabilityBuffers as *mut FlareDisabilityBuffers,
        ), 1);
    }

    #[test]
    fn annual_group_reader_merges_detectors_sharing_a_target_id() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let groups = [0u32, 0u32];
        let types = [0u8];
        let mut total = [0.0f64; 2];
        let mut slight = [0.0f64; 2];
        let mut strong = [0.0f64; 2];
        let mut qualified = [0.0f64; 2];
        let mut max_b = [0.0f32; 2];
        let mut kinds = [7u32; 1];
        let mut over30 = [9u32; 1];
        let mut continuous = [-1.0f64; 1];
        let mut prohibited = [9u8; 1];
        let mut segment_targets = [99u32; 4];
        let mut segment_starts = [0i64; 4];
        let mut segment_ends = [0i64; 4];
        let mut segment_minutes = [0.0f64; 4];
        let buffers = FlareAnnualBuffers {
            total_minutes: total.as_mut_ptr(),
            slight_minutes: slight.as_mut_ptr(),
            strong_minutes: strong.as_mut_ptr(),
            rule_qualified_minutes: qualified.as_mut_ptr(),
            max_b: max_b.as_mut_ptr(),
            target_types: kinds.as_mut_ptr(),
            over30_counts: over30.as_mut_ptr(),
            max_continuous_minutes: continuous.as_mut_ptr(),
            prohibited: prohibited.as_mut_ptr(),
            segment_targets: segment_targets.as_mut_ptr(),
            segment_starts: segment_starts.as_mut_ptr(),
            segment_ends: segment_ends.as_mut_ptr(),
            segment_minutes: segment_minutes.as_mut_ptr(),
        };
        let mut written = 0usize;
        let status = flare_annual(
            events_pointer(&events), catalog_pointer(&catalog),
            groups.as_ptr(), 1, types.as_ptr(), 1,
            &buffers as *const FlareAnnualBuffers as *mut FlareAnnualBuffers,
            4, &mut written,
        );
        assert_eq!(status, 0, "{}", unsafe {
            std::ffi::CStr::from_ptr(flare_last_error()).to_string_lossy()
        });
        // Detector rows stay per detector.
        assert!((total[0] - 2.0).abs() < 1.0e-9);
        // The unqualified slight event still counts as impact for detector 1.
        assert!((total[1] - 1.0).abs() < 1.0e-9);
        assert_eq!(qualified[1], 0.0);
        assert!((qualified[0] - 2.0).abs() < 1.0e-9);
        // One target row for the shared id.
        assert_eq!(kinds[0], 0);
        assert_eq!(over30[0], 0);
        assert!((continuous[0] - 2.0).abs() < 1.0e-9);
        assert_eq!(prohibited[0], 0);
        assert_eq!(written, 1);
        assert_eq!(segment_targets[0], 0);
        assert!((segment_minutes[0] - 2.0).abs() < 1.0e-9);
    }
    /// 1.7.1: the standard reader at code 0 must equal the legacy export, and
    /// the daily/yearly extras must follow the window group.
    #[test]
    fn annual_standard_zero_matches_the_legacy_export() {
        let events = synthetic_events();
        let catalog = t0_catalog();
        let types = [0u8, 0u8];
        let mut total = [0.0f64; 2];
        let mut slight = [0.0f64; 2];
        let mut strong = [0.0f64; 2];
        let mut qualified = [0.0f64; 2];
        let mut max_b = [0.0f32; 2];
        let mut kinds = [0u32; 2];
        let mut over30 = [0u32; 2];
        let mut continuous = [0.0f64; 2];
        let mut prohibited = [0u8; 2];
        let mut seg_targets = [0u32; 4];
        let mut seg_starts = [0i64; 4];
        let mut seg_ends = [0i64; 4];
        let mut seg_minutes = [0.0f64; 4];
        let buffers = FlareAnnualBuffers {
            total_minutes: total.as_mut_ptr(),
            slight_minutes: slight.as_mut_ptr(),
            strong_minutes: strong.as_mut_ptr(),
            rule_qualified_minutes: qualified.as_mut_ptr(),
            max_b: max_b.as_mut_ptr(),
            target_types: kinds.as_mut_ptr(),
            over30_counts: over30.as_mut_ptr(),
            max_continuous_minutes: continuous.as_mut_ptr(),
            prohibited: prohibited.as_mut_ptr(),
            segment_targets: seg_targets.as_mut_ptr(),
            segment_starts: seg_starts.as_mut_ptr(),
            segment_ends: seg_ends.as_mut_ptr(),
            segment_minutes: seg_minutes.as_mut_ptr(),
        };
        let mut written = 0usize;
        let status = flare_annual(
            events_pointer(&events), catalog_pointer(&catalog),
            ptr::null(), 0, types.as_ptr(), 1,
            &buffers as *const FlareAnnualBuffers as *mut FlareAnnualBuffers,
            4, &mut written);
        assert_eq!(status, 0, "{}", message());

        let mut standard_total = [0.0f64; 2];
        let mut standard_qualified = [0.0f64; 2];
        let mut standard_max_b = [0.0f32; 2];
        let mut standard_kinds = [0u32; 2];
        let mut standard_over30 = [0u32; 2];
        let mut standard_continuous = [0.0f64; 2];
        let mut standard_prohibited = [0u8; 2];
        let mut standard_seg_targets = [0u32; 4];
        let mut standard_seg_starts = [0i64; 4];
        let mut standard_seg_ends = [0i64; 4];
        let mut standard_seg_minutes = [0.0f64; 4];
        let mut max_daily = [0.0f64; 2];
        let mut annual_hours = [0.0f64; 2];
        let standard_buffers = FlareAnnualBuffers {
            total_minutes: standard_total.as_mut_ptr(),
            slight_minutes: ptr::null_mut(),
            strong_minutes: ptr::null_mut(),
            rule_qualified_minutes: standard_qualified.as_mut_ptr(),
            max_b: standard_max_b.as_mut_ptr(),
            target_types: standard_kinds.as_mut_ptr(),
            over30_counts: standard_over30.as_mut_ptr(),
            max_continuous_minutes: standard_continuous.as_mut_ptr(),
            prohibited: standard_prohibited.as_mut_ptr(),
            segment_targets: standard_seg_targets.as_mut_ptr(),
            segment_starts: standard_seg_starts.as_mut_ptr(),
            segment_ends: standard_seg_ends.as_mut_ptr(),
            segment_minutes: standard_seg_minutes.as_mut_ptr(),
        };
        let extras = FlareAnnualStandardBuffers {
            max_daily_minutes: max_daily.as_mut_ptr(),
            annual_hours: annual_hours.as_mut_ptr(),
        };
        let mut standard_written = 0usize;
        let status = flare_annual_with_standard(
            events_pointer(&events), catalog_pointer(&catalog),
            ptr::null(), 0, types.as_ptr(), 0, 1,
            &standard_buffers as *const FlareAnnualBuffers as *mut FlareAnnualBuffers,
            4, &mut standard_written,
            &extras as *const FlareAnnualStandardBuffers
                as *mut FlareAnnualStandardBuffers);
        assert_eq!(status, 0, "{}", message());
        assert_eq!(standard_written, written);
        assert_eq!(standard_total, total);
        assert_eq!(standard_qualified, qualified);
        assert_eq!(standard_max_b, max_b);
        assert_eq!(standard_kinds, kinds);
        assert_eq!(standard_over30, over30);
        assert_eq!(standard_continuous, continuous);
        assert_eq!(standard_prohibited, prohibited);
        assert_eq!(standard_seg_starts, seg_starts);
        assert_eq!(standard_seg_ends, seg_ends);
        assert_eq!(standard_seg_minutes, seg_minutes);
        // Two qualified minutes on day 0 belong to window group 0.
        assert_eq!(max_daily, [2.0, 0.0]);
        assert_eq!(annual_hours, [2.0 / 60.0, 0.0]);

        // Standard 1 follows the CN bit, which these synthetic rows lack.
        let status = flare_annual_with_standard(
            events_pointer(&events), catalog_pointer(&catalog),
            ptr::null(), 0, types.as_ptr(), 1, 0,
            &standard_buffers as *const FlareAnnualBuffers as *mut FlareAnnualBuffers,
            4, &mut standard_written,
            &extras as *const FlareAnnualStandardBuffers
                as *mut FlareAnnualStandardBuffers);
        assert_eq!(status, 0, "{}", message());
        assert_eq!(standard_qualified, [0.0, 0.0]);
        assert_eq!(max_daily, [0.0, 0.0]);
    }

    /// 1.7.1: explicit-date catalogs and their true solar time are reachable
    /// through the C ABI.
    #[test]
    fn explicit_date_catalog_and_true_solar_time_round_trip() {
        let months = [3u32, 6, 9, 12];
        let days = [20u32, 21, 23, 22];
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_catalog_create_with_dates(
            2001, 22.55, 114.10, 8.0,
            months.as_ptr(), days.as_ptr(), months.len(),
            ptr::null(), 0,
            10.0, 1.0,
            &mut handle,
        );
        assert_eq!(status, 0, "{}", message());
        let mut count = 0u32;
        assert_eq!(flare_catalog_count(handle, &mut count), 0);
        assert!(count > 4 * 300, "only {count} samples");
        let mut at = 0.0f64;
        assert_eq!(flare_catalog_true_solar_hour(handle, 0, &mut at), 0);
        assert!(at > 0.0 && at < 24.0, "AT {at}");
        assert_eq!(flare_true_solar_hour(
            2001, 12, 22, 12.0 * 3600.0, 114.10, 8.0, &mut at), 0);
        assert!(at > 0.0 && at < 24.0, "AT {at}");
        flare_catalog_release(handle);
    }

    #[test]
    fn apparent_catalog_entry_samples_sixty_at_minutes() {
        assert_eq!(flare_apparent_catalog_abi(), 1);
        let months = [6u32];
        let days = [21u32];
        let hours = [12u32];
        let mut handle: *mut c_void = ptr::null_mut();
        let status = flare_catalog_create_apparent_v1(
            2001, 22.55, 114.10, 8.0,
            months.as_ptr(), days.as_ptr(), 1,
            hours.as_ptr(), hours.len(),
            10.0, 1.0,
            &mut handle,
        );
        assert_eq!(status, 0, "{}", message());
        let mut count = 0u32;
        assert_eq!(flare_catalog_count(handle, &mut count), 0);
        assert_eq!(count, 60);
        let mut at = 0.0f64;
        assert_eq!(flare_catalog_true_solar_hour(handle, 0, &mut at), 0);
        assert!((at - 12.0).abs() < 1.0e-9, "AT {at}");
        assert_eq!(flare_catalog_true_solar_hour(handle, 59, &mut at), 0);
        let expected = 12.0 + 59.0 / 60.0;
        assert!((at - expected).abs() < 1.0e-9, "AT {at} vs {expected}");
        flare_catalog_release(handle);
    }

    // -----------------------------------------------------------------
    // 1.12.2 Annual bundle differential tests
    // -----------------------------------------------------------------

    fn bundle_compat_events() -> Box<FfiEvents> {
        let catalog = t0_catalog();
        let time_count = catalog.catalog.samples.len() as u32;
        let mut events = flare_core::EventColumns::default();
        let all = flare_core::STANDARD_FLAG_CN_NATIONAL
            | flare_core::STANDARD_FLAG_CN_SHANGHAI
            | flare_core::STANDARD_FLAG_DE_LAI
            | flare_core::STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED;
        let rows = [
            (0_u32, 0_u32, 0_u32, flare_core::STRONG, true,
             3000.0_f32, 10.0_f64, 11_u32, all),
            (0_u32, 1_u32, 1_u32, flare_core::STRONG, true,
             5000.0_f32, 20.0_f64, 22_u32, all),
            (1_u32, 0_u32, 2_u32, flare_core::SLIGHT, true,
             2500.0_f32, 35.0_f64, 33_u32,
             flare_core::STANDARD_FLAG_CN_NATIONAL
                | flare_core::STANDARD_FLAG_CN_SHANGHAI
                | flare_core::STANDARD_FLAG_DE_LAI
                | flare_core::STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED),
            (1_u32, 1_u32, 4_u32, flare_core::STRONG, false,
             800.0_f32, 60.0_f64, 44_u32, flare_core::STANDARD_FLAG_DE_LAI),
        ];
        for (detector, sequence, time, severity, rule_qualified,
             luminance, elevation, face, flags) in rows {
            events.push_with_standard(
                detector, sequence, time, severity, rule_qualified,
                luminance, 5.0, 1.0, flags);
            let direction = [
                0.0,
                elevation.to_radians().cos(),
                elevation.to_radians().sin(),
            ];
            events.s2_evidence.push(flare_core::S2EventEvidence::new(
                direction, f64::from(luminance), face));
            events.s2_evidence_available = true;
        }
        Box::new(FfiEvents {
            store: EventStore::new(events, 2, time_count, 1.0)
                .expect("bundle events store"),
            summary: None,
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        })
    }

    #[derive(Clone)]
    struct AnnualOut {
        detector_count: usize,
        group_count: usize,
        total: Vec<f64>,
        slight: Vec<f64>,
        strong: Vec<f64>,
        qualified: Vec<f64>,
        max_b: Vec<f32>,
        kinds: Vec<u32>,
        over30: Vec<u32>,
        continuous: Vec<f64>,
        prohibited: Vec<u8>,
        max_daily: Vec<f64>,
        annual_hours: Vec<f64>,
        seg_targets: Vec<u32>,
        seg_starts: Vec<i64>,
        seg_ends: Vec<i64>,
        seg_minutes: Vec<f64>,
        written: usize,
    }

    impl AnnualOut {
        fn new(detectors: usize, groups: usize, segment_cap: usize) -> Self {
            Self {
                detector_count: detectors,
                group_count: groups,
                total: vec![0.25; detectors],
                slight: vec![0.25; detectors],
                strong: vec![0.25; detectors],
                qualified: vec![0.25; detectors],
                max_b: vec![-7.0; detectors],
                kinds: vec![7; groups],
                over30: vec![7; groups],
                continuous: vec![-7.0; groups],
                prohibited: vec![7; groups],
                max_daily: vec![-7.0; groups],
                annual_hours: vec![-7.0; groups],
                seg_targets: vec![7; segment_cap],
                seg_starts: vec![-7; segment_cap],
                seg_ends: vec![-7; segment_cap],
                seg_minutes: vec![-7.0; segment_cap],
                written: 0,
            }
        }

        fn buffers(&mut self) -> FlareAnnualBuffers {
            FlareAnnualBuffers {
                total_minutes: self.total.as_mut_ptr(),
                slight_minutes: self.slight.as_mut_ptr(),
                strong_minutes: self.strong.as_mut_ptr(),
                rule_qualified_minutes: self.qualified.as_mut_ptr(),
                max_b: self.max_b.as_mut_ptr(),
                target_types: self.kinds.as_mut_ptr(),
                over30_counts: self.over30.as_mut_ptr(),
                max_continuous_minutes: self.continuous.as_mut_ptr(),
                prohibited: self.prohibited.as_mut_ptr(),
                segment_targets: self.seg_targets.as_mut_ptr(),
                segment_starts: self.seg_starts.as_mut_ptr(),
                segment_ends: self.seg_ends.as_mut_ptr(),
                segment_minutes: self.seg_minutes.as_mut_ptr(),
            }
        }

        fn extras(&mut self) -> FlareAnnualStandardBuffers {
            FlareAnnualStandardBuffers {
                max_daily_minutes: self.max_daily.as_mut_ptr(),
                annual_hours: self.annual_hours.as_mut_ptr(),
            }
        }

        fn assert_same(&self, other: &Self, label: &str) {
            assert_eq!(self.written, other.written, "{label}: segment count");
            assert_bits_f64(&self.total, &other.total, &format!("{label}: total"));
            assert_bits_f64(&self.slight, &other.slight, &format!("{label}: slight"));
            assert_bits_f64(&self.strong, &other.strong, &format!("{label}: strong"));
            assert_bits_f64(&self.qualified, &other.qualified, &format!("{label}: qualified"));
            assert_bits_f32(&self.max_b, &other.max_b, &format!("{label}: max_b"));
            assert_eq!(self.kinds, other.kinds, "{label}: kinds");
            assert_eq!(self.over30, other.over30, "{label}: over30");
            assert_bits_f64(&self.continuous, &other.continuous, &format!("{label}: continuous"));
            assert_eq!(self.prohibited, other.prohibited, "{label}: prohibited");
            assert_bits_f64(&self.max_daily, &other.max_daily, &format!("{label}: max_daily"));
            assert_bits_f64(&self.annual_hours, &other.annual_hours, &format!("{label}: annual_hours"));
            assert_eq!(self.seg_targets, other.seg_targets, "{label}: seg_targets");
            assert_eq!(self.seg_starts, other.seg_starts, "{label}: seg_starts");
            assert_eq!(self.seg_ends, other.seg_ends, "{label}: seg_ends");
            assert_bits_f64(&self.seg_minutes, &other.seg_minutes, &format!("{label}: seg_minutes"));
        }
    }

    #[derive(Clone)]
    struct AssessmentOut {
        count: usize,
        requested_stride: u32,
        effective_stride: u32,
        s2_time: Vec<u8>,
        s2_lum: Vec<u8>,
        s2_pass: Vec<u8>,
        s2_cont: Vec<f64>,
        s2_applicable: Vec<f32>,
        s2_violation: Vec<f32>,
        rule: Vec<u32>,
        applicable: Vec<u8>,
        coverage: Vec<u8>,
        verdict: Vec<u8>,
        evidence_status: Vec<u8>,
        accepted: Vec<u64>,
        retained: Vec<u64>,
        summarized: Vec<u64>,
        peak0: Vec<f64>,
        peak15: Vec<f64>,
        worst_b: Vec<f64>,
        worst_limit: Vec<f64>,
        worst_ratio: Vec<f64>,
        worst_elevation: Vec<f64>,
        worst_detector: Vec<u32>,
        worst_sequence: Vec<u32>,
        worst_time: Vec<u32>,
        worst_face: Vec<u32>,
        worst_tier: Vec<u8>,
        seg_start: Vec<i64>,
        seg_end: Vec<i64>,
    }

    impl AssessmentOut {
        fn new(count: usize, sentinel: bool) -> Self {
            let u8v = if sentinel { 0xA5 } else { 0 };
            let f64v = if sentinel { 1.2345e300 } else { 0.0 };
            let f32v = if sentinel { 1.2345e30 } else { 0.0 };
            let u32v = if sentinel { 0xDEAD_BEEF } else { 0 };
            let u64v = if sentinel { 0xDEAD_BEEF_1234_5678 } else { 0 };
            let i64v = if sentinel { 777_777 } else { 0 };
            Self {
                count,
                requested_stride: 0,
                effective_stride: 0,
                s2_time: vec![u8v; count],
                s2_lum: vec![u8v; count],
                s2_pass: vec![u8v; count],
                s2_cont: vec![f64v; count],
                s2_applicable: vec![f32v; count],
                s2_violation: vec![f32v; count],
                rule: vec![u32v; count],
                applicable: vec![u8v; count],
                coverage: vec![u8v; count],
                verdict: vec![u8v; count],
                evidence_status: vec![u8v; count],
                accepted: vec![u64v; count],
                retained: vec![u64v; count],
                summarized: vec![u64v; count],
                peak0: vec![f64v; count],
                peak15: vec![f64v; count],
                worst_b: vec![f64v; count],
                worst_limit: vec![f64v; count],
                worst_ratio: vec![f64v; count],
                worst_elevation: vec![f64v; count],
                worst_detector: vec![u32v; count],
                worst_sequence: vec![u32v; count],
                worst_time: vec![u32v; count],
                worst_face: vec![u32v; count],
                worst_tier: vec![u8v; count],
                seg_start: vec![i64v; count],
                seg_end: vec![i64v; count],
            }
        }

        fn buffers(&mut self) -> FlareAnnualAssessmentBuffersV1 {
            let mut buffers = FlareAnnualAssessmentBuffersV1 {
                rule_version: self.rule.as_mut_ptr(),
                applicability: self.applicable.as_mut_ptr(),
                coverage_status: self.coverage.as_mut_ptr(),
                evaluation_verdict: self.verdict.as_mut_ptr(),
                evidence_status: self.evidence_status.as_mut_ptr(),
                accepted_total: self.accepted.as_mut_ptr(),
                retained_rows: self.retained.as_mut_ptr(),
                summarized_total: self.summarized.as_mut_ptr(),
                peak_b_0_15: self.peak0.as_mut_ptr(),
                peak_b_15_30: self.peak15.as_mut_ptr(),
                worst_b: self.worst_b.as_mut_ptr(),
                worst_limit: self.worst_limit.as_mut_ptr(),
                worst_excess_ratio: self.worst_ratio.as_mut_ptr(),
                worst_elevation_deg: self.worst_elevation.as_mut_ptr(),
                worst_detector: self.worst_detector.as_mut_ptr(),
                worst_sequence: self.worst_sequence.as_mut_ptr(),
                worst_time_index: self.worst_time.as_mut_ptr(),
                worst_first_face: self.worst_face.as_mut_ptr(),
                worst_tier: self.worst_tier.as_mut_ptr(),
                worst_segment_start_microseconds: self.seg_start.as_mut_ptr(),
                worst_segment_end_microseconds: self.seg_end.as_mut_ptr(),
                ..FlareAnnualAssessmentBuffersV1::default()
            };
            buffers.s2.time_fail = self.s2_time.as_mut_ptr();
            buffers.s2.luminance_fail = self.s2_lum.as_mut_ptr();
            buffers.s2.pass = self.s2_pass.as_mut_ptr();
            buffers.s2.time_max_cont_min = self.s2_cont.as_mut_ptr();
            buffers.s2.peak_b_applicable = self.s2_applicable.as_mut_ptr();
            buffers.s2.peak_b_violation = self.s2_violation.as_mut_ptr();
            buffers
        }

        fn assert_core_same(&self, other: &Self, label: &str) {
            assert_eq!(self.requested_stride, other.requested_stride, "{label}: req stride");
            assert_eq!(self.effective_stride, other.effective_stride, "{label}: eff stride");
            assert_eq!(self.rule, other.rule, "{label}: rule");
            assert_eq!(self.applicable, other.applicable, "{label}: applicable");
            assert_eq!(self.coverage, other.coverage, "{label}: coverage");
            assert_eq!(self.verdict, other.verdict, "{label}: verdict");
            assert_eq!(self.accepted, other.accepted, "{label}: accepted");
            assert_eq!(self.retained, other.retained, "{label}: retained");
            assert_eq!(self.summarized, other.summarized, "{label}: summarized");
        }

        fn assert_same(&self, other: &Self, label: &str) {
            self.assert_core_same(other, label);
            assert_eq!(self.s2_time, other.s2_time, "{label}: s2_time");
            assert_eq!(self.s2_lum, other.s2_lum, "{label}: s2_lum");
            assert_eq!(self.s2_pass, other.s2_pass, "{label}: s2_pass");
            assert_bits_f64(&self.s2_cont, &other.s2_cont, &format!("{label}: s2_cont"));
            assert_bits_f32(&self.s2_applicable, &other.s2_applicable, &format!("{label}: s2_applicable"));
            assert_bits_f32(&self.s2_violation, &other.s2_violation, &format!("{label}: s2_violation"));
            assert_eq!(self.evidence_status, other.evidence_status, "{label}: evidence_status");
            assert_bits_f64(&self.peak0, &other.peak0, &format!("{label}: peak0"));
            assert_bits_f64(&self.peak15, &other.peak15, &format!("{label}: peak15"));
            assert_bits_f64(&self.worst_b, &other.worst_b, &format!("{label}: worst_b"));
            assert_bits_f64(&self.worst_limit, &other.worst_limit, &format!("{label}: worst_limit"));
            assert_bits_f64(&self.worst_ratio, &other.worst_ratio, &format!("{label}: worst_ratio"));
            assert_bits_f64(&self.worst_elevation, &other.worst_elevation, &format!("{label}: worst_elevation"));
            assert_eq!(self.worst_detector, other.worst_detector, "{label}: worst_detector");
            assert_eq!(self.worst_sequence, other.worst_sequence, "{label}: worst_sequence");
            assert_eq!(self.worst_time, other.worst_time, "{label}: worst_time");
            assert_eq!(self.worst_face, other.worst_face, "{label}: worst_face");
            assert_eq!(self.worst_tier, other.worst_tier, "{label}: worst_tier");
            assert_eq!(self.seg_start, other.seg_start, "{label}: seg_start");
            assert_eq!(self.seg_end, other.seg_end, "{label}: seg_end");
        }
    }

    fn assert_bits_f64(first: &[f64], second: &[f64], label: &str) {
        assert_eq!(first.len(), second.len(), "{label}: len");
        for index in 0..first.len() {
            assert_eq!(
                first[index].to_bits(), second[index].to_bits(),
                "{label}[{index}]: {} vs {}", first[index], second[index]);
        }
    }

    fn assert_bits_f32(first: &[f32], second: &[f32], label: &str) {
        assert_eq!(first.len(), second.len(), "{label}: len");
        for index in 0..first.len() {
            assert_eq!(
                first[index].to_bits(), second[index].to_bits(),
                "{label}[{index}]: {} vs {}", first[index], second[index]);
        }
    }

    fn old_annual(
        events: &FfiEvents,
        catalog: &FfiCatalog,
        groups: &[u32],
        types: &[u8],
        standard: u32,
        include_segments: u32,
        stride: u32,
        segment_cap: usize,
    ) -> AnnualOut {
        let detector_count = groups.len();
        let group_count = types.len();
        let mut out = AnnualOut::new(detector_count, group_count, segment_cap);
        let mut buffers = out.buffers();
        let mut extras = out.extras();
        let mut written = 0usize;
        let status = flare_annual_with_standard_strided(
            events_pointer(events), catalog_pointer(catalog),
            groups.as_ptr(), group_count as u32, types.as_ptr(),
            standard, include_segments, &mut buffers, segment_cap,
            &mut written, &mut extras, stride,
        );
        assert_eq!(status, 0, "{}", message());
        out.written = written;
        out
    }

    fn old_assessment(
        events: &FfiEvents,
        catalog: &FfiCatalog,
        groups: &[u32],
        types: &[u8],
        standard: u32,
        stride: u32,
    ) -> AssessmentOut {
        let group_count = types.len();
        let mut out = AssessmentOut::new(group_count, false);
        let mut buffers = out.buffers();
        let mut segments = usize::MAX;
        let status = flare_annual_assessment_v1(
            events_pointer(events), catalog_pointer(catalog),
            groups.as_ptr(), group_count as u32, types.as_ptr(),
            standard, 0, stride, ptr::null_mut(), 0, &mut segments,
            ptr::null_mut(), &mut buffers,
        );
        assert_eq!(status, 0, "{}", message());
        out.requested_stride = buffers.requested_time_stride;
        out.effective_stride = buffers.effective_time_stride;
        out
    }

    fn bundle_read(
        events: &FfiEvents,
        catalog: &FfiCatalog,
        groups: &[u32],
        types: &[u8],
        standard: u32,
        include_segments: u32,
        stride: u32,
        include_s2_evidence: u32,
        segment_cap: usize,
        include_annual: bool,
        include_assessment: bool,
        sentinel: bool,
    ) -> (Option<AnnualOut>, Option<AssessmentOut>, usize) {
        let detector_count = groups.len();
        let group_count = types.len();
        let mut annual = if include_annual {
            Some(AnnualOut::new(detector_count, group_count, segment_cap))
        } else {
            None
        };
        let mut assessment = if include_assessment {
            Some(AssessmentOut::new(group_count, sentinel))
        } else {
            None
        };
        let mut annual_buffers = FlareAnnualBuffers::default();
        let mut extras_buffers = FlareAnnualStandardBuffers::default();
        let mut assessment_buffers = FlareAnnualAssessmentBuffersV1::default();
        let mut annual_ptr = ptr::null_mut();
        let mut extras_ptr = ptr::null_mut();
        let mut assessment_ptr = ptr::null_mut();
        if let Some(out) = annual.as_mut() {
            annual_buffers = out.buffers();
            extras_buffers = out.extras();
            annual_ptr = &mut annual_buffers;
            extras_ptr = &mut extras_buffers;
        }
        if let Some(out) = assessment.as_mut() {
            assessment_buffers = out.buffers();
            assessment_ptr = &mut assessment_buffers;
        }
        let mut written = 0usize;
        let written_ptr = if include_annual {
            &mut written as *mut usize
        } else {
            ptr::null_mut()
        };
        let status = flare_annual_bundle_v1(
            events_pointer(events), catalog_pointer(catalog),
            groups.as_ptr(), group_count as u32, types.as_ptr(),
            standard, include_segments, stride, include_s2_evidence,
            annual_ptr,
            if include_annual { segment_cap } else { 0 },
            written_ptr,
            extras_ptr,
            assessment_ptr,
        );
        assert_eq!(status, 0, "{}", message());
        if let Some(out) = annual.as_mut() {
            out.written = written;
        }
        if let Some(out) = assessment.as_mut() {
            out.requested_stride = assessment_buffers.requested_time_stride;
            out.effective_stride = assessment_buffers.effective_time_stride;
        }
        (annual, assessment, written)
    }

    #[test]
    fn annual_bundle_matches_legacy_for_all_standards_and_strides() {
        let catalog = t0_catalog();
        let events = bundle_compat_events();
        let group_cases: [(&[u32], &[u8]); 2] = [
            (&[0_u32, 1_u32], &[0_u8, 0_u8]),
            (&[0_u32, 0_u32], &[0_u8]),
        ];
        for (groups, types) in group_cases {
            for standard in 0..=3_u32 {
                for &(segments, stride) in &[(0_u32, 1_u32), (1, 1), (1, 2), (0, 2)] {
                    let label = format!(
                        "std={standard} seg={segments} stride={stride} groups={}",
                        types.len());
                    let old_annual = old_annual(
                        &events, &catalog, groups, types, standard, segments, stride, 64);
                    let old_assessment = old_assessment(
                        &events, &catalog, groups, types, standard, stride);
                    let (annual, assessment, _) = bundle_read(
                        &events, &catalog, groups, types, standard, segments, stride,
                        1, 64, true, true, false);
                    annual.expect("annual").assert_same(&old_annual, &label);
                    assessment.expect("assessment")
                        .assert_same(&old_assessment, &label);
                    // Public ReadAnnualAssessment shape: assessment only,
                    // no Annual buffer and no segment allocation.
                    let (none_annual, only_assessment, _) = bundle_read(
                        &events, &catalog, groups, types, standard, 0, stride,
                        1, 0, false, true, false);
                    assert!(none_annual.is_none());
                    only_assessment.expect("assessment-only")
                        .assert_same(&old_assessment, &label);

                    // Segment count query must match the actual segment count.
                    let mut required = usize::MAX;
                    let status = flare_annual_bundle_v1(
                        events_pointer(&events), catalog_pointer(&catalog),
                        groups.as_ptr(), types.len() as u32, types.as_ptr(),
                        standard, segments, stride, 0,
                        ptr::null_mut(), 0, &mut required,
                        ptr::null_mut(), ptr::null_mut(),
                    );
                    assert_eq!(status, 0, "{}", message());
                    assert_eq!(required, old_annual.written, "{label}: count query");
                }
            }
        }
    }

    #[test]
    fn annual_bundle_lean_assessment_skips_s2_evidence() {
        let catalog = t0_catalog();
        let events = bundle_compat_events();
        let groups = [0_u32, 1_u32];
        let types = [0_u8, 0_u8];
        for standard in [1_u32, 3] {
            let label = format!("lean std={standard}");
            let old_annual = old_annual(
                &events, &catalog, &groups, &types, standard, 1, 1, 64);
            let old_assessment = old_assessment(
                &events, &catalog, &groups, &types, standard, 1);
            let (annual, assessment, _) = bundle_read(
                &events, &catalog, &groups, &types, standard, 1, 1,
                0, 64, true, true, true);
            annual.expect("annual").assert_same(&old_annual, &label);
            let assessment = assessment.expect("assessment");
            assessment.assert_core_same(&old_assessment, &label);
            // Evidence-dependent fields must stay untouched in lean mode.
            assert!(assessment.s2_time.iter().all(|&value| value == 0xA5));
            assert!(assessment.s2_lum.iter().all(|&value| value == 0xA5));
            assert!(assessment.s2_pass.iter().all(|&value| value == 0xA5));
            assert!(assessment.evidence_status.iter().all(|&value| value == 0xA5));
            assert!(assessment.peak0.iter().all(|&value| value == 1.2345e300));
            assert!(assessment.worst_b.iter().all(|&value| value == 1.2345e300));
        }
    }

    #[test]
    fn annual_bundle_sweep_counts_collapse_repeated_analyses() {
        let catalog = t0_catalog();
        let events = bundle_compat_events();
        let groups = [0_u32, 1_u32];
        let types = [0_u8, 0_u8];
        // Old S2 assessment: requested std2 + S2 sweep + evidence sweep (3).
        reset_annual_sweep_counter();
        let _ = old_assessment(
            &events, &catalog, &groups, &types, 2, 1);
        assert_eq!(annual_sweep_counter(), 3, "legacy S2 assessment sweeps");
        // Old S1 assessment: std1 + S2 + evidence + extra std1 (4).
        reset_annual_sweep_counter();
        let _ = old_assessment(
            &events, &catalog, &groups, &types, 1, 1);
        assert_eq!(annual_sweep_counter(), 4, "legacy S1 assessment sweeps");

        for (standard, s2_evidence, expected) in [
            (0_u32, 0_u32, 1_u64),
            (1, 0, 1),
            (1, 1, 2),
            (2, 0, 1),
            (2, 1, 1),
            (3, 0, 1),
            (3, 1, 2),
        ] {
            reset_annual_sweep_counter();
            let (_, _, _) = bundle_read(
                &events, &catalog, &groups, &types, standard, 0, 1,
                s2_evidence, 64, true, true, false);
            assert_eq!(
                annual_sweep_counter(), expected,
                "bundle std={standard} s2={s2_evidence}");
        }
        // Assessment-only S2 (S2 Evidence battery shape) is one sweep.
        reset_annual_sweep_counter();
        let (_, assessment, _) = bundle_read(
            &events, &catalog, &groups, &types, 2, 0, 1,
            1, 0, false, true, false);
        assert!(assessment.is_some());
        assert_eq!(annual_sweep_counter(), 1);
        // Assessment-only standard 3 with full legacy S2 evidence is one S2
        // sweep; no discarded standard-3 analysis.
        reset_annual_sweep_counter();
        let (_, assessment, _) = bundle_read(
            &events, &catalog, &groups, &types, 3, 0, 1,
            1, 0, false, true, false);
        assert!(assessment.is_some());
        assert_eq!(annual_sweep_counter(), 1);
    }

    #[test]
    fn annual_bundle_matches_legacy_summary_path() {
        let catalog = t0_catalog();
        let mut summary = flare_core::SummaryStore::new(
            1, 0, None, flare_core::DisabilityParams::default());
        for standard in 0..4_u32 {
            summary.set_annual_row(standard as usize, 0, flare_core::SummaryAnnualRow {
                event_count: 11 + u64::from(standard),
                total_minutes: 12.0 + standard as f64,
                slight_minutes: 2.0,
                strong_minutes: 10.0,
                rule_qualified_minutes: 7.0,
                max_b: 1234.5,
                over30_days: if standard == 1 { 2 } else { 0 },
                max_continuous_minutes: 21.0,
                prohibited: if standard == 0 { 1 } else { 0 },
                max_daily_minutes: 9.0,
                annual_hours: 1.25,
            });
        }
        summary.set_s2_row(0, flare_core::SummaryS2Row {
            time_fail: 1,
            luminance_fail: 0,
            pass: 0,
            time_max_cont_min: 31.0,
            peak_b_applicable: 2500.0,
            peak_b_violation: 0.0,
            peak_b_0_15: 2500.0,
            peak_b_15_30: 0.0,
            worst_luminance: Some(flare_core::S2WorstEvent {
                detector: 0,
                time_index: 1,
                sequence_index: 2,
                first_face: 3,
                tier: flare_core::S2_TIER_NEAR,
                luminance: 2500.0,
                limit: 2000.0,
                excess_ratio: 1.25,
                elevation_deg: 10.0,
            }),
            worst_segment: Some(flare_core::Segment {
                start_microseconds: 0,
                end_microseconds: 31 * 60_000_000,
            }),
            evidence_available: true,
        });
        let events = FfiEvents {
            store: EventStore::new(
                flare_core::EventColumns::default(), 1, 1, 1.0).expect("store"),
            context: test_context(),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        };
        let groups = [0_u32];
        let types = [0_u8];
        for standard in 0..4_u32 {
            let old_annual = old_annual(
                &events, &catalog, &groups, &types, standard, 0, 1, 4);
            let old_assessment = old_assessment(
                &events, &catalog, &groups, &types, standard, 1);
            let (annual, assessment, _) = bundle_read(
                &events, &catalog, &groups, &types, standard, 0, 1,
                1, 4, true, true, false);
            let label = format!("summary std={standard}");
            annual.expect("annual").assert_same(&old_annual, &label);
            assessment.expect("assessment").assert_same(&old_assessment, &label);
            let (_, only_assessment, _) = bundle_read(
                &events, &catalog, &groups, &types, standard, 0, 1,
                1, 0, false, true, false);
            only_assessment.expect("assessment-only")
                .assert_same(&old_assessment, &label);
        }
    }

}

#[cfg(test)]
mod summary_latency_tests {
    use super::*;

    /// G16-05: a 50,000-detector summary table must answer the two supported
    /// downstream readers well inside the 50 ms budget.
    #[test]
    fn summary_reads_stay_under_the_latency_gate() {
        let detectors = 50_000_u32;
        let mut summary = flare_core::SummaryStore::new(
            detectors, 0, None, flare_core::DisabilityParams::default());
        for index in 0..detectors as usize {
            summary.annual_total_minutes[index] = f64::from((index % 720) as u32);
            summary.annual_max_b[index] = 1_000.0 + index as f32;
            summary.dg_max_lv[index] = 100.0 + index as f64 * 0.01;
            summary.dg_exceeded_minutes[index] = f64::from((index % 60) as u32);
        }
        let events = Box::new(FfiEvents {
            store: EventStore::new(
                flare_core::EventColumns::default(), detectors, 1, 1.0).expect("store"),
            summary: Some(summary),
            pool: FlarePoolCaps::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
            context: std::sync::Arc::new(SolveContext {
                detectors: vec![([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])],
                eyes: vec![[0.0, 0.0, 1.0]],
                groups: Vec::new(),
                sequences: Vec::new(),
                triangle_groups: Vec::new(),
                triangle_faces: Vec::new(),
                face_offsets: Vec::new(),
                face_count: 0,
                solar_disk: 0.266,
                trace: Default::default(),
                rough: None,
                rough_face_count: 0,
                rough_triangles: Vec::new(),
                rough_materials: Vec::new(),
                rough_visibility: std::sync::Mutex::new(vec![None; 1]),
                receiver_projection_available: false,
                stats_availability: 0,
            }),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: FlareSolveTimingDetail::default(),
            cull: FlareCullInfo::default(),
            cull_v2: Default::default(),
        });
        let handle = (&*events as *const FfiEvents).cast::<c_void>();
        let options = SolarOptions {
            year: 2026,
            latitude: 32.0,
            longitude: 113.0,
            timezone: 8.0,
            months: vec![9],
            days: vec![25, 26, 27, 28, 29],
            dates: Vec::new(),
            hours: Vec::new(),
            minutes: Vec::new(),
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
        };
        let catalog_box = Box::new(FfiCatalog {
            catalog: flare_core::generate(&options).expect("catalog"),
            year: options.year,
            latitude: options.latitude,
            longitude: options.longitude,
            timezone: options.timezone,
        });
        let catalog = (&*catalog_box as *const FfiCatalog).cast::<c_void>();
        let message = || {
            LAST_ERROR.with(|cell| cell.borrow().to_string_lossy().into_owned())
        };

        let count = detectors as usize;
        let mut total = vec![0.0_f64; count];
        let mut slight = vec![0.0_f64; count];
        let mut strong = vec![0.0_f64; count];
        let mut qualified = vec![0.0_f64; count];
        let mut max_b = vec![0.0_f32; count];
        let mut kinds = vec![0_u32; count];
        let mut over30 = vec![0_u32; count];
        let mut continuous = vec![0.0_f64; count];
        let mut prohibited = vec![0_u8; count];
        let buffers = FlareAnnualBuffers {
            total_minutes: total.as_mut_ptr(),
            slight_minutes: slight.as_mut_ptr(),
            strong_minutes: strong.as_mut_ptr(),
            rule_qualified_minutes: qualified.as_mut_ptr(),
            max_b: max_b.as_mut_ptr(),
            target_types: kinds.as_mut_ptr(),
            over30_counts: over30.as_mut_ptr(),
            max_continuous_minutes: continuous.as_mut_ptr(),
            prohibited: prohibited.as_mut_ptr(),
            segment_targets: std::ptr::null_mut(),
            segment_starts: std::ptr::null_mut(),
            segment_ends: std::ptr::null_mut(),
            segment_minutes: std::ptr::null_mut(),
        };
        let mut segments = 0_usize;
        let mut buffers = buffers;
        let group_types = vec![0_u8; count];
        let started = std::time::Instant::now();
        let status = flare_annual(
            handle, catalog, std::ptr::null(), 0, group_types.as_ptr(), 0,
            &mut buffers, 0, &mut segments);
        let annual_ms = started.elapsed().as_secs_f64() * 1.0e3;
        assert_eq!(status, 0, "annual reader failed: {}", message());
        assert_eq!(segments, 0);

        let params = FlareDisabilityParams::default();
        let mut lv = vec![0.0_f64; count];
        let mut ti = vec![0.0_f64; count];
        let mut peak = vec![0.0_f64; count];
        let mut exceeded = vec![0.0_f64; count];
        let mut pct = vec![0.0_f64; count];
        let mut exempted = vec![0.0_f64; count];
        let disability = FlareDisabilityBuffers {
            max_lv: lv.as_mut_ptr(),
            max_ti: ti.as_mut_ptr(),
            peak_irradiance: peak.as_mut_ptr(),
            exceeded_minutes: exceeded.as_mut_ptr(),
            exceeded_pct: pct.as_mut_ptr(),
            exempted_minutes: exempted.as_mut_ptr(),
        };
        let mut disability = disability;
        let started = std::time::Instant::now();
        let status = flare_disability_glare(
            handle, catalog, std::ptr::null(), std::ptr::null(),
            std::ptr::null(), &params, &mut disability);
        let disability_ms = started.elapsed().as_secs_f64() * 1.0e3;
        assert_eq!(status, 0, "disability reader failed: {}", message());

        println!(
            "G16-05 reads on {detectors} detectors: annual {annual_ms:.2} ms, \
             disability {disability_ms:.2} ms");
        assert!(annual_ms < 50.0, "annual summary read took {annual_ms:.2} ms");
        assert!(disability_ms < 50.0, "disability summary read took {disability_ms:.2} ms");
    }

}
