//! CIE 146:2002 general disability glare and threshold increment (0.9.0).
//!
//! Everything here is pure math over the event store, so the same numbers feed
//! the C ABI (`flare_disability_glare`) and the unit tests:
//!
//! - equivalent veiling luminance `Lv` from a corneal illuminance and the angle
//!   between the glare source and the line of sight (CIE 146:2002, valid for
//!   0.1..100 degrees);
//! - threshold increment `TI` in percent (CIE 31 / EN 13201 two-slope form);
//! - the solar-disk fill ratio of a coplanar reflecting patch, which restores
//!   grid independence between a coarse board and its fine triangulation;
//! - a per-detector scan that sums the veiling luminance path by path (each
//!   path keeps its own angle, because `Lv` is strongly non-linear in theta)
//!   and the reflected irradiance as a plain sum.
//!
//! The reflectance of one stored event is recovered exactly from the event
//! luminance: the accepted event already stores `B = throughput * dni_lux / PI`,
//! so `throughput = B * PI / dni_lux` without a single extra byte. Only the
//! solar-disk fill ratio has to be stored per event (`fill_ratio_u16`).

use crate::solar::{catalog_coverage, CoverageInterval, SolarCatalog, MICROSECONDS_PER_DAY};
use crate::store::EventStore;
use crate::{Error, Result};

/// Default observer age in years (conservative international practice).
pub const DEFAULT_AGE: f64 = 60.0;
/// Default CIE 146 eye pigmentation factor (dark brown eyes).
pub const DEFAULT_PIGMENTATION: f64 = 0.5;
/// Default veiling-luminance threshold (cd/m^2).
pub const DEFAULT_LV_THRESHOLD: f64 = 500.0;
/// Background adaptation presets, cd/m^2, indexed by `adaptation_mode_`.
pub const ADAPTATION_URBAN_DAYTIME: f64 = 1000.0;
pub const ADAPTATION_ROADWAY: f64 = 5.0;
pub const ADAPTATION_TWILIGHT: f64 = 10.0;
/// Lower guard on the adaptation luminance (keeps TI finite).
pub const MIN_ADAPTATION_LUMINANCE: f64 = 0.05;
/// CIE 146:2002 domain: angles at or beyond this contribute nothing.
pub const MAX_GLARE_ANGLE_DEGREES: f64 = 100.0;
/// CIE 146:2002 lower clamp: a source straight ahead is treated as 0.1 deg.
pub const MIN_GLARE_ANGLE_DEGREES: f64 = 0.1;
/// 1.7.1 Holladay (1927) / Hassall (1991) domain and clamp.
pub const HOLLADAY_MIN_ANGLE_DEGREES: f64 = 1.5;
pub const HOLLADAY_MAX_ANGLE_DEGREES: f64 = 60.0;
/// Read-time disability-glare model codes.
pub const DISABILITY_MODEL_CIE146: u32 = 0;
pub const DISABILITY_MODEL_HOLLADAY: u32 = 1;
/// Quantisation scale of `EventColumns::fill_ratio_u16`.
pub const FILL_RATIO_SCALE: f64 = 65_535.0;
/// Distance guard for the solid-angle division.
pub const MIN_PATCH_DISTANCE: f64 = 1.0e-3;

/// Background adaptation luminance for a preset (`0` urban day, `1` roadway,
/// `2` twilight). A positive `override_lb` always wins.
pub fn adaptation_luminance(mode: u32, override_lb: f64) -> f64 {
    let preset = match mode {
        1 => ADAPTATION_ROADWAY,
        2 => ADAPTATION_TWILIGHT,
        _ => ADAPTATION_URBAN_DAYTIME,
    };
    let value = if override_lb > 0.0 { override_lb } else { preset };
    value.max(MIN_ADAPTATION_LUMINANCE)
}

/// CIE 146:2002 general disability glare equation: Lv / E_glare.
///
/// `theta_degrees` is clamped to [0.1, 100]; at or beyond 100 degrees the
/// source is outside the effective field and the veiling luminance is zero.
pub fn veil_per_lux(theta_degrees: f64, age: f64, pigmentation_p: f64) -> f64 {
    if !theta_degrees.is_finite() || theta_degrees >= MAX_GLARE_ANGLE_DEGREES {
        return 0.0;
    }
    let theta = theta_degrees.max(MIN_GLARE_ANGLE_DEGREES);
    let age = if age.is_finite() { age.clamp(1.0, 120.0) } else { DEFAULT_AGE };
    let p = if pigmentation_p.is_finite() {
        pigmentation_p.clamp(0.0, 1.2)
    } else {
        DEFAULT_PIGMENTATION
    };
    let ageing = 1.0 + (age / 62.5).powi(4);
    10.0 / theta.powi(3)
        + (5.0 / theta.powi(2) + 0.1 * p / theta) * ageing
        + 0.0025 * p
}

/// Equivalent veiling luminance (cd/m^2) of a source that puts
/// `illuminance_lux` on the cornea at `theta_degrees` from the line of sight.
pub fn veil_luminance(
    illuminance_lux: f64,
    theta_degrees: f64,
    age: f64,
    pigmentation_p: f64,
) -> f64 {
    if !illuminance_lux.is_finite() || illuminance_lux <= 0.0 {
        return 0.0;
    }
    illuminance_lux * veil_per_lux(theta_degrees, age, pigmentation_p)
}

/// Holladay (1927) / Hassall (1991) simplified veiling luminance:
/// `Lv = 10 * E / theta^2`, with theta clamped to [1.5, 60] degrees.
///
/// This is the Sydney DCP baseline. Age and pigmentation are ignored: the
/// formula has no ageing term, so the old inputs stay accepted but unused.
pub fn holladay_veil_luminance(illuminance_lux: f64, theta_degrees: f64) -> f64 {
    if !illuminance_lux.is_finite() || illuminance_lux <= 0.0 {
        return 0.0;
    }
    if !theta_degrees.is_finite() || theta_degrees > HOLLADAY_MAX_ANGLE_DEGREES {
        return 0.0;
    }
    let theta = theta_degrees.max(HOLLADAY_MIN_ANGLE_DEGREES);
    10.0 * illuminance_lux / (theta * theta)
}

/// Model-dispatched veiling luminance (1.7.1).
pub fn veil_luminance_model(
    model: u32,
    illuminance_lux: f64,
    theta_degrees: f64,
    age: f64,
    pigmentation_p: f64,
) -> f64 {
    if model == DISABILITY_MODEL_HOLLADAY {
        holladay_veil_luminance(illuminance_lux, theta_degrees)
    } else {
        veil_luminance(illuminance_lux, theta_degrees, age, pigmentation_p)
    }
}

/// CIE 31 / EN 13201 threshold increment in percent.
pub fn threshold_increment(veil: f64, adaptation_lb: f64) -> f64 {
    if !veil.is_finite() || veil <= 0.0 {
        return 0.0;
    }
    let lb = if adaptation_lb.is_finite() {
        adaptation_lb.max(MIN_ADAPTATION_LUMINANCE)
    } else {
        ADAPTATION_URBAN_DAYTIME
    };
    if lb <= 5.0 {
        65.0 * veil / lb.powf(0.8)
    } else {
        95.0 * veil / lb.powf(1.05)
    }
}

/// Solid angle of the solar disk for an angular radius in degrees.
pub fn solar_disk_solid_angle(radius_degrees: f64) -> f64 {
    let radius = radius_degrees.to_radians();
    std::f64::consts::PI * radius.sin().powi(2)
}

/// Fill ratio of the solar disk by a coplanar patch seen from a detector.
///
/// `omega = A * |n . d| / d^2` (clamped distance), `f = min(1, omega / Omega_sun)`.
/// A patch larger than the solar image keeps a full disk; a small one is
/// cropped proportionally, which is what makes a 900-face facade and a
/// 100-triangle board agree.
pub fn patch_fill_ratio(
    patch_area: f64,
    normal: [f64; 3],
    direction: [f64; 3],
    distance: f64,
    omega_sun: f64,
) -> f64 {
    if !(patch_area > 0.0) || !(omega_sun > 0.0) || !distance.is_finite() {
        return 0.0;
    }
    let distance = distance.max(MIN_PATCH_DISTANCE);
    let cosine = normal[0] * direction[0]
        + normal[1] * direction[1]
        + normal[2] * direction[2];
    let omega = patch_area * cosine.abs() / (distance * distance);
    if !omega.is_finite() || omega <= 0.0 {
        return 0.0;
    }
    (omega / omega_sun).min(1.0)
}

/// Fill ratio stored in two bytes: quantisation error < 1.6e-5.
pub fn quantize_fill_ratio(value: f64) -> u16 {
    let scaled = (value.clamp(0.0, 1.0) * FILL_RATIO_SCALE).round();
    if !scaled.is_finite() {
        return 0;
    }
    scaled as u16
}

pub fn dequantize_fill_ratio(value: u16) -> f64 {
    f64::from(value) / FILL_RATIO_SCALE
}

/// Everything the CIE 146 query needs; the age, pigmentation, threshold and
/// adaptation luminance are read-time parameters, so dragging a slider never
/// re-traces the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisabilityParams {
    pub age: f64,
    pub pigmentation_p: f64,
    pub lv_threshold: f64,
    pub adaptation_lb: f64,
    pub exempt_direct_sun: bool,
}

impl Default for DisabilityParams {
    fn default() -> Self {
        Self {
            age: DEFAULT_AGE,
            pigmentation_p: DEFAULT_PIGMENTATION,
            lv_threshold: DEFAULT_LV_THRESHOLD,
            adaptation_lb: ADAPTATION_URBAN_DAYTIME,
            exempt_direct_sun: false,
        }
    }
}

impl DisabilityParams {
    pub fn validate(&self) -> Result<()> {
        for (name, value) in [
            ("age", self.age),
            ("pigmentation_p", self.pigmentation_p),
            ("lv_threshold", self.lv_threshold),
            ("adaptation_lb", self.adaptation_lb),
        ] {
            if !value.is_finite() {
                return Err(Error::invalid(name, "must be a finite number"));
            }
        }
        if !(1.0..=120.0).contains(&self.age) {
            return Err(Error::invalid("age", "must be within [1, 120]"));
        }
        if !(0.0..=1.2).contains(&self.pigmentation_p) {
            return Err(Error::invalid("pigmentation_p", "must be within [0, 1.2]"));
        }
        if !(self.lv_threshold > 0.0) {
            return Err(Error::invalid("lv_threshold", "must be positive"));
        }
        if !(self.adaptation_lb > 0.0) {
            return Err(Error::invalid("adaptation_lb", "must be positive"));
        }
        Ok(())
    }
}

/// Per-detector CIE 146 figures; absent entries are explicit zeros.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DetectorDisability {
    pub max_lv: f64,
    pub max_ti: f64,
    pub peak_irradiance: f64,
    /// Specular-only projected irradiance when receiver_cosine is available.
    pub peak_projected_irradiance: f64,
    pub exceeded_minutes: f64,
    pub exceeded_pct: f64,
    pub exempted_minutes: f64,
    /// Annual over-threshold minutes before exemptions; `raw = net + exempt`.
    pub raw_exceeded_minutes: f64,
    /// 1.10.0: largest daily net over-threshold minutes after exemptions.
    pub max_daily_exceeded_minutes: f64,
    /// Largest daily raw over-threshold minutes before exemptions.
    pub max_daily_raw_exceeded_minutes: f64,
    /// Largest daily direct-sun-exempted minutes.
    pub max_daily_exempted_minutes: f64,
}

/// One (detector, instant) whose reflected veiling luminance exceeds the
/// threshold. Only produced when exemptions are requested.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exceedance {
    pub detector: u32,
    pub time: u32,
    pub veiling: f64,
}

/// A shadow ray the host must trace: detector looking at the sun through the
/// reflecting scene. `veiling` is the reflection-only Lv, kept for reporting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowCandidate {
    pub detector: u32,
    pub time: u32,
    pub veiling: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisabilityScan {
    pub detectors: Vec<DetectorDisability>,
    /// Sorted by (detector, time); empty unless exemptions were requested.
    pub exceedances: Vec<Exceedance>,
    pub catalog_minutes: f64,
    /// Shared clipped coverage used by the optical scan and exemption fold.
    pub coverage: Vec<Option<CoverageInterval>>,
}

/// Sum the veiling luminance path by path and the irradiance as a plain sum.
///
/// Each event contributes `E_s = B * PI * f * cos(theta)` and
/// `I_s = dni_w_m2 * (B * PI / dni_lux) * f`; the first is turned into
/// `Lv_s` with its own angle and then added, never averaged.
pub fn disability_scan(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    collect_exceedances: bool,
) -> Result<DisabilityScan> {
    disability_scan_model(
        store, catalog, params, DISABILITY_MODEL_CIE146, collect_exceedances)
}

/// Model-aware variant (1.7.1): CIE 146:2002 or Holladay/Hassall.
pub fn disability_scan_model(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    model: u32,
    collect_exceedances: bool,
) -> Result<DisabilityScan> {
    disability_scan_model_strided(
        store, catalog, params, model, collect_exceedances, 1)
}

/// 1.7.3: model-aware specular scan with a catalog time stride.
///
/// Only events at catalog indices divisible by `time_stride` contribute; the
/// repetition count uses `catalog_step * stride`, so a 1-minute catalog read
/// with stride 5 matches a native 5-minute catalog.
pub fn disability_scan_model_strided(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    model: u32,
    collect_exceedances: bool,
    time_stride: u32,
) -> Result<DisabilityScan> {
    if time_stride == 0 {
        return Err(Error::invalid("time_stride", "must be at least 1"));
    }
    if model != DISABILITY_MODEL_CIE146 && model != DISABILITY_MODEL_HOLLADAY {
        return Err(Error::invalid(
            "disability_model",
            format!("{model} is not a supported model code (0 = CIE, 1 = Holladay)"),
        ));
    }
    params.validate()?;
    if catalog.samples.len() < store.time_count as usize {
        return Err(Error::shape(
            "catalog",
            format!(
                "{} samples for {} event times",
                catalog.samples.len(),
                store.time_count
            ),
        ));
    }
    let step = store.time_step_minutes * f64::from(time_stride);
    if !step.is_finite() || step <= 0.0 {
        return Err(Error::invalid("time_step_minutes", "must be positive"));
    }
    let step_microseconds = (step * 60_000_000.0).round() as i64;
    let (coverage, catalog_minutes) = catalog_coverage(
        catalog, store.time_count, time_stride, step_microseconds)?;
    let coverage = &coverage;
    let detector_count = store.detector_count as usize;
    let time_count = store.time_count as usize;
    let events = &store.events;
    let samples = &catalog.samples;
    // The scan is memory bound on the by-time lookup, so it scales with the
    // core count; 16 shards keep the host responsive on a 24-core machine.
    // Shards are aligned to calendar-day starts so the per-day maximum never
    // splits one day across two threads.
    let mut day_starts: Vec<u32> = Vec::new();
    let mut previous_day = i64::MIN;
    for time in 0..time_count {
        let day = (samples[time].hoy / 24.0).floor() as i64;
        if day != previous_day {
            day_starts.push(time as u32);
            previous_day = day;
        }
    }
    let day_count = day_starts.len();
    let threads = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(16)
        .min(day_count.max(1))
        .max(1);
    let day_shard = (day_count + threads - 1) / threads.max(1);
    let age = params.age;
    let p = params.pigmentation_p;
    let threshold = params.lv_threshold;

    // Shard the catalog timeline instead of the detectors: the by-time index is
    // contiguous, so the sweep is a plain forward pass over the events with no
    // sort and no per-detector pairing. Each shard keeps dense per-detector
    // accumulators for the (detector, instant) sums and folds them into its own
    // per-detector maxima; the shards merge afterwards.
    struct Shard {
        rows: Vec<DetectorDisability>,
        exceeded: Vec<i64>,
        max_daily: Vec<i64>,
        exceedances: Vec<Exceedance>,
    }
    let shards: Vec<Shard> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|slot| {
                let first_day = (slot * day_shard).min(day_count);
                let last_day = ((slot + 1) * day_shard).min(day_count);
                let start = day_starts.get(first_day).copied()
                    .unwrap_or(time_count as u32) as usize;
                let end = day_starts.get(last_day).copied()
                    .unwrap_or(time_count as u32) as usize;
                scope.spawn(move || {
                    let mut rows = vec![DetectorDisability::default(); detector_count];
                    let mut exceeded = vec![0_i64; detector_count];
                    let mut day_stamp = vec![i64::MIN; detector_count];
                    let mut day_exceeded = vec![0_i64; detector_count];
                    let mut max_daily = vec![0_i64; detector_count];
                    let mut exceedances = Vec::new();
                    let mut lv_sum = vec![0.0_f64; detector_count];
                    let mut irr_sum = vec![0.0_f64; detector_count];
                    let mut projected_sum = vec![0.0_f64; detector_count];
                    let mut stamp = vec![u32::MAX; detector_count];
                    let mut touched: Vec<u32> = Vec::new();
                    for time in start..end {
                        if time % time_stride as usize != 0 {
                            continue;
                        }
                        let coverage_us = coverage[time].map_or(0, |interval| {
                            interval.end_microseconds - interval.start_microseconds
                        });
                        touched.clear();
                        // One division per instant instead of one per path.
                        let irradiance_factor = if samples[time].illuminance > 0.0 {
                            samples[time].dni_w_m2 / samples[time].illuminance
                        } else {
                            0.0
                        };
                        let day = (samples[time].hoy / 24.0).floor() as i64;
                        for &id in store.events_at_time(time as u32) {
                            let id = id as usize;
                            let detector = events.detector_index[id] as usize;
                            let fill = dequantize_fill_ratio(events.fill_ratio_u16[id]);
                            if fill <= 0.0 {
                                continue;
                            }
                            if stamp[detector] != time as u32 {
                                stamp[detector] = time as u32;
                                lv_sum[detector] = 0.0;
                                irr_sum[detector] = 0.0;
                                projected_sum[detector] = 0.0;
                                touched.push(detector as u32);
                            }
                            let luminance = f64::from(events.luminance[id]);
                            let scale = luminance * std::f64::consts::PI;
                            if irradiance_factor > 0.0 {
                                let contribution = irradiance_factor * scale * fill;
                                irr_sum[detector] += contribution;
                                projected_sum[detector] += contribution
                                    * f64::from(events.receiver_cosine.get(id).copied().unwrap_or(0.0));
                            }
                            let theta = f64::from(events.theta[id]);
                            if !(theta < MAX_GLARE_ANGLE_DEGREES) {
                                continue;
                            }
                            let cosine = theta.to_radians().cos();
                            if cosine <= 0.0 {
                                continue;
                            }
                            let corneal = scale * fill * cosine;
                            lv_sum[detector] += veil_luminance_model(
                                model, corneal, theta, age, p);
                        }
                        for &detector in &touched {
                            let detector = detector as usize;
                            let veiling = lv_sum[detector];
                            let irradiance = irr_sum[detector];
                            let row = &mut rows[detector];
                            if veiling > row.max_lv {
                                row.max_lv = veiling;
                            }
                            if irradiance > row.peak_irradiance {
                                row.peak_irradiance = irradiance;
                            }
                            if projected_sum[detector] > row.peak_projected_irradiance {
                                row.peak_projected_irradiance = projected_sum[detector];
                            }
                            if veiling > threshold {
                                exceeded[detector] += coverage_us;
                                if day_stamp[detector] != day {
                                    day_stamp[detector] = day;
                                    day_exceeded[detector] = 0;
                                }
                                day_exceeded[detector] += coverage_us;
                                if day_exceeded[detector] > max_daily[detector] {
                                    max_daily[detector] = day_exceeded[detector];
                                }
                                if collect_exceedances {
                                    exceedances.push(Exceedance {
                                        detector: detector as u32,
                                        time: time as u32,
                                        veiling,
                                    });
                                }
                            }
                        }
                    }
                    Shard {
                        rows,
                        exceeded,
                        max_daily,
                        exceedances,
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("disability shard"))
            .collect()
    });

    let mut detectors = vec![DetectorDisability::default(); detector_count];
    let mut exceedances = Vec::new();
    for shard in shards {
        for (detector, row) in shard.rows.into_iter().enumerate() {
            let merged = &mut detectors[detector];
            if row.max_lv > merged.max_lv {
                merged.max_lv = row.max_lv;
            }
            if row.peak_irradiance > merged.peak_irradiance {
                merged.peak_irradiance = row.peak_irradiance;
            }
            if row.peak_projected_irradiance > merged.peak_projected_irradiance {
                merged.peak_projected_irradiance = row.peak_projected_irradiance;
            }
            let count = shard.exceeded[detector];
            merged.exceeded_minutes += count as f64 / 60_000_000.0;
            let daily = shard.max_daily[detector] as f64 / 60_000_000.0;
            if daily > merged.max_daily_exceeded_minutes {
                merged.max_daily_exceeded_minutes = daily;
            }
        }
        exceedances.extend(shard.exceedances);
    }
    for row in &mut detectors {
        row.max_ti = threshold_increment(row.max_lv, params.adaptation_lb);
        row.raw_exceeded_minutes = row.exceeded_minutes;
        row.max_daily_raw_exceeded_minutes = row.max_daily_exceeded_minutes;
        row.exceeded_pct = if catalog_minutes > 0.0 {
            100.0 * row.exceeded_minutes / catalog_minutes
        } else {
            0.0
        };
    }
    if collect_exceedances {
        exceedances.sort_unstable_by_key(|entry| (entry.detector, entry.time));
    }
    Ok(DisabilityScan {
        detectors,
        exceedances,
        catalog_minutes,
        coverage: coverage.clone(),
    })
}

/// CIE 146 scan over the specular events plus the 1.0.0 rough moments.
///
/// Both streams are keyed by `(detector, instant)`; the merge is a per-detector
/// two-pointer walk (the rough CSR is already time-ordered, the event stream is
/// sorted once per detector). With no rough store this is exactly
/// [`disability_scan`] — the 0.9.0 fast path, 0 ULP.
pub fn disability_scan_with_rough(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    rough: Option<&crate::store::RoughMomentStore>,
    collect_exceedances: bool,
) -> Result<DisabilityScan> {
    disability_scan_with_rough_model(
        store, catalog, params, rough, DISABILITY_MODEL_CIE146, collect_exceedances)
}

/// Model-aware specular + rough scan (1.7.1).
pub fn disability_scan_with_rough_model(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    rough: Option<&crate::store::RoughMomentStore>,
    model: u32,
    collect_exceedances: bool,
) -> Result<DisabilityScan> {
    disability_scan_with_rough_model_strided(
        store, catalog, params, rough, model, collect_exceedances, 1)
}

/// 1.7.3: specular + rough scan with a catalog time stride.
pub fn disability_scan_with_rough_model_strided(
    store: &EventStore,
    catalog: &SolarCatalog,
    params: &DisabilityParams,
    rough: Option<&crate::store::RoughMomentStore>,
    model: u32,
    collect_exceedances: bool,
    time_stride: u32,
) -> Result<DisabilityScan> {
    if time_stride == 0 {
        return Err(Error::invalid("time_stride", "must be at least 1"));
    }
    if model != DISABILITY_MODEL_CIE146 && model != DISABILITY_MODEL_HOLLADAY {
        return Err(Error::invalid(
            "disability_model",
            format!("{model} is not a supported model code (0 = CIE, 1 = Holladay)"),
        ));
    }
    // A chunk-local store can hold zero moments rows while still carrying a
    // non-zero per-detector irradiance peak (the sparse Lv filter drops every
    // row of a dim chunk). Treating that as "no rough track" would silently
    // drop the peak, so the peak array decides too.
    let rough = match rough {
        Some(store)
            if !store.is_empty()
                || store.peak_irradiance.iter().any(|value| *value > 0.0) =>
        {
            store
        }
        _ => {
            return disability_scan_model_strided(
                store, catalog, params, model, collect_exceedances, time_stride)
        }
    };
    params.validate()?;
    if catalog.samples.len() < store.time_count as usize {
        return Err(Error::shape(
            "catalog",
            format!(
                "{} samples for {} event times",
                catalog.samples.len(),
                store.time_count
            ),
        ));
    }
    let step = store.time_step_minutes * f64::from(time_stride);
    if !step.is_finite() || step <= 0.0 {
        return Err(Error::invalid("time_step_minutes", "must be positive"));
    }
    let step_microseconds = (step * 60_000_000.0).round() as i64;
    let (coverage, catalog_minutes) = catalog_coverage(
        catalog, store.time_count, time_stride, step_microseconds)?;
    let coverage = &coverage;
    let detector_count = store.detector_count as usize;
    let events = &store.events;
    let samples = &catalog.samples;
    let age = params.age;
    let p = params.pigmentation_p;
    let threshold = params.lv_threshold;
    let threads = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(16)
        .min(detector_count.max(1));
    let shard = (detector_count + threads - 1) / threads.max(1);
    let shards: Vec<(Vec<DetectorDisability>, Vec<Exceedance>)> =
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|slot| {
                    let start = (slot * shard).min(detector_count);
                    let end = ((slot + 1) * shard).min(detector_count);
                    scope.spawn(move || {
                        let mut rows = Vec::with_capacity(end.saturating_sub(start));
                        let mut exceedances = Vec::new();
                        for detector in start..end {
                            let ids = store.events_of_detector(detector as u32);
                            let mut pairs: Vec<(u32, u32)> = ids
                                .iter()
                                .map(|id| (events.time_index[*id as usize], *id))
                                .collect();
                            pairs.sort_unstable();
                            let (rough_start, rough_end) =
                                rough.range(detector as u32);
                            let mut spec = 0_usize;
                            let mut rough_index = rough_start;
                            let mut row = DetectorDisability::default();
                            let mut exceeded = 0_i64;
                            let mut day_stamp = i64::MIN;
                            let mut day_exceeded = 0_i64;
                            let mut max_day_exceeded = 0_i64;
                            loop {
                                let spec_time = if spec < pairs.len() {
                                    Some(pairs[spec].0)
                                } else {
                                    None
                                };
                                let rough_time = if rough_index < rough_end {
                                    Some(rough.time_index[rough_index])
                                } else {
                                    None
                                };
                                let time = match (spec_time, rough_time) {
                                    (None, None) => break,
                                    (Some(value), None) => value,
                                    (None, Some(value)) => value,
                                    (Some(a), Some(b)) => a.min(b),
                                };
                                if time % time_stride != 0 {
                                    while spec < pairs.len() && pairs[spec].0 == time {
                                        spec += 1;
                                    }
                                    while rough_index < rough_end
                                        && rough.time_index[rough_index] == time
                                    {
                                        rough_index += 1;
                                    }
                                    continue;
                                }
                                let coverage_us = coverage[time as usize].map_or(0, |interval| {
                                    interval.end_microseconds - interval.start_microseconds
                                });
                                let mut veiling = 0.0_f64;
                                let mut irradiance = 0.0_f64;
                                let mut projected = 0.0_f64;
                                while spec < pairs.len() && pairs[spec].0 == time {
                                    let id = pairs[spec].1 as usize;
                                    spec += 1;
                                    let sample = &samples[time as usize];
                                    let fill =
                                        dequantize_fill_ratio(events.fill_ratio_u16[id]);
                                    if fill <= 0.0 {
                                        continue;
                                    }
                                    let luminance = f64::from(events.luminance[id]);
                                    let scale = luminance * std::f64::consts::PI;
                                    if sample.illuminance > 0.0 {
                                        let contribution = sample.dni_w_m2
                                            * (scale / sample.illuminance) * fill;
                                        irradiance += contribution;
                                        projected += contribution
                                            * f64::from(events.receiver_cosine.get(id).copied().unwrap_or(0.0));
                                    }
                                    let theta = f64::from(events.theta[id]);
                                    if !(theta < MAX_GLARE_ANGLE_DEGREES) {
                                        continue;
                                    }
                                    let cosine = theta.to_radians().cos();
                                    if cosine <= 0.0 {
                                        continue;
                                    }
                                    veiling += veil_luminance_model(
                                        model, scale * fill * cosine, theta, age, p);
                                }
                                if rough_index < rough_end
                                    && rough.time_index[rough_index] == time
                                {
                                    veiling += if model == DISABILITY_MODEL_HOLLADAY {
                                        rough.lv_holladay(rough_index)
                                    } else {
                                        rough.lv(rough_index, age, p)
                                    };
                                    irradiance +=
                                        f64::from(rough.irradiance_w_m2[rough_index]);
                                    rough_index += 1;
                                }
                                if veiling > row.max_lv {
                                    row.max_lv = veiling;
                                }
                                if irradiance > row.peak_irradiance {
                                    row.peak_irradiance = irradiance;
                                }
                                if projected > row.peak_projected_irradiance {
                                    row.peak_projected_irradiance = projected;
                                }
                                if veiling > threshold {
                                    exceeded += coverage_us;
                                    let day =
                                        (samples[time as usize].hoy / 24.0).floor() as i64;
                                    if day_stamp != day {
                                        day_stamp = day;
                                        day_exceeded = 0;
                                    }
                                    day_exceeded += coverage_us;
                                    if day_exceeded > max_day_exceeded {
                                        max_day_exceeded = day_exceeded;
                                    }
                                    if collect_exceedances {
                                        exceedances.push(Exceedance {
                                            detector: detector as u32,
                                            time,
                                            veiling,
                                        });
                                    }
                                }
                            }
                            // 1.0.1: the sparse store only keeps rows with
                            // Lv >= min_lv; Pass C records the exact
                            // per-detector rough irradiance peak separately.
                            if let Some(peak) = rough.peak_irradiance.get(detector) {
                                if f64::from(*peak) > row.peak_irradiance {
                                    row.peak_irradiance = f64::from(*peak);
                                }
                            }
                            row.max_ti =
                                threshold_increment(row.max_lv, params.adaptation_lb);
                            row.exceeded_minutes = exceeded as f64 / 60_000_000.0;
                            row.max_daily_exceeded_minutes =
                                max_day_exceeded as f64 / 60_000_000.0;
                            row.exceeded_pct = if catalog_minutes > 0.0 {
                                100.0 * row.exceeded_minutes / catalog_minutes
                            } else {
                                0.0
                            };
                            row.raw_exceeded_minutes = row.exceeded_minutes;
                            row.max_daily_raw_exceeded_minutes =
                                row.max_daily_exceeded_minutes;
                            rows.push(row);
                        }
                        (rows, exceedances)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("disability shard"))
                .collect()
        });
    let mut detectors = Vec::with_capacity(detector_count);
    let mut exceedances = Vec::new();
    for (mut rows, mut found) in shards {
        detectors.append(&mut rows);
        exceedances.append(&mut found);
    }
    if collect_exceedances {
        exceedances.sort_unstable_by_key(|entry| (entry.detector, entry.time));
    }
    Ok(DisabilityScan {
        detectors,
        exceedances,
        catalog_minutes,
        coverage: coverage.clone(),
    })
}

/// Keep only the instants where the unblocked sun would out-glare the
/// reflection, i.e. the cases the direct-sun exemption can actually change.
///
/// `eyes` is one unit gaze vector per detector; the sun direction and the
/// illuminance come from the catalog sample at the exceedance instant.
pub fn shadow_candidates(
    scan: &DisabilityScan,
    catalog: &SolarCatalog,
    eyes: &[[f64; 3]],
    params: &DisabilityParams,
) -> Vec<ShadowCandidate> {
    shadow_candidates_model(scan, catalog, eyes, params, DISABILITY_MODEL_CIE146)
}

/// Model-aware sun-dominance pruning (1.7.1).
pub fn shadow_candidates_model(
    scan: &DisabilityScan,
    catalog: &SolarCatalog,
    eyes: &[[f64; 3]],
    params: &DisabilityParams,
    model: u32,
) -> Vec<ShadowCandidate> {
    if !params.exempt_direct_sun {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for entry in &scan.exceedances {
        let detector = entry.detector as usize;
        let Some(eye) = eyes.get(detector).and_then(|value| unit(*value)) else {
            continue;
        };
        let Some(sample) = catalog.samples.get(entry.time as usize) else {
            continue;
        };
        let cosine = dot(eye, sample.direction).clamp(-1.0, 1.0);
        if cosine <= 0.0 {
            continue;
        }
        let theta = cosine.acos().to_degrees();
        if theta >= MAX_GLARE_ANGLE_DEGREES {
            continue;
        }
        let sun_veil = veil_luminance_model(
            model, sample.illuminance * cosine, theta,
            params.age, params.pigmentation_p);
        // Pruning: a sun that cannot out-glare the reflection is never exempt.
        if sun_veil <= entry.veiling {
            continue;
        }
        candidates.push(ShadowCandidate {
            detector: entry.detector,
            time: entry.time,
            veiling: entry.veiling,
        });
    }
    candidates
}

/// Subtract the minutes whose direct sun is visible: those become exempted
/// instead of exceeded.
pub fn apply_exemptions(
    scan: &mut DisabilityScan,
    candidates: &[ShadowCandidate],
    sun_visible: &[bool],
    step_minutes: f64,
    catalog_minutes: f64,
) {
    debug_assert_eq!(candidates.len(), sun_visible.len());
    let has_coverage = !scan.coverage.is_empty();
    // Rebuild every receptor/day before applying visibility. A day whose raw
    // maximum is not the annual maximum still contributes its own net value.
    let mut daily = std::collections::HashMap::<(u32, i64), [f64; 2]>::new();
    if has_coverage {
        for entry in &scan.exceedances {
            if let Some(interval) = scan.coverage
                .get(entry.time as usize)
                .and_then(|value| *value)
            {
                let day = interval.start_microseconds.div_euclid(MICROSECONDS_PER_DAY);
                let row = daily.entry((entry.detector, day)).or_insert([0.0, 0.0]);
                row[0] += interval.minutes();
            }
        }
    }
    let mut annual_exempt = vec![0.0_f64; scan.detectors.len()];
    for (candidate, visible) in candidates.iter().zip(sun_visible.iter()) {
        if !*visible || candidate.detector as usize >= scan.detectors.len() {
            continue;
        }
        let interval = scan.coverage
            .get(candidate.time as usize)
            .and_then(|value| *value);
        let minutes = interval.map_or(step_minutes, |value| value.minutes());
        annual_exempt[candidate.detector as usize] += minutes;
        if let Some(interval) = interval {
            let day = interval.start_microseconds.div_euclid(MICROSECONDS_PER_DAY);
            if let Some(row) = daily.get_mut(&(candidate.detector, day)) {
                row[1] += minutes;
            }
        }
    }
    for (detector, row) in scan.detectors.iter_mut().enumerate() {
        let exempt = annual_exempt[detector];
        row.exceeded_minutes = (row.raw_exceeded_minutes - exempt).max(0.0);
        row.exempted_minutes = exempt;
        row.exceeded_pct = if catalog_minutes > 0.0 {
            100.0 * row.exceeded_minutes / catalog_minutes
        } else {
            0.0
        };
        if has_coverage {
            let mut max_raw = 0.0_f64;
            let mut max_net = 0.0_f64;
            let mut max_exempt = 0.0_f64;
            for ((entry_detector, _), values) in &daily {
                if *entry_detector == detector as u32 {
                    max_raw = max_raw.max(values[0]);
                    max_net = max_net.max((values[0] - values[1]).max(0.0));
                    max_exempt = max_exempt.max(values[1]);
                }
            }
            row.max_daily_raw_exceeded_minutes = max_raw;
            row.max_daily_exceeded_minutes = max_net;
            row.max_daily_exempted_minutes = max_exempt;
        }
    }
}

pub fn dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

pub fn unit(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solar::{SkyGrid, SolarSample};
    use crate::store::{EventColumns, WINDOW_TYPE};

    /// 09_01 §1.2 / §3.2: the CIE 146:2002 reference table (values are Lv at
    /// E = 1 lux, six decimals, tolerance 1e-5).
    #[test]
    fn cie_146_reference_table_matches() {
        let table: [(f64, f64, [f64; 5]); 4] = [
            (20.0, 0.5, [15.104203, 0.293452, 0.030036, 0.008918, 0.003542]),
            (20.0, 1.0, [15.155977, 0.304807, 0.034655, 0.011852, 0.005634]),
            (60.0, 0.5, [19.340450, 0.469613, 0.051474, 0.014977, 0.005406]),
            (60.0, 1.0, [19.434167, 0.489356, 0.058889, 0.019309, 0.008197]),
        ];
        let thetas = [1.0_f64, 5.0, 15.0, 30.0, 60.0];
        for (age, p, expected) in table {
            for (slot, theta) in thetas.iter().enumerate() {
                let got = veil_luminance(1.0, *theta, age, p);
                assert!(
                    (got - expected[slot]).abs() < 1.0e-5,
                    "age {age} p {p} theta {theta}: {got} vs {}",
                    expected[slot]
                );
            }
        }
    }

    #[test]
    fn cie_146_boundaries_are_finite_and_zero_beyond_the_domain() {
        // theta = 0 clamps to 0.1 instead of dividing by zero. 1.8.0 G180-05
        // also pins the 0.0314 deg case (the 4B det 707 source): it must be
        // bit-identical to the 0.1 deg clamp, not 30x brighter.
        let zero = veil_luminance(1.0, 0.0, 60.0, 0.5);
        assert!(zero.is_finite() && zero > 0.0);
        assert_eq!(zero, veil_luminance(1.0, 0.1, 60.0, 0.5));
        assert_eq!(zero, veil_luminance(1.0, 0.0314, 60.0, 0.5));
        // 105 degrees is outside the effective field.
        assert_eq!(veil_luminance(1.0, 105.0, 60.0, 0.5), 0.0);
        assert_eq!(veil_luminance(1.0, 100.0, 60.0, 0.5), 0.0);
        // A dark cornea has no glare.
        assert_eq!(veil_luminance(0.0, 5.0, 60.0, 0.5), 0.0);
        assert_eq!(veil_luminance(f64::NAN, 5.0, 60.0, 0.5), 0.0);
    }

    /// 09_01 §4: the three TI presets at Lv = 500 cd/m^2.
    #[test]
    fn threshold_increment_matches_the_preset_table() {
        for (mode, expected) in [
            (0_u32, 33.6274_f64),
            (1, 8968.2428),
            (2, 4233.4420),
        ] {
            let lb = adaptation_luminance(mode, 0.0);
            let ti = threshold_increment(500.0, lb);
            assert!(
                (ti - expected).abs() < 1.0e-4,
                "mode {mode}: {ti} vs {expected}"
            );
        }
        // A positive override wins over the preset and the guard keeps TI finite.
        assert_eq!(adaptation_luminance(0, 20.0), 20.0);
        assert_eq!(adaptation_luminance(0, 0.0), ADAPTATION_URBAN_DAYTIME);
        assert_eq!(adaptation_luminance(0, 0.001), MIN_ADAPTATION_LUMINANCE);
        assert!(threshold_increment(500.0, 0.0).is_finite());
        assert_eq!(threshold_increment(0.0, 1000.0), 0.0);
    }

    #[test]
    fn solar_disk_solid_angle_matches_the_reference_value() {
        let omega = solar_disk_solid_angle(0.266);
        assert!(
            (omega - 6.7711862682e-5).abs() < 1.0e-9,
            "omega {omega}"
        );
    }

    /// 09_01 §2.2 step B: a patch bigger than the solar image keeps f = 1; a
    /// small or far patch is cropped proportionally.
    #[test]
    fn patch_fill_ratio_is_grid_independent_and_capped() {
        let omega_sun = solar_disk_solid_angle(0.266);
        let normal = [0.0, 1.0, 0.0];
        let direction = [0.0, 1.0, 0.0];
        // 10 m^2 at 500 m: omega < Omega_sun -> cropped.
        let far = patch_fill_ratio(10.0, normal, direction, 500.0, omega_sun);
        assert!(far < 1.0 && far > 0.0, "far {far}");
        // Same patch at 50 m: omega > Omega_sun -> full disk.
        let near = patch_fill_ratio(10.0, normal, direction, 50.0, omega_sun);
        assert_eq!(near, 1.0);
        // A triangle of the same board (1/100 area) contributes 1/100 of the
        // patch solid angle, so the connected patch is what must be summed.
        let hundredth = patch_fill_ratio(0.1, normal, direction, 500.0, omega_sun);
        assert!((hundredth * 100.0 - far).abs() < 1.0e-12);
        // Degenerate inputs stay zero.
        assert_eq!(patch_fill_ratio(0.0, normal, direction, 10.0, omega_sun), 0.0);
        assert_eq!(patch_fill_ratio(1.0, normal, direction, 10.0, 0.0), 0.0);
        // Quantisation keeps the fill inside 1.6e-5.
        for value in [0.0, 0.25, 0.5, 1.0] {
            let round = dequantize_fill_ratio(quantize_fill_ratio(value));
            assert!((round - value).abs() < 1.6e-5);
        }
    }

    fn catalog_for(hoys: &[f64], illuminance: f64) -> SolarCatalog {
        SolarCatalog {
            samples: hoys
                .iter()
                .map(|&hoy| SolarSample {
                    year: 2026,
                    month: 6,
                    day: 21,
                    hour: 12,
                    minute: 0.0,
                    altitude_degrees: 45.0,
                    azimuth_degrees: 90.0,
                    direction: [1.0, 0.0, 0.0],
                    illuminance,
                    dni_w_m2: 100_000.0 / 94.0,
                    hoy,
                })
                .collect(),
            grid: SkyGrid::default(),
        }
    }

    fn push(
        events: &mut EventColumns,
        detector: u32,
        time: u32,
        luminance: f32,
        theta: f32,
        fill: u16,
    ) {
        events.push(
            detector, 0, time, crate::store::SLIGHT, true, luminance, theta);
        let last = events.fill_ratio_u16.len() - 1;
        events.fill_ratio_u16[last] = fill;
    }

    #[test]
    fn two_paths_at_different_angles_add_their_own_veiling_luminance() {
        // Same instant, two paths with theta 5 and 15 degrees. Lv must be
        // Lv(E1, 5) + Lv(E2, 15), not Lv(E1 + E2, mean angle).
        let catalog = catalog_for(&[10.0], 100_000.0);
        let mut events = EventColumns::default();
        let b1 = 2_000.0_f32;
        let b2 = 1_000.0_f32;
        push(&mut events, 0, 0, b1, 5.0, 65_535);
        push(&mut events, 0, 0, b2, 15.0, 65_535);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let params = DisabilityParams::default();
        let scan = disability_scan(&store, &catalog, &params, false).expect("scan");
        // E_s = throughput * dni_lux * fill * cos(theta) = B * PI * cos(theta).
        let e1 = f64::from(b1) * std::f64::consts::PI
            * (5.0_f64).to_radians().cos();
        let e2 = f64::from(b2) * std::f64::consts::PI
            * (15.0_f64).to_radians().cos();
        let expected = veil_luminance(e1, 5.0, params.age, params.pigmentation_p)
            + veil_luminance(e2, 15.0, params.age, params.pigmentation_p);
        assert!(
            (scan.detectors[0].max_lv - expected).abs() < 1.0e-9,
            "{} vs {expected}",
            scan.detectors[0].max_lv
        );
        // Irradiance adds as the sum of both paths.
        let throughput = |b: f32| f64::from(b) * std::f64::consts::PI / 100_000.0;
        let expected_irradiance =
            catalog.samples[0].dni_w_m2 * (throughput(b1) + throughput(b2));
        assert!(
            (scan.detectors[0].peak_irradiance - expected_irradiance).abs() < 1.0e-9,
            "{} vs {expected_irradiance}",
            scan.detectors[0].peak_irradiance
        );
    }

    #[test]
    fn fill_ratio_scales_the_contribution_and_the_minutes() {
        let catalog = catalog_for(&[10.0, 11.0], 100_000.0);
        let mut events = EventColumns::default();
        // Full disk at instant 0, half disk at instant 1.
        push(&mut events, 0, 0, 5_000.0, 5.0, 65_535);
        push(&mut events, 0, 1, 5_000.0, 5.0, quantize_fill_ratio(0.5));
        let store = EventStore::new(events, 1, 2, 1.0).expect("store");
        let params = DisabilityParams::default();
        let scan = disability_scan(&store, &catalog, &params, false).expect("scan");
        let full = veil_luminance(
            5_000.0 * std::f64::consts::PI * (5.0_f64).to_radians().cos(),
            5.0, params.age, params.pigmentation_p);
        assert!((scan.detectors[0].max_lv - full).abs() < 1.0e-9);
        // A half-only scan must prove the optical scaling itself; the full-disk
        // instant above would otherwise mask a broken half-disk contribution.
        let mut half_events = EventColumns::default();
        push(&mut half_events, 0, 1, 5_000.0, 5.0, quantize_fill_ratio(0.5));
        let half_store = EventStore::new(half_events, 1, 2, 1.0).expect("half store");
        let half = disability_scan(&half_store, &catalog, &params, false).expect("half scan");
        let quantized_half = dequantize_fill_ratio(quantize_fill_ratio(0.5));
        assert!((half.detectors[0].max_lv - full * quantized_half).abs() < 1.0e-9);
        assert!((half.detectors[0].peak_irradiance
            - scan.detectors[0].peak_irradiance * quantized_half).abs() < 1.0e-9);
        // Both instants exceed 500 cd/m^2, so two minutes are counted.
        assert_eq!(scan.detectors[0].exceeded_minutes, 2.0);
        assert!((scan.detectors[0].exceeded_pct - 100.0).abs() < 1.0e-9);
        assert_eq!(scan.detectors[0].exempted_minutes, 0.0);
    }

    #[test]
    fn receiver_projection_is_separate_from_directional_irradiance() {
        let catalog = catalog_for(&[10.0], 100_000.0);
        let mut events = EventColumns::default();
        push(&mut events, 0, 0, 5_000.0, 5.0, u16::MAX);
        events.receiver_cosine.push(0.5);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let scan = disability_scan(&store, &catalog, &DisabilityParams::default(), false)
            .expect("scan");
        assert!(scan.detectors[0].peak_irradiance > 0.0);
        assert!((scan.detectors[0].peak_projected_irradiance
            - scan.detectors[0].peak_irradiance * 0.5).abs() < 1.0e-9);
    }

    #[test]
    fn shadow_candidates_prune_a_sun_that_cannot_out_glare() {
        // The sun sits 60 degrees off the gaze: E_sun = 1e5 * 0.5 = 5e4 lux,
        // Lv_sun = 5e4 * veil(60 deg) which is small; a strong reflection
        // (B = 50000) wins and must not spawn a shadow ray.
        let catalog = catalog_for(&[10.0], 100_000.0);
        let mut events = EventColumns::default();
        push(&mut events, 0, 0, 50_000.0, 5.0, 65_535);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let params = DisabilityParams {
            exempt_direct_sun: true,
            ..DisabilityParams::default()
        };
        let scan = disability_scan(&store, &catalog, &params, true).expect("scan");
        assert_eq!(scan.exceedances.len(), 1);
        let eye = [(60.0_f64).to_radians().cos(), (60.0_f64).to_radians().sin(), 0.0];
        let candidates = shadow_candidates(&scan, &catalog, &[eye], &params);
        assert!(candidates.is_empty(), "sun cannot dominate");
        // With the gaze on the sun the same reflection loses.
        let candidates = shadow_candidates(&scan, &catalog, &[[1.0, 0.0, 0.0]], &params);
        assert_eq!(candidates.len(), 1);
        // Exemptions off: no candidates at all.
        let off = DisabilityParams {
            exempt_direct_sun: false,
            ..DisabilityParams::default()
        };
        assert!(shadow_candidates(&scan, &catalog, &[[1.0, 0.0, 0.0]], &off).is_empty());
    }

    #[test]
    fn exemptions_move_minutes_from_exceeded_to_exempted() {
        let catalog = catalog_for(&[10.0, 11.0], 100_000.0);
        let mut events = EventColumns::default();
        push(&mut events, 0, 0, 50_000.0, 5.0, 65_535);
        push(&mut events, 0, 1, 50_000.0, 5.0, 65_535);
        let store = EventStore::new(events, 1, 2, 1.0).expect("store");
        let params = DisabilityParams {
            exempt_direct_sun: true,
            ..DisabilityParams::default()
        };
        let mut scan = disability_scan(&store, &catalog, &params, true).expect("scan");
        let candidates =
            shadow_candidates(&scan, &catalog, &[[1.0, 0.0, 0.0]], &params);
        assert_eq!(candidates.len(), 2);
        let minutes = scan.catalog_minutes;
        apply_exemptions(&mut scan, &candidates, &[true, false], 1.0, minutes);
        assert_eq!(scan.detectors[0].exceeded_minutes, 1.0);
        assert_eq!(scan.detectors[0].raw_exceeded_minutes, 2.0);
        assert_eq!(scan.detectors[0].exempted_minutes, 1.0);
        assert_eq!(scan.detectors[0].max_daily_raw_exceeded_minutes, 2.0);
        assert_eq!(scan.detectors[0].max_daily_exceeded_minutes, 1.0);
        assert_eq!(scan.detectors[0].max_daily_exempted_minutes, 1.0);
        assert!((scan.detectors[0].exceeded_pct - 50.0).abs() < 1.0e-9);
    }

    #[test]
    fn exemptions_recompute_daily_raw_net_and_exempt_independently() {
        let mut hoys: Vec<f64> = (0..20).map(|index| 10.0 + index as f64 / 60.0)
            .collect();
        hoys.extend((0..12).map(|index| 34.0 + index as f64 / 60.0));
        let catalog = catalog_for(&hoys, 100_000.0);
        let mut events = EventColumns::default();
        for time in 0..32_u32 {
            push(&mut events, 0, time, 50_000.0, 5.0, u16::MAX);
        }
        let store = EventStore::new(events, 1, 32, 1.0).expect("store");
        let params = DisabilityParams {
            exempt_direct_sun: true,
            ..DisabilityParams::default()
        };
        let mut scan = disability_scan(&store, &catalog, &params, true).expect("scan");
        let peak = scan.detectors[0].max_lv;
        let candidates = shadow_candidates(&scan, &catalog, &[[1.0, 0.0, 0.0]], &params);
        let visible: Vec<bool> = (0..32).map(|index| index < 20).collect();
        let minutes = scan.catalog_minutes;
        apply_exemptions(&mut scan, &candidates, &visible, 1.0, minutes);
        let row = scan.detectors[0];
        assert_eq!(row.raw_exceeded_minutes, 32.0);
        assert_eq!(row.exceeded_minutes, 12.0);
        assert_eq!(row.exempted_minutes, 20.0);
        assert_eq!(row.max_daily_raw_exceeded_minutes, 20.0);
        assert_eq!(row.max_daily_exceeded_minutes, 12.0);
        assert_eq!(row.max_daily_exempted_minutes, 20.0);
        assert_eq!(row.max_lv, peak, "exemptions never rewrite the optical peak");
    }

    #[test]
    fn invalid_parameters_are_rejected() {
        let catalog = catalog_for(&[10.0], 100_000.0);
        let store = EventStore::new(EventColumns::default(), 1, 1, 1.0).expect("store");
        for params in [
            DisabilityParams { age: 0.0, ..DisabilityParams::default() },
            DisabilityParams { pigmentation_p: 2.0, ..DisabilityParams::default() },
            DisabilityParams { lv_threshold: 0.0, ..DisabilityParams::default() },
            DisabilityParams { adaptation_lb: -1.0, ..DisabilityParams::default() },
        ] {
            assert!(disability_scan(&store, &catalog, &params, false).is_err());
        }
        assert!(disability_scan(&store, &catalog, &DisabilityParams::default(), false).is_ok());
        assert_eq!(
            DisabilityParams::default().age, DEFAULT_AGE);
        assert_eq!(WINDOW_TYPE, 0);
    }

    /// G171-03 (4): the Holladay formula is 10 E / theta^2 with the
    /// 1.5..60 degree domain.
    #[test]
    fn holladay_formula_and_domain_match_the_brief() {
        assert!((holladay_veil_luminance(100.0, 2.0) - 250.0).abs() < 1.0e-6);
        assert!((holladay_veil_luminance(100.0, 4.0) - 62.5).abs() < 1.0e-6);
        // theta below 1.5 clamps, above 60 contributes nothing.
        assert!((holladay_veil_luminance(100.0, 0.5)
            - holladay_veil_luminance(100.0, 1.5)).abs() < 1.0e-12);
        assert_eq!(holladay_veil_luminance(100.0, 61.0), 0.0);
        assert!((holladay_veil_luminance(100.0, 60.0) - 1000.0 / 3600.0).abs() < 1.0e-9);
        assert_eq!(holladay_veil_luminance(0.0, 10.0), 0.0);
    }

    #[test]
    fn holladay_ignores_age_and_pigmentation() {
        let young = veil_luminance_model(
            DISABILITY_MODEL_HOLLADAY, 100.0, 10.0, 20.0, 0.0);
        let old = veil_luminance_model(
            DISABILITY_MODEL_HOLLADAY, 100.0, 10.0, 80.0, 1.2);
        assert_eq!(young, old);
        assert!((young - 10.0).abs() < 1.0e-12);
        assert!(veil_luminance_model(
            DISABILITY_MODEL_CIE146, 100.0, 10.0, 80.0, 1.2)
            > veil_luminance_model(
                DISABILITY_MODEL_CIE146, 100.0, 10.0, 20.0, 0.0));
    }

    /// The new daily maximum splits runs at calendar-day boundaries and
    /// reports 2 min on day 0 vs 3 min in total.
    #[test]
    fn fractional_steps_use_clipped_minutes_not_tick_counts() {
        let hoys: Vec<f64> = (0..86).map(|index| 9.0 + index as f64 * 0.7 / 60.0)
            .collect();
        let catalog = catalog_for(&hoys, 100_000.0);
        let mut events = EventColumns::default();
        for time in 0..86_u32 {
            push(&mut events, 0, time, 5_000.0, 5.0, u16::MAX);
        }
        let store = EventStore::new(events, 1, 86, 0.7).expect("store");
        let scan = disability_scan(&store, &catalog, &DisabilityParams::default(), false)
            .expect("scan");
        assert!((scan.catalog_minutes - 60.0).abs() < 1.0e-9);
        assert!((scan.detectors[0].exceeded_minutes - 60.0).abs() < 1.0e-9);
        assert!((scan.detectors[0].max_daily_exceeded_minutes - 60.0).abs() < 1.0e-9);
        assert!((scan.detectors[0].exceeded_pct - 100.0).abs() < 1.0e-9);
    }

    #[test]
    fn max_daily_exceeded_minutes_uses_calendar_days() {
        let catalog = catalog_for(&[1.0, 1.0 + 1.0 / 60.0, 25.0], 100_000.0);
        let mut events = EventColumns::default();
        push(&mut events, 0, 0, 50_000.0, 5.0, 65_535);
        push(&mut events, 0, 1, 50_000.0, 5.0, 65_535);
        push(&mut events, 0, 2, 50_000.0, 5.0, 65_535);
        let store = EventStore::new(events, 1, 3, 1.0).expect("store");
        let scan = disability_scan(&store, &catalog, &DisabilityParams::default(), false)
            .expect("scan");
        assert_eq!(scan.detectors[0].exceeded_minutes, 3.0);
        assert_eq!(scan.detectors[0].max_daily_exceeded_minutes, 2.0);
    }
}
