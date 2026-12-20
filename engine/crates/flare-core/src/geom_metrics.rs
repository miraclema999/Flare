//! 1.7.3 native detector geometry metrics.
//!
//! Reads the per-event [`crate::store::EventGeomMeta`] side table and builds
//! one 100% geometric row per detector. The reader is only valid for a full
//! event store (`summary_only == false`); streaming results keep no geometry.

use std::collections::HashMap;

use crate::store::{EventGeomMeta, EventStore, DRIVER_TYPE};
use crate::{Error, Result, SolarCatalog};

/// Solar angular radius and the matching solid angle used by the FBA/S3
/// formulas. The fill stored in [`EventGeomMeta`] already uses the solve's
/// disk; this constant is the 0.266 deg reference the brief fixes. The legacy
/// identifier says DIAMETER, but the value is passed to `solar_disk_solid_angle`
/// as a radius; keep the identifier for API compatibility.
pub const SOLAR_DIAMETER_DEGREES: f64 = 0.266;

/// One detector's geometry aggregate. Float fields are NaN when the selected
/// stride leaves no event at that detector; counts and `max_n_panels` are 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DetectorGeomMetrics {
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
    pub s3_max_lspec_cdm2: f64,
    pub s3_noexempt_max_daily_min: f64,
    pub s3_noexempt_annual_hr: f64,
    pub s3_road_fail: u8,
    pub s3_noexempt_pass: u8,
}

/// Validate the shared stride / catalog / geometry preconditions.
fn validate_input(
    store: &EventStore,
    catalog: &SolarCatalog,
    target_types: &[u8],
    time_stride: u32,
) -> Result<()> {
    if time_stride == 0 {
        return Err(Error::invalid("time_stride", "must be at least 1"));
    }
    if !store.time_step_minutes.is_finite() || store.time_step_minutes <= 0.0 {
        return Err(Error::invalid(
            "time_step_minutes",
            "must be a finite positive number",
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
    if target_types.len() != store.detector_count as usize {
        return Err(Error::shape(
            "target_types",
            format!(
                "{} types for {} detectors",
                target_types.len(),
                store.detector_count
            ),
        ));
    }
    let count = store.events.len();
    if !store.events.geom.is_empty() && store.events.geom.len() != count {
        return Err(Error::shape(
            "events",
            format!(
                "geom has {} entries for {count} events",
                store.events.geom.len()
            ),
        ));
    }
    if count > 0 && store.events.geom.is_empty() {
        return Err(Error::invalid(
            "geometry_metrics",
            "the event store has no geometry side table; turn summary_only off and re-run",
        ));
    }
    Ok(())
}

/// Native 100% geometry summary for every detector.
///
/// `time_stride` keeps only catalog indices divisible by the stride and folds
/// durations with `effective_step = catalog_step * stride`, exactly like
/// [`crate::annual_analysis_standard_strided`].
pub fn detector_geometry_metrics(
    store: &EventStore,
    catalog: &SolarCatalog,
    target_types: &[u8],
    time_stride: u32,
) -> Result<Vec<DetectorGeomMetrics>> {
    validate_input(store, catalog, target_types, time_stride)?;
    let detector_count = store.detector_count as usize;
    let events = &store.events;
    let samples = &catalog.samples;
    let omega_sun = crate::disability_glare::solar_disk_solid_angle(
        SOLAR_DIAMETER_DEGREES,
    );
    let effective_step = store.time_step_minutes * f64::from(time_stride);

    let mut rows = vec![DetectorGeomMetrics::default(); detector_count];
    let mut finite_dist = vec![0_u64; detector_count];
    let mut finite_log = vec![0_u64; detector_count];
    let mut min_dist = vec![f64::INFINITY; detector_count];
    let mut min_view = vec![f64::INFINITY; detector_count];
    let mut min_elev = vec![f64::INFINITY; detector_count];
    let mut min_sun = vec![f64::INFINITY; detector_count];
    let mut sum_fill = vec![0.0_f64; detector_count];
    let mut sum_log = vec![0.0_f64; detector_count];
    let mut sum_elev = vec![0.0_f64; detector_count];

    // Main sweep: per-event aggregates plus the per-instant patch panel count.
    let mut cell: HashMap<u32, Vec<u32>> = HashMap::new();
    for time in (0..store.time_count).step_by(time_stride as usize) {
        let ids = store.events_at_time(time);
        if ids.is_empty() {
            continue;
        }
        cell.clear();
        for &id in ids {
            let id = id as usize;
            let detector = events.detector_index[id] as usize;
            let meta: EventGeomMeta = events.geom[id];
            let row = &mut rows[detector];
            row.event_count += 1;
            let bounce = meta.bounce_count();
            if bounce >= 2 {
                row.two_bounce_event_count += 1;
            }
            let elevation = f64::from(meta.theta_elev_deg);
            if elevation < 0.0 {
                row.neg_elev_event_count += 1;
            }
            let distance = f64::from(meta.first_hit_dist_m);
            if distance.is_finite() {
                finite_dist[detector] += 1;
                min_dist[detector] = min_dist[detector].min(distance);
            }
            let fill = f64::from(meta.fill_ratio);
            if fill.is_finite() {
                sum_fill[detector] += fill;
            }
            let omega = f64::from(meta.omega_patch_sr);
            if omega.is_finite() {
                finite_log[detector] += 1;
                sum_log[detector] += (omega.max(1.0e-12) / omega_sun).log10();
            }
            let theta_view = f64::from(events.theta[id]);
            min_view[detector] = min_view[detector].min(theta_view);
            if elevation.is_finite() {
                sum_elev[detector] += elevation;
                min_elev[detector] = min_elev[detector].min(elevation);
            }
            let theta_sun = f64::from(meta.theta_sun_deg);
            min_sun[detector] = min_sun[detector].min(theta_sun);
            let horizontal = f64::from(meta.horizontal_deg);
            if horizontal.abs() <= 30.0 {
                let lspec = f64::from(events.luminance[id])
                    * std::f64::consts::PI / omega_sun * fill;
                if lspec > row.s3_max_lspec_cdm2 {
                    row.s3_max_lspec_cdm2 = lspec;
                }
            }
            cell.entry(events.detector_index[id])
                .or_default()
                .push(meta.patch_group_id());
        }
        for (detector, groups) in cell.iter_mut() {
            groups.sort_unstable();
            groups.dedup();
            let slot = *detector as usize;
            rows[slot].max_n_panels = rows[slot].max_n_panels.max(groups.len() as u32);
        }
    }

    // S3 no-exempt: distinct instants per detector, in chronological order,
    // without any elevation or sun-mask filter.
    let mut selected: Vec<u32> =
        (0..store.time_count).step_by(time_stride as usize).collect();
    let mut chronological = true;
    let mut previous = f64::NEG_INFINITY;
    for &time in &selected {
        let hoy = samples[time as usize].hoy;
        if hoy < previous {
            chronological = false;
            break;
        }
        previous = hoy;
    }
    if !chronological {
        selected.sort_by(|first, second| {
            samples[*first as usize]
                .hoy
                .total_cmp(&samples[*second as usize].hoy)
                .then_with(|| first.cmp(second))
        });
    }
    let mut day_stamp = vec![i64::MIN; detector_count];
    let mut day_count = vec![0_u32; detector_count];
    let mut max_day_count = vec![0_u32; detector_count];
    let mut total_times = vec![0_u64; detector_count];
    let mut instant_stamp = vec![u32::MAX; detector_count];
    for time in selected {
        let ids = store.events_at_time(time);
        if ids.is_empty() {
            continue;
        }
        let day = (samples[time as usize].hoy / 24.0).floor() as i64;
        for &id in ids {
            let detector = events.detector_index[id as usize] as usize;
            if instant_stamp[detector] == time {
                continue;
            }
            instant_stamp[detector] = time;
            if day_stamp[detector] != day {
                if day_stamp[detector] != i64::MIN {
                    max_day_count[detector] = max_day_count[detector].max(day_count[detector]);
                }
                day_stamp[detector] = day;
                day_count[detector] = 0;
            }
            day_count[detector] += 1;
            total_times[detector] += 1;
        }
    }

    for detector in 0..detector_count {
        let count = rows[detector].event_count;
        let row = &mut rows[detector];
        if count == 0 {
            row.min_dist_m = f64::NAN;
            row.mean_f_fill = f64::NAN;
            row.mean_log10_omega_ratio = f64::NAN;
            row.min_theta_view_deg = f64::NAN;
            row.mean_theta_elev_deg = f64::NAN;
            row.min_theta_elev_deg = f64::NAN;
            row.min_theta_sun_deg = f64::NAN;
        } else {
            row.min_dist_m = if finite_dist[detector] > 0 {
                min_dist[detector]
            } else {
                f64::NAN
            };
            row.mean_f_fill = sum_fill[detector] / count as f64;
            row.mean_log10_omega_ratio = if finite_log[detector] > 0 {
                sum_log[detector] / finite_log[detector] as f64
            } else {
                f64::NAN
            };
            row.min_theta_view_deg = min_view[detector];
            row.mean_theta_elev_deg = sum_elev[detector] / count as f64;
            row.min_theta_elev_deg = min_elev[detector];
            row.min_theta_sun_deg = min_sun[detector];
        }
        if day_count[detector] > 0 {
            max_day_count[detector] = max_day_count[detector].max(day_count[detector]);
        }
        row.s3_noexempt_max_daily_min = f64::from(max_day_count[detector]) * effective_step;
        row.s3_noexempt_annual_hr =
            total_times[detector] as f64 * effective_step / 60.0;
        row.s3_noexempt_pass =
            u8::from(row.s3_noexempt_max_daily_min <= 30.0
                && row.s3_noexempt_annual_hr <= 30.0);
        row.s3_road_fail =
            u8::from(target_types[detector] == DRIVER_TYPE
                && row.s3_max_lspec_cdm2 > 30_000.0);
    }
    Ok(rows)
}
