//! Read-only solve diagnostics and bounded JSONL sample access.

use super::*;

pub const DIAG_GENERATED: u32 = 1 << 0;
pub const DIAG_TRACED: u32 = 1 << 1;
pub const DIAG_SEQUENCE_MATCHED: u32 = 1 << 2;
pub const DIAG_VALID_FIELDS: u32 = 1 << 3;
pub const DIAG_UNIQUE: u32 = 1 << 4;
pub const DIAG_DISK_ACCEPTED: u32 = 1 << 5;
pub const DIAG_STORED: u32 = 1 << 6;
pub const DIAG_SUMMARIZED: u32 = 1 << 7;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareSolveDiagnosticsV1 {
    pub struct_size: u32,
    pub available_mask: u32,
    pub sample_count: u32,
    pub _padding: u32,
    pub generated: u64,
    pub traced: u64,
    pub sequence_matched: u64,
    pub valid_fields: u64,
    pub unique: u64,
    pub disk_accepted: u64,
    pub stored: u64,
    pub summarized: u64,
    pub dropped_samples: u64,
}

impl Default for FlareSolveDiagnosticsV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            available_mask: 0,
            sample_count: 0,
            _padding: 0,
            generated: 0,
            traced: 0,
            sequence_matched: 0,
            valid_fields: 0,
            unique: 0,
            disk_accepted: 0,
            stored: 0,
            summarized: 0,
            dropped_samples: 0,
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_solve_diagnostics_abi() -> u32 {
    1
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAdaptiveSamplingInfoV1 {
    pub struct_size: u32,
    pub enabled: u32,
    pub stable: u32,
    pub incomplete: u32,
    pub round_count: u32,
    pub baseline_rays: u64,
    pub supplemental_rays: u64,
}

impl Default for FlareAdaptiveSamplingInfoV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            enabled: 0,
            stable: 0,
            incomplete: 0,
            round_count: 0,
            baseline_rays: 0,
            supplemental_rays: 0,
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_events_adaptive_sampling_v1(
    handle: *const c_void,
    out: *mut FlareAdaptiveSamplingInfoV1,
) -> i32 {
    status(|| {
        if handle.is_null() || out.is_null() {
            return Err("event handle or adaptive info output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        let out = unsafe { &mut *out };
        if out.struct_size < std::mem::size_of::<FlareAdaptiveSamplingInfoV1>() as u32 {
            return Err("FlareAdaptiveSamplingInfoV1.struct_size is too small".into());
        }
        let report = &events.diagnostics.adaptive;
        out.enabled = u32::from(report.enabled);
        out.stable = u32::from(report.stable);
        out.incomplete = u32::from(report.incomplete);
        out.round_count = report.rounds.len() as u32;
        out.baseline_rays = report.baseline_rays;
        out.supplemental_rays = report.supplemental_rays;
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_events_diagnostics_v1(
    handle: *const c_void,
    out: *mut FlareSolveDiagnosticsV1,
) -> i32 {
    status(|| {
        if handle.is_null() || out.is_null() {
            return Err("event handle or diagnostics output is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        let out = unsafe { &mut *out };
        if out.struct_size < std::mem::size_of::<FlareSolveDiagnosticsV1>() as u32 {
            return Err("FlareSolveDiagnosticsV1.struct_size is too small".into());
        }
        let counters = &events.diagnostics.counters;
        let mut mask = 0_u32;
        macro_rules! field {
            ($name:ident, $flag:ident) => {
                if let Some(value) = counters.$name {
                    mask |= $flag;
                    out.$name = value;
                } else {
                    out.$name = 0;
                }
            };
        }
        field!(generated, DIAG_GENERATED);
        field!(traced, DIAG_TRACED);
        field!(sequence_matched, DIAG_SEQUENCE_MATCHED);
        field!(valid_fields, DIAG_VALID_FIELDS);
        field!(unique, DIAG_UNIQUE);
        field!(disk_accepted, DIAG_DISK_ACCEPTED);
        field!(stored, DIAG_STORED);
        field!(summarized, DIAG_SUMMARIZED);
        out.available_mask = mask;
        out.sample_count = events.diagnostics.samples.len() as u32;
        out.dropped_samples = events.diagnostics.dropped_samples;
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_event_diagnostic_sample_json(
    handle: *const c_void,
    index: u32,
    out_bytes: *mut u8,
    out_capacity: usize,
    out_written: *mut usize,
) -> i32 {
    status(|| {
        if handle.is_null() || out_written.is_null() {
            return Err("event handle or out_written is null".into());
        }
        let events = unsafe { &*handle.cast::<FfiEvents>() };
        let sample = events.diagnostics.samples.get(index as usize)
            .ok_or_else(|| format!("diagnostic sample {index} is out of range"))?;
        let json = sample.to_json();
        let bytes = json.as_bytes();
        unsafe { *out_written = bytes.len() };
        if out_bytes.is_null() {
            return Ok(());
        }
        if out_capacity < bytes.len() {
            return Err(format!(
                "diagnostic JSON buffer holds {out_capacity} bytes, {} required",
                bytes.len(),
            ));
        }
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out_bytes, bytes.len()) };
        Ok(())
    })
}
