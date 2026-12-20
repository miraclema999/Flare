//! Per-minute window-standard series for the upgraded Minute Plot.
//!
//! Read-time only: these functions never touch the solve path. They project
//! the already accepted EventStore / standard flags into one row per relevant
//! catalog minute for a single detector:
//! - S1 Window: qualified continuous segments; code 2 marks a segment >30 min.
//! - S2 Window: time channel + luminance channel combined into 1/2/3/4.
//! - S3 Window: qualified events after the 10 deg direct-sun mask; code 2 marks
//!   a calendar day whose cumulative qualified duration > 30 min.
//! - S4 Window: per-minute veiling luminance / irradiance, with an optional
//!   direct-sun exemption applied by the caller (FFI has the scene handle).

use std::collections::BTreeMap;

use crate::disability_glare::{
    dequantize_fill_ratio, veil_luminance_model, DisabilityParams,
    DISABILITY_MODEL_HOLLADAY, MAX_GLARE_ANGLE_DEGREES,
};
use crate::solar::{catalog_coverage_interval, hoy_microseconds, CoverageInterval, SolarCatalog};
use crate::store::{
    EventStore, RoughMomentStore, STANDARD_CN_NATIONAL, STANDARD_CN_SHANGHAI,
    STANDARD_DE_LAI, STANDARD_FLAG_CN_NATIONAL,
    STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, STANDARD_FLAG_DE_LAI,
    STANDARD_FLAG_SUN_MASK_10, WINDOW_CONTINUOUS_MINUTES,
};
use crate::{Error, Result};

const MICROSECONDS_PER_MINUTE: f64 = 60_000_000.0;
const MICROSECONDS_PER_DAY: i64 = 86_400_000_000;

pub const MINUTE_FLAG_QUALIFIED: u32 = 1;
pub const MINUTE_FLAG_TIME_OVER30: u32 = 2;
pub const MINUTE_FLAG_LUMINANCE_FAIL: u32 = 4;
pub const MINUTE_FLAG_DAY_OVER30: u32 = 8;
pub const MINUTE_FLAG_ANNUAL_OVER30H: u32 = 16;
pub const MINUTE_FLAG_RAW_EXCEEDED: u32 = 32;
pub const MINUTE_FLAG_EXEMPTED: u32 = 64;

/// One per-minute row for a window standard. `value` is the per-minute S4
/// veiling luminance for standard 4 and 0 for S1-S3.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MinuteStandardRow {
    pub time: u32,
    pub code: u32,
    pub flags: u32,
    pub value: f64,
}

/// Per-minute raw S4 values for one detector before direct-sun exemption.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MinuteS4Row {
    pub time: u32,
    pub veiling: f64,
    pub irradiance: f64,
    pub raw_exceeded: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct SimpleUnion {
    first: i64,
    last: i64,
    total: i64,
    has: bool,
}

impl SimpleUnion {
    fn push(&mut self, start: i64, end: i64) {
        if end <= start {
            return;
        }
        if !self.has {
            self.has = true;
            self.first = start;
            self.last = end;
            self.total = end - start;
        } else if start <= self.last {
            if end > self.last {
                self.total += end - self.last;
                self.last = end;
            }
        } else {
            self.total += end - start;
            self.last = end;
        }
    }

    fn minutes(&self) -> f64 {
        self.total as f64 / MICROSECONDS_PER_MINUTE
    }
}

fn catalog_order(store: &EventStore, catalog: &SolarCatalog) -> Result<Vec<u32>> {
    let mut order: Vec<u32> = (0..store.time_count).collect();
    let mut ascending = true;
    let mut previous = i64::MIN;
    for time in 0..store.time_count {
        let start = hoy_microseconds(catalog.samples[time as usize].hoy)?;
        if start < previous {
            ascending = false;
            break;
        }
        previous = start;
    }
    if !ascending {
        let mut keyed: Vec<(i64, u32)> = order
            .iter()
            .map(|&time| (hoy_microseconds(catalog.samples[time as usize].hoy).unwrap_or(i64::MAX), time))
            .collect();
        keyed.sort_unstable();
        order = keyed.into_iter().map(|(_, time)| time).collect();
    }
    Ok(order)
}

fn coverage_spans(
    store: &EventStore,
    catalog: &SolarCatalog,
    order: &[u32],
) -> Result<Vec<(i64, i64)>> {
    let step = (store.time_step_minutes * MICROSECONDS_PER_MINUTE).round() as i64;
    let mut spans = vec![(0_i64, 0_i64); store.time_count as usize];
    for position in 0..order.len() {
        let interval: CoverageInterval =
            catalog_coverage_interval(catalog, order, position, 1, step)?;
        let time = order[position] as usize;
        spans[time] = (interval.start_microseconds, interval.end_microseconds);
    }
    Ok(spans)
}

fn validate_window_detector(store: &EventStore, detector: u32) -> Result<()> {
    if detector >= store.detector_count {
        return Err(Error::invalid(
            "detector",
            format!("detector {detector} is outside {} detectors", store.detector_count)
        ));
    }
    Ok(())
}

/// S1/S2/S3 window per-minute series for one detector.
pub fn window_minute_series(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector: u32,
    standard: u8,
) -> Result<Vec<MinuteStandardRow>> {
    validate_window_detector(store, detector)?;
    if !matches!(standard, STANDARD_CN_NATIONAL | STANDARD_CN_SHANGHAI | STANDARD_DE_LAI) {
        return Err(Error::invalid(
            "standard",
            format!("window minute series requires standard 1, 2 or 3, got {standard}"),
        ));
    }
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
    if !store.time_step_minutes.is_finite() || store.time_step_minutes <= 0.0 {
        return Err(Error::invalid("time_step_minutes", "must be positive"));
    }
    let order = catalog_order(store, catalog)?;
    let spans = coverage_spans(store, catalog, &order)?;
    let events = &store.events;
    let mut time_flags = vec![0_u8; store.time_count as usize];
    const BIT_GEOM: u8 = 1;
    const BIT_LUM: u8 = 2;
    const BIT_S3: u8 = 4;
    for &id in store.events_of_detector(detector) {
        let id = id as usize;
        let time = events.time_index[id] as usize;
        let flags = events.standard_flags.get(id).copied().unwrap_or(0);
        let mut bits = 0_u8;
        if standard == STANDARD_CN_NATIONAL || standard == STANDARD_CN_SHANGHAI {
            if flags & STANDARD_FLAG_CN_NATIONAL != 0 {
                bits |= BIT_GEOM;
            }
        }
        if standard == STANDARD_CN_SHANGHAI
            && flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED != 0
        {
            bits |= BIT_LUM;
        }
        if standard == STANDARD_DE_LAI
            && flags & STANDARD_FLAG_DE_LAI != 0
            && flags & STANDARD_FLAG_SUN_MASK_10 == 0
        {
            bits |= BIT_S3;
        }
        if bits != 0 && time < time_flags.len() {
            time_flags[time] |= bits;
        }
    }

    // S1/S2 time-channel continuous segments (per calendar day, clipped
    // coverage intervals). For S3, accumulate per-day interval unions.
    let mut time_over30 = vec![false; store.time_count as usize];
    if standard == STANDARD_CN_NATIONAL || standard == STANDARD_CN_SHANGHAI {
        let mut current: Option<(i64, i64, i64, Vec<u32>)> = None; // day, start, end, times
        for &time in &order {
            let t = time as usize;
            if time_flags[t] & BIT_GEOM == 0 {
                continue;
            }
            let (start, end) = spans[t];
            if end <= start {
                continue;
            }
            let day = start.div_euclid(MICROSECONDS_PER_DAY);
            let close = match &current {
                Some((cur_day, _, cur_end, _)) => day != *cur_day || start > *cur_end,
                None => false,
            };
            if close {
                if let Some((_, seg_start, seg_end, times)) = current.take() {
                    let duration =
                        (seg_end - seg_start) as f64 / MICROSECONDS_PER_MINUTE;
                    if duration > WINDOW_CONTINUOUS_MINUTES {
                        for t in times {
                            time_over30[t as usize] = true;
                        }
                    }
                }
            }
            match &mut current {
                Some((_, _, cur_end, times)) => {
                    if end > *cur_end {
                        *cur_end = end;
                    }
                    times.push(time);
                }
                None => {
                    current = Some((day, start, end, vec![time]));
                }
            }
        }
        if let Some((_, seg_start, seg_end, times)) = current {
            let duration = (seg_end - seg_start) as f64 / MICROSECONDS_PER_MINUTE;
            if duration > WINDOW_CONTINUOUS_MINUTES {
                for t in times {
                    time_over30[t as usize] = true;
                }
            }
        }
    }

    let mut annual_over30h = false;
    let mut day_unions: BTreeMap<i64, SimpleUnion> = BTreeMap::new();
    if standard == STANDARD_DE_LAI {
        for &time in &order {
            let t = time as usize;
            if time_flags[t] & BIT_S3 == 0 {
                continue;
            }
            let (start, end) = spans[t];
            if end <= start {
                continue;
            }
            let day = start.div_euclid(MICROSECONDS_PER_DAY);
            day_unions.entry(day).or_default().push(start, end);
        }
        let annual_minutes: f64 = day_unions.values().map(SimpleUnion::minutes).sum();
        annual_over30h = annual_minutes / 60.0 > 30.0;
    }

    let mut rows = Vec::new();
    for time in 0..store.time_count {
        let t = time as usize;
        let bits = time_flags[t];
        if bits == 0 {
            continue;
        }
        let mut code = 0_u32;
        let mut flags = 0_u32;
        match standard {
            STANDARD_CN_NATIONAL => {
                if bits & BIT_GEOM != 0 {
                    flags |= MINUTE_FLAG_QUALIFIED;
                    if time_over30[t] {
                        code = 2;
                        flags |= MINUTE_FLAG_TIME_OVER30;
                    } else {
                        code = 1;
                    }
                }
            }
            STANDARD_CN_SHANGHAI => {
                let geom = bits & BIT_GEOM != 0;
                let lum = bits & BIT_LUM != 0;
                if geom {
                    flags |= MINUTE_FLAG_QUALIFIED;
                }
                if time_over30[t] {
                    flags |= MINUTE_FLAG_TIME_OVER30;
                }
                if lum {
                    flags |= MINUTE_FLAG_LUMINANCE_FAIL;
                }
                if geom && time_over30[t] && lum {
                    code = 4;
                } else if geom && time_over30[t] {
                    code = 2;
                } else if lum {
                    code = 3;
                } else if geom {
                    code = 1;
                }
            }
            STANDARD_DE_LAI => {
                if bits & BIT_S3 != 0 {
                    flags |= MINUTE_FLAG_QUALIFIED;
                    let (start, _) = spans[t];
                    let day = start.div_euclid(MICROSECONDS_PER_DAY);
                    let day_over = day_unions
                        .get(&day)
                        .map(|u| u.minutes() > WINDOW_CONTINUOUS_MINUTES)
                        .unwrap_or(false);
                    if day_over {
                        code = 2;
                        flags |= MINUTE_FLAG_DAY_OVER30;
                    } else {
                        code = 1;
                    }
                    if annual_over30h {
                        flags |= MINUTE_FLAG_ANNUAL_OVER30H;
                    }
                }
            }
            _ => {}
        }
        if code != 0 {
            rows.push(MinuteStandardRow { time, code, flags, value: 0.0 });
        }
    }
    Ok(rows)
}

/// Per-minute S4 raw values for one detector. The caller applies direct-sun
/// exemptions with the exact annual shadow trace; without exemptions each
/// `raw_exceeded` row is already the final exceeded state.
pub fn s4_minute_raw_series(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector: u32,
    params: &DisabilityParams,
    model: u32,
    rough: Option<&RoughMomentStore>,
) -> Result<Vec<MinuteS4Row>> {
    validate_window_detector(store, detector)?;
    params.validate()?;
    if !matches!(model, 0 | 1) {
        return Err(Error::invalid(
            "disability_model",
            format!("{model} is not supported (0 = CIE 146, 1 = Holladay)"),
        ));
    }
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
    let events = &store.events;
    let samples = &catalog.samples;
    let mut pairs: Vec<(u32, u32)> = store
        .events_of_detector(detector)
        .iter()
        .map(|&id| (events.time_index[id as usize], id))
        .collect();
    pairs.sort_unstable();
    let (rough_start, rough_end) = rough.map(|r| r.range(detector)).unwrap_or((0, 0));
    let has_rough = rough.is_some_and(|r| {
        rough_end > rough_start || !r.time_index.is_empty()
    });
    let rough = if has_rough {
        rough.unwrap()
    } else {
        // Keep a zero-length placeholder to keep indexing simple below.
        rough.unwrap_or(&EMPTY_ROUGH)
    };
    let mut rows = Vec::new();
    let mut spec = 0_usize;
    let mut rough_index = rough_start;
    loop {
        let spec_time = pairs.get(spec).map(|entry| entry.0);
        let rough_time = if has_rough && rough_index < rough_end {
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
        let mut veiling = 0.0_f64;
        let mut irradiance = 0.0_f64;
        let sample = &samples[time as usize];
        let irradiance_factor = if sample.illuminance > 0.0 {
            sample.dni_w_m2 / sample.illuminance
        } else {
            0.0
        };
        let mut had_any = false;
        while spec < pairs.len() && pairs[spec].0 == time {
            let id = pairs[spec].1 as usize;
            spec += 1;
            had_any = true;
            let fill = dequantize_fill_ratio(events.fill_ratio_u16[id]);
            if fill <= 0.0 {
                continue;
            }
            let scale = f64::from(events.luminance[id]) * std::f64::consts::PI;
            if irradiance_factor > 0.0 {
                irradiance += irradiance_factor * scale * fill;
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
                model, scale * fill * cosine, theta,
                params.age, params.pigmentation_p,
            );
        }
        if has_rough && rough_index < rough_end && rough.time_index[rough_index] == time {
            had_any = true;
            veiling += if model == DISABILITY_MODEL_HOLLADAY {
                rough.lv_holladay(rough_index)
            } else {
                rough.lv(rough_index, params.age, params.pigmentation_p)
            };
            irradiance += f64::from(rough.irradiance_w_m2[rough_index]);
            rough_index += 1;
        }
        if had_any {
            rows.push(MinuteS4Row {
                time,
                veiling,
                irradiance,
                raw_exceeded: veiling > params.lv_threshold,
            });
        }
    }
    Ok(rows)
}

// Empty placeholder only used when no rough store is present; its range is 0.
static EMPTY_ROUGH: RoughMomentStore = RoughMomentStore {
    num_detectors: 0,
    rough_face_count: 0,
    by_detector_offsets: Vec::new(),
    time_index: Vec::new(),
    m0: Vec::new(),
    m1: Vec::new(),
    m2: Vec::new(),
    m3: Vec::new(),
    irradiance_w_m2: Vec::new(),
    holladay: Vec::new(),
    peak_irradiance: Vec::new(),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solar::SolarSample;
    use crate::store::{
        EventColumns, STANDARD_CN_NATIONAL, STANDARD_CN_SHANGHAI, STANDARD_DE_LAI,
        STANDARD_FLAG_CN_NATIONAL, STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
        STANDARD_FLAG_DE_LAI, STANDARD_FLAG_SUN_MASK_10,
    };
    use crate::{SkyGrid, SolarCatalog};

    fn catalog(hours: &[f64]) -> SolarCatalog {
        let samples: Vec<SolarSample> = hours
            .iter()
            .enumerate()
            .map(|(index, &hour)| SolarSample {
                year: 2026,
                month: 1,
                day: 1,
                hour: hour.floor() as u32,
                minute: hour.fract() * 60.0,
                altitude_degrees: 30.0,
                azimuth_degrees: 180.0,
                direction: [0.0, 0.0, 1.0],
                illuminance: 100_000.0,
                dni_w_m2: 1_000.0,
                hoy: hour,
            })
            .collect();
        let grid = SkyGrid::build(&samples);
        SolarCatalog { samples, grid }
    }

    fn store_with_events(
        time_count: u32,
        events: Vec<(u32, u32, u8, u8)>,
    ) -> EventStore {
        let mut columns = EventColumns::default();
        for (detector, time, severity, flags) in events {
            columns.push(detector, 0, time, severity, true, 500.0, 20.0);
            let last = columns.standard_flags.len() - 1;
            columns.standard_flags[last] = flags;
        }
        EventStore::new(columns, 1, time_count, 1.0).unwrap()
    }

    #[test]
    fn s1_marks_only_segments_over_thirty_minutes() {
        let cat = catalog(&[10.0, 10.0 + 1.0 / 60.0, 10.0 + 2.0 / 60.0]);
        let store = store_with_events(
            3,
            vec![
                (0, 0, 1, STANDARD_FLAG_CN_NATIONAL),
                (0, 1, 1, STANDARD_FLAG_CN_NATIONAL),
            ],
        );
        let rows = window_minute_series(&store, &cat, 0, STANDARD_CN_NATIONAL)
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.code == 1));

        // 31 consecutive minutes on a fresh catalog exceed 30 min.
        let hours: Vec<f64> = (0..31)
            .map(|minute| 10.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog31 = catalog(&hours);
        let events: Vec<(u32, u32, u8, u8)> = (0..31)
            .map(|minute| (0, minute, 1, STANDARD_FLAG_CN_NATIONAL))
            .collect();
        let store31 = store_with_events(31, events);
        let rows = window_minute_series(&store31, &catalog31, 0, STANDARD_CN_NATIONAL)
            .unwrap();
        assert_eq!(rows.len(), 31);
        assert!(rows.iter().all(|row| row.code == 2));
        assert!(rows.iter().all(|row| row.flags & MINUTE_FLAG_TIME_OVER30 != 0));
    }

    #[test]
    fn s2_separates_luminance_from_time_channel() {
        let cat = catalog(&[10.0, 10.0 + 1.0 / 60.0]);
        let store = store_with_events(
            2,
            vec![
                (0, 0, 1, STANDARD_FLAG_CN_NATIONAL),
                (
                    0,
                    1,
                    1,
                    STANDARD_FLAG_CN_NATIONAL
                        | STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
                ),
            ],
        );
        let rows = window_minute_series(&store, &cat, 0, STANDARD_CN_SHANGHAI)
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].code, 1);
        assert_eq!(rows[1].code, 3);
        assert_eq!(
            rows[1].flags & MINUTE_FLAG_LUMINANCE_FAIL,
            MINUTE_FLAG_LUMINANCE_FAIL
        );
    }

    #[test]
    fn s4_minute_veiling_matches_the_disability_scan() {
        let cat = catalog(&[10.0]);
        let store = store_with_events(1, vec![(0, 0, 1, 0)]);
        let params = DisabilityParams::default();
        let rows = s4_minute_raw_series(&store, &cat, 0, &params, 0, None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        let scan = crate::disability_glare::disability_scan_model(
            &store, &cat, &params, 0, false,
        )
        .unwrap();
        assert!((rows[0].veiling - scan.detectors[0].max_lv).abs() < 1.0e-12);
        assert!(!rows[0].raw_exceeded);
    }

    #[test]
    fn s3_excludes_sun_mask_and_marks_day_over_thirty() {
        let cat = catalog(&[10.0]);
        let store = store_with_events(
            1,
            vec![(0, 0, 1, STANDARD_FLAG_DE_LAI | STANDARD_FLAG_SUN_MASK_10)],
        );
        let rows = window_minute_series(&store, &cat, 0, STANDARD_DE_LAI)
            .unwrap();
        assert!(rows.is_empty());

        let hours: Vec<f64> = (0..31)
            .map(|minute| 10.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog_many = catalog(&hours);
        let events: Vec<(u32, u32, u8, u8)> = (0..31)
            .map(|minute| (0, minute, 1, STANDARD_FLAG_DE_LAI))
            .collect();
        let store_many = store_with_events(31, events);
        let rows = window_minute_series(&store_many, &catalog_many, 0, STANDARD_DE_LAI)
            .unwrap();
        assert_eq!(rows.len(), 31);
        assert!(rows.iter().all(|row| row.code == 2));
        assert!(rows.iter().all(|row| row.flags & MINUTE_FLAG_DAY_OVER30 != 0));
    }
}
