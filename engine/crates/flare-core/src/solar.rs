//! Native solar catalog and sky-grid CSR (M2b).
//!
//! This is a line-by-line port of `SolarCatalog.generate` in `flare/core.py`
//! (same f64 formulas, same input order, same altitude filter). The catalog is
//! paired with a static 360 x 90 sky grid in CSR form: every cell lists the
//! time indices whose sun direction falls in it, so a culling stage can look
//! up the few instants that can possibly reflect instead of scanning the whole
//! catalog.
//!
//! The parity oracle stays the Python implementation: `scripts/parity_solar.py`
//! (run inside Rhino) compares every sample of the native catalog against
//! `SolarCatalog.generate` for the T0/T1 configurations, a leap year and a
//! southern-hemisphere site.

use crate::{Error, Result};

const AZIMUTH_CELLS: u32 = 360;
const ALTITUDE_CELLS: u32 = 90;

#[derive(Clone, Debug)]
pub struct SolarOptions {
    pub year: i32,
    pub latitude: f64,
    pub longitude: f64,
    pub timezone: f64,
    /// Month numbers in input order; empty means 1..=12.
    pub months: Vec<u32>,
    /// Day-of-month numbers in input order; empty means every valid day.
    pub days: Vec<u32>,
    /// Explicit (month, day) pairs in input order (1.7.1).
    ///
    /// When non-empty this replaces the months x days Cartesian product, so a
    /// standard can request its exact typical-day list (for example the 24
    /// solar terms of 2001) without generating every day of those months.
    /// `months` / `days` are then ignored; `hours` and the time step still
    /// apply.
    pub dates: Vec<(u32, u32)>,
    /// Local hours in input order; empty means 0..=23.
    pub hours: Vec<u32>,
    /// Minutes in input order; empty means a single sample at minute 0.
    pub minutes: Vec<f64>,
    pub min_altitude: f64,
    /// When set, replaces `minutes` with fixed ticks: step * i < 60.
    pub time_step_minutes: Option<f64>,
}

impl Default for SolarOptions {
    fn default() -> Self {
        Self {
            year: 2026,
            latitude: 32.0,
            longitude: 113.0,
            timezone: 8.0,
            months: Vec::new(),
            days: Vec::new(),
            dates: Vec::new(),
            hours: Vec::new(),
            minutes: Vec::new(),
            min_altitude: 0.0,
            time_step_minutes: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolarSample {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    /// Minute within the hour, possibly fractional.
    pub minute: f64,
    pub altitude_degrees: f64,
    pub azimuth_degrees: f64,
    pub direction: [f64; 3],
    pub illuminance: f64,
    /// Direct normal irradiance in W/m^2 (Littlefair 1988 efficacy inverse).
    pub dni_w_m2: f64,
    /// Ladybug fractional hour of year.
    pub hoy: f64,
}

#[derive(Clone, Debug, Default)]
pub struct SkyGrid {
    pub azimuth_cells: u32,
    pub altitude_cells: u32,
    /// Prefix offsets, one more entry than cells.
    pub cell_start: Vec<u32>,
    /// Time indices grouped by cell, ascending inside each cell.
    pub cell_times: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct SolarCatalog {
    pub samples: Vec<SolarSample>,
    pub grid: SkyGrid,
}

pub const MICROSECONDS_PER_HOUR: i64 = 3_600_000_000;
pub const MICROSECONDS_PER_DAY: i64 = 86_400_000_000;

/// Actual covered half-open interval for one selected catalog sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverageInterval {
    pub start_microseconds: i64,
    pub end_microseconds: i64,
}

impl CoverageInterval {
    pub fn minutes(self) -> f64 {
        (self.end_microseconds - self.start_microseconds) as f64 / 60_000_000.0
    }
}

pub fn hoy_microseconds(hoy: f64) -> Result<i64> {
    if !hoy.is_finite() {
        return Err(Error::invalid("hoy", "must be finite"));
    }
    Ok((hoy * 3_600_000_000.0).round() as i64)
}

/// Clip a nominal sample interval at the next selected sample and, when the
/// nominal interval is not already bounded by that next sample, at the local
/// hour/day restart. No coverage is invented across missing samples or tails.
///
/// A catalog generated on a phase-shifted grid (for example apparent solar
/// time stored with local-standard timestamps) is continuous across local
/// clock hours. Its next selected sample sits at `start + step`, so wall-clock
/// hour boundaries are not sampling restarts and must not open a gap there.
pub fn catalog_coverage_interval(
    catalog: &SolarCatalog,
    order: &[u32],
    position: usize,
    time_stride: u32,
    step_microseconds: i64,
) -> Result<CoverageInterval> {
    if time_stride == 0 {
        return Err(Error::invalid("time_stride", "must be at least 1"));
    }
    if step_microseconds <= 0 {
        return Err(Error::invalid("step_microseconds", "must be positive"));
    }
    let time = *order.get(position).ok_or_else(|| {
        Error::invalid("catalog_order", "coverage position is outside the order")
    })?;
    let sample = catalog.samples.get(time as usize).ok_or_else(|| {
        Error::invalid("time_index", format!("{time} is outside the catalog"))
    })?;
    let start = hoy_microseconds(sample.hoy)?;
    let next = order.get(position + time_stride as usize)
        .and_then(|next_time| catalog.samples.get(*next_time as usize))
        .map(|next_sample| hoy_microseconds(next_sample.hoy))
        .transpose()?;
    if let Some(next_start) = next {
        if next_start <= start {
            return Err(Error::invalid(
                "catalog",
                format!("duplicate or non-chronological sample at time {time}"),
            ));
        }
    }
    let hour_end = start
        .div_euclid(MICROSECONDS_PER_HOUR)
        .checked_add(1)
        .and_then(|value| value.checked_mul(MICROSECONDS_PER_HOUR))
        .ok_or_else(|| Error::invalid("catalog", "hour boundary overflows microseconds"))?;
    let nominal_end = start.checked_add(step_microseconds)
        .ok_or_else(|| Error::invalid("catalog", "sample interval overflows microseconds"))?;
    let continuous_to_next = next
        .is_some_and(|next_start| next_start <= nominal_end);
    let end = next.map_or(nominal_end, |next_start| nominal_end.min(next_start));
    let end = if continuous_to_next { end } else { end.min(hour_end) };
    if end <= start {
        return Err(Error::invalid(
            "catalog",
            format!("zero-length coverage at time {time}"),
        ));
    }
    Ok(CoverageInterval {
        start_microseconds: start,
        end_microseconds: end,
    })
}

/// Coverage for a naturally ordered store time axis, plus the total duration
/// including selected instants that have no event.
pub fn catalog_coverage(
    catalog: &SolarCatalog,
    time_count: u32,
    time_stride: u32,
    step_microseconds: i64,
) -> Result<(Vec<Option<CoverageInterval>>, f64)> {
    if time_count as usize > catalog.samples.len() {
        return Err(Error::shape("catalog", "fewer samples than store time slots"));
    }
    let order: Vec<u32> = (0..time_count).collect();
    let mut intervals = vec![None; time_count as usize];
    let mut total = 0.0;
    let mut position = 0_usize;
    while position < time_count as usize {
        let interval = catalog_coverage_interval(
            catalog, &order, position, time_stride, step_microseconds)?;
        total += interval.minutes();
        intervals[position] = Some(interval);
        position += time_stride as usize;
    }
    Ok((intervals, total))
}

fn finite(value: f64, name: &'static str) -> Result<f64> {
    if !value.is_finite() {
        return Err(Error::invalid(name, "expected a finite number"));
    }
    Ok(value)
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn day_of_year(year: i32, month: u32, day: u32) -> u32 {
    let mut total = day;
    for value in 1..month {
        total += days_in_month(year, value);
    }
    total
}

fn solar_declination(annual_day: u32, year: i32) -> f64 {
    let n0 = 79.6764 + 0.2422 * f64::from(year - 1985)
        - ((f64::from(year - 1985)) / 4.0).floor();
    let theta = 2.0 * std::f64::consts::PI * (f64::from(annual_day) - n0) / 365.2422;
    let delta = 0.3723
        + 23.2567 * theta.sin()
        + 0.1149 * (2.0 * theta).sin()
        - 0.1712 * (3.0 * theta).sin()
        - 0.758 * theta.cos()
        + 0.3656 * (2.0 * theta).cos()
        + 0.0201 * (3.0 * theta).cos();
    delta.to_radians()
}

fn equation_of_time(annual_day: u32) -> f64 {
    let tau = (360.0 * (f64::from(annual_day) - 1.0) / 365.0).to_radians();
    2.2918 * (0.0075 + 0.1868 * tau.cos() - 3.2077 * tau.sin()
        - 1.4615 * (2.0 * tau).cos() - 4.089 * (2.0 * tau).sin())
}

fn apparent_solar_time(local_standard_time: f64, longitude: f64,
                       standard_meridian: f64, equation_minutes: f64) -> f64 {
    local_standard_time + equation_minutes / 60.0
        + (longitude - standard_meridian) / 15.0
}

fn hour_angle(local_standard_time: f64, longitude: f64, standard_meridian: f64,
              equation_minutes: f64) -> f64 {
    let apparent = apparent_solar_time(
        local_standard_time, longitude, standard_meridian, equation_minutes);
    (15.0 * (apparent - 12.0)).to_radians()
}

/// True solar time (AT) of one catalog sample, in hours within [0, 24).
///
/// Shenzhen SJG 188-2025 section 4.3.11:
/// `AT = CST + e - (120 - lambda) / 15`, with `e` in hours. The catalog's
/// `position` already folds `e` and the longitude correction into the hour
/// angle, so this helper only exposes that same apparent solar time for
/// reporting. It does not alter the catalog or any existing sample field.
pub fn true_solar_hour_of(
    year: i32,
    month: u32,
    day: u32,
    local_hour: f64,
    longitude: f64,
    timezone: f64,
) -> Result<f64> {
    if !(1..=12).contains(&month) {
        return Err(Error::invalid("month", "must be within 1..=12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(Error::invalid("day", "day is outside the month"));
    }
    let local_hour = finite(local_hour, "local_hour")?;
    let longitude = finite(longitude, "longitude")?;
    let timezone = finite(timezone, "timezone")?;
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(Error::invalid("longitude", "must be within [-180, 180]"));
    }
    if !(-12.0..=14.0).contains(&timezone) {
        return Err(Error::invalid("timezone", "must be within [-12, 14]"));
    }
    let annual_day = day_of_year(year, month, day);
    let equation = equation_of_time(annual_day);
    let apparent = apparent_solar_time(
        local_hour, longitude, 15.0 * timezone, equation);
    Ok(apparent.rem_euclid(24.0))
}

/// True solar time (AT) of an existing catalog sample, in hours.
pub fn true_solar_hour_of_sample(
    sample: &SolarSample,
    longitude: f64,
    timezone: f64,
) -> Result<f64> {
    true_solar_hour_of(
        sample.year as i32,
        sample.month,
        sample.day,
        f64::from(sample.hour) + sample.minute / 60.0,
        longitude,
        timezone,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApparentDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: f64,
}

/// Full apparent-solar timestamp, including the date carry discarded by
/// `true_solar_hour_of` when it returns only an hour within [0, 24).
pub fn true_solar_datetime_of(
    year: i32,
    month: u32,
    day: u32,
    local_hour: f64,
    longitude: f64,
    timezone: f64,
) -> Result<ApparentDateTime> {
    if !(1..=12).contains(&month) {
        return Err(Error::invalid("month", "must be within 1..=12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(Error::invalid("day", "day is outside the month"));
    }
    let local_hour = finite(local_hour, "local_hour")?;
    let longitude = finite(longitude, "longitude")?;
    let timezone = finite(timezone, "timezone")?;
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(Error::invalid("longitude", "must be within [-180, 180]"));
    }
    if !(-12.0..=14.0).contains(&timezone) {
        return Err(Error::invalid("timezone", "must be within [-12, 14]"));
    }
    let equation = equation_of_time(day_of_year(year, month, day));
    let mut apparent = apparent_solar_time(
        local_hour, longitude, 15.0 * timezone, equation);
    let mut at_date = (year, month, day);
    // The equation of time belongs to the apparent date. Near midnight the
    // first estimate can cross a day, so iterate until the date and EOT agree.
    for _ in 0..4 {
        let equation = equation_of_time(day_of_year(at_date.0, at_date.1, at_date.2));
        apparent = apparent_solar_time(
            local_hour, longitude, 15.0 * timezone, equation);
        let day_shift = (apparent / 24.0).floor() as i32;
        let next = add_days(year, month, day, day_shift);
        if next == at_date {
            break;
        }
        at_date = next;
    }
    Ok(ApparentDateTime {
        year: at_date.0,
        month: at_date.1,
        day: at_date.2,
        hour: apparent.rem_euclid(24.0),
    })
}

pub fn true_solar_datetime_of_sample(
    sample: &SolarSample,
    longitude: f64,
    timezone: f64,
) -> Result<ApparentDateTime> {
    true_solar_datetime_of(
        sample.year as i32,
        sample.month,
        sample.day,
        f64::from(sample.hour) + sample.minute / 60.0,
        longitude,
        timezone,
    )
}

/// Altitude and azimuth in degrees plus the unit direction (Python order).
fn solar_position(latitude_degrees: f64, declination: f64, hour_angle: f64)
    -> (f64, f64, [f64; 3]) {
    let latitude = latitude_degrees.to_radians();
    let sin_altitude = latitude.sin() * declination.sin()
        + latitude.cos() * declination.cos() * hour_angle.cos();
    let altitude = sin_altitude.clamp(-1.0, 1.0).asin();
    let cos_altitude = altitude.cos().max(1.0e-15);
    let sin_azimuth = declination.cos() * hour_angle.sin() / cos_altitude;
    let cos_azimuth = (hour_angle.cos() * declination.cos() * latitude.sin()
        - declination.sin() * latitude.cos()) / cos_altitude;
    let azimuth = sin_azimuth.atan2(cos_azimuth);
    let direction = [
        -azimuth.sin() * altitude.cos(),
        -azimuth.cos() * altitude.cos(),
        altitude.sin(),
    ];
    let length = (direction[0] * direction[0] + direction[1] * direction[1]
        + direction[2] * direction[2]).sqrt();
    let direction = [
        direction[0] / length,
        direction[1] / length,
        direction[2] / length,
    ];
    (altitude.to_degrees(), azimuth.to_degrees(), direction)
}

fn direct_normal_illuminance(altitude_degrees: f64) -> f64 {
    if altitude_degrees <= 0.0 {
        return 0.0;
    }
    137000.0 * (-0.223 / altitude_degrees.to_radians().sin()).exp()
}

/// Luminous efficacy of direct normal irradiance (Littlefair 1988), lm/W.
///
/// `gamma` is the solar altitude clamped to [0, 54.4] degrees; the polynomial
/// is the standard clear-sky fit used by the international reflected-glare
/// practice (PV-GlareCheck, RWDI) to convert DNI illuminance to W/m^2.
pub fn luminous_efficacy_lm_per_watt(altitude_degrees: f64) -> f64 {
    let gamma = altitude_degrees.clamp(0.0, 54.4);
    51.8 + 1.646 * gamma - 0.01513 * gamma * gamma
}

/// Direct normal irradiance (W/m^2) from the catalog illuminance (lux).
///
/// The illuminance formula stays untouched (0.8.7 bit-parity); the irradiance
/// is its inverse through the Littlefair efficacy, so `dni_w_m2` is only defined
/// where the sun is above the horizon.
pub fn direct_normal_irradiance(illuminance_lux: f64, altitude_degrees: f64) -> f64 {
    if !(illuminance_lux > 0.0) {
        return 0.0;
    }
    illuminance_lux / luminous_efficacy_lm_per_watt(altitude_degrees)
}

/// Cell of a sun direction. The azimuth is derived from the direction itself
/// (atan2(y, x), mathematical convention) so the grid and the culling ranges
/// speak the same language; the astronomical azimuth in SolarSample uses
/// another convention (0 = south, east negative) and must not be mixed in.
pub fn cell_of_direction(direction: [f64; 3]) -> u32 {
    let mut azimuth = direction[1].atan2(direction[0]).to_degrees();
    if azimuth < 0.0 {
        azimuth += 360.0;
    }
    let column = (azimuth.floor() as i64).clamp(0, AZIMUTH_CELLS as i64 - 1) as u32;
    let altitude = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
    let row = (((altitude + 90.0) / 2.0).floor() as i64)
        .clamp(0, ALTITUDE_CELLS as i64 - 1) as u32;
    row * AZIMUTH_CELLS + column
}

fn cell_of(sample: &SolarSample) -> u32 {
    cell_of_direction(sample.direction)
}

/// Geometric solar altitude in degrees at a fraction-of-year HOY.
///
/// Mirrors `workflow._solar_altitude`: the timestamp is
/// `datetime(year, 1, 1) + timedelta(hours = hoy)` (timedelta rounds to whole
/// microseconds), and the astronomy matches `flare.core.solar_position`. The
/// HOY reader uses it to tell `night` from `not_computed` rows without a
/// catalog sample.
pub fn altitude_at_hoy(
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
    hoy: f64,
) -> Result<f64> {
    if !hoy.is_finite() || hoy < 0.0 {
        return Err(Error::invalid("hoy", "value must be finite and non-negative"));
    }
    let latitude = finite(latitude, "latitude")?;
    let longitude = finite(longitude, "longitude")?;
    let timezone = finite(timezone, "timezone")?;
    let total_microseconds = (hoy * 3_600_000_000.0).round() as i64;
    let day_index = total_microseconds.div_euclid(86_400_000_000);
    let remainder = total_microseconds.rem_euclid(86_400_000_000);
    let annual_day = (day_index + 1) as u32;
    if annual_day > 366 {
        return Err(Error::invalid("hoy", "outside the analysis year"));
    }
    let local_standard_time = remainder as f64 / 1_000_000.0 / 3600.0;
    let declination = solar_declination(annual_day, year);
    let equation = equation_of_time(annual_day);
    let angle = hour_angle(local_standard_time, longitude, 15.0 * timezone, equation);
    let (altitude, _, _) = solar_position(latitude, declination, angle);
    Ok(altitude)
}

/// Solar altitude and astronomical azimuth (both degrees) for one local
/// standard calendar minute.
///
/// `minute_of_day` is 0..1439 on the catalog's local-standard clock; the
/// equation of time and the longitude correction are folded in exactly like
/// `generate` folds them for catalog samples, so a mask built from this helper
/// agrees with the catalog at every sampled minute. Azimuth keeps the catalog
/// convention (`0 = south`, east negative).
pub fn solar_position_at_local_minute(
    year: i32,
    month: u32,
    day: u32,
    minute_of_day: u32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
) -> Result<(f64, f64)> {
    let latitude = finite(latitude, "latitude")?;
    let longitude = finite(longitude, "longitude")?;
    let timezone = finite(timezone, "timezone")?;
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(Error::invalid("latitude", "must be within [-90, 90]"));
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(Error::invalid("longitude", "must be within [-180, 180]"));
    }
    if !(-12.0..=14.0).contains(&timezone) {
        return Err(Error::invalid("timezone", "must be within [-12, 14]"));
    }
    if !(1..=12).contains(&month) {
        return Err(Error::invalid("month", "must be within 1..=12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(Error::invalid("day", "day is outside the month"));
    }
    if minute_of_day >= 1_440 {
        return Err(Error::invalid("minute_of_day", "must be within 0..1439"));
    }
    let annual_day = day_of_year(year, month, day);
    let declination = solar_declination(annual_day, year);
    let equation = equation_of_time(annual_day);
    let local_time = f64::from(minute_of_day) / 60.0;
    let angle = hour_angle(local_time, longitude, 15.0 * timezone, equation);
    let (altitude, azimuth, _) = solar_position(latitude, declination, angle);
    Ok((altitude, azimuth))
}

/// Solar position on an **apparent-solar-time (AT) minute grid**.
///
/// `minute_of_day` is AT, so the hour angle is directly
/// `15 * (AT/60 - 12)`; no equation-of-time or longitude correction is
/// applied a second time. This is the mask companion for
/// `flare_group_minutes_v1` with `time_basis=1`.
pub fn solar_position_at_apparent_minute(
    year: i32,
    month: u32,
    day: u32,
    minute_of_day: u32,
    latitude: f64,
) -> Result<(f64, f64)> {
    let latitude = finite(latitude, "latitude")?;
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(Error::invalid("latitude", "must be within [-90, 90]"));
    }
    if !(1..=12).contains(&month) {
        return Err(Error::invalid("month", "must be within 1..=12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(Error::invalid("day", "day is outside the month"));
    }
    if minute_of_day >= 1_440 {
        return Err(Error::invalid("minute_of_day", "must be within 0..1439"));
    }
    let annual_day = day_of_year(year, month, day);
    let declination = solar_declination(annual_day, year);
    let apparent_hour = f64::from(minute_of_day) / 60.0;
    let angle = (15.0 * (apparent_hour - 12.0)).to_radians();
    let (altitude, azimuth, _) = solar_position(latitude, declination, angle);
    Ok((altitude, azimuth))
}
pub fn days_in_year(year: i32) -> u32 {
    if is_leap(year) { 366 } else { 365 }
}

/// Inverse of `day_of_year_of`: the (month, day) of a 1-based day index.
pub fn month_day_of(year: i32, day_of_year: u32) -> Result<(u32, u32)> {
    let total = days_in_year(year);
    if !(1..=total).contains(&day_of_year) {
        return Err(Error::invalid(
            "day_of_year",
            format!("must be within 1..={total}"),
        ));
    }
    let mut remaining = day_of_year;
    for month in 1..=12 {
        let days = days_in_month(year, month);
        if remaining <= days {
            return Ok((month, remaining));
        }
        remaining -= days;
    }
    Err(Error::invalid("day_of_year", "outside the calendar"))
}

/// Day of year (1-based) for a valid Gregorian calendar date.
pub fn day_of_year_of(year: i32, month: u32, day: u32) -> Result<u32> {
    if !(1..=12).contains(&month) {
        return Err(Error::invalid("month", "must be within 1..=12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(Error::invalid("day", "day is outside the month"));
    }
    Ok(day_of_year(year, month, day))
}

fn add_days(year: i32, month: u32, day: u32, mut offset: i32) -> (i32, u32, u32) {
    let mut year = year;
    let mut month = month;
    let mut day = day;
    while offset > 0 {
        day += 1;
        if day > days_in_month(year, month) {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
        offset -= 1;
    }
    while offset < 0 {
        day -= 1;
        if day == 0 {
            month = if month == 1 { 12 } else { month - 1 };
            if month == 12 {
                year -= 1;
            }
            day = days_in_month(year, month);
        }
        offset += 1;
    }
    (year, month, day)
}

fn continuous_hoy(year: i32, month: u32, day: u32, hour: f64, reference_year: i32) -> f64 {
    let mut days = day_of_year(year, month, day) as i32 - 1;
    if year > reference_year {
        for item in reference_year..year {
            days += days_in_year(item) as i32;
        }
    } else if year < reference_year {
        for item in year..reference_year {
            days -= days_in_year(item) as i32;
        }
    }
    f64::from(days) * 24.0 + hour
}

/// The 24 solar terms of the 2001 reference year (GB 55016 / GB/T 18091).
///
/// This is the exact `(month, day)` list the Solver's CN 2001 preset uses;
/// `is_cn_24_solar_term_day` only matches that reference year, because the
/// terms drift by roughly one day in other years.
pub const CN_2001_SOLAR_TERM_DATES: [(u32, u32); 24] = [
    (1, 5), (1, 20), (2, 4), (2, 18), (3, 5), (3, 20), (4, 5), (4, 20),
    (5, 5), (5, 21), (6, 5), (6, 21), (7, 7), (7, 23), (8, 7), (8, 23),
    (9, 7), (9, 23), (10, 8), (10, 23), (11, 7), (11, 22), (12, 7),
    (12, 22),
];

/// `true` for one of the 24 solar-term dates of the 2001 reference year.
pub fn is_cn_24_solar_term_day(year: i32, month: u32, day: u32) -> bool {
    year == 2001 && CN_2001_SOLAR_TERM_DATES.contains(&(month, day))
}

/// Generate the catalog and its sky grid; mirrors SolarCatalog.generate.
pub fn generate(options: &SolarOptions) -> Result<SolarCatalog> {
    generate_with_basis(options, false)
}

/// Generate directly on an apparent-solar-time grid. The AT clock drives the
/// sun position; local standard timestamps are derived only as metadata.
pub fn generate_apparent(options: &SolarOptions) -> Result<SolarCatalog> {
    generate_with_basis(options, true)
}

fn generate_with_basis(options: &SolarOptions, apparent_time: bool) -> Result<SolarCatalog> {
    let latitude = finite(options.latitude, "latitude")?;
    let longitude = finite(options.longitude, "longitude")?;
    let timezone = finite(options.timezone, "timezone")?;
    let min_altitude = finite(options.min_altitude, "min_altitude")?;
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(Error::invalid("latitude", "must be within [-90, 90]"));
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(Error::invalid("longitude", "must be within [-180, 180]"));
    }
    if !(-12.0..=14.0).contains(&timezone) {
        return Err(Error::invalid("timezone", "must be within [-12, 14]"));
    }
    if !(0.0..90.0).contains(&min_altitude) {
        return Err(Error::invalid("min_altitude", "must be within [0, 90)"));
    }
    let minutes: Vec<f64> = match options.time_step_minutes {
        Some(step) => {
            if !step.is_finite() || !(0.0..=60.0).contains(&step) || step <= 0.0 {
                return Err(Error::invalid("time_step_minutes", "must be within (0, 60]"));
            }
            let ticks = ((60.0 - 1.0e-9) / step).ceil().max(1.0) as usize;
            (0..ticks).map(|index| step * index as f64).collect()
        }
        None if options.minutes.is_empty() => vec![0.0],
        None => {
            for minute in &options.minutes {
                if !minute.is_finite() || !(0.0..60.0).contains(minute) {
                    return Err(Error::invalid("minutes", "must be within [0, 60)"));
                }
            }
            options.minutes.clone()
        }
    };
    let months: Vec<u32> = if options.dates.is_empty() {
        if options.months.is_empty() {
            (1..=12).collect()
        } else {
            options.months.clone()
        }
    } else {
        Vec::new()
    };
    let hours: Vec<u32> = if options.hours.is_empty() {
        (0..24).collect()
    } else {
        options.hours.clone()
    };
    let standard_meridian = 15.0 * timezone;
    // Explicit (month, day) pairs replace the Cartesian product; otherwise the
    // historical months-outer / days-inner order is reconstructed exactly.
    let mut day_pairs: Vec<(u32, u32)> = Vec::new();
    if !options.dates.is_empty() {
        for &(month, day) in &options.dates {
            if !(1..=12).contains(&month) {
                return Err(Error::invalid("dates", "month must be within 1..=12"));
            }
            if day < 1 || day > days_in_month(options.year, month) {
                return Err(Error::invalid("dates", "day is outside the month"));
            }
            day_pairs.push((month, day));
        }
    } else {
        for month in months {
            if !(1..=12).contains(&month) {
                return Err(Error::invalid("months", "must be within 1..=12"));
            }
            let month_days: Vec<u32> = if options.days.is_empty() {
                (1..=days_in_month(options.year, month)).collect()
            } else {
                options.days.clone()
            };
            for day in month_days {
                if day < 1 || day > days_in_month(options.year, month) {
                    return Err(Error::invalid("days", "day is outside the month"));
                }
                day_pairs.push((month, day));
            }
        }
    }
    let mut samples = Vec::new();
    for (month, day) in day_pairs {
        let annual_day = day_of_year(options.year, month, day);
        let declination = solar_declination(annual_day, options.year);
        let equation = equation_of_time(annual_day);
        for hour in &hours {
            if *hour > 23 {
                return Err(Error::invalid("hours", "must be within 0..=23"));
            }
            for minute in &minutes {
                let clock = f64::from(*hour) + minute / 60.0;
                let (year, month, day, hour, minute, hoy, angle) = if apparent_time {
                    let angle = (15.0 * (clock - 12.0)).to_radians();
                    let local = clock - equation / 60.0
                        - (longitude - standard_meridian) / 15.0;
                    let day_shift = (local / 24.0).floor() as i32;
                    let (year, month, day) = add_days(options.year, month, day, day_shift);
                    let local_hour = local.rem_euclid(24.0);
                    let hour = local_hour.floor() as u32;
                    let minute = (local_hour - f64::from(hour)) * 60.0;
                    let hoy = continuous_hoy(year, month, day, local_hour, options.year);
                    (year, month, day, hour, minute, hoy, angle)
                } else {
                    let angle = hour_angle(clock, longitude, standard_meridian, equation);
                    let hoy = (f64::from(annual_day) - 1.0) * 24.0 + clock;
                    (options.year, month, day, *hour, *minute, hoy, angle)
                };
                let (altitude, azimuth, direction) =
                    solar_position(latitude, declination, angle);
                if altitude + 1.0e-9 >= min_altitude {
                    let illuminance = direct_normal_illuminance(altitude);
                    samples.push(SolarSample {
                        year: year as u32,
                        month,
                        day,
                        hour,
                        minute,
                        altitude_degrees: altitude,
                        azimuth_degrees: azimuth,
                        direction,
                        illuminance,
                        dni_w_m2: direct_normal_irradiance(illuminance, altitude),
                        hoy,
                    });
                }
            }
        }
    }
    let grid = SkyGrid::build(&samples);
    Ok(SolarCatalog { samples, grid })
}

impl SkyGrid {
    /// 360 x 90 cells over azimuth [0,360) and altitude [-90,90) in 2 deg rows.
    pub fn build(samples: &[SolarSample]) -> Self {
        let cells = (AZIMUTH_CELLS * ALTITUDE_CELLS) as usize;
        let mut counts = vec![0_u32; cells + 1];
        for sample in samples {
            counts[cell_of(sample) as usize + 1] += 1;
        }
        for index in 0..cells {
            counts[index + 1] += counts[index];
        }
        let mut cursor = counts.clone();
        let mut cell_times = vec![0_u32; samples.len()];
        for (time_index, sample) in samples.iter().enumerate() {
            let cell = cell_of(sample) as usize;
            let slot = cursor[cell] as usize;
            cell_times[slot] = time_index as u32;
            cursor[cell] += 1;
        }
        SkyGrid {
            azimuth_cells: AZIMUTH_CELLS,
            altitude_cells: ALTITUDE_CELLS,
            cell_start: counts,
            cell_times,
        }
    }

    pub fn cell(&self, azimuth_degrees: f64, altitude_degrees: f64) -> u32 {
        let mut azimuth = azimuth_degrees % 360.0;
        if azimuth < 0.0 {
            azimuth += 360.0;
        }
        let column = (azimuth.floor() as i64).clamp(0, self.azimuth_cells as i64 - 1) as u32;
        let row = (((altitude_degrees + 90.0) / 2.0).floor() as i64)
            .clamp(0, self.altitude_cells as i64 - 1) as u32;
        row * self.azimuth_cells + column
    }

    /// Time indices of one cell, ascending.
    pub fn times(&self, cell: u32) -> &[u32] {
        let start = self.cell_start[cell as usize] as usize;
        let end = self.cell_start[cell as usize + 1] as usize;
        &self.cell_times[start..end]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equinox_declination_is_near_zero() {
        // 2026-03-20 is close to the March equinox.
        let declination = solar_declination(day_of_year(2026, 3, 20), 2026);
        assert!(declination.to_degrees().abs() < 1.0);
    }

    #[test]
    fn altitude_at_hoy_matches_the_catalog_altitudes() {
        // Each catalog sample carries its own geometric altitude, so the HOY
        // helper must reproduce it for the same instant.
        let options = SolarOptions {
            months: vec![9],
            days: vec![25, 26, 27, 28, 29],
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        for sample in catalog.samples.iter().step_by(97) {
            let altitude = altitude_at_hoy(
                options.year, options.latitude, options.longitude,
                options.timezone, sample.hoy,
            ).expect("altitude");
            assert!(
                (altitude - sample.altitude_degrees).abs() < 1.0e-9,
                "hoy {}: {} vs catalog {}",
                sample.hoy, altitude, sample.altitude_degrees
            );
        }
        // Midnight is below the horizon; local noon in September is above.
        let midnight = altitude_at_hoy(2026, 32.0, 113.0, 8.0, 0.0).expect("midnight");
        assert!(midnight < 0.0, "midnight altitude {midnight}");
        let noon = altitude_at_hoy(2026, 32.0, 113.0, 8.0, 9.0 * 24.0 * 31.0 + 12.0)
            .expect("noon");
        assert!(noon > 0.0, "noon altitude {noon}");
    }

    #[test]
    fn t0_catalog_matches_known_counts() {
        // The T0 configuration: 2026, lat 32, lon 113, tz 8, 25-29 September.
        let options = SolarOptions {
            months: vec![9],
            days: vec![25, 26, 27, 28, 29],
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        assert_eq!(catalog.samples.len(), 3561);
        let first = catalog.samples.first().expect("first");
        assert_eq!((first.month, first.day), (9, 25));
        assert!(first.altitude_degrees > 0.0 && first.altitude_degrees < 5.0,
                "first altitude {}", first.altitude_degrees);
        let last = catalog.samples.last().expect("last");
        assert_eq!((last.month, last.day), (9, 29));
        assert!(last.altitude_degrees > 0.0 && last.altitude_degrees < 8.0,
                "last altitude {}", last.altitude_degrees);
        // The sky grid covers every sample exactly once.
        assert_eq!(catalog.grid.cell_times.len(), catalog.samples.len());
        assert_eq!(catalog.grid.cell_start[catalog.grid.cell_start.len() - 1] as usize,
                   catalog.samples.len());
    }

    #[test]
    fn full_year_and_leap_year_sample_counts() {
        let plain = generate(&SolarOptions {
            year: 2026, time_step_minutes: Some(1.0), ..SolarOptions::default()
        }).expect("plain year");
        assert_eq!(plain.samples.len(), 263555);
        let leap = generate(&SolarOptions {
            year: 2024, time_step_minutes: Some(1.0), ..SolarOptions::default()
        }).expect("leap year");
        // A leap year adds one day of daylight (at most 1440 minutes).
        assert!(leap.samples.len() > plain.samples.len());
        assert!(leap.samples.len() - plain.samples.len() < 1440);
    }

    #[test]
    fn grid_is_sorted_and_complete() {
        let options = SolarOptions {
            months: vec![6], days: vec![21], time_step_minutes: Some(10.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        let mut seen = vec![0_usize; catalog.samples.len()];
        for cell in 0..(AZIMUTH_CELLS * ALTITUDE_CELLS) {
            let times = catalog.grid.times(cell);
            for pair in times.windows(2) {
                assert!(pair[0] < pair[1], "cell {cell} is not ascending");
            }
            for time in times {
                seen[*time as usize] += 1;
                let sample = &catalog.samples[*time as usize];
                assert_eq!(cell_of_direction(sample.direction), cell);
            }
        }
        assert!(seen.iter().all(|count| *count == 1));
    }

    #[test]
    fn sun_below_horizon_is_excluded() {
        let options = SolarOptions {
            months: vec![12], days: vec![21], hours: vec![0, 12],
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        assert!(catalog.samples.iter().all(|sample| sample.altitude_degrees > 0.0));
    }

    /// 09_01 §1.2: the five Littlefair efficacy reference values.
    #[test]
    fn littlefair_efficacy_matches_the_standard_table() {
        for (altitude, expected) in [
            (0.0_f64, 51.8000_f64),
            (10.0, 66.7470),
            (30.0, 87.5630),
            (54.4, 96.5673),
            (70.0, 96.5673),
        ] {
            let efficacy = luminous_efficacy_lm_per_watt(altitude);
            assert!(
                (efficacy - expected).abs() < 1.0e-4,
                "altitude {altitude}: {efficacy} vs {expected}"
            );
        }
        // Above 54.4 degrees the clamped gamma keeps the efficacy constant.
        assert_eq!(
            luminous_efficacy_lm_per_watt(70.0),
            luminous_efficacy_lm_per_watt(54.4)
        );
    }

    /// The illuminance stays the 0.8.7 formula bit for bit; dni_w_m2 is its
    /// Littlefair inverse and lands in the physical clear-sky band.
    #[test]
    fn dni_w_m2_inverts_the_illuminance_without_touching_it() {
        let options = SolarOptions {
            months: vec![9],
            days: vec![25, 26, 27, 28, 29],
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        let mut lowest = f64::MAX;
        let mut highest = 0.0_f64;
        for sample in &catalog.samples {
            let illuminance = 137000.0
                * (-0.223 / sample.altitude_degrees.to_radians().sin()).exp();
            assert_eq!(sample.illuminance, illuminance, "illuminance drifted");
            let expected = illuminance
                / luminous_efficacy_lm_per_watt(sample.altitude_degrees);
            assert!(
                (sample.dni_w_m2 - expected).abs() < 1.0e-9,
                "altitude {}: {} vs {}",
                sample.altitude_degrees, sample.dni_w_m2, expected
            );
            assert!(sample.dni_w_m2.is_finite() && sample.dni_w_m2 >= 0.0);
            // A sun below ~0.2 deg underflows the illuminance to zero; every
            // sample that still carries light must keep a physical DNI.
            if sample.illuminance > 0.0 {
                assert!(sample.dni_w_m2 > 0.0);
                lowest = lowest.min(sample.dni_w_m2);
            }
            highest = highest.max(sample.dni_w_m2);
        }
        // Low-sun September samples: a clear-sky DNI well under the solar
        // constant.
        assert!(lowest.is_finite() && lowest < 50.0, "lowest dni {lowest}");
        assert!(highest > 100.0 && highest < 1100.0, "highest dni {highest}");
    }

    /// 1.7.1: an explicit date list replaces the months x days product.
    #[test]
    fn explicit_dates_replace_the_cartesian_product() {
        let options = SolarOptions {
            year: 2001,
            latitude: 22.55,
            longitude: 114.10,
            timezone: 8.0,
            months: vec![1, 6],
            days: Vec::new(),
            dates: vec![(1, 5), (6, 21)],
            hours: vec![12],
            min_altitude: 10.0,
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        assert!(!catalog.samples.is_empty());
        for sample in &catalog.samples {
            assert!(
                (sample.month, sample.day) == (1, 5)
                    || (sample.month, sample.day) == (6, 21),
                "unexpected day {}-{}", sample.month, sample.day
            );
            assert!(sample.altitude_degrees >= 10.0);
        }
        // One hour of 1-minute ticks per day: 2 x 60 samples, not a month.
        assert_eq!(catalog.samples.len(), 120);
    }

    #[test]
    fn shifted_apparent_grid_coverage_stays_one_minute_across_hours() {
        let catalog = generate_apparent(&SolarOptions {
            year: 2001,
            latitude: 31.23,
            longitude: 121.47,
            timezone: 8.0,
            dates: vec![(6, 21)],
            hours: (6..=16).collect(),
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        }).expect("apparent catalog");
        let count = catalog.samples.len();
        assert_eq!(count, 660);
        assert!(catalog.samples.iter().any(|sample| {
            let phase = hoy_microseconds(sample.hoy)
                .expect("microseconds")
                .rem_euclid(MICROSECONDS_PER_HOUR);
            phase > 0 && phase + 60_000_000 > MICROSECONDS_PER_HOUR
        }));
        let (coverage, total) =
            catalog_coverage(&catalog, count as u32, 1, 60_000_000)
                .expect("coverage");
        assert!((total - 660.0).abs() < 1.0e-9);
        assert!(coverage.iter().all(|interval| {
            (interval.expect("selected").minutes() - 1.0).abs() < 1.0e-9
        }));
    }

    #[test]
    fn minimum_altitude_includes_the_exact_boundary() {
        let mut options = SolarOptions {
            year: 2001,
            latitude: 22.55,
            longitude: 114.10,
            timezone: 8.0,
            dates: vec![(6, 21)],
            hours: vec![12],
            min_altitude: 0.0,
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("baseline catalog");
        let sample = catalog.samples[0];
        options.min_altitude = sample.altitude_degrees;
        let filtered = generate(&options).expect("inclusive boundary catalog");
        assert!(filtered.samples.iter().any(|candidate|
            candidate.hoy == sample.hoy
            && candidate.altitude_degrees == sample.altitude_degrees));
    }

    #[test]
    fn apparent_catalog_samples_the_at_grid_and_preserves_date_carry() {
        let options = SolarOptions {
            year: 2001,
            latitude: 22.55,
            longitude: 114.10,
            timezone: 8.0,
            dates: vec![(6, 21)],
            hours: vec![12],
            min_altitude: 10.0,
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let apparent = generate_apparent(&options).expect("AT catalog");
        assert_eq!(apparent.samples.len(), 60);
        for (index, sample) in apparent.samples.iter().enumerate() {
            let at = true_solar_datetime_of_sample(sample, 114.10, 8.0)
                .expect("round trip");
            let expected = 12.0 + index as f64 / 60.0;
            assert!((at.hour - expected).abs() < 1.0e-9, "{at:?} vs {expected}");
            assert_eq!((at.year, at.month, at.day), (2001, 6, 21));
        }

        let rollover = SolarOptions {
            latitude: 0.0,
            longitude: 180.0,
            timezone: -12.0,
            hours: vec![12],
            minutes: vec![0.0],
            time_step_minutes: None,
            ..options.clone()
        };
        let catalog = generate_apparent(&rollover).expect("date rollover catalog");
        assert_eq!(catalog.samples.len(), 1);
        let sample = &catalog.samples[0];
        assert_eq!((sample.year, sample.month, sample.day), (2001, 6, 20));
        let at = true_solar_datetime_of_sample(sample, 180.0, -12.0)
            .expect("AT date");
        assert_eq!((at.year, at.month, at.day), (2001, 6, 21));
        assert!((at.hour - 12.0).abs() < 1.0e-9, "{at:?}");
    }

    /// G171-02: the 2001 24-solar-term preset is 24 exact days, never the
    /// months x days product, and every sample sits at or above 10 degrees.
    #[test]
    fn twenty_four_solar_terms_2001_keep_their_exact_dates() {
        let dates = vec![
            (1, 5), (1, 20), (2, 4), (2, 18), (3, 5), (3, 20), (4, 5), (4, 20),
            (5, 5), (5, 21), (6, 5), (6, 21), (7, 7), (7, 23), (8, 7), (8, 23),
            (9, 7), (9, 23), (10, 8), (10, 23), (11, 7), (11, 22), (12, 7),
            (12, 22),
        ];
        let options = SolarOptions {
            year: 2001,
            latitude: 22.55,
            longitude: 114.10,
            timezone: 8.0,
            dates,
            min_altitude: 10.0,
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        let mut days: Vec<(u32, u32)> = catalog.samples.iter()
            .map(|sample| (sample.month, sample.day))
            .collect();
        days.dedup();
        assert_eq!(days.len(), 24, "expected exactly 24 solar-term days");
        for sample in &catalog.samples {
            assert!(
                sample.altitude_degrees >= 10.0,
                "altitude {} on {}-{}", sample.altitude_degrees,
                sample.month, sample.day
            );
        }
        // 24 days of daylight at 1-minute steps: a few hundred samples per day.
        assert!(catalog.samples.len() > 24 * 300);
        assert!(catalog.samples.len() < 24 * 900);
    }

    /// G171-05: the AT conversion reproduces the Shenzhen SJG 188-2025
    /// Appendix D equation-of-time values at the four cardinal terms' noon
    /// within one minute.
    #[test]
    fn true_solar_time_matches_the_shenzhen_2001_terms() {
        // (month, day, e in minutes from SJG 188-2025 Appendix D)
        let terms = [(3u32, 20u32, -7.5833_f64), (6, 21, -1.65),
                     (9, 23, 7.5), (12, 22, 1.6)];
        let longitude = 114.10;
        let timezone = 8.0;
        for (month, day, equation_minutes) in terms {
            let expected = 12.0 + equation_minutes / 60.0
                + (longitude - 120.0) / 15.0;
            let actual = true_solar_hour_of(
                2001, month, day, 12.0, longitude, timezone).expect("at");
            assert!(
                (actual - expected).abs() < 1.0 / 60.0,
                "{month}-{day}: {actual} vs {expected}"
            );
        }
        // The sample helper and the instant helper agree.
        let options = SolarOptions {
            year: 2001,
            latitude: 22.55,
            longitude,
            timezone,
            dates: vec![(12, 22)],
            hours: vec![12],
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        let sample = catalog.samples.first().expect("sample");
        assert!((true_solar_hour_of_sample(sample, longitude, timezone)
            .expect("sample at")
            - true_solar_hour_of(2001, 12, 22, 12.0, longitude, timezone)
                .expect("instant at")).abs() < 1.0e-12);
    }

    /// The local-minute helper must agree with the catalog sample it mirrors;
    /// the mask and the sparse table then share one solar altitude.
    #[test]
    fn local_minute_position_matches_the_catalog_sample() {
        let options = SolarOptions {
            year: 2001,
            latitude: 35.0,
            longitude: 113.0,
            timezone: 8.0,
            dates: vec![(6, 21)],
            hours: vec![12],
            time_step_minutes: Some(1.0),
            ..SolarOptions::default()
        };
        let catalog = generate(&options).expect("catalog");
        let sample = catalog.samples.first().expect("sample");
        let (altitude, azimuth) = solar_position_at_local_minute(
            2001, 6, 21, 12 * 60, 35.0, 113.0, 8.0).expect("position");
        assert!((altitude - sample.altitude_degrees).abs() < 1.0e-12);
        assert!((azimuth - sample.azimuth_degrees).abs() < 1.0e-12);
        // Midnight is below the horizon and noon is above it.
        let (midnight, _) = solar_position_at_local_minute(
            2001, 6, 21, 0, 35.0, 113.0, 8.0).expect("position");
        assert!(midnight < 0.0);
        assert!(altitude > 0.0);
    }

    #[test]
    fn calendar_helpers_report_the_reference_year() {
        assert_eq!(days_in_year(2001), 365);
        assert_eq!(days_in_year(2000), 366);
        assert_eq!(day_of_year_of(2001, 1, 1).expect("doy"), 1);
        assert_eq!(day_of_year_of(2001, 12, 31).expect("doy"), 365);
        assert!(is_cn_24_solar_term_day(2001, 6, 21));
        assert!(!is_cn_24_solar_term_day(2001, 6, 22));
        assert!(!is_cn_24_solar_term_day(2002, 6, 21));
        let mut days = std::collections::HashSet::new();
        for (month, day) in CN_2001_SOLAR_TERM_DATES {
            assert!(is_cn_24_solar_term_day(2001, month, day));
            days.insert((month, day));
        }
        assert_eq!(days.len(), 24);
    }
}
