//! Group-minute export (Flare 1.9.2, ABI 4 additive).
//!
//! The reader folds a live full event store into one sparse row per
//! `(calendar minute, physical receptor group)`, plus a per-latitude
//! `365 x 1,440` solar-calendar mask. It is the native half of the
//! `flare_group_minutes_v1` contract; the C# `FlareReaders.ExportGroupMinutes`
//! streams the callback rows to CSV and the Python `flare-export` package
//! materialises dense tables offline.
//!
//! Semantics follow the retired 1.7.4 temporal prototype for the per-detector
//! quantities (Lv at 20/40/60, Holladay, reflected irradiance, L_spec, S1/S2/S3)
//! and add the group aggregation: means and p50/p95 over the active detectors
//! of the group, not over its events.

use std::collections::HashSet;
use std::ffi::c_char;
use std::os::raw::c_void;
use std::ptr;

use flare_core::{
    day_of_year_of, days_in_year, dequantize_fill_ratio, is_cn_24_solar_term_day,
    month_day_of, shadow_candidates_model, solar_disk_solid_angle,
    solar_position_at_apparent_minute, solar_position_at_local_minute,
    true_solar_datetime_of_sample, veil_luminance_model, DisabilityParams,
    DisabilityScan, Exceedance, DISABILITY_MODEL_CIE146, DISABILITY_MODEL_HOLLADAY,
    MAX_GLARE_ANGLE_DEGREES, SOLAR_DIAMETER_DEGREES, STANDARD_FLAG_CN_NATIONAL,
    catalog_coverage_interval,
    STANDARD_FLAG_CN_SHANGHAI, STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
    STANDARD_FLAG_DE_LAI, STANDARD_FLAG_SUN_MASK_10,
};

use super::{read_f64_array, read_u32_array, status, FfiCatalog, FfiEvents, FfiScene, SUMMARY_ONLY_PREFIX};

/// Native catalog time basis: local standard time on the catalog's clock.
pub const FLARE_TIME_BASIS_NATIVE: u32 = 2;
/// 1.9.4: event-level apparent-solar-time (AT) binning; rows are keyed by AT.
pub const FLARE_TIME_BASIS_APPARENT: u32 = 1;
const BATCH_ROWS: usize = 4_096;
const LV_LIMIT: f64 = 500.0;
const IRR_LIMIT_W_M2: f64 = 800.0;

pub const FLARE_DOMAIN_FACADE_WINDOW: u8 = 0;
pub const FLARE_DOMAIN_STATIONARY_PLAZA: u8 = 1;
pub const FLARE_DOMAIN_DRIVER_ROAD: u8 = 2;

pub const FLARE_RTYPE_WINDOW: u8 = 0;
pub const FLARE_RTYPE_PLAZA: u8 = 1;
pub const FLARE_RTYPE_ROAD_FLAT: u8 = 2;
pub const FLARE_RTYPE_ROAD_SLOPE: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareGroupInfoV1 {
    pub struct_size: u32,
    pub group_id: u32,
    pub detector_count: u32,
    pub receptor_domain: u8,
    pub receptor_type: u8,
    pub _pad: [u8; 2],
    pub group_code_utf8: *const c_char,
    pub group_name_utf8: *const c_char,
}

impl Default for FlareGroupInfoV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            group_id: 0,
            detector_count: 0,
            receptor_domain: 0,
            receptor_type: 0,
            _pad: [0; 2],
            group_code_utf8: ptr::null(),
            group_name_utf8: ptr::null(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareGroupMinuteOptionsV1 {
    pub struct_size: u32,
    pub time_basis: u32,
    pub domain_mask: u32,
    pub include_inactive: u32,
    pub start_day_index: u32,
    pub end_day_index: u32,
    pub min_altitude_mdeg: i32,
    pub _reserved: u32,
}

impl Default for FlareGroupMinuteOptionsV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            time_basis: 0,
            domain_mask: u32::MAX,
            include_inactive: 0,
            start_day_index: u32::MAX,
            end_day_index: u32::MAX,
            min_altitude_mdeg: 0,
            _reserved: 0,
        }
    }
}

/// Additive tail: when `base.struct_size >= size_of::<Self>()` the caller may
/// supply the packed scene, detector positions and gaze vectors so S4 applies
/// the same direct-sun exemption as `Flare Disability Glare`. A 32-byte
/// options struct keeps the exact spec behaviour and reports the no-exempt S4
/// count for both S4 columns.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareGroupMinuteOptionsV1Ext {
    pub base: FlareGroupMinuteOptionsV1,
    pub scene: *const c_void,
    pub detector_positions: *const f64,
    pub eye_directions: *const f64,
}

impl Default for FlareGroupMinuteOptionsV1Ext {
    fn default() -> Self {
        Self {
            base: FlareGroupMinuteOptionsV1::default(),
            scene: ptr::null(),
            detector_positions: ptr::null(),
            eye_directions: ptr::null(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareGroupMinuteRowV1 {
    pub struct_size: u32,
    pub group_id: u32,
    pub catalog_time_index: u32,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub minute_of_day: u16,
    pub day_of_year: u16,
    pub _pad0: u16,
    pub group_detector_count: u32,
    pub available_detectors: u32,
    pub active_detectors: u32,
    pub _pad1: u32,
    pub event_count: u64,
    pub two_bounce_event_count: u32,
    pub neg_elev_event_count: u32,
    pub max_n_panels: u32,
    pub _pad2: u32,
    pub solar_altitude_deg: f64,
    pub max_b_cdm2: f64,
    pub mean_lv_cie20_cdm2: f64,
    pub max_lv_cie20_cdm2: f64,
    pub mean_lv_cie40_cdm2: f64,
    pub p50_lv_cie40_cdm2: f64,
    pub p95_lv_cie40_cdm2: f64,
    pub max_lv_cie40_cdm2: f64,
    pub mean_lv_cie60_cdm2: f64,
    pub max_lv_cie60_cdm2: f64,
    pub mean_lv_holladay_cdm2: f64,
    pub max_lv_holladay_cdm2: f64,
    pub mean_irefl_wm2: f64,
    pub max_irefl_wm2: f64,
    pub max_lspec_cdm2: f64,
    pub min_theta_view_deg: f64,
    pub s1_active_detectors: u32,
    pub s2_active_detectors: u32,
    pub s3_qualified_detectors: u32,
    pub s4_lv_exceeded_detectors: u32,
    pub s4_failed_detectors: u32,
    pub s4_failed_noexempt_detectors: u32,
}

impl FlareGroupMinuteRowV1 {
    fn blank() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            min_theta_view_deg: f64::NAN,
            ..Self::default()
        }
    }
}

pub type FlareGroupMinuteCallbackV1 = Option<
    unsafe extern "C" fn(
        rows: *const FlareGroupMinuteRowV1,
        row_count: u32,
        user_data: *mut c_void,
    ) -> i32,
>;

/// Instant-aggregated group-minute schema v2. The v1 50-column CSV is frozen.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareGroupMinuteRowV2 {
    pub struct_size: u32,
    pub group_id: u32,
    pub catalog_time_index: u32,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub minute_of_day: u16,
    pub day_of_year: u16,
    pub _pad0: u16,
    pub group_detector_count: u32,
    pub available_detectors: u32,
    pub active_detectors: u32,
    pub _pad1: u32,
    pub event_count: u64,
    pub solar_altitude_deg: f64,
    pub max_b_cdm2: f64,
    pub mean_lv_cie20_cdm2: f64,
    pub max_lv_cie20_cdm2: f64,
    pub mean_lv_cie40_cdm2: f64,
    pub max_lv_cie40_cdm2: f64,
    pub mean_lv_cie60_cdm2: f64,
    pub max_lv_cie60_cdm2: f64,
    pub mean_lv_holladay_cdm2: f64,
    pub max_lv_holladay_cdm2: f64,
    pub mean_irefl_wm2: f64,
    pub max_irefl_wm2: f64,
    pub peak_projected_irefl_wm2: f64,
    pub max_lspec_cdm2: f64,
    pub min_theta_view_deg: f64,
    pub covered_minutes: f64,
    pub raw_s4_exceeded_minutes: f64,
    pub net_s4_exceeded_minutes: f64,
    pub exempt_s4_minutes: f64,
    pub s1_active_detectors: u32,
    pub s2_time_qualified_detectors: u32,
    pub s2_luminance_exceeded_detectors: u32,
    pub s3_qualified_detectors: u32,
    pub s4_raw_exceeded_detectors: u32,
    pub s4_net_failed_detectors: u32,
    /// 0 = complete, 1 = incomplete/missing, 2 = not applicable, 3 = unsupported.
    pub coverage_status: u8,
    /// 0 = specular only, 1 = specular+rough, 2 = rough export unsupported.
    pub rough_coverage: u8,
    /// 0 = no exemption, 1 = per-instant direct-sun exemption.
    pub exemption_model: u8,
    pub _pad2: [u8; 3],
}

impl FlareGroupMinuteRowV2 {
    fn blank() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            min_theta_view_deg: f64::NAN,
            ..Self::default()
        }
    }
}

pub type FlareGroupMinuteCallbackV2 = Option<
    unsafe extern "C" fn(
        rows: *const FlareGroupMinuteRowV2,
        row_count: u32,
        user_data: *mut c_void,
    ) -> i32,
>;

struct EmitterV2 {
    callback: FlareGroupMinuteCallbackV2,
    user_data: *mut c_void,
    buffer: Vec<FlareGroupMinuteRowV2>,
    rows: u64,
}

impl EmitterV2 {
    fn new(callback: FlareGroupMinuteCallbackV2, user_data: *mut c_void) -> Self {
        Self {
            callback,
            user_data,
            buffer: Vec::with_capacity(BATCH_ROWS),
            rows: 0,
        }
    }

    fn push(&mut self, row: FlareGroupMinuteRowV2) -> Result<(), String> {
        self.buffer.push(row);
        if self.buffer.len() >= BATCH_ROWS {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        if let Some(callback) = self.callback {
            let code = unsafe {
                callback(self.buffer.as_ptr(), self.buffer.len() as u32, self.user_data)
            };
            if code != 0 {
                return Err("group-minute v2 export cancelled by the callback".into());
            }
        }
        self.rows += self.buffer.len() as u64;
        self.buffer.clear();
        Ok(())
    }
}

/// Actual catalog coverage sidecar for group-minute v2 materialization.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareCatalogCoverageRowV1 {
    pub struct_size: u32,
    pub time_basis: u32,
    pub catalog_time_index: u32,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub minute_of_day: u16,
    pub day_of_year: u16,
    pub _pad: u16,
    pub covered_minutes: f64,
    pub hoy: f64,
}

#[no_mangle]
pub extern "C" fn flare_catalog_coverage_abi() -> u32 {
    1
}

#[no_mangle]
pub extern "C" fn flare_catalog_coverage_row_v1_size() -> usize {
    std::mem::size_of::<FlareCatalogCoverageRowV1>()
}

#[no_mangle]
pub extern "C" fn flare_catalog_coverage_v1(
    catalog: *const c_void,
    time_basis: u32,
    time_step_minutes: f64,
    out: *mut FlareCatalogCoverageRowV1,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if catalog.is_null() || out_count.is_null() {
            return Err("catalog or out_count is null".into());
        }
        if !time_step_minutes.is_finite() || time_step_minutes <= 0.0 {
            return Err("time_step_minutes must be finite and positive".into());
        }
        if time_basis != 1 && time_basis != 2 {
            return Err("coverage time_basis must be 1 (AT) or 2 (local standard)".into());
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        let count = catalog.catalog.samples.len();
        unsafe { *out_count = count };
        if out.is_null() {
            return Ok(());
        }
        if capacity < count {
            return Err(format!("coverage buffer holds {capacity} rows, {count} required"));
        }
        let order: Vec<u32> = (0..count as u32).collect();
        let step_microseconds = (time_step_minutes * 60_000_000.0).round() as i64;
        for (index, sample) in catalog.catalog.samples.iter().enumerate() {
            let key = minute_key_for_sample(sample, catalog, time_basis)?;
            let interval = catalog_coverage_interval(
                &catalog.catalog, &order, index, 1, step_microseconds)
                .map_err(|error| error.to_string())?;
            let row = FlareCatalogCoverageRowV1 {
                struct_size: std::mem::size_of::<FlareCatalogCoverageRowV1>() as u32,
                time_basis,
                catalog_time_index: index as u32,
                year: key.year as u16,
                month: key.month,
                day: key.day,
                hour: key.hour,
                minute: key.minute,
                minute_of_day: key.minute_of_day,
                day_of_year: key.day_of_year,
                _pad: 0,
                covered_minutes: (interval.end_microseconds - interval.start_microseconds) as f64
                    / 60_000_000.0,
                hoy: sample.hoy,
            };
            unsafe { *out.add(index) = row };
        }
        Ok(())
    })
}

/// One row of the per-latitude 365 x 1,440 solar-calendar mask.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlareCalendarMaskRowV1 {
    pub struct_size: u32,
    pub time_basis: u32,
    pub year: u16,
    pub day_of_year: u16,
    pub minute_of_day: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub is_daylight: u8,
    pub is_h_ge_10: u8,
    pub is_cn24_term_day: u8,
    pub _pad: [u8; 3],
    pub solar_altitude_deg: f64,
    pub solar_azimuth_deg: f64,
}

impl FlareCalendarMaskRowV1 {
    fn new() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            time_basis: FLARE_TIME_BASIS_NATIVE,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct GroupMeta {
    detector_count: u32,
    domain: u8,
    #[allow(dead_code)]
    receptor_type: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct MinuteKey {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    minute_of_day: u16,
    day_of_year: u16,
}

impl MinuteKey {
    fn from_sample(sample: &flare_core::SolarSample) -> Result<Self, String> {
        let month = u8::try_from(sample.month).map_err(|_| "sample month is invalid")?;
        let day = u8::try_from(sample.day).map_err(|_| "sample day is invalid")?;
        let hour = u8::try_from(sample.hour).map_err(|_| "sample hour is invalid")?;
        if hour > 23 {
            return Err(format!("catalog hour {hour} is outside 0..=23"));
        }
        let minute = sample.minute.floor().clamp(0.0, 59.0) as u8;
        let minute_of_day = u16::from(hour) * 60 + u16::from(minute);
        let day_of_year = day_of_year_of(
            sample.year as i32,
            u32::from(month),
            u32::from(day),
        )
        .map_err(|error| error.to_string())? as u16;
        Ok(Self {
            year: sample.year as u16,
            month,
            day,
            hour,
            minute,
            minute_of_day,
            day_of_year,
        })
    }

    /// Exploratory local→AT rebin with a full apparent date. Formal CN runs
    /// use independently generated AT catalogs; this path preserves date carry.
    fn from_sample_at(
        sample: &flare_core::SolarSample,
        longitude: f64,
        timezone: f64,
    ) -> Result<Self, String> {
        let at = true_solar_datetime_of_sample(sample, longitude, timezone)
            .map_err(|error| error.to_string())?;
        let month = u8::try_from(at.month).map_err(|_| "sample month is invalid")?;
        let day = u8::try_from(at.day).map_err(|_| "sample day is invalid")?;
        let at_hour = at.hour;
        let mut minute_of_day = (at_hour * 60.0).floor() as u32;
        if minute_of_day >= 1_440 {
            minute_of_day = 1_439;
        }
        let hour = u8::try_from(minute_of_day / 60)
            .map_err(|_| "AT hour is invalid")?;
        let minute = u8::try_from(minute_of_day % 60)
            .map_err(|_| "AT minute is invalid")?;
        let day_of_year = day_of_year_of(at.year, at.month, at.day)
            .map_err(|error| error.to_string())? as u16;
        Ok(Self {
            year: u16::try_from(at.year).map_err(|_| "AT year is outside u16")?,
            month,
            day,
            hour,
            minute,
            minute_of_day: minute_of_day as u16,
            day_of_year,
        })
    }
}

fn minute_key_for_sample(
    sample: &flare_core::SolarSample,
    catalog: &FfiCatalog,
    time_basis: u32,
) -> Result<MinuteKey, String> {
    match time_basis {
        FLARE_TIME_BASIS_APPARENT => {
            MinuteKey::from_sample_at(sample, catalog.longitude, catalog.timezone)
        }
        FLARE_TIME_BASIS_NATIVE => MinuteKey::from_sample(sample),
        other => Err(format!("unsupported time_basis {other}")),
    }
}

#[derive(Debug)]
struct ExportConfig {
    detector_group: Vec<u32>,
    groups: Vec<GroupMeta>,
    group_enabled: Vec<bool>,
    include_inactive: bool,
    start_day_index: u32,
    end_day_index: u32,
    min_altitude_deg: f64,
    time_basis: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct InstantOptics {
    lv20: f64,
    lv40: f64,
    lv60: f64,
    holladay: f64,
    irradiance: f64,
    projected_irradiance: f64,
    max_b: f64,
    min_theta: f64,
    max_lspec: f64,
    event_count: u64,
    has_event: bool,
    s1: bool,
    s2_time: bool,
    s2_luminance: bool,
    s3: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct DetectorMinuteV2 {
    covered_minutes: f64,
    peak_lv20: f64,
    weighted_lv20: f64,
    peak_lv40: f64,
    weighted_lv40: f64,
    peak_lv60: f64,
    weighted_lv60: f64,
    peak_holladay: f64,
    weighted_holladay: f64,
    peak_irradiance: f64,
    weighted_irradiance: f64,
    peak_projected_irradiance: f64,
    max_b: f64,
    min_theta: f64,
    max_lspec: f64,
    event_count: u64,
    raw_exceeded_minutes: f64,
    exempted_minutes: f64,
    active: bool,
    s1: bool,
    s2_time: bool,
    s2_luminance: bool,
    s3: bool,
    rough_active: bool,
}

impl DetectorMinuteV2 {
    fn accumulate_optics(&mut self, optics: InstantOptics, coverage_minutes: f64) {
        self.covered_minutes += coverage_minutes;
        self.peak_lv20 = self.peak_lv20.max(optics.lv20);
        self.weighted_lv20 += optics.lv20 * coverage_minutes;
        self.peak_lv40 = self.peak_lv40.max(optics.lv40);
        self.weighted_lv40 += optics.lv40 * coverage_minutes;
        self.peak_lv60 = self.peak_lv60.max(optics.lv60);
        self.weighted_lv60 += optics.lv60 * coverage_minutes;
        self.peak_holladay = self.peak_holladay.max(optics.holladay);
        self.weighted_holladay += optics.holladay * coverage_minutes;
        self.peak_irradiance = self.peak_irradiance.max(optics.irradiance);
        self.weighted_irradiance += optics.irradiance * coverage_minutes;
        self.peak_projected_irradiance = self.peak_projected_irradiance
            .max(optics.projected_irradiance);
        self.max_b = self.max_b.max(optics.max_b);
        self.min_theta = self.min_theta.min(optics.min_theta);
        self.max_lspec = self.max_lspec.max(optics.max_lspec);
        self.event_count += optics.event_count;
        if optics.lv40 > LV_LIMIT || optics.irradiance > IRR_LIMIT_W_M2 {
            self.raw_exceeded_minutes += coverage_minutes;
        }
        self.active |= optics.has_event;
        self.s1 |= optics.s1;
        self.s2_time |= optics.s2_time;
        self.s2_luminance |= optics.s2_luminance;
        self.s3 |= optics.s3;
    }

    fn mean_lv20(self) -> f64 {
        if self.covered_minutes > 0.0 {
            self.weighted_lv20 / self.covered_minutes
        } else {
            0.0
        }
    }

    fn mean_lv40(self) -> f64 {
        if self.covered_minutes > 0.0 {
            self.weighted_lv40 / self.covered_minutes
        } else {
            0.0
        }
    }

    fn mean_lv60(self) -> f64 {
        if self.covered_minutes > 0.0 {
            self.weighted_lv60 / self.covered_minutes
        } else {
            0.0
        }
    }

    fn mean_holladay(self) -> f64 {
        if self.covered_minutes > 0.0 {
            self.weighted_holladay / self.covered_minutes
        } else {
            0.0
        }
    }

    fn mean_irradiance(self) -> f64 {
        if self.covered_minutes > 0.0 {
            self.weighted_irradiance / self.covered_minutes
        } else {
            0.0
        }
    }

    fn net_exceeded_minutes(self) -> f64 {
        (self.raw_exceeded_minutes - self.exempted_minutes).max(0.0)
    }
}

fn instant_optics(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    time: u32,
    detector: u32,
    is_driver: bool,
) -> InstantOptics {
    let columns = &events.store.events;
    let sample = &catalog.catalog.samples[time as usize];
    let mut result = InstantOptics {
        min_theta: f64::INFINITY,
        ..InstantOptics::default()
    };
    for &id in events.store.events_at_time(time) {
        let id = id as usize;
        if columns.detector_index[id] != detector {
            continue;
        }
        result.has_event = true;
        result.event_count += 1;
        let standard = columns.standard_flags.get(id).copied().unwrap_or(0);
        result.s1 |= standard & STANDARD_FLAG_CN_NATIONAL != 0;
        result.s2_time |= standard & STANDARD_FLAG_CN_NATIONAL != 0;
        result.s2_luminance |= if is_driver {
            standard & STANDARD_FLAG_CN_SHANGHAI != 0
        } else {
            standard & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED != 0
        };
        if !is_driver
            && standard & STANDARD_FLAG_DE_LAI != 0
            && standard & STANDARD_FLAG_SUN_MASK_10 == 0
        {
            result.s3 = true;
        }
        let luminance = f64::from(columns.luminance[id]);
        result.max_b = result.max_b.max(luminance);
        let theta = f64::from(columns.theta[id]);
        if theta.is_finite() {
            result.min_theta = result.min_theta.min(theta);
        }
        if let Some(meta) = columns.geom.get(id) {
            if meta.horizontal_deg.abs() <= 30.0 {
                let lspec = luminance * std::f64::consts::PI
                    / solar_disk_solid_angle(SOLAR_DIAMETER_DEGREES)
                    * f64::from(meta.fill_ratio);
                result.max_lspec = result.max_lspec.max(lspec);
                if is_driver && lspec > 30_000.0 {
                    result.s3 = true;
                }
            }
        }
        let fill = dequantize_fill_ratio(columns.fill_ratio_u16[id]);
        if fill <= 0.0 || !(theta < MAX_GLARE_ANGLE_DEGREES) {
            continue;
        }
        let cosine = theta.to_radians().cos();
        if cosine <= 0.0 {
            continue;
        }
        let scale = luminance * std::f64::consts::PI;
        let corneal = scale * fill * cosine;
        result.lv20 += veil_luminance_model(
            DISABILITY_MODEL_CIE146, corneal, theta, 20.0, 0.5);
        result.lv40 += veil_luminance_model(
            DISABILITY_MODEL_CIE146, corneal, theta, 40.0, 0.5);
        result.lv60 += veil_luminance_model(
            DISABILITY_MODEL_CIE146, corneal, theta, 60.0, 0.5);
        result.holladay += veil_luminance_model(
            DISABILITY_MODEL_HOLLADAY, corneal, theta, 40.0, 0.5);
        if sample.illuminance > 0.0 {
            let contribution = sample.dni_w_m2 / sample.illuminance * scale * fill;
            result.irradiance += contribution;
            result.projected_irradiance += contribution
                * f64::from(columns.receiver_cosine.get(id).copied().unwrap_or(0.0));
        }
    }
    result
}

struct DetectorAccumulator {
    event_count: u32,
    two_bounce_events: u32,
    neg_elev_events: u32,
    max_b: f64,
    min_theta: f64,
    lv20: f64,
    lv40: f64,
    lv60: f64,
    lv_holladay: f64,
    irradiance: f64,
    max_lspec: f64,
    s1: bool,
    s2: bool,
    s3: bool,
    panels: HashSet<u32>,
}

impl Default for DetectorAccumulator {
    fn default() -> Self {
        Self {
            event_count: 0,
            two_bounce_events: 0,
            neg_elev_events: 0,
            max_b: 0.0,
            min_theta: f64::INFINITY,
            lv20: 0.0,
            lv40: 0.0,
            lv60: 0.0,
            lv_holladay: 0.0,
            irradiance: 0.0,
            max_lspec: 0.0,
            s1: false,
            s2: false,
            s3: false,
            panels: HashSet::new(),
        }
    }
}

impl DetectorAccumulator {
    fn reset(&mut self) {
        self.event_count = 0;
        self.two_bounce_events = 0;
        self.neg_elev_events = 0;
        self.max_b = 0.0;
        self.min_theta = f64::INFINITY;
        self.lv20 = 0.0;
        self.lv40 = 0.0;
        self.lv60 = 0.0;
        self.lv_holladay = 0.0;
        self.irradiance = 0.0;
        self.max_lspec = 0.0;
        self.s1 = false;
        self.s2 = false;
        self.s3 = false;
        self.panels.clear();
    }
}

/// Linear-interpolation quantile, matching NumPy's `method="linear"`.
fn quantile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let position = fraction * (sorted.len() - 1) as f64;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    if lower == upper {
        sorted[lower]
    } else {
        sorted[lower] + (sorted[upper] - sorted[lower]) * (position - lower as f64)
    }
}

fn read_options(
    options: *const FlareGroupMinuteOptionsV1,
) -> Result<(FlareGroupMinuteOptionsV1Ext, bool), String> {
    if options.is_null() {
        return Ok((FlareGroupMinuteOptionsV1Ext::default(), false));
    }
    let base = unsafe { *options };
    if base.struct_size < std::mem::size_of::<FlareGroupMinuteOptionsV1>() as u32 {
        return Err(format!(
            "FlareGroupMinuteOptionsV1.struct_size is {}, expected at least {}",
            base.struct_size,
            std::mem::size_of::<FlareGroupMinuteOptionsV1>()
        ));
    }
    let mut ext = FlareGroupMinuteOptionsV1Ext {
        base,
        ..FlareGroupMinuteOptionsV1Ext::default()
    };
    let mut has_scene = false;
    if base.struct_size as usize >= std::mem::size_of::<FlareGroupMinuteOptionsV1Ext>() {
        if (options as usize) % std::mem::align_of::<FlareGroupMinuteOptionsV1Ext>() != 0 {
            return Err("FlareGroupMinuteOptionsV1 is not 8-byte aligned".into());
        }
        let tail = unsafe { &*options.cast::<FlareGroupMinuteOptionsV1Ext>() };
        ext.scene = tail.scene;
        ext.detector_positions = tail.detector_positions;
        ext.eye_directions = tail.eye_directions;
        has_scene = !tail.scene.is_null();
    }
    Ok((ext, has_scene))
}

fn read_groups(
    groups: *const FlareGroupInfoV1,
    group_count: u32,
) -> Result<Vec<GroupMeta>, String> {
    if group_count == 0 {
        return Err("group_count must be at least 1".into());
    }
    if groups.is_null() {
        return Err("groups is null".into());
    }
    let base_size = std::mem::size_of::<FlareGroupInfoV1>() as u32;
    let mut result = Vec::with_capacity(group_count as usize);
    for index in 0..group_count as usize {
        let info = unsafe { *groups.add(index) };
        if info.struct_size < base_size {
            return Err(format!(
                "groups[{index}].struct_size is {}, expected at least {base_size}",
                info.struct_size
            ));
        }
        if info.group_id != index as u32 {
            return Err(format!(
                "groups[{index}].group_id is {}, expected {index} (groups must be \
                 contiguous 0..group_count-1)",
                info.group_id
            ));
        }
        if info.receptor_domain > FLARE_DOMAIN_DRIVER_ROAD {
            return Err(format!(
                "groups[{index}].receptor_domain is {}, expected 0..=2",
                info.receptor_domain
            ));
        }
        if info.receptor_type > FLARE_RTYPE_ROAD_SLOPE {
            return Err(format!(
                "groups[{index}].receptor_type is {}, expected 0..=3",
                info.receptor_type
            ));
        }
        result.push(GroupMeta {
            detector_count: info.detector_count,
            domain: info.receptor_domain,
            receptor_type: info.receptor_type,
        });
    }
    Ok(result)
}

fn build_config(
    detector_group: &[u32],
    detector_count: u32,
    mut groups: Vec<GroupMeta>,
    options: &FlareGroupMinuteOptionsV1,
    catalog_year: i32,
) -> Result<ExportConfig, String> {
    if detector_count == 0 {
        return Err("detector_count must be at least 1".into());
    }
    if detector_group.len() != detector_count as usize {
        return Err(format!(
            "detector_group has {} entries, detector_count is {detector_count}",
            detector_group.len()
        ));
    }
    let group_count = groups.len() as u32;
    let mut counts = vec![0_u32; groups.len()];
    for (detector, &group) in detector_group.iter().enumerate() {
        if group >= group_count {
            return Err(format!(
                "detector {detector} maps to group {group}, but group_count is {group_count}"
            ));
        }
        counts[group as usize] = counts[group as usize]
            .checked_add(1)
            .ok_or_else(|| "detector group count overflow".to_string())?;
    }
    for (index, meta) in groups.iter_mut().enumerate() {
        if meta.detector_count != counts[index] {
            return Err(format!(
                "group {index} declares {} detectors, the map assigns {}",
                meta.detector_count, counts[index]
            ));
        }
    }
    let time_basis = if options.time_basis == 0 {
        FLARE_TIME_BASIS_NATIVE
    } else {
        options.time_basis
    };
    if time_basis != FLARE_TIME_BASIS_NATIVE && time_basis != FLARE_TIME_BASIS_APPARENT {
        return Err(format!(
            "requested time_basis {time_basis} is unsupported; use 1 (AT) or 2 (local standard)"
        ));
    }
    let total_days = days_in_year(catalog_year);
    let start = if options.start_day_index == u32::MAX {
        0
    } else {
        options.start_day_index
    };
    let end = if options.end_day_index == u32::MAX {
        total_days - 1
    } else {
        options.end_day_index
    };
    if start > end {
        return Err(format!(
            "start_day_index {start} is after end_day_index {end}"
        ));
    }
    if end >= total_days {
        return Err(format!(
            "end_day_index {end} is outside 0..={} for {catalog_year}",
            total_days - 1
        ));
    }
    let domain_mask = options.domain_mask;
    let group_enabled = groups
        .iter()
        .map(|meta| {
            domain_mask == u32::MAX || (domain_mask & (1_u32 << meta.domain)) != 0
        })
        .collect();
    Ok(ExportConfig {
        detector_group: detector_group.to_vec(),
        groups,
        group_enabled,
        include_inactive: options.include_inactive != 0,
        start_day_index: start,
        end_day_index: end,
        min_altitude_deg: if options.min_altitude_mdeg > 0 {
            f64::from(options.min_altitude_mdeg) / 1000.0
        } else {
            0.0
        },
        time_basis,
    })
}

fn read_detector_group(
    pointer: *const u32,
    detector_count: u32,
) -> Result<Vec<u32>, String> {
    if pointer.is_null() {
        return Err("detector_group is null".into());
    }
    let values = unsafe { std::slice::from_raw_parts(pointer, detector_count as usize) };
    Ok(values.to_vec())
}

fn minute_in_window(
    key: MinuteKey,
    config: &ExportConfig,
    altitude_degrees: f64,
) -> bool {
    let day_index = u32::from(key.day_of_year).saturating_sub(1);
    if day_index < config.start_day_index || day_index > config.end_day_index {
        return false;
    }
    if altitude_degrees <= 0.0 {
        return false;
    }
    if config.min_altitude_deg > 0.0 && altitude_degrees < config.min_altitude_deg {
        return false;
    }
    true
}

struct Emitter {
    callback: FlareGroupMinuteCallbackV1,
    user_data: *mut c_void,
    buffer: Vec<FlareGroupMinuteRowV1>,
    rows: u64,
}

impl Emitter {
    fn new(
        callback: FlareGroupMinuteCallbackV1,
        user_data: *mut c_void,
    ) -> Self {
        Self {
            callback,
            user_data,
            buffer: Vec::with_capacity(BATCH_ROWS),
            rows: 0,
        }
    }

    fn push(&mut self, row: FlareGroupMinuteRowV1) -> Result<(), String> {
        self.buffer.push(row);
        if self.buffer.len() >= BATCH_ROWS {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        if let Some(callback) = self.callback {
            let code = unsafe {
                callback(
                    self.buffer.as_ptr(),
                    self.buffer.len() as u32,
                    self.user_data,
                )
            };
            if code != 0 {
                return Err("group-minute export cancelled by the callback".into());
            }
        }
        self.rows += self.buffer.len() as u64;
        self.buffer.clear();
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn accumulate_event(
    accumulator: &mut DetectorAccumulator,
    events: &FfiEvents,
    catalog: &FfiCatalog,
    slot: usize,
    sample_index: u32,
    is_driver: bool,
) {
    let columns = &events.store.events;
    accumulator.event_count += 1;
    if let Some(meta) = columns.geom.get(slot) {
        accumulator.panels.insert(meta.patch_group_id());
        if meta.bounce_count() >= 2 {
            accumulator.two_bounce_events += 1;
        }
        if meta.theta_elev_deg < 0.0 {
            accumulator.neg_elev_events += 1;
        }
    }
    let standard = columns.standard_flags.get(slot).copied().unwrap_or(0);
    if standard & STANDARD_FLAG_CN_NATIONAL != 0 {
        accumulator.s1 = true;
    }
    if standard & STANDARD_FLAG_CN_SHANGHAI != 0 {
        accumulator.s2 = true;
    }
    if !is_driver
        && standard & STANDARD_FLAG_DE_LAI != 0
        && standard & STANDARD_FLAG_SUN_MASK_10 == 0
    {
        accumulator.s3 = true;
    }
    let luminance = f64::from(columns.luminance[slot]);
    accumulator.max_b = accumulator.max_b.max(luminance);
    let theta = f64::from(columns.theta[slot]);
    if theta.is_finite() {
        accumulator.min_theta = accumulator.min_theta.min(theta);
    }
    if let Some(meta) = columns.geom.get(slot) {
        if meta.horizontal_deg.abs() <= 30.0 {
            let lspec = luminance * std::f64::consts::PI
                / solar_disk_solid_angle(SOLAR_DIAMETER_DEGREES)
                * f64::from(meta.fill_ratio);
            accumulator.max_lspec = accumulator.max_lspec.max(lspec);
            // Roadway S3 is the FBA instantaneous failure criterion. Unlike
            // stationary LAI exposure, the native roadway rule has no separate
            // direct-sun exemption (matching S3RoadFail/S3NoexemptPass).
            if is_driver && lspec > 30_000.0 {
                accumulator.s3 = true;
            }
        }
    }
    let fill = dequantize_fill_ratio(columns.fill_ratio_u16[slot]);
    if fill <= 0.0 {
        return;
    }
    let sample = &catalog.catalog.samples[sample_index as usize];
    let scale = luminance * std::f64::consts::PI;
    if sample.illuminance > 0.0 {
        accumulator.irradiance +=
            sample.dni_w_m2 / sample.illuminance * scale * fill;
    }
    if !(theta < MAX_GLARE_ANGLE_DEGREES) {
        return;
    }
    let cosine = theta.to_radians().cos();
    if cosine <= 0.0 {
        return;
    }
    let corneal = scale * fill * cosine;
    accumulator.lv20 += veil_luminance_model(
        DISABILITY_MODEL_CIE146, corneal, theta, 20.0, 0.5);
    accumulator.lv40 += veil_luminance_model(
        DISABILITY_MODEL_CIE146, corneal, theta, 40.0, 0.5);
    accumulator.lv60 += veil_luminance_model(
        DISABILITY_MODEL_CIE146, corneal, theta, 60.0, 0.5);
    accumulator.lv_holladay += veil_luminance_model(
        DISABILITY_MODEL_HOLLADAY, corneal, theta, 40.0, 0.5);
}

#[allow(clippy::too_many_arguments)]
fn emit_minute(
    key: MinuteKey,
    first_time_index: u32,
    altitude: f64,
    config: &ExportConfig,
    accumulators: &[DetectorAccumulator],
    touched: &[Vec<u32>],
    emitter: &mut Emitter,
    exempted: Option<&HashSet<(u32, u16, u16)>>,
) -> Result<(), String> {
    for (group_id, meta) in config.groups.iter().enumerate() {
        if !config.group_enabled[group_id] {
            continue;
        }
        let detectors = &touched[group_id];
        let active = detectors.len() as u32;
        if active == 0 {
            if !config.include_inactive {
                continue;
            }
            let mut row = FlareGroupMinuteRowV1::blank();
            row.group_id = group_id as u32;
            row.catalog_time_index = first_time_index;
            row.year = key.year;
            row.month = key.month;
            row.day = key.day;
            row.hour = key.hour;
            row.minute = key.minute;
            row.minute_of_day = key.minute_of_day;
            row.day_of_year = key.day_of_year;
            row.group_detector_count = meta.detector_count;
            row.available_detectors = meta.detector_count;
            row.active_detectors = 0;
            row.solar_altitude_deg = altitude;
            emitter.push(row)?;
            continue;
        }

        let count = f64::from(active);
        let mut event_count = 0_u64;
        let mut two_bounce = 0_u32;
        let mut neg_elev = 0_u32;
        let mut max_n_panels = 0_u32;
        let mut max_b = 0.0_f64;
        let mut min_theta = f64::INFINITY;
        let mut sum_lv20 = 0.0;
        let mut max_lv20 = 0.0_f64;
        let mut sum_lv40 = 0.0;
        let mut max_lv40 = 0.0_f64;
        let mut sum_lv60 = 0.0;
        let mut max_lv60 = 0.0_f64;
        let mut sum_lv_holladay = 0.0;
        let mut max_lv_holladay = 0.0_f64;
        let mut sum_irradiance = 0.0;
        let mut max_irradiance = 0.0_f64;
        let mut max_lspec = 0.0_f64;
        let mut s1 = 0_u32;
        let mut s2 = 0_u32;
        let mut s3 = 0_u32;
        let mut s4_lv = 0_u32;
        let mut s4_failed = 0_u32;
        let mut s4_failed_noexempt = 0_u32;
        let mut lv40_values = Vec::with_capacity(detectors.len());

        for &detector in detectors {
            let accumulator = &accumulators[detector as usize];
            event_count += u64::from(accumulator.event_count);
            two_bounce = two_bounce.saturating_add(accumulator.two_bounce_events);
            neg_elev = neg_elev.saturating_add(accumulator.neg_elev_events);
            max_n_panels = max_n_panels.max(accumulator.panels.len() as u32);
            max_b = max_b.max(accumulator.max_b);
            if accumulator.min_theta.is_finite() {
                min_theta = min_theta.min(accumulator.min_theta);
            }
            sum_lv20 += accumulator.lv20;
            max_lv20 = max_lv20.max(accumulator.lv20);
            sum_lv40 += accumulator.lv40;
            max_lv40 = max_lv40.max(accumulator.lv40);
            sum_lv60 += accumulator.lv60;
            max_lv60 = max_lv60.max(accumulator.lv60);
            sum_lv_holladay += accumulator.lv_holladay;
            max_lv_holladay = max_lv_holladay.max(accumulator.lv_holladay);
            sum_irradiance += accumulator.irradiance;
            max_irradiance = max_irradiance.max(accumulator.irradiance);
            max_lspec = max_lspec.max(accumulator.max_lspec);
            if accumulator.s1 {
                s1 += 1;
            }
            if accumulator.s2 {
                s2 += 1;
            }
            if accumulator.s3 {
                s3 += 1;
            }
            let lv_exceeded = accumulator.lv40 > LV_LIMIT;
            if lv_exceeded {
                s4_lv += 1;
            }
            let exempt = lv_exceeded && exempted.is_some_and(|set| {
                set.contains(&(detector, key.day_of_year, key.minute_of_day))
            });
            if (lv_exceeded && !exempt) || accumulator.irradiance > IRR_LIMIT_W_M2 {
                s4_failed += 1;
            }
            if lv_exceeded || accumulator.irradiance > IRR_LIMIT_W_M2 {
                s4_failed_noexempt += 1;
            }
            lv40_values.push(accumulator.lv40);
        }
        lv40_values.sort_by(|first, second| first.total_cmp(second));

        let mut row = FlareGroupMinuteRowV1::blank();
        row.group_id = group_id as u32;
        row.catalog_time_index = first_time_index;
        row.year = key.year;
        row.month = key.month;
        row.day = key.day;
        row.hour = key.hour;
        row.minute = key.minute;
        row.minute_of_day = key.minute_of_day;
        row.day_of_year = key.day_of_year;
        row.group_detector_count = meta.detector_count;
        row.available_detectors = meta.detector_count;
        row.active_detectors = active;
        row.event_count = event_count;
        row.two_bounce_event_count = two_bounce;
        row.neg_elev_event_count = neg_elev;
        row.max_n_panels = max_n_panels;
        row.solar_altitude_deg = altitude;
        row.max_b_cdm2 = max_b;
        row.mean_lv_cie20_cdm2 = sum_lv20 / count;
        row.max_lv_cie20_cdm2 = max_lv20;
        row.mean_lv_cie40_cdm2 = sum_lv40 / count;
        row.p50_lv_cie40_cdm2 = quantile(&lv40_values, 0.50);
        row.p95_lv_cie40_cdm2 = quantile(&lv40_values, 0.95);
        row.max_lv_cie40_cdm2 = max_lv40;
        row.mean_lv_cie60_cdm2 = sum_lv60 / count;
        row.max_lv_cie60_cdm2 = max_lv60;
        row.mean_lv_holladay_cdm2 = sum_lv_holladay / count;
        row.max_lv_holladay_cdm2 = max_lv_holladay;
        row.mean_irefl_wm2 = sum_irradiance / count;
        row.max_irefl_wm2 = max_irradiance;
        row.max_lspec_cdm2 = max_lspec;
        row.min_theta_view_deg = if min_theta.is_finite() {
            min_theta
        } else {
            f64::NAN
        };
        row.s1_active_detectors = s1;
        row.s2_active_detectors = s2;
        row.s3_qualified_detectors = s3;
        row.s4_lv_exceeded_detectors = s4_lv;
        row.s4_failed_detectors = if exempted.is_some() {
            s4_failed
        } else {
            s4_failed_noexempt
        };
        row.s4_failed_noexempt_detectors = s4_failed_noexempt;
        emitter.push(row)?;
    }
    Ok(())
}

fn emit_minute_v2(
    key: MinuteKey,
    first_time_index: u32,
    altitude: f64,
    config: &ExportConfig,
    minutes: &[DetectorMinuteV2],
    emitter: &mut EmitterV2,
    exemption_model: u8,
    rough_coverage: u8,
) -> Result<(), String> {
    for (group_id, meta) in config.groups.iter().enumerate() {
        if !config.group_enabled[group_id] {
            continue;
        }
        let rows: Vec<DetectorMinuteV2> = minutes
            .iter()
            .enumerate()
            .filter(|(detector, _)| config.detector_group[*detector] as usize == group_id)
            .map(|(_, row)| *row)
            .collect();
        let active = rows.iter().filter(|row| row.active).count() as u32;
        let rough_active = rows.iter().any(|row| row.rough_active);
        if active == 0 && !rough_active && !config.include_inactive {
            continue;
        }
        let active_rows: Vec<DetectorMinuteV2> = rows
            .iter()
            .copied()
            .filter(|row| row.active)
            .collect();
        let count = active_rows.len() as f64;
        let mean = |select: fn(DetectorMinuteV2) -> f64| {
            if count > 0.0 {
                active_rows.iter().map(|row| select(*row)).sum::<f64>() / count
            } else {
                0.0
            }
        };
        let max = |select: fn(DetectorMinuteV2) -> f64| {
            active_rows.iter().map(|row| select(*row)).fold(0.0, f64::max)
        };
        let mut row = FlareGroupMinuteRowV2::blank();
        row.group_id = group_id as u32;
        row.catalog_time_index = first_time_index;
        row.year = key.year;
        row.month = key.month;
        row.day = key.day;
        row.hour = key.hour;
        row.minute = key.minute;
        row.minute_of_day = key.minute_of_day;
        row.day_of_year = key.day_of_year;
        row.group_detector_count = meta.detector_count;
        row.available_detectors = meta.detector_count;
        row.active_detectors = active;
        row.event_count = rows.iter().map(|value| value.event_count).sum();
        row.solar_altitude_deg = altitude;
        row.max_b_cdm2 = max(|value| value.max_b);
        row.mean_lv_cie20_cdm2 = mean(DetectorMinuteV2::mean_lv20);
        row.max_lv_cie20_cdm2 = max(|value| value.peak_lv20);
        row.mean_lv_cie40_cdm2 = mean(DetectorMinuteV2::mean_lv40);
        row.max_lv_cie40_cdm2 = max(|value| value.peak_lv40);
        row.mean_lv_cie60_cdm2 = mean(DetectorMinuteV2::mean_lv60);
        row.max_lv_cie60_cdm2 = max(|value| value.peak_lv60);
        row.mean_lv_holladay_cdm2 = mean(DetectorMinuteV2::mean_holladay);
        row.max_lv_holladay_cdm2 = max(|value| value.peak_holladay);
        row.mean_irefl_wm2 = mean(DetectorMinuteV2::mean_irradiance);
        row.max_irefl_wm2 = max(|value| value.peak_irradiance);
        row.peak_projected_irefl_wm2 = max(|value| value.peak_projected_irradiance);
        row.max_lspec_cdm2 = max(|value| value.max_lspec);
        let min_theta = active_rows
            .iter()
            .map(|value| value.min_theta)
            .filter(|theta| theta.is_finite())
            .fold(f64::INFINITY, f64::min);
        row.min_theta_view_deg = if min_theta.is_finite() {
            min_theta
        } else {
            f64::NAN
        };
        row.covered_minutes = rows
            .iter()
            .map(|value| value.covered_minutes)
            .fold(0.0, f64::max);
        row.raw_s4_exceeded_minutes = max(|value| value.raw_exceeded_minutes);
        row.net_s4_exceeded_minutes = max(|value| value.net_exceeded_minutes());
        row.exempt_s4_minutes = max(|value| value.exempted_minutes);
        row.s1_active_detectors = active_rows.iter().filter(|value| value.s1).count() as u32;
        row.s2_time_qualified_detectors =
            active_rows.iter().filter(|value| value.s2_time).count() as u32;
        row.s2_luminance_exceeded_detectors =
            active_rows.iter().filter(|value| value.s2_luminance).count() as u32;
        row.s3_qualified_detectors =
            active_rows.iter().filter(|value| value.s3).count() as u32;
        row.s4_raw_exceeded_detectors = active_rows
            .iter()
            .filter(|value| value.raw_exceeded_minutes > 0.0)
            .count() as u32;
        row.s4_net_failed_detectors = active_rows
            .iter()
            .filter(|value| value.net_exceeded_minutes() > 0.0)
            .count() as u32;
        row.coverage_status = if rough_active && rough_coverage == 2 { 3 } else { 0 };
        row.rough_coverage = rough_coverage;
        row.exemption_model = exemption_model;
        if rough_active && active == 0 {
            row.max_b_cdm2 = f64::NAN;
            row.mean_lv_cie20_cdm2 = f64::NAN;
            row.max_lv_cie20_cdm2 = f64::NAN;
            row.mean_lv_cie40_cdm2 = f64::NAN;
            row.max_lv_cie40_cdm2 = f64::NAN;
            row.mean_lv_cie60_cdm2 = f64::NAN;
            row.max_lv_cie60_cdm2 = f64::NAN;
            row.mean_lv_holladay_cdm2 = f64::NAN;
            row.max_lv_holladay_cdm2 = f64::NAN;
            row.mean_irefl_wm2 = f64::NAN;
            row.max_irefl_wm2 = f64::NAN;
            row.peak_projected_irefl_wm2 = f64::NAN;
            row.max_lspec_cdm2 = f64::NAN;
            row.raw_s4_exceeded_minutes = f64::NAN;
            row.net_s4_exceeded_minutes = f64::NAN;
            row.exempt_s4_minutes = f64::NAN;
        }
        emitter.push(row)?;
    }
    Ok(())
}

fn stream_group_minutes_v2(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    config: &ExportConfig,
    emitter: &mut EmitterV2,
    exempted: Option<&HashSet<(u32, u32)>>,
) -> Result<(), String> {
    let store = &events.store;
    if catalog.catalog.samples.len() < store.time_count as usize {
        return Err("catalog has fewer samples than the event time count".into());
    }
    let detector_count = store.detector_count as usize;
    let order: Vec<u32> = (0..store.time_count).collect();
    let step_microseconds = (store.time_step_minutes * 60_000_000.0).round() as i64;
    let mut minutes: Vec<DetectorMinuteV2> =
        (0..detector_count).map(|_| DetectorMinuteV2::default()).collect();
    let mut current_key: Option<MinuteKey> = None;
    let mut first_time_index = 0_u32;
    let mut current_altitude = 0.0_f64;
    let mut current_ok = false;
    let mut previous_key: Option<MinuteKey> = None;
    for time_index in 0..store.time_count {
        let sample = &catalog.catalog.samples[time_index as usize];
        let key = minute_key_for_sample(sample, catalog, config.time_basis)?;
        if let Some(previous) = previous_key {
            if key < previous {
                return Err("catalog time axis is not chronological".into());
            }
        }
        previous_key = Some(key);
        if current_key != Some(key) {
            if let Some(previous) = current_key {
                if current_ok {
                    emit_minute_v2(
                        previous,
                        first_time_index,
                        current_altitude,
                        config,
                        &minutes,
                        emitter,
                        u8::from(exempted.is_some()),
                        if events.context.rough.is_some() { 2 } else { 0 },
                    )?;
                }
                minutes.iter_mut().for_each(|row| *row = DetectorMinuteV2::default());
            }
            current_key = Some(key);
            first_time_index = time_index;
            current_altitude = sample.altitude_degrees;
            current_ok = minute_in_window(key, config, current_altitude);
        }
        if !current_ok {
            continue;
        }
        let coverage = catalog_coverage_interval(
            &catalog.catalog, &order, time_index as usize, 1, step_microseconds)
            .map_err(|error| error.to_string())?;
        for detector in 0..detector_count {
            let is_driver = config.groups[config.detector_group[detector] as usize].domain
                == FLARE_DOMAIN_DRIVER_ROAD;
            let optics = instant_optics(events, catalog, time_index, detector as u32, is_driver);
            minutes[detector].accumulate_optics(optics, coverage.minutes());
            if let Some(rough) = events.context.rough.as_ref() {
                let (start, end) = rough.range(detector as u32);
                if rough.time_index[start..end].binary_search(&time_index).is_ok() {
                    minutes[detector].rough_active = true;
                }
            }
            if exempted.is_some_and(|set| set.contains(&(detector as u32, time_index))) {
                minutes[detector].exempted_minutes += coverage.minutes();
            }
        }
    }
    if let Some(key) = current_key {
        if current_ok {
            emit_minute_v2(
                key,
                first_time_index,
                current_altitude,
                config,
                &minutes,
                emitter,
                u8::from(exempted.is_some()),
                if events.context.rough.is_some() { 2 } else { 0 },
            )?;
        }
    }
    emitter.flush()
}

fn stream_group_minutes(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    config: &ExportConfig,
    emitter: &mut Emitter,
    exempted: Option<&HashSet<(u32, u16, u16)>>,
) -> Result<(), String> {
    let store = &events.store;
    if catalog.catalog.samples.len() < store.time_count as usize {
        return Err("catalog has fewer samples than the event time count".into());
    }
    let detector_count = store.detector_count as usize;
    let group_count = config.groups.len();
    let mut accumulators: Vec<DetectorAccumulator> =
        (0..detector_count).map(|_| DetectorAccumulator::default()).collect();
    let mut stamps = vec![u32::MAX; detector_count];
    let mut touched: Vec<Vec<u32>> = (0..group_count).map(|_| Vec::new()).collect();
    let mut minute_serial = 0_u32;
    let mut current_key: Option<MinuteKey> = None;
    let mut first_time_index = 0_u32;
    let mut current_altitude = 0.0_f64;
    let mut current_ok = false;
    let mut previous_key: Option<MinuteKey> = None;

    let flush = |key: MinuteKey,
                 first_time_index: u32,
                 altitude: f64,
                 ok: bool,
                 touched: &mut Vec<Vec<u32>>,
                 accumulators: &mut Vec<DetectorAccumulator>,
                 stamps: &mut [u32],
                 emitter: &mut Emitter|
     -> Result<(), String> {
        if ok {
            emit_minute(
                key,
                first_time_index,
                altitude,
                config,
                accumulators,
                touched,
                emitter,
                exempted,
            )?;
        }
        for group in touched.iter_mut() {
            for detector in group.drain(..) {
                stamps[detector as usize] = u32::MAX;
                accumulators[detector as usize].reset();
            }
        }
        Ok(())
    };

    for time_index in 0..store.time_count {
        let sample = &catalog.catalog.samples[time_index as usize];
        let key = minute_key_for_sample(sample, catalog, config.time_basis)?;
        if let Some(previous) = previous_key {
            if key < previous {
                return Err(format!(
                    "catalog time axis is not chronological at index {time_index}: \
                     {}-{:02}-{:02} {:02}:{:02} follows an earlier minute key",
                    key.year, key.month, key.day, key.hour, key.minute
                ));
            }
        }
        previous_key = Some(key);
        if current_key != Some(key) {
            if let Some(previous) = current_key {
                flush(
                    previous,
                    first_time_index,
                    current_altitude,
                    current_ok,
                    &mut touched,
                    &mut accumulators,
                    &mut stamps,
                    emitter,
                )?;
            }
            current_key = Some(key);
            first_time_index = time_index;
            minute_serial = minute_serial.wrapping_add(1);
            current_altitude = sample.altitude_degrees;
            current_ok = minute_in_window(key, config, current_altitude);
        }
        if !current_ok {
            continue;
        }
        for &event_id in store.events_at_time(time_index) {
            let slot = event_id as usize;
            let detector = store.events.detector_index[slot];
            let detector_slot = detector as usize;
            let group = config.detector_group[detector_slot] as usize;
            if stamps[detector_slot] != minute_serial {
                stamps[detector_slot] = minute_serial;
                accumulators[detector_slot].reset();
                touched[group].push(detector);
            }
            accumulate_event(
                &mut accumulators[detector_slot],
                events,
                catalog,
                slot,
                time_index,
                config.groups[group].domain == FLARE_DOMAIN_DRIVER_ROAD,
            );
        }
    }
    if let Some(key) = current_key {
        flush(
            key,
            first_time_index,
            current_altitude,
            current_ok,
            &mut touched,
            &mut accumulators,
            &mut stamps,
            emitter,
        )?;
    }
    emitter.flush()
}

/// Pre-pass for the direct-sun exemption: one exceeded (detector, minute) row
/// per active detector whose minute Lv(CIE40) is above 500 cd/m^2.
fn collect_exceedances(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    config: &ExportConfig,
) -> Result<Vec<Exceedance>, String> {
    let store = &events.store;
    let detector_count = store.detector_count as usize;
    let group_count = config.groups.len();
    let mut lv40 = vec![0.0_f64; detector_count];
    let mut stamps = vec![u32::MAX; detector_count];
    let mut touched: Vec<Vec<u32>> = (0..group_count).map(|_| Vec::new()).collect();
    let mut minute_serial = 0_u32;
    let mut current_key: Option<MinuteKey> = None;
    let mut first_time_index = 0_u32;
    let mut current_ok = false;
    let mut previous_key: Option<MinuteKey> = None;
    let mut exceedances = Vec::new();

    for time_index in 0..store.time_count {
        let sample = &catalog.catalog.samples[time_index as usize];
        let key = minute_key_for_sample(sample, catalog, config.time_basis)?;
        if let Some(previous) = previous_key {
            if key < previous {
                return Err("catalog time axis is not chronological".into());
            }
        }
        previous_key = Some(key);
        if current_key != Some(key) {
            if let Some(_previous) = current_key {
                if current_ok {
                    for group in touched.iter() {
                        for &detector in group {
                            let value = lv40[detector as usize];
                            if value > LV_LIMIT {
                                exceedances.push(Exceedance {
                                    detector,
                                    time: first_time_index,
                                    veiling: value,
                                });
                            }
                        }
                    }
                }
                for group in touched.iter_mut() {
                    for detector in group.drain(..) {
                        stamps[detector as usize] = u32::MAX;
                        lv40[detector as usize] = 0.0;
                    }
                }
            }
            current_key = Some(key);
            first_time_index = time_index;
            minute_serial = minute_serial.wrapping_add(1);
            current_ok = minute_in_window(key, config, sample.altitude_degrees);
        }
        if !current_ok {
            continue;
        }
        for &event_id in store.events_at_time(time_index) {
            let slot = event_id as usize;
            let detector = store.events.detector_index[slot];
            let detector_slot = detector as usize;
            if stamps[detector_slot] != minute_serial {
                stamps[detector_slot] = minute_serial;
                lv40[detector_slot] = 0.0;
                let group = config.detector_group[detector_slot] as usize;
                touched[group].push(detector);
            }
            let columns = &store.events;
            let theta = f64::from(columns.theta[slot]);
            let fill = dequantize_fill_ratio(columns.fill_ratio_u16[slot]);
            if fill <= 0.0 || !(theta < MAX_GLARE_ANGLE_DEGREES) {
                continue;
            }
            let cosine = theta.to_radians().cos();
            if cosine <= 0.0 {
                continue;
            }
            let luminance = f64::from(columns.luminance[slot]);
            let corneal = luminance * std::f64::consts::PI * fill * cosine;
            lv40[detector_slot] += veil_luminance_model(
                DISABILITY_MODEL_CIE146, corneal, theta, 40.0, 0.5);
        }
    }
    if let Some(_key) = current_key {
        if current_ok {
            for group in touched.iter() {
                for &detector in group {
                    let value = lv40[detector as usize];
                    if value > LV_LIMIT {
                        exceedances.push(Exceedance {
                            detector,
                            time: first_time_index,
                            veiling: value,
                        });
                    }
                }
            }
        }
    }
    Ok(exceedances)
}

fn direct_sun_exemptions(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    config: &ExportConfig,
    ext: &FlareGroupMinuteOptionsV1Ext,
) -> Result<HashSet<(u32, u16, u16)>, String> {
    if ext.scene.is_null() {
        return Err("scene is required for the direct-sun exemption".into());
    }
    let detector_count = events.store.detector_count as usize;
    let flat_positions = read_f64_array(
        ext.detector_positions, detector_count * 3, "detector_positions")?;
    let flat_eyes = read_f64_array(
        ext.eye_directions, detector_count * 3, "eye_directions")?;
    let positions: Vec<[f64; 3]> = flat_positions
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect();
    let eyes: Vec<[f64; 3]> = flat_eyes
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect();
    let exceedances = collect_exceedances(events, catalog, config)?;
    if exceedances.is_empty() {
        return Ok(HashSet::new());
    }
    let params = DisabilityParams {
        age: 40.0,
        pigmentation_p: 0.5,
        lv_threshold: LV_LIMIT,
        adaptation_lb: 1000.0,
        exempt_direct_sun: true,
    };
    let scan = DisabilityScan {
        detectors: Vec::new(),
        exceedances,
        catalog_minutes: 0.0,
        coverage: Vec::new(),
    };
    let candidates = shadow_candidates_model(
        &scan, &catalog.catalog, &eyes, &params, DISABILITY_MODEL_CIE146);
    if candidates.is_empty() {
        return Ok(HashSet::new());
    }
    let scene = unsafe { &*ext.scene.cast::<FfiScene>() };
    let visible = flare_pipeline::sun_visibility(
        &scene.backend,
        &scene.handle,
        &catalog.catalog,
        &positions,
        &candidates,
        events.context.trace,
    )
    .map_err(|error| error.to_string())?;
    let mut exempted = HashSet::new();
    for (candidate, is_visible) in candidates.iter().zip(visible.iter()) {
        if !*is_visible {
            continue;
        }
        let Some(sample) = catalog.catalog.samples.get(candidate.time as usize) else {
            continue;
        };
        let key = minute_key_for_sample(sample, catalog, config.time_basis)?;
        exempted.insert((
            candidate.detector,
            key.day_of_year,
            key.minute_of_day,
        ));
    }
    Ok(exempted)
}

fn direct_sun_instant_exemptions(
    events: &FfiEvents,
    catalog: &FfiCatalog,
    config: &ExportConfig,
    ext: &FlareGroupMinuteOptionsV1Ext,
) -> Result<HashSet<(u32, u32)>, String> {
    if ext.scene.is_null() {
        return Err("scene is required for the per-instant direct-sun exemption".into());
    }
    let detector_count = events.store.detector_count as usize;
    let flat_positions = read_f64_array(
        ext.detector_positions, detector_count * 3, "detector_positions")?;
    let flat_eyes = read_f64_array(
        ext.eye_directions, detector_count * 3, "eye_directions")?;
    let positions: Vec<[f64; 3]> = flat_positions
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect();
    let eyes: Vec<[f64; 3]> = flat_eyes
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect();
    let mut exceedances = Vec::new();
    for time in 0..events.store.time_count {
        for detector in 0..detector_count {
            let is_driver = config.groups[config.detector_group[detector] as usize].domain
                == FLARE_DOMAIN_DRIVER_ROAD;
            let optics = instant_optics(events, catalog, time, detector as u32, is_driver);
            if optics.lv40 > LV_LIMIT || optics.irradiance > IRR_LIMIT_W_M2 {
                exceedances.push(Exceedance {
                    detector: detector as u32,
                    time,
                    veiling: optics.lv40,
                });
            }
        }
    }
    if exceedances.is_empty() {
        return Ok(HashSet::new());
    }
    let params = DisabilityParams {
        age: 40.0,
        pigmentation_p: 0.5,
        lv_threshold: LV_LIMIT,
        adaptation_lb: 1000.0,
        exempt_direct_sun: true,
    };
    let scan = DisabilityScan {
        detectors: Vec::new(),
        exceedances,
        catalog_minutes: 0.0,
        coverage: Vec::new(),
    };
    let candidates = shadow_candidates_model(
        &scan, &catalog.catalog, &eyes, &params, DISABILITY_MODEL_CIE146);
    if candidates.is_empty() {
        return Ok(HashSet::new());
    }
    let scene = unsafe { &*ext.scene.cast::<FfiScene>() };
    let visible = flare_pipeline::sun_visibility(
        &scene.backend,
        &scene.handle,
        &catalog.catalog,
        &positions,
        &candidates,
        events.context.trace,
    )
    .map_err(|error| error.to_string())?;
    let mut exempted = HashSet::new();
    for (candidate, is_visible) in candidates.iter().zip(visible.iter()) {
        if *is_visible {
            exempted.insert((candidate.detector, candidate.time));
        }
    }
    Ok(exempted)
}

#[no_mangle]
pub extern "C" fn flare_group_minutes_v2_abi() -> u32 {
    2
}

#[no_mangle]
pub extern "C" fn flare_group_minute_row_v2_size() -> usize {
    std::mem::size_of::<FlareGroupMinuteRowV2>()
}

/// Stream per-instant group-minute v2 rows; the v1 50-column schema is frozen.
#[no_mangle]
pub extern "C" fn flare_group_minutes_v2(
    events: *const c_void,
    catalog: *const c_void,
    detector_group: *const u32,
    detector_count: u32,
    groups: *const FlareGroupInfoV1,
    group_count: u32,
    options: *const FlareGroupMinuteOptionsV1,
    callback: FlareGroupMinuteCallbackV2,
    user_data: *mut c_void,
    out_rows: *mut u64,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || detector_group.is_null()
            || out_rows.is_null()
        {
            return Err("event/catalog/group handles or out_rows is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return Err("summary_only does not retain group-minute rows; rerun Full".into());
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        let detector_group = read_u32_array(
            detector_group, detector_count as usize, "detector_group")?;
        let (ext, has_scene) = read_options(options)?;
        let config = build_config(
            &detector_group,
            detector_count,
            read_groups(groups, group_count)?,
            &ext.base,
            catalog.year,
        )?;
        let mut emitter = EmitterV2::new(callback, user_data);
        let exemptions = if has_scene {
            Some(direct_sun_instant_exemptions(events, catalog, &config, &ext)?)
        } else {
            None
        };
        stream_group_minutes_v2(events, catalog, &config, &mut emitter,
            exemptions.as_ref())?;
        unsafe {
            *out_rows = emitter.rows;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_group_minutes_abi() -> u32 {
    1
}

#[no_mangle]
pub extern "C" fn flare_group_minute_row_v1_size() -> usize {
    std::mem::size_of::<FlareGroupMinuteRowV1>()
}

#[no_mangle]
pub extern "C" fn flare_group_minute_options_v1_size() -> usize {
    std::mem::size_of::<FlareGroupMinuteOptionsV1Ext>()
}

/// Stream sparse group-minute rows. `out_rows` receives the emitted row count;
/// the callback may be NULL for a sizing/count-only pass.
#[no_mangle]
pub extern "C" fn flare_group_minutes_v1(
    events: *const c_void,
    catalog: *const c_void,
    detector_group: *const u32,
    detector_count: u32,
    groups: *const FlareGroupInfoV1,
    group_count: u32,
    options: *const FlareGroupMinuteOptionsV1,
    callback: FlareGroupMinuteCallbackV1,
    user_data: *mut c_void,
    out_rows: *mut u64,
) -> i32 {
    status(|| {
        if events.is_null() || catalog.is_null() || out_rows.is_null() {
            return Err("event handle, catalog or out_rows is null".into());
        }
        let events = unsafe { &*events.cast::<FfiEvents>() };
        if events.summary.is_some() {
            return Err(format!(
                "{SUMMARY_ONLY_PREFIX} group-minute export needs the full event store"
            ));
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        let (ext, has_scene) = read_options(options)?;
        let detector_group = read_detector_group(detector_group, detector_count)?;
        let groups = read_groups(groups, group_count)?;
        let config = build_config(
            &detector_group,
            detector_count,
            groups,
            &ext.base,
            catalog.year,
        )?;
        if events.store.detector_count != detector_count {
            return Err(format!(
                "detector_count {detector_count} does not match the event store \
                 ({} detectors)",
                events.store.detector_count
            ));
        }
        if catalog.catalog.samples.len() < events.store.time_count as usize {
            return Err("catalog has fewer samples than the event time count".into());
        }
        let exempted = if has_scene {
            Some(direct_sun_exemptions(events, catalog, &config, &ext)?)
        } else {
            None
        };
        let mut emitter = Emitter::new(callback, user_data);
        stream_group_minutes(
            events,
            catalog,
            &config,
            &mut emitter,
            exempted.as_ref(),
        )?;
        unsafe {
            *out_rows = emitter.rows;
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn flare_calendar_mask_abi() -> u32 {
    1
}

/// Shared implementation for local and AT calendar masks.
fn calendar_mask_impl(
    catalog: &FfiCatalog,
    time_basis: u32,
    out: *mut FlareCalendarMaskRowV1,
    capacity: usize,
    out_count: *mut usize,
) -> Result<(), String> {
    if time_basis != FLARE_TIME_BASIS_NATIVE && time_basis != FLARE_TIME_BASIS_APPARENT {
        return Err(format!(
            "mask time_basis {time_basis} is unsupported; use 1 (AT) or 2 (local standard)"
        ));
    }
    let year = catalog.year;
    let days = days_in_year(year);
    let total = days as usize * 1_440;
    unsafe {
        *out_count = total;
    }
    if out.is_null() {
        return Ok(());
    }
    if capacity < total {
        return Err(format!(
            "calendar mask buffer holds {capacity} rows, {total} required"
        ));
    }
    for day_index in 1..=days {
        let (month, day) = month_day_of(year, day_index)
            .map_err(|error| error.to_string())?;
        for minute_of_day in 0..1_440_u32 {
            let (altitude, azimuth) = if time_basis == FLARE_TIME_BASIS_APPARENT {
                solar_position_at_apparent_minute(
                    year,
                    month,
                    day,
                    minute_of_day,
                    catalog.latitude,
                )
            } else {
                solar_position_at_local_minute(
                    year,
                    month,
                    day,
                    minute_of_day,
                    catalog.latitude,
                    catalog.longitude,
                    catalog.timezone,
                )
            }
            .map_err(|error| error.to_string())?;
            let mut row = FlareCalendarMaskRowV1::new();
            row.time_basis = time_basis;
            row.year = year as u16;
            row.day_of_year = day_index as u16;
            row.minute_of_day = minute_of_day as u16;
            row.month = month as u8;
            row.day = day as u8;
            row.hour = (minute_of_day / 60) as u8;
            row.minute = (minute_of_day % 60) as u8;
            row.is_daylight = u8::from(altitude > 0.0);
            row.is_h_ge_10 = u8::from(altitude >= 10.0);
            row.is_cn24_term_day =
                u8::from(is_cn_24_solar_term_day(year, month, day));
            row.solar_altitude_deg = altitude;
            row.solar_azimuth_deg = azimuth;
            unsafe {
                *out.add((day_index as usize - 1) * 1_440
                    + minute_of_day as usize) = row;
            }
        }
    }
    Ok(())
}

/// Full-year local-standard solar-calendar mask. `out == NULL` reports the
/// row count without filling. 365 x 1,440 rows for 2001.
#[no_mangle]
pub extern "C" fn flare_calendar_daylight_mask_v1(
    catalog: *const c_void,
    out: *mut FlareCalendarMaskRowV1,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if catalog.is_null() || out_count.is_null() {
            return Err("catalog or out_count is null".into());
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        calendar_mask_impl(catalog, FLARE_TIME_BASIS_NATIVE, out, capacity, out_count)
    })
}

/// 1.9.4: full-year mask on the requested time basis (1 = apparent solar,
/// 2 = local standard). The AT mask uses `15 * (AT/60 - 12)` directly.
#[no_mangle]
pub extern "C" fn flare_calendar_daylight_mask_with_basis_v1(
    catalog: *const c_void,
    time_basis: u32,
    out: *mut FlareCalendarMaskRowV1,
    capacity: usize,
    out_count: *mut usize,
) -> i32 {
    status(|| {
        if catalog.is_null() || out_count.is_null() {
            return Err("catalog or out_count is null".into());
        }
        let catalog = unsafe { &*catalog.cast::<FfiCatalog>() };
        calendar_mask_impl(catalog, time_basis, out, capacity, out_count)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flare_core::{
        EventColumns, EventGeomMeta, EventStore, SolarCatalog, SolarSample, SkyGrid,
        TraceOptions,
    };
    use std::sync::Arc;

    fn sample(year: u32, month: u32, day: u32, hour: u32, minute: f64) -> SolarSample {
        let (altitude, azimuth) = solar_position_at_local_minute(
            year as i32, month, day, hour * 60 + minute.floor() as u32,
            35.0, 113.0, 8.0).expect("position");
        let direction = [0.0, 0.0, 1.0];
        SolarSample {
            year,
            month,
            day,
            hour,
            minute,
            altitude_degrees: altitude,
            azimuth_degrees: azimuth,
            direction,
            illuminance: 120_000.0,
            dni_w_m2: 120_000.0 / 100.0,
            hoy: (day_of_year_of(year as i32, month, day).expect("doy") - 1) as f64
                * 24.0 + f64::from(hour) + minute / 60.0,
        }
    }

    fn catalog_stub() -> FfiCatalog {
        let samples = vec![
            sample(2001, 6, 21, 12, 0.0),
            sample(2001, 6, 21, 12, 1.0),
            sample(2001, 6, 21, 12, 2.0),
        ];
        FfiCatalog {
            catalog: SolarCatalog { samples, grid: SkyGrid::default() },
            year: 2001,
            latitude: 35.0,
            longitude: 113.0,
            timezone: 8.0,
        }
    }

    fn events_stub() -> FfiEvents {
        let mut events = EventColumns::default();
        let push = |events: &mut EventColumns,
                    detector: u32,
                    time: u32,
                    luminance: f32,
                    theta: f32,
                    fill: f64,
                    standard: u8,
                    panel: u32| {
            events.push_with_standard(
                detector, 0, time, 0, false, luminance, theta, fill, standard);
            events.geom.push(EventGeomMeta::new(
                10.0, 5.0, 1.0, 0.001, 1.0, 0.0, panel, 0));
        };
        push(&mut events, 0, 0, 100.0, 10.0, 1.0,
             STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI, 1);
        push(&mut events, 1, 0, 200.0, 5.0, 1.0,
             STANDARD_FLAG_CN_NATIONAL, 1);
        push(&mut events, 2, 0, 50.0, 20.0, 1.0,
             STANDARD_FLAG_DE_LAI, 2);
        push(&mut events, 0, 1, 300.0, 3.0, 1.0,
             STANDARD_FLAG_CN_SHANGHAI, 3);
        push(&mut events, 3, 1, 10.0, 30.0, 1.0, 0, 4);
        let store = EventStore::new(events, 4, 3, 1.0).expect("store");
        FfiEvents {
            store,
            context: Arc::new(super::super::SolveContext {
                detectors: Vec::new(),
                eyes: Vec::new(),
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
                rough_visibility: std::sync::Mutex::new(Vec::new()),
                receiver_projection_available: false,
                stats_availability: 0,
            }),
            face_severity: Vec::new(),
            face_severity_skipped: true,
            timing: Default::default(),
            cull: Default::default(),
            cull_v2: Default::default(),
            summary: None,
            pool: Default::default(),
            face_mode: 0,
            diagnostics: flare_pipeline::SolveDiagnostics::default(),
        }
    }

    fn info(index: u32, count: u32) -> FlareGroupInfoV1 {
        FlareGroupInfoV1 {
            group_id: index,
            detector_count: count,
            ..FlareGroupInfoV1::default()
        }
    }

    fn events_from_columns(
        columns: EventColumns,
        time_count: u32,
        time_step_minutes: f64,
    ) -> FfiEvents {
        let mut events = events_stub();
        events.store = EventStore::new(columns, 1, time_count, time_step_minutes)
            .expect("single-detector store");
        events
    }

    /// Push one event whose CIE40 Lv is the requested value after the normal
    /// event-store f32/fill path. A zero request creates an explicit zero tick.
    fn push_lv40(columns: &mut EventColumns, time: u32, sequence: u32, lv: f64) {
        let theta = 0.0_f64;
        let luminance = if lv == 0.0 {
            0.0
        } else {
            lv / (std::f64::consts::PI
                * flare_core::veil_per_lux(theta, 40.0, 0.5))
        };
        columns.push_with_standard(
            0,
            sequence,
            time,
            flare_core::SLIGHT,
            true,
            luminance as f32,
            theta as f32,
            1.0,
            0,
        );
    }

    fn run_single_detector_v2(
        events: &FfiEvents,
        catalog: &FfiCatalog,
        exempted: Option<&HashSet<(u32, u32)>>,
    ) -> Vec<FlareGroupMinuteRowV2> {
        let detector_group = [0_u32];
        let groups = [info(0, 1)];
        let options = FlareGroupMinuteOptionsV1::default();
        let config = build_config(
            &detector_group,
            1,
            read_groups(groups.as_ptr(), 1).expect("groups"),
            &options,
            catalog.year,
        )
        .expect("single-detector config");
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV2,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV2>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut rows = Vec::new();
        let mut emitter = EmitterV2::new(
            Some(collect), &mut rows as *mut Vec<_> as *mut c_void);
        stream_group_minutes_v2(events, catalog, &config, &mut emitter, exempted)
            .expect("single-detector v2 stream");
        assert_eq!(emitter.rows, rows.len() as u64);
        rows
    }

    fn run_export(
        include_inactive: u32,
    ) -> (Vec<FlareGroupMinuteRowV1>, u64) {
        let events = events_stub();
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        let options = FlareGroupMinuteOptionsV1 {
            include_inactive,
            ..FlareGroupMinuteOptionsV1::default()
        };
        let config = build_config(
            &detector_group, 4, read_groups(groups.as_ptr(), 2).expect("groups"),
            &options, 2001).expect("config");
        let mut emitter = Emitter::new(None, ptr::null_mut());
        stream_group_minutes(
            &events, &catalog, &config, &mut emitter, None).expect("stream");
        // Re-run into a collecting callback so the test can inspect rows.
        let mut rows: Vec<FlareGroupMinuteRowV1> = Vec::new();
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV1,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV1>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut emitter = Emitter::new(
            Some(collect),
            (&mut rows) as *mut Vec<FlareGroupMinuteRowV1> as *mut c_void,
        );
        stream_group_minutes(
            &events, &catalog, &config, &mut emitter, None).expect("stream");
        (rows, emitter.rows)
    }

    #[test]
    fn struct_layouts_match_the_header() {
        assert_eq!(std::mem::size_of::<FlareGroupInfoV1>(), 32);
        assert_eq!(std::mem::size_of::<FlareGroupMinuteOptionsV1>(), 32);
        assert_eq!(std::mem::size_of::<FlareGroupMinuteOptionsV1Ext>(), 56);
        assert_eq!(std::mem::size_of::<FlareGroupMinuteRowV1>(), 216);
        assert_eq!(std::mem::size_of::<FlareCalendarMaskRowV1>(), 40);
    }

    #[test]
    fn aggregates_follow_the_event_and_detector_counts() {
        let (rows, total) = run_export(0);
        assert_eq!(total, 4, "two active minutes x two groups");
        let first = rows.iter().find(|row| {
            row.group_id == 0 && row.minute == 0
        }).expect("group 0 minute 0");
        assert_eq!(first.group_detector_count, 2);
        assert_eq!(first.available_detectors, 2);
        assert_eq!(first.active_detectors, 2);
        assert_eq!(first.event_count, 2);
        assert_eq!(first.max_n_panels, 1);
        assert_eq!(first.s1_active_detectors, 2);
        assert_eq!(first.s2_active_detectors, 1);
        assert_eq!(first.s3_qualified_detectors, 0);
        assert!((first.min_theta_view_deg - 5.0).abs() < 1.0e-6);
        assert!(first.p50_lv_cie40_cdm2 <= first.p95_lv_cie40_cdm2);
        assert!(first.p95_lv_cie40_cdm2 <= first.max_lv_cie40_cdm2);
        assert!(first.mean_lv_cie40_cdm2 <= first.max_lv_cie40_cdm2);
        // L_spec = B * pi / Omega_sun * fill.  Omega_sun is a solid angle,
        // not the 0.266-degree angular diameter; this guards the regression
        // that inflated L_spec by ~3,900x.
        let expected_lspec = 200.0 * std::f64::consts::PI
            / flare_core::solar_disk_solid_angle(flare_core::SOLAR_DIAMETER_DEGREES)
            * 1.0;
        assert!(
            (first.max_lspec_cdm2 - expected_lspec).abs() / expected_lspec < 1.0e-12,
            "max_lspec {} != {}",
            first.max_lspec_cdm2,
            expected_lspec
        );

        let plaza = rows.iter().find(|row| {
            row.group_id == 1 && row.minute == 0
        }).expect("group 1 minute 0");
        assert_eq!(plaza.active_detectors, 1);
        assert_eq!(plaza.s3_qualified_detectors, 1);
        assert_eq!(plaza.max_n_panels, 1);

        let next = rows.iter().find(|row| {
            row.group_id == 0 && row.minute == 1
        }).expect("group 0 minute 1");
        assert_eq!(next.active_detectors, 1);
        assert_eq!(next.event_count, 1);
    }

    #[test]
    fn road_s3_uses_fba_lspec_not_the_stationary_lai_flag() {
        let events = events_stub();
        let catalog = catalog_stub();
        let mut driver = DetectorAccumulator::default();
        accumulate_event(&mut driver, &events, &catalog, 0, 0, true);
        accumulate_event(&mut driver, &events, &catalog, 0, 0, true);
        assert_eq!(driver.event_count, 2, "two path events on one detector");
        assert!(driver.max_lspec > 30_000.0);
        assert!(driver.s3, "the detector enters the S3 set only once");

        let mut stationary = DetectorAccumulator::default();
        accumulate_event(&mut stationary, &events, &catalog, 0, 0, false);
        assert!(!stationary.s3, "CN-only stationary event is not LAI-qualified");
    }

    #[test]
    fn r3_t07_full_v2_stream_is_exact_for_one_minute_thirty_seconds_and_one_second() {
        for (step_minutes, tick_count) in [(1.0, 1_u32), (0.5, 2), (1.0 / 60.0, 60)] {
            let samples = (0..tick_count)
                .map(|time| sample(
                    2001, 6, 21, 12, f64::from(time) * step_minutes))
                .collect();
            let mut catalog = catalog_stub();
            catalog.catalog.samples = samples;
            let mut columns = EventColumns::default();
            for time in 0..tick_count {
                push_lv40(&mut columns, time, 0, 300.0);
            }
            let events = events_from_columns(columns, tick_count, step_minutes);
            let rows = run_single_detector_v2(&events, &catalog, None);
            assert_eq!(rows.len(), 1, "step {step_minutes}");
            let row = rows[0];
            assert_eq!(row.event_count, u64::from(tick_count));
            assert!((row.covered_minutes - 1.0).abs() < 1.0e-9,
                "step {step_minutes}, coverage {}", row.covered_minutes);
            assert!((row.max_lv_cie40_cdm2 - 300.0).abs() < 2.0e-5,
                "step {step_minutes}, peak {}", row.max_lv_cie40_cdm2);
            assert!((row.mean_lv_cie40_cdm2 - 300.0).abs() < 2.0e-5,
                "step {step_minutes}, mean {}", row.mean_lv_cie40_cdm2);
            assert_eq!(row.raw_s4_exceeded_minutes, 0.0);
            assert_eq!(row.net_s4_exceeded_minutes, 0.0);
            assert_eq!(row.exempt_s4_minutes, 0.0);
            assert_eq!(row.s4_raw_exceeded_detectors, 0);
            assert_eq!(row.s4_net_failed_detectors, 0);
        }
    }

    #[test]
    fn r3_t08_simultaneous_paths_precede_zero_half_minute_weighting() {
        let mut catalog = catalog_stub();
        catalog.catalog.samples = vec![
            sample(2001, 6, 21, 12, 0.0),
            sample(2001, 6, 21, 12, 0.5),
        ];
        let mut columns = EventColumns::default();
        push_lv40(&mut columns, 0, 0, 300.0);
        push_lv40(&mut columns, 0, 1, 300.0);
        // The next half-minute is explicitly present but optically zero.
        push_lv40(&mut columns, 1, 0, 0.0);
        let events = events_from_columns(columns, 2, 0.5);
        let rows = run_single_detector_v2(&events, &catalog, None);
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row.event_count, 3);
        assert_eq!(row.covered_minutes, 1.0);
        assert!((row.max_lv_cie40_cdm2 - 600.0).abs() < 4.0e-5,
            "peak {}", row.max_lv_cie40_cdm2);
        assert!((row.mean_lv_cie40_cdm2 - 300.0).abs() < 2.0e-5,
            "mean {}", row.mean_lv_cie40_cdm2);
        assert_eq!(row.raw_s4_exceeded_minutes, 0.5);
        assert_eq!(row.net_s4_exceeded_minutes, 0.5);
        assert_eq!(row.exempt_s4_minutes, 0.0);
        assert_eq!(row.s4_raw_exceeded_detectors, 1);
        assert_eq!(row.s4_net_failed_detectors, 1);
    }

    #[test]
    fn r3_t15_v2_raw_net_and_exempt_are_folded_per_instant_and_day() {
        let mut catalog = catalog_stub();
        catalog.catalog.samples = (0..20)
            .map(|minute| sample(2001, 6, 21, 10, f64::from(minute)))
            .chain((0..12).map(|minute| sample(2001, 6, 22, 10, f64::from(minute))))
            .collect();
        let mut columns = EventColumns::default();
        for time in 0..32_u32 {
            push_lv40(&mut columns, time, 0, 600.0);
        }
        let events = events_from_columns(columns, 32, 1.0);
        let exemptions: HashSet<(u32, u32)> =
            (0..20_u32).map(|time| (0, time)).collect();
        let rows = run_single_detector_v2(&events, &catalog, Some(&exemptions));
        assert_eq!(rows.len(), 32);
        for row in &rows {
            assert_eq!(row.raw_s4_exceeded_minutes, 1.0);
            if row.catalog_time_index < 20 {
                assert_eq!(row.net_s4_exceeded_minutes, 0.0);
                assert_eq!(row.exempt_s4_minutes, 1.0);
            } else {
                assert_eq!(row.net_s4_exceeded_minutes, 1.0);
                assert_eq!(row.exempt_s4_minutes, 0.0);
            }
            assert_eq!(row.raw_s4_exceeded_minutes,
                row.net_s4_exceeded_minutes + row.exempt_s4_minutes);
        }
        let sum = |select: fn(&FlareGroupMinuteRowV2) -> f64| -> f64 {
            rows.iter().map(select).sum()
        };
        assert_eq!(sum(|row| row.raw_s4_exceeded_minutes), 32.0);
        assert_eq!(sum(|row| row.net_s4_exceeded_minutes), 12.0);
        assert_eq!(sum(|row| row.exempt_s4_minutes), 20.0);
        let first_day = rows[0].day_of_year;
        let second_day = rows[31].day_of_year;
        assert_ne!(first_day, second_day);
        for (day, raw, net, exempt) in [
            (first_day, 20.0, 0.0, 20.0),
            (second_day, 12.0, 12.0, 0.0),
        ] {
            let daily = |select: fn(&FlareGroupMinuteRowV2) -> f64| -> f64 {
                rows.iter().filter(|row| row.day_of_year == day).map(select).sum()
            };
            assert_eq!(daily(|row| row.raw_s4_exceeded_minutes), raw);
            assert_eq!(daily(|row| row.net_s4_exceeded_minutes), net);
            assert_eq!(daily(|row| row.exempt_s4_minutes), exempt);
        }
    }

    #[test]
    fn r3_t11_strided_assessment_uses_selected_samples_when_stride_is_five() {
        let mut catalog = catalog_stub();
        catalog.catalog.samples = (0..6)
            .map(|minute| sample(2001, 6, 21, 12, f64::from(minute)))
            .collect();
        let mut columns = EventColumns::default();
        for time in 0..6_u32 {
            let high = time == 1;
            let luminance = if high { 2500.0 } else { 1000.0 };
            let direction = [0.0, 10.0_f64.to_radians().cos(),
                10.0_f64.to_radians().sin()];
            let flags = STANDARD_FLAG_CN_NATIONAL
                | if high { STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED } else { 0 };
            columns.push_with_standard(
                0, 0, time, flare_core::STRONG, true, luminance, 0.0, 1.0, flags);
            columns.s2_evidence_available = true;
            columns.s2_evidence.push(flare_core::S2EventEvidence::new(
                direction, f64::from(luminance), 100 + time));
        }
        let events = events_from_columns(columns, 6, 1.0);
        let groups = [0_u32];
        let types = [flare_core::WINDOW_TYPE];

        // The strided subset sees ticks 0 and 5 only, hence it misses the
        // sole highlight at tick 1. Its evidence/duration/verdict are all
        // computed from those selected samples, not from the full catalog.
        let (_, sampled) = flare_core::annual_analysis_standard_strided(
            &events.store,
            &catalog.catalog,
            &groups,
            &types,
            flare_core::STANDARD_CN_SHANGHAI,
            false,
            5,
        )
        .expect("strided exploratory read");
        assert_eq!(sampled.s2_luminance_fail, vec![0]);
        assert_eq!(sampled.s2_pass, vec![1]);
        assert!(sampled.s2_evidence_available);
        assert!((sampled.s2_peak_b_0_15[0] - 1000.0).abs() < 1.0e-6);
        assert!(sampled.s2_worst_luminance[0].is_none());
        assert!((sampled.s2_time_max_cont_min[0] - 10.0).abs() < 1.0e-9);

        let mut luminance_fail = [1_u8];
        let mut pass = [0_u8];
        let mut applicable_peak = [0.0_f32];
        let mut accepted = [0_u64];
        let mut worst_time = [0_u32];
        let mut verdict = [u8::MAX];
        let mut assessment = super::super::FlareAnnualAssessmentBuffersV1 {
            evaluation_verdict: verdict.as_mut_ptr(),
            accepted_total: accepted.as_mut_ptr(),
            worst_time_index: worst_time.as_mut_ptr(),
            ..super::super::FlareAnnualAssessmentBuffersV1::default()
        };
        assessment.s2.luminance_fail = luminance_fail.as_mut_ptr();
        assessment.s2.pass = pass.as_mut_ptr();
        assessment.s2.peak_b_applicable = applicable_peak.as_mut_ptr();
        let mut segment_count = 0_usize;
        let status = super::super::flare_annual_assessment_v1(
            &events as *const FfiEvents as *const c_void,
            &catalog as *const FfiCatalog as *const c_void,
            groups.as_ptr(),
            1,
            types.as_ptr(),
            flare_core::STANDARD_CN_SHANGHAI as u32,
            0,
            5,
            ptr::null_mut(),
            0,
            &mut segment_count,
            ptr::null_mut(),
            &mut assessment,
        );
        assert_eq!(status, 0);
        assert_eq!(assessment.requested_time_stride, 5);
        assert_eq!(assessment.effective_time_stride, 5);
        assert_eq!(accepted, [6]);
        assert_eq!(luminance_fail, [0]);
        assert_eq!(pass, [1]);
        assert_eq!(applicable_peak, [1000.0]);
        assert_eq!(worst_time, [u32::MAX]);
        assert_eq!(verdict, [super::super::ASSESSMENT_VERDICT_PASS]);
    }

    #[test]
    fn r3_t17_reaccept_rejects_same_length_catalog_with_different_dates() {
        let original = FfiCatalog {
            catalog: SolarCatalog {
                samples: vec![sample(2001, 6, 21, 12, 0.0)],
                grid: SkyGrid::default(),
            },
            year: 2001,
            latitude: 35.0,
            longitude: 113.0,
            timezone: 8.0,
        };
        let different_date = FfiCatalog {
            catalog: SolarCatalog {
                samples: vec![sample(2001, 6, 22, 12, 0.0)],
                grid: SkyGrid::default(),
            },
            year: 2001,
            latitude: 35.0,
            longitude: 113.0,
            timezone: 8.0,
        };
        assert_eq!(original.catalog.samples.len(), different_date.catalog.samples.len());
        assert_ne!(super::super::catalog_fingerprint(&original),
            super::super::catalog_fingerprint(&different_date));
        let fixture = events_stub();
        let candidates = super::super::FfiCandidates {
            columns: flare_core::CandidateColumns::default(),
            retained: true,
            detector_count: 1,
            time_count: 1,
            time_step_minutes: 1.0,
            catalog_fingerprint: super::super::catalog_fingerprint(&original),
            adaptive: flare_pipeline::AdaptiveSamplingReport::default(),
            context: Arc::clone(&fixture.context),
        };
        let mut handle = ptr::null_mut();
        let status = super::super::flare_build_event_store(
            &candidates as *const super::super::FfiCandidates as *const c_void,
            &different_date as *const FfiCatalog as *const c_void,
            0.266,
            &mut handle,
        );
        assert_ne!(status, 0);
        assert!(handle.is_null());
        let message = unsafe {
            std::ffi::CStr::from_ptr(super::super::flare_last_error())
                .to_string_lossy()
                .into_owned()
        };
        assert!(message.contains("catalog content differs"), "{message}");
    }

    #[test]
    fn lspec_and_veiling_read_their_documented_fill_columns() {
        let mut events = events_stub();
        events.store.events.fill_ratio_u16[0] = 16_384;
        events.store.events.geom[0] = EventGeomMeta::new(
            10.0, 5.0, 1.0, 0.001, 0.75, 0.0, 1, 0);
        let catalog = catalog_stub();
        let mut driver = DetectorAccumulator::default();
        accumulate_event(&mut driver, &events, &catalog, 0, 0, true);
        let expected_lspec = 100.0 * std::f64::consts::PI
            / solar_disk_solid_angle(SOLAR_DIAMETER_DEGREES) * 0.75;
        assert!((driver.max_lspec - expected_lspec).abs() / expected_lspec < 1.0e-12);
        let fill = dequantize_fill_ratio(16_384);
        let expected_irradiance = 1200.0 / 120_000.0
            * 100.0 * std::f64::consts::PI * fill;
        assert!(
            (driver.irradiance - expected_irradiance).abs() < 1.0e-12,
            "{} vs {expected_irradiance}", driver.irradiance,
        );
        assert!(driver.lv40 > 0.0);
    }

    fn run_export_v2(
        include_inactive: u32,
    ) -> (Vec<FlareGroupMinuteRowV2>, u64) {
        let events = events_stub();
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        let options = FlareGroupMinuteOptionsV1 {
            include_inactive,
            ..FlareGroupMinuteOptionsV1::default()
        };
        let config = build_config(
            &detector_group, 4, read_groups(groups.as_ptr(), 2).expect("groups"),
            &options, 2001).expect("config");
        let mut emitter = EmitterV2::new(None, ptr::null_mut());
        stream_group_minutes_v2(&events, &catalog, &config, &mut emitter, None)
            .expect("stream v2");
        let mut rows = Vec::new();
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV2,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV2>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut emitter = EmitterV2::new(Some(collect), &mut rows as *mut _ as *mut c_void);
        stream_group_minutes_v2(&events, &catalog, &config, &mut emitter, None)
            .expect("stream v2 callback");
        (rows, emitter.rows)
    }

    #[test]
    fn catalog_coverage_abi_streams_actual_minutes() {
        let catalog = catalog_stub();
        let mut count = 0_usize;
        assert_eq!(flare_catalog_coverage_abi(), 1);
        assert_eq!(flare_catalog_coverage_row_v1_size(),
            std::mem::size_of::<FlareCatalogCoverageRowV1>());
        assert_eq!(flare_catalog_coverage_v1(
            &catalog as *const FfiCatalog as *const c_void,
            2, 1.0, ptr::null_mut(), 0, &mut count), 0);
        assert_eq!(count, 3);
        let mut rows = vec![FlareCatalogCoverageRowV1::default(); count];
        assert_eq!(flare_catalog_coverage_v1(
            &catalog as *const FfiCatalog as *const c_void,
            2, 1.0, rows.as_mut_ptr(), rows.len(), &mut count), 0);
        assert!(rows.iter().all(|row| row.time_basis == 2));
        assert!(rows.iter().all(|row| (row.covered_minutes - 1.0).abs() < 1.0e-9));
        assert_eq!(rows.iter().map(|row| row.catalog_time_index).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(rows[1].hour, 12);
        assert_eq!(rows[1].minute, 1);
    }

    #[test]
    fn rough_only_minute_is_unsupported_not_computed_zero() {
        let mut events = events_stub();
        events.store = EventStore::new(EventColumns::default(), 4, 3, 1.0)
            .expect("empty specular store");
        let rough = flare_core::RoughMomentStore::from_records(4, 1, &[
            flare_core::RoughMomentRecord {
                detector: 0,
                time: 0,
                moments: [1.0, 2.0, 3.0, 4.0],
                irradiance: 5.0,
                holladay: 6.0,
            },
        ]).expect("rough store");
        Arc::get_mut(&mut events.context).expect("unique context").rough = Some(rough);
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        let options = FlareGroupMinuteOptionsV1::default();
        let config = build_config(
            &detector_group, 4, read_groups(groups.as_ptr(), 2).expect("groups"),
            &options, 2001).expect("config");
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV2,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV2>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut rows: Vec<FlareGroupMinuteRowV2> = Vec::new();
        let mut emitter = EmitterV2::new(Some(collect), &mut rows as *mut _ as *mut c_void);
        stream_group_minutes_v2(&events, &catalog, &config, &mut emitter, None)
            .expect("rough-only export");
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row.coverage_status, 3);
        assert_eq!(row.rough_coverage, 2);
        assert_eq!(row.active_detectors, 0);
        assert_eq!(row.event_count, 0);
        assert!(row.mean_lv_cie40_cdm2.is_nan());
        assert!(row.max_b_cdm2.is_nan());
        assert!((row.covered_minutes - 1.0).abs() < 1.0e-9);
    }

    #[test]
    fn minute_v2_row_export_preserves_v1_shape_and_complete_status() {
        let (rows, count) = run_export_v2(1);
        assert_eq!(count, 6, "three minutes x two groups");
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|row| row.coverage_status == 0));
        assert!(rows.iter().all(|row| row.rough_coverage == 0));
        let covered: Vec<f64> = rows.iter().map(|row| row.covered_minutes).collect();
        assert!(rows.iter().all(|row| (row.covered_minutes - 1.0).abs() < 1.0e-9), "{covered:?}");
        assert!(rows.iter().all(|row| row.available_detectors == 2));
        let (v1_rows, v1_count) = run_export(1);
        assert_eq!(v1_count, 6);
        assert_eq!(v1_rows.len(), 6);
    }

    #[test]
    fn minute_v2_mean_is_not_the_sum_of_instantaneous_peaks() {
        let mut events = events_stub();
        let mut columns = EventColumns::default();
        for _ in 0..2 {
            columns.push_with_standard(
                0, 0, 0, 2, true, 5_000.0, 5.0, 1.0, STANDARD_FLAG_CN_NATIONAL);
        }
        events.store = EventStore::new(columns, 1, 2, 0.5).expect("subminute store");
        let catalog = FfiCatalog {
            catalog: SolarCatalog {
                samples: vec![
                    sample(2001, 6, 21, 12, 0.0),
                    sample(2001, 6, 21, 12, 0.5),
                ],
                grid: SkyGrid::default(),
            },
            year: 2001,
            latitude: 35.0,
            longitude: 113.0,
            timezone: 8.0,
        };
        let detector_group = [0_u32];
        let groups = [info(0, 1)];
        let options = FlareGroupMinuteOptionsV1::default();
        let config = build_config(
            &detector_group, 1, read_groups(groups.as_ptr(), 1).expect("groups"),
            &options, 2001).expect("config");
        let mut rows = Vec::new();
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV2,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV2>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut emitter = EmitterV2::new(Some(collect), &mut rows as *mut _ as *mut c_void);
        stream_group_minutes_v2(&events, &catalog, &config, &mut emitter, None)
            .expect("subminute v2");
        assert_eq!(rows.len(), 1);
        let row: FlareGroupMinuteRowV2 = rows[0];
        assert!((row.mean_lv_cie40_cdm2 * 2.0 - row.max_lv_cie40_cdm2).abs() < 1.0e-6);
        assert_eq!(row.covered_minutes, 1.0);
        assert_eq!(row.raw_s4_exceeded_minutes, 0.5);
        assert_eq!(row.event_count, 2);
    }

    #[test]
    fn inactive_rows_keep_the_daylight_denominator_and_nan_theta() {
        let (rows, _) = run_export(1);
        assert_eq!(rows.len(), 6, "three minutes x two groups");
        let quiet = rows.iter().find(|row| {
            row.minute == 2 && row.group_id == 0
        }).expect("quiet group 0");
        assert_eq!(quiet.available_detectors, 2);
        assert_eq!(quiet.active_detectors, 0);
        assert_eq!(quiet.event_count, 0);
        assert!(quiet.min_theta_view_deg.is_nan());
        assert!(quiet.solar_altitude_deg > 0.0);
    }

    #[test]
    fn group_map_is_validated_against_the_declared_counts() {
        let groups = [info(0, 3), info(1, 1)];
        let error = build_config(
            &[0, 0, 1, 1], 4,
            read_groups(groups.as_ptr(), 2).expect("groups"),
            &FlareGroupMinuteOptionsV1::default(), 2001,
        ).expect_err("mismatch must fail");
        assert!(error.contains("declares 3"));
    }

    #[test]
    fn abi_entry_point_streams_rows_and_reports_the_count() {
        let events = events_stub();
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV1,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV1>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut rows: Vec<FlareGroupMinuteRowV1> = Vec::new();
        let mut out_rows = 0_u64;
        let status = flare_group_minutes_v1(
            (&events) as *const FfiEvents as *const c_void,
            (&catalog) as *const FfiCatalog as *const c_void,
            detector_group.as_ptr(),
            4,
            groups.as_ptr(),
            2,
            ptr::null(),
            Some(collect),
            (&mut rows) as *mut Vec<FlareGroupMinuteRowV1> as *mut c_void,
            &mut out_rows,
        );
        assert_eq!(status, 0);
        assert_eq!(out_rows, 4);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.struct_size == 216));
    }

    #[test]
    fn abi_v2_entry_point_streams_rows_and_reports_the_count() {
        assert_eq!(flare_group_minutes_v2_abi(), 2);
        assert_eq!(flare_group_minute_row_v2_size(),
            std::mem::size_of::<FlareGroupMinuteRowV2>());
        let events = events_stub();
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        unsafe extern "C" fn collect(
            batch: *const FlareGroupMinuteRowV2,
            count: u32,
            user: *mut c_void,
        ) -> i32 {
            let rows = &mut *(user as *mut Vec<FlareGroupMinuteRowV2>);
            rows.extend_from_slice(std::slice::from_raw_parts(batch, count as usize));
            0
        }
        let mut rows: Vec<FlareGroupMinuteRowV2> = Vec::new();
        let mut out_rows = 0_u64;
        let status = flare_group_minutes_v2(
            (&events) as *const FfiEvents as *const c_void,
            (&catalog) as *const FfiCatalog as *const c_void,
            detector_group.as_ptr(),
            4,
            groups.as_ptr(),
            2,
            ptr::null(),
            Some(collect),
            (&mut rows) as *mut Vec<FlareGroupMinuteRowV2> as *mut c_void,
            &mut out_rows,
        );
        assert_eq!(status, 0);
        assert_eq!(out_rows, 4);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row|
            row.struct_size as usize == std::mem::size_of::<FlareGroupMinuteRowV2>()));
    }

    #[test]
    fn at_key_uses_true_solar_clock() {
        let noon = sample(2001, 6, 21, 12, 0.0);
        let key = MinuteKey::from_sample_at(&noon, 113.0, 8.0)
            .expect("AT key");
        let at = flare_core::true_solar_hour_of(
            2001, 6, 21, 12.0, 113.0, 8.0).expect("AT");
        assert_eq!(key.minute_of_day, (at * 60.0).floor() as u16);
        assert_ne!(key.minute_of_day, 720, "AT must differ from local noon");

        // R3 T17: AT conversion carries the complete date, including the year,
        // rather than reusing the local-standard date with a wrapped time.
        let rollover = sample(2001, 1, 1, 0, 0.0);
        let key = MinuteKey::from_sample_at(&rollover, 113.0, 8.0)
            .expect("previous-year AT key");
        assert_eq!((key.year, key.month, key.day), (2000, 12, 31));
        assert_eq!(key.day_of_year, 366, "2000 was a leap year");
        let at = flare_core::true_solar_datetime_of_sample(&rollover, 113.0, 8.0)
            .expect("AT datetime");
        assert_eq!((at.year, at.month, at.day), (2000, 12, 31));
        assert_eq!(key.minute_of_day, (at.hour * 60.0).floor() as u16);
    }

    #[test]
    #[ignore = "explicit PR7 release-mode annual/export timing evidence"]
    fn annual_and_group_minute_v2_stream_timing() {
        const ROWS: usize = 1_000_000;
        let mut events = events_stub();
        let template = events.store.events.clone();
        let mut columns = EventColumns::default();
        for index in 0..ROWS {
            let source = index % template.len();
            let detector = (index / (3 * 16) % 4) as u32;
            let time = (index / 16 % 3) as u32;
            let sequence = (index % 16) as u32;
            columns.push_with_standard(
                detector,
                sequence,
                time,
                template.severity[source],
                template.rule_qualified[source] != 0,
                template.luminance[source],
                template.theta[source],
                f64::from(template.fill_ratio_u16[source]) / f64::from(u16::MAX),
                template.standard_flags[source],
            );
            columns.geom.push(template.geom[source]);
        }
        events.store = EventStore::new(columns, 4, 3, 1.0).expect("timing store");
        let catalog = catalog_stub();
        let detector_group = [0_u32, 0, 1, 1];
        let groups = [info(0, 2), info(1, 2)];
        let options = FlareGroupMinuteOptionsV1::default();
        let config = build_config(
            &detector_group,
            4,
            read_groups(groups.as_ptr(), 2).expect("groups"),
            &options,
            2001,
        )
        .expect("config");
        let mut annual_times = Vec::new();
        let mut export_times = Vec::new();
        for _ in 0..7 {
            let started = std::time::Instant::now();
            let annual = flare_core::annual_analysis_standard_strided(
                &events.store,
                &catalog.catalog,
                &detector_group,
                &[0, 0],
                1,
                true,
                1,
            )
            .expect("annual timing read");
            annual_times.push(started.elapsed().as_secs_f64());
            std::hint::black_box(&annual);

            let started = std::time::Instant::now();
            let mut emitter = EmitterV2::new(None, ptr::null_mut());
            stream_group_minutes_v2(&events, &catalog, &config, &mut emitter, None)
                .expect("v2 timing stream");
            export_times.push(started.elapsed().as_secs_f64());
            assert!(emitter.rows > 0);
        }
        fn median(mut values: Vec<f64>) -> f64 {
            values.sort_by(f64::total_cmp);
            values[values.len() / 2]
        }
        println!(
            "PR7_READ_EXPORT events={} detectors=4 catalog_minutes=3 annual_ms={:.3} group_minute_v2_ms={:.3}",
            ROWS,
            median(annual_times) * 1.0e3,
            median(export_times) * 1.0e3,
        );
    }

    #[test]
    fn calendar_mask_has_one_row_per_minute_and_24_term_days() {
        let catalog = catalog_stub();
        let mut count = 0_usize;
        assert_eq!(flare_calendar_daylight_mask_v1(
            (&catalog) as *const FfiCatalog as *const c_void,
            ptr::null_mut(), 0, &mut count), 0);
        assert_eq!(count, 365 * 1_440);
        let mut rows = vec![FlareCalendarMaskRowV1::default(); count];
        assert_eq!(flare_calendar_daylight_mask_v1(
            (&catalog) as *const FfiCatalog as *const c_void,
            rows.as_mut_ptr(), count, &mut count), 0);
        let daylight = rows.iter().filter(|row| row.is_daylight != 0).count();
        assert!(daylight > 0 && daylight < count);
        let term_days = rows.iter().filter(|row| row.is_cn24_term_day != 0).count();
        assert_eq!(term_days, 24 * 1_440);
        let midnight = rows.iter().find(|row| {
            row.day_of_year == 172 && row.minute_of_day == 0
        }).expect("midnight");
        assert_eq!(midnight.is_daylight, 0);
        assert!(!midnight.solar_altitude_deg.is_nan());
        for row in &rows {
            assert!(row.is_h_ge_10 == 0 || row.is_daylight == 1);
        }
    }
}
