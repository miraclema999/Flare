//! Native Annual and HOY projections over the columnar event store (M4-2).
//!
//! This mirrors `flare/events.py` (`continuous_analysis`, `_window_report`,
//! `_driver_report`, `hoy_summary`) and `flare/workflow.py`
//! (`annual_analysis`, `hoy_analysis`) on top of `EventStore`:
//!
//! - interval unions are computed in integer microseconds since 1 January
//!   00:00, so per-day merging and segment reconstruction are exact;
//! - window targets merge qualifying events per calendar day (nights split
//!   runs) and count a run as over-30 only when it is strictly longer than
//!   30 minutes;
//! - driver targets merge qualifying events across day boundaries and report
//!   `prohibited` when any event qualifies;
//! - HOY rows keep the requested order and duplicates, and pick the
//!   representative event by `(severity, B)` with the earlier input event
//!   winning ties, exactly like `max(..., key=...)` in `hoy_summary`.
//!
//! `rule_qualified` is evaluated once at acceptance time (store.rs), so these
//! readers never recompute elevation or driver view angles.

use crate::solar::{catalog_coverage_interval, SolarCatalog};
use crate::store::{EventStore, S2EvidenceRow, S2WorstEvent, SLIGHT, STRONG, WINDOW_TYPE};
use crate::{Error, Result};

const MICROSECONDS_PER_MINUTE: f64 = 60_000_000.0;
const MICROSECONDS_PER_DAY: i64 = 86_400_000_000;
pub const HOY_TOLERANCE: f64 = 1.0e-9;

/// One merged impact interval, in microseconds since 1 January 00:00.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    pub start_microseconds: i64,
    pub end_microseconds: i64,
}

impl Segment {
    pub fn minutes(&self) -> f64 {
        (self.end_microseconds - self.start_microseconds) as f64
            / MICROSECONDS_PER_MINUTE
    }
}

/// Detector-level Annual figures; absent entries are explicit zeros.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DetectorAnnual {
    pub slight_minutes: f64,
    pub strong_minutes: f64,
    pub total_minutes: f64,
    pub rule_qualified_minutes: f64,
    /// Peak luminance over every event, acceptable ones included.
    pub max_b: f32,
}

/// Target-level Annual figures; in the targeted pipeline one target per
/// detector, but the type still decides which report (window/driver) applies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetAnnual {
    pub target_type: u8,
    pub over30_count: u32,
    pub max_continuous_minutes: f64,
    pub prohibited: bool,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnualAnalysis {
    pub detectors: Vec<DetectorAnnual>,
    pub targets: Vec<TargetAnnual>,
    pub event_count: usize,
}

/// One requested HOY; arrays are indexed by detector.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoyRow {
    pub hoy: f64,
    pub values: Vec<f32>,
    pub severities: Vec<u8>,
    pub thetas: Vec<f32>,
    pub event_counts: Vec<u32>,
    /// True when the catalog has a sample within half a catalog time step of this HOY.
    pub computed: bool,
}

/// Incremental union of intervals pushed in ascending start order.
#[derive(Clone, Copy, Debug, Default)]
struct IntervalUnion {
    total_microseconds: i64,
    first_microseconds: i64,
    last_microseconds: i64,
    has: bool,
}

impl IntervalUnion {
    fn push(&mut self, start: i64, end: i64) {
        if !self.has {
            self.has = true;
            self.first_microseconds = start;
            self.last_microseconds = end;
            self.total_microseconds = end - start;
        } else if start <= self.last_microseconds {
            if end > self.last_microseconds {
                self.total_microseconds += end - self.last_microseconds;
                self.last_microseconds = end;
            }
        } else {
            self.total_microseconds += end - start;
            self.last_microseconds = end;
        }
    }

    fn minutes(&self) -> f64 {
        self.total_microseconds as f64 / MICROSECONDS_PER_MINUTE
    }

    fn segment(&self) -> Segment {
        Segment {
            start_microseconds: self.first_microseconds,
            end_microseconds: self.last_microseconds,
        }
    }
}

fn start_microseconds(hoy: f64) -> i64 {
    // 1 hour = 3.6e9 microseconds; hoy is the fractional hour of year.
    (hoy * 3_600_000_000.0).round() as i64
}

fn step_microseconds(store: &EventStore) -> Result<i64> {
    let step = (store.time_step_minutes * MICROSECONDS_PER_MINUTE).round() as i64;
    if step <= 0 {
        return Err(Error::invalid(
            "time_step_minutes",
            "must be at least one microsecond",
        ));
    }
    Ok(step)
}

/// Annual projection over every detector, mirroring workflow.annual_analysis
/// and events.continuous_analysis. `target_types` holds one type per detector:
/// this is the identity grouping (one target group per detector).
pub fn annual_analysis(
    store: &EventStore,
    catalog: &SolarCatalog,
    target_types: &[u8],
    include_segments: bool,
) -> Result<AnnualAnalysis> {
    let groups: Vec<u32> = (0..store.detector_count).collect();
    annual_analysis_grouped(store, catalog, &groups, target_types, include_segments)
}

/// Per-target extras introduced by the 1.7.1 multi-standard readers.
///
/// Rows follow the target groups. Only window groups carry values: the
/// Chinese/German duration limits are assessed at sensitive windows, while a
/// driver target has its own single-event prohibition rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnualStandardExtras {
    /// Largest cumulative qualified minutes within one calendar day.
    pub max_daily_minutes: Vec<f64>,
    /// Total qualified minutes over the year, expressed in hours.
    pub annual_hours: Vec<f64>,
    /// Shanghai 2024 S2 duration failure (strictly over 30 min), per group.
    pub s2_time_fail: Vec<u8>,
    /// Shanghai 2024 S2 luminance failure (any event reaches its tier), per group.
    pub s2_luminance_fail: Vec<u8>,
    /// Corrected S2 pass = !(time_fail OR luminance_fail), per group.
    pub s2_pass: Vec<u8>,
    /// Maximum continuous S2 duration, per group.
    pub s2_time_max_cont_min: Vec<f64>,
    /// Peak luminance among events in the applicable 0..45 deg cone.
    pub s2_peak_b_applicable: Vec<f32>,
    /// Peak luminance among events that violate their luminance tier.
    pub s2_peak_b_violation: Vec<f32>,
    pub s2_peak_b_0_15: Vec<f64>,
    pub s2_peak_b_15_30: Vec<f64>,
    pub s2_worst_luminance: Vec<Option<S2WorstEvent>>,
    pub s2_worst_segment: Vec<Option<Segment>>,
    pub s2_evidence_available: bool,
}

/// Annual projection with `_target_ids`-style grouping.
///
/// `detector_group_indices[d]` is the target group of detector `d`
/// (`0 .. group_count`), `group_target_types[g]` its window/driver kind.
/// Detector-level outputs stay one row per detector; target-level outputs
/// (`over30_counts`, `max_continuous_minutes`, `prohibited`, segments) become
/// one row per group, i.e. per distinct target id.
///
/// The sweep walks the catalog instants in order and uses the by-time index,
/// so a group's qualified minutes arrive chronologically without sorting or
/// buffering whole detectors: a group that spans thousands of detectors costs
/// the same memory as a single one. With unique ids every group holds exactly
/// one detector and the result is identical to the ungrouped reader.
pub fn annual_analysis_grouped(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector_group_indices: &[u32],
    group_target_types: &[u8],
    include_segments: bool,
) -> Result<AnnualAnalysis> {
    annual_analysis_with_standard(
        store,
        catalog,
        detector_group_indices,
        group_target_types,
        crate::store::STANDARD_LEGACY,
        include_segments,
        false,
        1,
    )
    .map(|(analysis, _)| analysis)
}

/// 1.7.1: the same sweep with a selectable compliance standard plus the
/// per-target daily/yearly duration extras.
///
/// `standard = 0` uses the stored legacy `rule_qualified` bit and therefore
/// reproduces `annual_analysis_grouped` bit for bit; standards 1..3 select the
/// corresponding pre-evaluated bit. The LAI option additionally removes every
/// event within 10 degrees of the direct sun.
pub fn annual_analysis_standard(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector_group_indices: &[u32],
    group_target_types: &[u8],
    standard: u8,
    include_segments: bool,
) -> Result<(AnnualAnalysis, AnnualStandardExtras)> {
    annual_analysis_with_standard(
        store,
        catalog,
        detector_group_indices,
        group_target_types,
        standard,
        include_segments,
        true,
        1,
    )
}

/// 1.7.3: the multi-standard Annual reader with a catalog time stride.
///
/// Only event rows whose catalog index is divisible by `time_stride` are
/// counted, and every duration uses `effective_step = catalog_step * stride`.
/// With `time_stride == 1` this is bit-identical to
/// [`annual_analysis_standard`].
#[allow(clippy::too_many_arguments)]
pub fn annual_analysis_standard_strided(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector_group_indices: &[u32],
    group_target_types: &[u8],
    standard: u8,
    include_segments: bool,
    time_stride: u32,
) -> Result<(AnnualAnalysis, AnnualStandardExtras)> {
    annual_analysis_with_standard(
        store,
        catalog,
        detector_group_indices,
        group_target_types,
        standard,
        include_segments,
        true,
        time_stride,
    )
}

#[allow(clippy::too_many_arguments)]
fn annual_analysis_with_standard(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector_group_indices: &[u32],
    group_target_types: &[u8],
    standard: u8,
    include_segments: bool,
    collect_extras: bool,
    time_stride: u32,
) -> Result<(AnnualAnalysis, AnnualStandardExtras)> {
    use crate::store::{
        STANDARD_CN_NATIONAL, STANDARD_CN_SHANGHAI, STANDARD_DE_LAI,
        STANDARD_FLAG_CN_NATIONAL, STANDARD_FLAG_CN_SHANGHAI,
        STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, STANDARD_FLAG_DE_LAI,
        STANDARD_FLAG_SUN_MASK_10, STANDARD_LEGACY,
    };
    let standard_bit = match standard {
        STANDARD_LEGACY => 0,
        STANDARD_CN_NATIONAL => STANDARD_FLAG_CN_NATIONAL,
        STANDARD_CN_SHANGHAI => STANDARD_FLAG_CN_SHANGHAI,
        STANDARD_DE_LAI => STANDARD_FLAG_DE_LAI,
        other => {
            return Err(Error::invalid(
                "standard",
                format!("{other} is not a supported standard code (0..3)"),
            ))
        }
    };
    let detector_count = store.detector_count as usize;
    let group_count = group_target_types.len();
    if detector_group_indices.len() != detector_count {
        return Err(Error::shape(
            "detector_group_indices",
            format!(
                "{} groups for {detector_count} detectors",
                detector_group_indices.len()
            ),
        ));
    }
    for (detector, group) in detector_group_indices.iter().enumerate() {
        if *group as usize >= group_count {
            return Err(Error::invalid(
                "detector_group_indices",
                format!("detector {detector} points at group {group} of {group_count}"),
            ));
        }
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
    if time_stride == 0 {
        return Err(Error::invalid("time_stride", "must be at least 1"));
    }
    let step = step_microseconds(store)? * i64::from(time_stride);
    let events = &store.events;
    let mut detectors = vec![DetectorAnnual::default(); detector_count];
    let mut targets = vec![TargetAnnual::default(); group_count];
    let mut selected_events = 0_usize;
    for group in 0..group_count {
        targets[group].target_type = group_target_types[group];
    }
    // Per detector: the four category unions plus the peak luminance. The
    // time sweep feeds them in ascending start order, which is what
    // IntervalUnion expects.
    let mut slight = vec![IntervalUnion::default(); detector_count];
    let mut strong = vec![IntervalUnion::default(); detector_count];
    let mut impact = vec![IntervalUnion::default(); detector_count];
    let mut qualified = vec![IntervalUnion::default(); detector_count];
    let mut max_b = vec![f32::MIN; detector_count];
    // Per group: window run state and driver state.
    let mut window = vec![IntervalUnion::default(); group_count];
    let mut window_day = vec![i64::MIN; group_count];
    let mut window_open = vec![false; group_count];
    let mut driver = vec![IntervalUnion::default(); group_count];
    let mut driver_open = vec![false; group_count];
    let mut over30_count = vec![0_u32; group_count];
    let mut max_continuous = vec![0.0_f64; group_count];
    let mut segments: Vec<Vec<Segment>> = (0..group_count).map(|_| Vec::new()).collect();
    let mut last_qualified_time = vec![u32::MAX; group_count];
    // 1.7.1 extras: per-day union plus its running maxima. They are only fed
    // when `collect_extras` is set, so the legacy reader keeps its exact cost.
    let mut day_union = vec![IntervalUnion::default(); group_count];
    let s2_enabled = standard == STANDARD_CN_SHANGHAI;
    let s2_len = if s2_enabled { group_count } else { 0 };
    let mut extras = AnnualStandardExtras {
        max_daily_minutes: vec![0.0; group_count],
        annual_hours: vec![0.0; group_count],
        s2_time_fail: vec![0; s2_len],
        s2_luminance_fail: vec![0; s2_len],
        s2_pass: vec![0; s2_len],
        s2_time_max_cont_min: vec![0.0; s2_len],
        s2_peak_b_applicable: vec![0.0; s2_len],
        s2_peak_b_violation: vec![0.0; s2_len],
        s2_peak_b_0_15: vec![0.0; s2_len],
        s2_peak_b_15_30: vec![0.0; s2_len],
        s2_worst_luminance: vec![None; s2_len],
        s2_worst_segment: vec![None; s2_len],
        s2_evidence_available: s2_enabled && store.s2_evidence.available,
    };
    // The precomputed S2 evidence rows describe the full catalog. For a
    // strided Full read the evidence must describe the selected subset too,
    // so it is rebuilt from the per-event evidence while sweeping that subset.
    let s2_strided_evidence =
        s2_enabled && time_stride > 1 && store.s2_evidence.available;
    let mut s2_group_evidence = if s2_strided_evidence {
        vec![S2EvidenceRow::default(); group_count]
    } else {
        Vec::new()
    };
    if extras.s2_evidence_available && !s2_strided_evidence {
        for detector in 0..detector_count {
            let group = detector_group_indices[detector] as usize;
            if group >= group_count {
                continue;
            }
            let row = &store.s2_evidence.rows[detector];
            extras.s2_peak_b_0_15[group] =
                extras.s2_peak_b_0_15[group].max(row.peak_b_0_15);
            extras.s2_peak_b_15_30[group] =
                extras.s2_peak_b_15_30[group].max(row.peak_b_15_30);
            if let Some(candidate) = row.worst_luminance {
                if extras.s2_worst_luminance[group]
                    .is_none_or(|current| candidate.supersedes(&current))
                {
                    extras.s2_worst_luminance[group] = Some(candidate);
                }
            }
        }
    }
    // Catalog samples are normally stored chronologically, but the readers must
    // not depend on it (tests and callers may build a catalog in any order).
    let mut order: Vec<u32> = (0..store.time_count).collect();
    let mut ascending = true;
    let mut previous = i64::MIN;
    for time in 0..store.time_count {
        let start = start_microseconds(catalog.samples[time as usize].hoy);
        if start < previous {
            ascending = false;
            break;
        }
        previous = start;
    }
    if !ascending {
        order.sort_by_key(|time| {
            (start_microseconds(catalog.samples[*time as usize].hoy), *time)
        });
    }

    // Every selected sample uses its actual clipped coverage. Hour/day
    // restarts and the next selected sample are hard boundaries, so fractional
    // steps cannot overlap two restarted hours or two calendar days.
    for (position, &time) in order.iter().enumerate() {
        if time % time_stride != 0 {
            continue;
        }
        let interval = catalog_coverage_interval(
            catalog, &order, position, time_stride, step)?;
        let start = interval.start_microseconds;
        let end = interval.end_microseconds;
        let ids = store.events_at_time(time);
        if ids.is_empty() {
            continue;
        }
        selected_events += ids.len();
        let day = start.div_euclid(MICROSECONDS_PER_DAY);
        for &id in ids {
            let id = id as usize;
            let detector = events.detector_index[id] as usize;
            let severity = events.severity[id];
            let flags = events.standard_flags.get(id).copied().unwrap_or(0);
            let group = detector_group_indices[detector] as usize;
            let is_window = group < group_count
                && group_target_types[group] == WINDOW_TYPE;
            if s2_strided_evidence && group < group_count {
                if let Some(evidence) = events.s2_evidence.get(id) {
                    s2_group_evidence[group].observe(
                        detector as u32,
                        time,
                        events.sequence_index[id],
                        flags,
                        evidence,
                    );
                }
            }
            let qualified_event = if standard == STANDARD_LEGACY {
                events.rule_qualified[id] != 0
            } else if s2_enabled && is_window {
                // S2 time channel: geometry only, all brightness levels count.
                // The luminance channel is independent and uses its own bit.
                let geometry_ok = (flags & STANDARD_FLAG_CN_NATIONAL) != 0;
                let luminance = events.luminance[id];
                if geometry_ok
                    && luminance > extras.s2_peak_b_applicable[group]
                {
                    extras.s2_peak_b_applicable[group] = luminance;
                }
                if (flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED) != 0 {
                    extras.s2_luminance_fail[group] = 1;
                    if luminance > extras.s2_peak_b_violation[group] {
                        extras.s2_peak_b_violation[group] = luminance;
                    }
                }
                geometry_ok
            } else {
                (flags & standard_bit) != 0
                    && !(standard == STANDARD_DE_LAI
                        && (flags & STANDARD_FLAG_SUN_MASK_10) != 0)
            };
            if events.luminance[id] > max_b[detector] {
                max_b[detector] = events.luminance[id];
            }
            if severity == SLIGHT {
                slight[detector].push(start, end);
            }
            if severity == STRONG {
                strong[detector].push(start, end);
            }
            if severity >= SLIGHT {
                impact[detector].push(start, end);
            }
            if !qualified_event {
                continue;
            }
            qualified[detector].push(start, end);
            if group >= group_count {
                continue;
            }
            // Several detectors of one target may qualify at the same instant:
            // the interval is counted once per group.
            if last_qualified_time[group] == time {
                continue;
            }
            last_qualified_time[group] = time;
            if group_target_types[group] == WINDOW_TYPE {
                // Windows merge per calendar day and never across nights; a
                // gap inside one day starts a new continuous segment. The day
                // union is finalized on a day change even when the previous
                // run already closed on a same-day gap.
                let day_changed = window_day[group] != i64::MIN
                    && day != window_day[group];
                if collect_extras && day_changed && day_union[group].has {
                    finish_daily_union(
                        &day_union[group],
                        &mut extras.max_daily_minutes[group],
                        &mut extras.annual_hours[group],
                    );
                    day_union[group] = IntervalUnion::default();
                }
                if window_open[group]
                    && (day_changed || start > window[group].last_microseconds)
                {
                    let finished_segment = finish_window_segment(
                        &window[group],
                        include_segments,
                        &mut segments[group],
                        &mut over30_count[group],
                        &mut max_continuous[group],
                    );
                    if s2_enabled {
                        update_s2_worst_segment(&mut extras, group, finished_segment);
                    }
                    window[group] = IntervalUnion::default();
                    window_open[group] = false;
                }
                window[group].push(start, end);
                if collect_extras {
                    // The running day union survives same-day gaps, so the
                    // daily total stays cumulative while the continuous-run
                    // union above restarts.
                    day_union[group].push(start, end);
                }
                window_day[group] = day;
                window_open[group] = true;
            } else {
                // Drivers merge qualifying intervals across day boundaries.
                if driver_open[group] && start > driver[group].last_microseconds {
                    if include_segments {
                        segments[group].push(driver[group].segment());
                    }
                    driver[group] = IntervalUnion::default();
                }
                driver[group].push(start, end);
                driver_open[group] = true;
            }
        }
    }
    if s2_strided_evidence {
        for group in 0..group_count {
            extras.s2_peak_b_0_15[group] = s2_group_evidence[group].peak_b_0_15;
            extras.s2_peak_b_15_30[group] = s2_group_evidence[group].peak_b_15_30;
            extras.s2_worst_luminance[group] =
                s2_group_evidence[group].worst_luminance;
        }
    }
    for group in 0..group_count {
        if group_target_types[group] == WINDOW_TYPE {
            if collect_extras && day_union[group].has {
                finish_daily_union(
                    &day_union[group],
                    &mut extras.max_daily_minutes[group],
                    &mut extras.annual_hours[group],
                );
                day_union[group] = IntervalUnion::default();
            }
            if window_open[group] {
                let finished_segment = finish_window_segment(
                    &window[group],
                    include_segments,
                    &mut segments[group],
                    &mut over30_count[group],
                    &mut max_continuous[group],
                );
                if s2_enabled {
                    update_s2_worst_segment(&mut extras, group, finished_segment);
                }
            }
            if collect_extras {
                extras.annual_hours[group] /= 60.0;
            }
        } else if driver_open[group] && include_segments {
            segments[group].push(driver[group].segment());
        }
        let is_window = group_target_types[group] == WINDOW_TYPE;
        let target = &mut targets[group];
        target.prohibited = !is_window && driver_open[group];
        target.over30_count = over30_count[group];
        target.max_continuous_minutes = max_continuous[group];
        target.segments = std::mem::take(&mut segments[group]);
        if s2_enabled {
            if is_window {
                extras.s2_time_max_cont_min[group] = max_continuous[group];
                let time_fail = max_continuous[group]
                    > crate::store::WINDOW_CONTINUOUS_MINUTES;
                extras.s2_time_fail[group] = u8::from(time_fail);
                // The legal pass is the AND of both subconditions; failure is
                // their OR. This is the corrected S2 rule.
                extras.s2_pass[group] = u8::from(
                    !time_fail && extras.s2_luminance_fail[group] == 0);
            } else {
                // The sensitive-building luminance table is not applied to
                // drivers; their existing S1/S2 driver prohibition remains.
                extras.s2_pass[group] = u8::from(!target.prohibited);
            }
        }
    }
    for detector in 0..detector_count {
        detectors[detector] = DetectorAnnual {
            slight_minutes: slight[detector].minutes(),
            strong_minutes: strong[detector].minutes(),
            total_minutes: impact[detector].minutes(),
            rule_qualified_minutes: qualified[detector].minutes(),
            // A detector without events reports an explicit zero peak, not the
            // "no value yet" sentinel.
            max_b: if max_b[detector] == f32::MIN {
                0.0
            } else {
                max_b[detector]
            },
        };
    }

    Ok((
        AnnualAnalysis {
            detectors,
            targets,
            event_count: selected_events,
        },
        extras,
    ))
}

/// Fold one finished calendar day into the LAI-style daily maximum and the
/// yearly total. `annual_minutes` accumulates minutes until the caller turns
/// it into hours; days are disjoint, so their union total is the yearly total.
fn finish_daily_union(union: &IntervalUnion, max_daily: &mut f64,
                      annual_minutes: &mut f64) {
    let minutes = union.minutes();
    if minutes > *max_daily {
        *max_daily = minutes;
    }
    *annual_minutes += minutes;
}

fn update_s2_worst_segment(
    extras: &mut AnnualStandardExtras,
    group: usize,
    segment: Segment,
) {
    if group >= extras.s2_worst_segment.len() {
        return;
    }
    let replace = extras.s2_worst_segment[group].is_none_or(|current| {
        segment.minutes() > current.minutes()
            || (segment.minutes() == current.minutes()
                && segment.start_microseconds < current.start_microseconds)
    });
    if replace {
        extras.s2_worst_segment[group] = Some(segment);
    }
}

fn finish_window_segment(
    union: &IntervalUnion,
    include_segments: bool,
    segments: &mut Vec<Segment>,
    over30_count: &mut u32,
    max_continuous: &mut f64,
) -> Segment {
    let segment = union.segment();
    let minutes = segment.minutes();
    if include_segments {
        segments.push(segment);
    }
    *max_continuous = max_continuous.max(minutes);
    if minutes > crate::store::WINDOW_CONTINUOUS_MINUTES {
        *over30_count += 1;
    }
    segment
}

/// One selected HOY-detail event: enough to re-trace its path on demand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailEvent {
    pub detector_index: u32,
    pub sequence_index: u32,
    pub time_index: u32,
    pub severity: u8,
    pub luminance: f32,
    pub theta: f32,
}

/// Catalog samples within half a catalog step of `hoy`, choosing the nearest
/// sample (and all duplicate samples at the same catalog time). A 1-minute
/// catalog therefore accepts arbitrary HOY values to the nearest minute
/// instead of requiring an exact decimal hour (e.g. 9.77 -> the 09:46 sample,
/// not an empty `not_computed` row). Samples farther than half a step remain
/// outside coverage (night / missing catalog instants).
fn nearest_catalog_times(index: &[(f64, u32)], hoy: f64, time_step_minutes: f64) -> Vec<u32> {
    let window = (time_step_minutes / 120.0).max(HOY_TOLERANCE);
    let low = index.partition_point(|entry| entry.0 < hoy - window);
    let high = index.partition_point(|entry| entry.0 <= hoy + window);
    if low >= high {
        return Vec::new();
    }
    let mut best = low;
    let mut best_diff = (index[low].0 - hoy).abs();
    for position in (low + 1)..high {
        let diff = (index[position].0 - hoy).abs();
        if diff < best_diff {
            best_diff = diff;
            best = position;
        }
    }
    let best_hoy = index[best].0;
    let mut times: Vec<u32> = index[low..high]
        .iter()
        .filter(|entry| (entry.0 - best_hoy).abs() <= HOY_TOLERANCE)
        .map(|entry| entry.1)
        .collect();
    times.sort_unstable();
    times
}

fn matching_times(
    catalog: &SolarCatalog,
    hoys: &[f64],
    time_step_minutes: f64,
) -> Vec<u32> {
    let mut index: Vec<(f64, u32)> = catalog
        .samples
        .iter()
        .enumerate()
        .map(|(time, sample)| (sample.hoy, time as u32))
        .collect();
    index.sort_unstable_by(|first, second| {
        first.0.total_cmp(&second.0).then_with(|| first.1.cmp(&second.1))
    });
    let mut times = Vec::new();
    for hoy in hoys {
        times.extend(nearest_catalog_times(&index, *hoy, time_step_minutes));
    }
    times.sort_unstable();
    times.dedup();
    times
}

/// Top detail events for one detector at the requested HOYs, sorted like
/// workflow.event_details: severity desc, luminance desc, time asc, input
/// order. The caller re-traces only these rows to recover faces and paths.
pub fn event_details(
    store: &EventStore,
    catalog: &SolarCatalog,
    detector: u32,
    hoys: &[f64],
    top_n: usize,
) -> Result<Vec<DetailEvent>> {
    if detector >= store.detector_count {
        return Err(Error::invalid(
            "detector_index",
            format!("{detector} is outside {} detectors", store.detector_count),
        ));
    }
    for hoy in hoys {
        if !hoy.is_finite() || *hoy < 0.0 {
            return Err(Error::invalid(
                "hoy",
                "HOY values must be finite and non-negative",
            ));
        }
    }
    let times = matching_times(catalog, hoys, store.time_step_minutes);
    if times.is_empty() || top_n == 0 {
        return Ok(Vec::new());
    }
    let events = &store.events;
    let mut selected: Vec<u32> = store
        .events_of_detector(detector)
        .iter()
        .copied()
        .filter(|id| times.binary_search(&events.time_index[*id as usize]).is_ok())
        .collect();
    selected.sort_unstable_by(|first, second| {
        let first = *first as usize;
        let second = *second as usize;
        events.severity[second]
            .cmp(&events.severity[first])
            .then_with(|| events.luminance[second].total_cmp(&events.luminance[first]))
            .then_with(|| events.time_index[first].cmp(&events.time_index[second]))
            .then_with(|| first.cmp(&second))
    });
    selected.truncate(top_n);
    Ok(selected
        .into_iter()
        .map(|id| {
            let id = id as usize;
            DetailEvent {
                detector_index: events.detector_index[id],
                sequence_index: events.sequence_index[id],
                time_index: events.time_index[id],
                severity: events.severity[id],
                luminance: events.luminance[id],
                theta: events.theta[id],
            }
        })
        .collect())
}

/// HOY projection: one representative event per detector and requested HOY,
/// mirroring events.hoy_summary. `hoys` keeps its order and duplicates.
pub fn hoy_analysis(
    store: &EventStore,
    catalog: &SolarCatalog,
    hoys: &[f64],
) -> Result<Vec<HoyRow>> {
    for hoy in hoys {
        if !hoy.is_finite() || *hoy < 0.0 {
            return Err(Error::invalid(
                "hoy",
                "HOY values must be finite and non-negative",
            ));
        }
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
    let mut catalog_index: Vec<(f64, u32)> = catalog
        .samples
        .iter()
        .enumerate()
        .map(|(time, sample)| (sample.hoy, time as u32))
        .collect();
    catalog_index.sort_unstable_by(|first, second| {
        first.0.total_cmp(&second.0).then_with(|| first.1.cmp(&second.1))
    });
    let detector_count = store.detector_count as usize;
    let events = &store.events;
    let mut rows = Vec::with_capacity(hoys.len());
    for &hoy in hoys {
        let matched = nearest_catalog_times(
            &catalog_index, hoy, store.time_step_minutes);
        let computed = !matched.is_empty();
        let mut row = HoyRow {
            hoy,
            values: vec![0.0; detector_count],
            severities: vec![0; detector_count],
            thetas: vec![0.0; detector_count],
            event_counts: vec![0; detector_count],
            computed,
        };
        // Best representative per detector: (severity, B), earlier event id
        // wins exact ties, like Python's stable max over input order.
        let mut best: Vec<Option<u32>> = vec![None; detector_count];
        for time in matched {
            for &id in store.events_at_time(time) {
                let id = id as usize;
                let detector = events.detector_index[id] as usize;
                row.event_counts[detector] += 1;
                let severity = events.severity[id];
                let luminance = events.luminance[id];
                let replace = match best[detector] {
                    None => true,
                    Some(current) => {
                        let current = current as usize;
                        severity > events.severity[current]
                            || (severity == events.severity[current]
                                && (luminance > events.luminance[current]
                                    || (luminance == events.luminance[current] && id < current)))
                    }
                };
                if replace {
                    best[detector] = Some(id as u32);
                    row.values[detector] = luminance;
                    row.severities[detector] = severity;
                    row.thetas[detector] = events.theta[id];
                }
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solar::{SkyGrid, SolarSample};
    use crate::store::{EventColumns, ACCEPTABLE, DRIVER_TYPE};

    fn catalog_for(hoys: &[f64]) -> SolarCatalog {
        SolarCatalog {
            samples: hoys
                .iter()
                .map(|&hoy| SolarSample {
                    year: 2026,
                    month: 1,
                    day: 1,
                    hour: 0,
                    minute: 0.0,
                    altitude_degrees: 45.0,
                    azimuth_degrees: 0.0,
                    direction: [1.0, 0.0, 0.0],
                    illuminance: 100_000.0,
                    dni_w_m2: 100_000.0 / crate::solar::luminous_efficacy_lm_per_watt(45.0),
                    hoy,
                })
                .collect(),
            grid: SkyGrid::default(),
        }
    }

    fn push_event(
        events: &mut EventColumns,
        detector: u32,
        time: u32,
        severity: u8,
        qualified: bool,
        luminance: f32,
        theta: f32,
    ) {
        events.detector_index.push(detector);
        events.sequence_index.push(0);
        events.time_index.push(time);
        events.severity.push(severity);
        events.rule_qualified.push(u8::from(qualified));
        events.standard_flags.push(0);
        events.luminance.push(luminance);
        events.theta.push(theta);
        events.fill_ratio_u16.push(u16::MAX);
    }

    fn push_flagged(
        events: &mut EventColumns,
        detector: u32,
        time: u32,
        severity: u8,
        qualified: bool,
        luminance: f32,
        theta: f32,
        flags: u8,
    ) {
        push_event(events, detector, time, severity, qualified, luminance, theta);
        let last = events.standard_flags.len() - 1;
        events.standard_flags[last] = flags;
    }

    #[test]
    fn detector_unions_keep_categories_separate() {
        // Four one-minute events from minute 0: slight, acceptable, strong,
        // strong. Slight stays 1 minute; strong merges to 2; total excludes
        // the acceptable event; max_B includes it.
        let catalog = catalog_for(&[0.0, 1.0 / 60.0, 2.0 / 60.0, 3.0 / 60.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 1, crate::store::ACCEPTABLE, false, 5000.0, 10.0);
        push_event(&mut events, 0, 2, STRONG, true, 6000.0, 10.0);
        push_event(&mut events, 0, 3, STRONG, true, 7000.0, 10.0);
        let store = EventStore::new(events, 1, 4, 1.0).expect("store");
        let analysis = annual_analysis(&store, &catalog, &[WINDOW_TYPE], true)
            .expect("analysis");
        let detector = &analysis.detectors[0];
        assert!((detector.slight_minutes - 1.0).abs() < 1.0e-12);
        assert!((detector.strong_minutes - 2.0).abs() < 1.0e-12);
        assert!((detector.total_minutes - 3.0).abs() < 1.0e-12);
        assert!((detector.rule_qualified_minutes - 3.0).abs() < 1.0e-12);
        assert_eq!(detector.max_b, 7000.0);
        let target = &analysis.targets[0];
        assert_eq!(target.over30_count, 0);
        assert!((target.max_continuous_minutes - 2.0).abs() < 1.0e-12);
        assert_eq!(target.segments.len(), 2);
        assert_eq!(target.segments[0], Segment {
            start_microseconds: 0,
            end_microseconds: 60_000_000,
        });
        assert_eq!(target.segments[1].start_microseconds, 120_000_000);
        assert_eq!(target.segments[1].end_microseconds, 240_000_000);
    }

    #[test]
    fn shifted_apparent_grid_keeps_continuous_runs_across_local_hours() {
        use crate::solar::{generate_apparent, SolarOptions};
        use crate::store::{STANDARD_CN_NATIONAL, STANDARD_CN_SHANGHAI};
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
        let count = catalog.samples.len() as u32;
        assert_eq!(count, 660);
        // Confirm the local timestamp grid is phase-shifted against clock hours.
        assert!(catalog.samples.iter().any(|sample| {
            let phase = crate::solar::hoy_microseconds(sample.hoy)
                .expect("microseconds")
                .rem_euclid(crate::solar::MICROSECONDS_PER_HOUR);
            phase > 0
                && phase + 60_000_000 > crate::solar::MICROSECONDS_PER_HOUR
        }));
        let mut events = EventColumns::default();
        for time in 0..count {
            push_flagged(
                &mut events, 0, time, SLIGHT, true, 1000.0, 10.0,
                crate::store::STANDARD_FLAG_CN_NATIONAL,
            );
        }
        let store = EventStore::new(events, 1, count, 1.0).expect("store");
        let (annual, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_NATIONAL, true,
        ).expect("annual");
        assert_eq!(annual.targets[0].segments.len(), 1,
            "an hour restart must not split a shifted AT grid");
        assert!((annual.targets[0].max_continuous_minutes - 660.0).abs() < 1.0e-9);
        assert!((annual.detectors[0].rule_qualified_minutes - 660.0).abs() < 1.0e-9);
        let (_, shanghai) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true,
        ).expect("S2 annual");
        assert!((shanghai.s2_time_max_cont_min[0] - 660.0).abs() < 1.0e-9);
        assert_eq!(shanghai.s2_time_fail, vec![1]);
    }

    #[test]
    fn fractional_steps_are_clipped_at_every_restarted_hour() {
        let hoys: Vec<f64> = (0..86).map(|index| 9.0 + index as f64 * 0.7 / 60.0)
            .collect();
        let catalog = catalog_for(&hoys);
        let (coverage, total) = crate::solar::catalog_coverage(&catalog, 86, 1, 42_000_000)
            .expect("coverage");
        assert_eq!(coverage.len(), 86);
        assert!((total - 60.0).abs() < 1.0e-9);
        assert!((coverage[85].expect("last").minutes() - 0.5).abs() < 1.0e-9);

        let mut events = EventColumns::default();
        for time in 0..86_u32 {
            push_flagged(
                &mut events, 0, time, SLIGHT, true, 1000.0, 10.0,
                crate::store::STANDARD_FLAG_CN_NATIONAL,
            );
        }
        let store = EventStore::new(events, 1, 86, 0.7).expect("store");
        let (annual, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], crate::store::STANDARD_CN_NATIONAL,
            false,
        ).expect("annual");
        assert!((annual.detectors[0].rule_qualified_minutes - 60.0).abs() < 1.0e-9);
    }

    #[test]
    fn duplicate_catalog_times_are_rejected() {
        let catalog = catalog_for(&[9.0, 9.0]);
        assert!(crate::solar::catalog_coverage(&catalog, 2, 1, 60_000_000).is_err());
    }

    #[test]
    fn window_runs_split_at_midnight_and_count_strictly_over_thirty() {
        // 31 qualified minutes ending at 23:59, then 11 minutes after
        // midnight: the two runs must not merge.
        let mut hoys = Vec::new();
        for minute in (1409..1440).rev() {
            hoys.push(23.0 + (minute - 1380) as f64 / 60.0);
        }
        for minute in 0..11 {
            hoys.push(24.0 + minute as f64 / 60.0);
        }
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..hoys.len() as u32 {
            push_event(&mut events, 0, time, SLIGHT, true, 1000.0, 10.0);
        }
        let store = EventStore::new(events, 1, hoys.len() as u32, 1.0).expect("store");
        let analysis = annual_analysis(&store, &catalog, &[WINDOW_TYPE], true)
            .expect("analysis");
        let target = &analysis.targets[0];
        assert_eq!(target.over30_count, 1);
        assert!((target.max_continuous_minutes - 31.0).abs() < 1.0e-12);
        assert_eq!(target.segments.len(), 2);
        assert!((target.segments[0].minutes() - 31.0).abs() < 1.0e-12,
                "segments {:?} max {}", target.segments, target.max_continuous_minutes);
        assert!((target.segments[1].minutes() - 11.0).abs() < 1.0e-12);
        // The midnight boundary shows up as the second segment starting on
        // the next day.
        assert_eq!(
            target.segments[1].start_microseconds,
            MICROSECONDS_PER_DAY
        );
    }

    #[test]
    fn driver_segments_merge_across_midnight() {
        let catalog = catalog_for(&[23.0 + 59.0 / 60.0, 24.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 1, SLIGHT, true, 1000.0, 10.0);
        let store = EventStore::new(events, 1, 2, 1.0).expect("store");
        let analysis = annual_analysis(&store, &catalog, &[DRIVER_TYPE], true)
            .expect("analysis");
        let target = &analysis.targets[0];
        assert!(target.prohibited);
        assert_eq!(target.over30_count, 0);
        assert_eq!(target.max_continuous_minutes, 0.0);
        assert_eq!(target.segments.len(), 1);
        assert!((target.segments[0].minutes() - 2.0).abs() < 1.0e-12);

        // A driver event without the qualification flag never prohibits.
        let mut quiet = EventColumns::default();
        push_event(&mut quiet, 0, 0, SLIGHT, false, 1000.0, 10.0);
        let quiet = EventStore::new(quiet, 1, 2, 1.0).expect("store");
        let analysis = annual_analysis(&quiet, &catalog, &[DRIVER_TYPE], false)
            .expect("analysis");
        assert!(!analysis.targets[0].prohibited);
        assert!(analysis.targets[0].segments.is_empty());
    }

    #[test]
    fn zero_event_detectors_report_explicit_zeros() {
        let catalog = catalog_for(&[0.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        let store = EventStore::new(events, 2, 1, 1.0).expect("store");
        let analysis = annual_analysis(&store, &catalog, &[WINDOW_TYPE, DRIVER_TYPE], true)
            .expect("analysis");
        assert_eq!(analysis.detectors.len(), 2);
        assert_eq!(analysis.detectors[1], DetectorAnnual::default());
        assert_eq!(analysis.targets[1].target_type, DRIVER_TYPE);
        assert!(!analysis.targets[1].prohibited);
        assert!(analysis.targets[1].segments.is_empty());
        assert_eq!(analysis.event_count, 1);
    }

    #[test]
    fn hoy_rows_follow_input_order_and_duplicates() {
        // Two events at hoy 1.0 for detector 0 (slight then strong) and one
        // for detector 1; the strong one represents detector 0.
        let catalog = catalog_for(&[1.0, 1.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 100.0, 10.0);
        push_event(&mut events, 1, 0, STRONG, true, 300.0, 20.0);
        push_event(&mut events, 0, 1, STRONG, true, 200.0, 30.0);
        let store = EventStore::new(events, 2, 2, 1.0).expect("store");
        // Exact/duplicate samples, a tiny floating offset and an arbitrary HOY
        // within half a 1-minute step all resolve to the same sample; a value
        // two minutes away is outside coverage.
        let rows = hoy_analysis(
            &store,
            &catalog,
            &[1.0, 1.0 + 2.0e-9, 1.0 + 2.0 / 60.0],
        )
        .expect("rows");
        assert_eq!(rows.len(), 3);
        assert!(rows[0].computed);
        assert_eq!(rows[0].event_counts, vec![2, 1]);
        assert_eq!(rows[0].severities, vec![STRONG, STRONG]);
        assert_eq!(rows[0].values, vec![200.0, 300.0]);
        assert_eq!(rows[0].thetas, vec![30.0, 20.0]);
        assert!(rows[1].computed, "float offset must snap to the sample");
        assert_eq!(rows[1].event_counts, vec![2, 1]);
        assert!(!rows[2].computed);
        assert_eq!(rows[2].event_counts, vec![0, 0]);
        assert_eq!(rows[2].values, vec![0.0, 0.0]);
    }

    #[test]
    fn hoy_snaps_an_arbitrary_value_to_the_nearest_minute_sample() {
        // 9.70 = 09:42 and 9.85 = 09:51 are exact samples; 9.77 = 09:46:12 is
        // between them and must resolve to its nearest minute sample.
        let mut hoys = Vec::new();
        for minute in 0..=11 {
            hoys.push(9.0 + 42.0 / 60.0 + f64::from(minute) / 60.0);
        }
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        // nearest sample to 9.77 is index 4 (09:46), not 09:42/09:51.
        push_event(&mut events, 0, 4, STRONG, true, 2500.0, 20.0);
        let store = EventStore::new(events, 1, hoys.len() as u32, 1.0)
            .expect("store");
        let rows = hoy_analysis(&store, &catalog, &[9.77]).expect("rows");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].computed);
        assert_eq!(rows[0].event_counts, vec![1]);
        assert_eq!(rows[0].values, vec![2500.0]);
    }

    #[test]
    fn hoy_ties_prefer_the_earlier_event_and_larger_luminance() {
        // Same severity, different B: larger B wins. Equal (severity, B):
        // the earlier input event wins.
        let catalog = catalog_for(&[2.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1500.0, 10.0);
        push_event(&mut events, 0, 0, SLIGHT, true, 1800.0, 11.0);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let rows = hoy_analysis(&store, &catalog, &[2.0]).expect("rows");
        assert_eq!(rows[0].values, vec![1800.0]);
        assert_eq!(rows[0].thetas, vec![11.0]);
        assert_eq!(rows[0].event_counts, vec![2]);
    }

    #[test]
    fn target_type_length_must_match_the_detector_count() {
        let catalog = catalog_for(&[0.0]);
        let store = EventStore::new(EventColumns::default(), 2, 1, 1.0).expect("store");
        assert!(annual_analysis(&store, &catalog, &[WINDOW_TYPE], true).is_err());
        assert!(annual_analysis(&store, &catalog, &[WINDOW_TYPE, WINDOW_TYPE], true)
            .is_ok());
    }

    #[test]
    fn segments_are_omitted_unless_requested() {
        let catalog = catalog_for(&[0.0, 1.0 / 60.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 1, SLIGHT, true, 1000.0, 10.0);
        let store = EventStore::new(events, 1, 2, 1.0).expect("store");
        let analysis = annual_analysis(&store, &catalog, &[WINDOW_TYPE], false)
            .expect("analysis");
        assert!(analysis.targets[0].segments.is_empty());
        assert!((analysis.targets[0].max_continuous_minutes - 2.0).abs() < 1.0e-12);
        assert!((analysis.detectors[0].total_minutes - 2.0).abs() < 1.0e-12);
    }

    #[test]
    fn detail_events_take_the_worst_rows_for_one_detector() {
        let catalog = catalog_for(&[1.0, 2.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 1, STRONG, true, 2000.0, 20.0);
        push_event(&mut events, 1, 1, STRONG, true, 3000.0, 20.0);
        let store = EventStore::new(events, 2, 2, 1.0).expect("store");
        let rows = event_details(&store, &catalog, 0, &[1.0, 2.0], 1)
            .expect("details");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].time_index, 1);
        assert_eq!(rows[0].severity, STRONG);
        assert_eq!(rows[0].luminance, 2000.0);
        let all = event_details(&store, &catalog, 0, &[1.0, 2.0], 20)
            .expect("details");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].time_index, 1);
        assert!(event_details(&store, &catalog, 2, &[1.0], 5).is_err());
    }

    /// 09_04 V-05: three detectors sharing one target id. Each is under 30
    /// minutes on its own, the merged target run is 45 minutes.
    #[test]
    fn same_target_id_merges_qualified_minutes_into_one_run() {
        // 09:00 + k minutes on 1 January (HOY = 9 + k/60).
        let mut hoys = Vec::new();
        for minute in 0..45 {
            hoys.push(9.0 + f64::from(minute) / 60.0);
        }
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        // Detector 0: minutes 0..20, detector 1: 15..35, detector 2: 30..45.
        for minute in 0..20 {
            push_event(&mut events, 0, minute, SLIGHT, true, 1000.0, 10.0);
        }
        for minute in 15..35 {
            push_event(&mut events, 1, minute, SLIGHT, true, 1000.0, 10.0);
        }
        for minute in 30..45 {
            push_event(&mut events, 2, minute, SLIGHT, true, 1000.0, 10.0);
        }
        let store = EventStore::new(events, 3, hoys.len() as u32, 1.0).expect("store");
        // One window group for all three detectors.
        let analysis = annual_analysis_grouped(
            &store, &catalog, &[0, 0, 0], &[WINDOW_TYPE], true).expect("grouped");
        // Detector rows keep their own 20/20/15 minutes.
        assert_eq!(analysis.detectors.len(), 3);
        assert!((analysis.detectors[0].rule_qualified_minutes - 20.0).abs() < 1e-12);
        assert!((analysis.detectors[1].rule_qualified_minutes - 20.0).abs() < 1e-12);
        assert!((analysis.detectors[2].rule_qualified_minutes - 15.0).abs() < 1e-12);
        // The merged target is one run of 45 minutes, over the 30-minute rule.
        assert_eq!(analysis.targets.len(), 1);
        let target = &analysis.targets[0];
        assert_eq!(target.over30_count, 1);
        assert!((target.max_continuous_minutes - 45.0).abs() < 1e-12);
        assert_eq!(target.segments.len(), 1);
        assert!((target.segments[0].minutes() - 45.0).abs() < 1e-12);

        // With three distinct ids the same events give three short runs.
        let analysis = annual_analysis_grouped(
            &store, &catalog, &[0, 1, 2],
            &[WINDOW_TYPE, WINDOW_TYPE, WINDOW_TYPE], true).expect("distinct");
        assert_eq!(analysis.targets.len(), 3);
        for target in &analysis.targets {
            assert_eq!(target.over30_count, 0);
            assert!((target.max_continuous_minutes - 20.0).abs() < 1e-12
                || (target.max_continuous_minutes - 15.0).abs() < 1e-12);
        }

        // A shared instant is counted once, not once per detector.
        let mut shared = EventColumns::default();
        for detector in 0..3 {
            push_event(&mut shared, detector, 0, STRONG, true, 2000.0, 5.0);
            push_event(&mut shared, detector, 1, STRONG, true, 2000.0, 5.0);
        }
        let store = EventStore::new(shared, 3, hoys.len() as u32, 1.0).expect("store");
        let analysis = annual_analysis_grouped(
            &store, &catalog, &[0, 0, 0], &[WINDOW_TYPE], true).expect("dedupe");
        assert_eq!(analysis.targets[0].max_continuous_minutes, 2.0);
    }

    /// Unique ids must reproduce the ungrouped reader item for item.
    #[test]
    fn unique_ids_match_the_ungrouped_reader() {
        let catalog = catalog_for(&[1.0, 2.0, 3.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 1, STRONG, true, 2500.0, 20.0);
        push_event(&mut events, 1, 1, SLIGHT, true, 1200.0, 30.0);
        push_event(&mut events, 1, 2, ACCEPTABLE, true, 900.0, 32.0);
        let store = EventStore::new(events, 2, 3, 1.0).expect("store");
        let plain = annual_analysis(
            &store, &catalog, &[WINDOW_TYPE, DRIVER_TYPE], true).expect("plain");
        let grouped = annual_analysis_grouped(
            &store, &catalog, &[0, 1], &[WINDOW_TYPE, DRIVER_TYPE], true).expect("grouped");
        assert_eq!(plain, grouped);
    }

    /// Driver groups merge across midnight and prohibit on any qualified event.
    #[test]
    fn driver_groups_merge_detectors_across_midnight() {
        let catalog = catalog_for(&[23.0 + 58.0 / 60.0, 23.0 + 59.0 / 60.0, 24.0]);
        let mut events = EventColumns::default();
        push_event(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 1, 1, SLIGHT, true, 1000.0, 10.0);
        push_event(&mut events, 0, 2, SLIGHT, true, 1000.0, 10.0);
        let store = EventStore::new(events, 2, 3, 1.0).expect("store");
        let analysis = annual_analysis_grouped(
            &store, &catalog, &[0, 0], &[DRIVER_TYPE], true).expect("driver");
        let target = &analysis.targets[0];
        assert!(target.prohibited);
        assert_eq!(target.segments.len(), 1);
        assert!((target.segments[0].minutes() - 3.0).abs() < 1e-12);
    }

    #[test]
    fn grouping_arguments_are_validated() {
        let catalog = catalog_for(&[0.0]);
        let store = EventStore::new(EventColumns::default(), 2, 1, 1.0).expect("store");
        assert!(annual_analysis_grouped(&store, &catalog, &[0], &[WINDOW_TYPE], true).is_err());
        assert!(annual_analysis_grouped(
            &store, &catalog, &[0, 2], &[WINDOW_TYPE], true).is_err());
        assert!(annual_analysis_grouped(
            &store, &catalog, &[0, 1], &[], true).is_err());
        assert!(annual_analysis_grouped(
            &store, &catalog, &[0, 0], &[WINDOW_TYPE], true).is_ok());
    }

    /// 1.7.1: standard 0 must be the 1.7.0 reader, item for item.
    #[test]
    fn standard_zero_reproduces_the_legacy_reader() {
        use crate::store::{
            STANDARD_FLAG_CN_NATIONAL, STANDARD_FLAG_CN_SHANGHAI,
            STANDARD_FLAG_SUN_MASK_10, STANDARD_LEGACY,
        };
        let catalog = catalog_for(&[1.0, 2.0, 3.0, 26.0]);
        let mut events = EventColumns::default();
        push_flagged(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0,
                     STANDARD_FLAG_CN_NATIONAL);
        push_flagged(&mut events, 0, 1, STRONG, true, 2500.0, 20.0,
                     STANDARD_FLAG_CN_SHANGHAI | STANDARD_FLAG_SUN_MASK_10);
        push_flagged(&mut events, 1, 2, SLIGHT, false, 1200.0, 30.0, 0);
        let store = EventStore::new(events, 2, 4, 1.0).expect("store");
        let legacy = annual_analysis_grouped(
            &store, &catalog, &[0, 1], &[WINDOW_TYPE, WINDOW_TYPE], true)
            .expect("legacy");
        let (again, extras) = annual_analysis_standard(
            &store, &catalog, &[0, 1], &[WINDOW_TYPE, WINDOW_TYPE],
            STANDARD_LEGACY, true)
            .expect("standard zero");
        assert_eq!(legacy, again);
        // Extras use the same qualified set: 2 minutes on day 0.
        assert_eq!(extras.max_daily_minutes, vec![2.0, 0.0]);
        assert_eq!(extras.annual_hours, vec![2.0 / 60.0, 0.0]);
    }

    /// G171-03 (1): the CN bit is what the reader follows, so a -10 deg
    /// driver event that still carries the legacy flag is not prohibited.
    #[test]
    fn cn_standard_ignores_legacy_negative_vertical_events() {
        use crate::store::{STANDARD_CN_NATIONAL, STANDARD_LEGACY};
        let catalog = catalog_for(&[1.0]);
        let mut events = EventColumns::default();
        push_flagged(&mut events, 0, 0, SLIGHT, true, 1000.0, 10.0, 0);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let (legacy, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[DRIVER_TYPE], STANDARD_LEGACY, false)
            .expect("legacy");
        assert!(legacy.targets[0].prohibited);
        let (cn, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[DRIVER_TYPE], STANDARD_CN_NATIONAL, false)
            .expect("cn");
        assert!(!cn.targets[0].prohibited);
    }

    /// 1.9.8: the Shanghai time channel includes both low and high luminance
    /// events; the luminance channel is independent and marks the violation.
    #[test]
    fn shanghai_s2_separates_time_and_luminance_channels() {
        use crate::store::{
            STANDARD_CN_NATIONAL, STANDARD_CN_SHANGHAI,
            STANDARD_FLAG_CN_NATIONAL, STANDARD_FLAG_CN_SHANGHAI,
            STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
        };
        let catalog = catalog_for(&[1.0, 2.0]);
        let mut events = EventColumns::default();
        push_flagged(&mut events, 0, 0, SLIGHT, true, 1800.0, 10.0,
                     STANDARD_FLAG_CN_NATIONAL);
        push_flagged(&mut events, 0, 1, STRONG, true, 2100.0, 10.0,
                     STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI
                     | STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED);
        let store = EventStore::new(events, 1, 2, 1.0).expect("store");
        let (cn, cn_extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_NATIONAL, false)
            .expect("cn");
        assert_eq!(cn.detectors[0].rule_qualified_minutes, 2.0);
        assert_eq!(cn_extras.max_daily_minutes, vec![2.0]);
        let (shanghai, sh_extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, false)
            .expect("shanghai");
        // The low-luminance event still contributes to the time channel, so
        // both minutes are present; the high event independently fails S2.
        assert_eq!(shanghai.detectors[0].rule_qualified_minutes, 2.0);
        assert_eq!(sh_extras.max_daily_minutes, vec![2.0]);
        assert_eq!(sh_extras.s2_time_fail, vec![0]);
        assert_eq!(sh_extras.s2_luminance_fail, vec![1]);
        assert_eq!(sh_extras.s2_pass, vec![0]);
        assert_eq!(sh_extras.s2_peak_b_violation, vec![2100.0]);
    }

    /// G171-03 (3): LAI daily maximum and yearly hours with the 10 deg mask.
    #[test]
    fn lai_daily_maximum_and_annual_hours_are_exact() {
        use crate::store::{
            STANDARD_DE_LAI, STANDARD_FLAG_DE_LAI, STANDARD_FLAG_SUN_MASK_10,
        };
        // Day 0: 12 minutes, one masked -> 11. Day 1: 20 minutes, none
        // masked. Day 2: 40 minutes, none masked.
        let day = |base: f64, count: usize| -> Vec<f64> {
            (0..count).map(|index| base + index as f64 / 60.0).collect()
        };
        let mut hoys = day(8.0, 12);
        hoys.extend(day(32.0, 20));
        hoys.extend(day(56.0, 40));
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..12_u32 {
            let masked = time == 3;
            let flags = STANDARD_FLAG_DE_LAI
                | if masked { STANDARD_FLAG_SUN_MASK_10 } else { 0 };
            push_flagged(&mut events, 0, time, SLIGHT, true, 1000.0, 10.0, flags);
        }
        for time in 12..32_u32 {
            push_flagged(&mut events, 0, time, SLIGHT, true, 1000.0, 10.0,
                         STANDARD_FLAG_DE_LAI);
        }
        for time in 32..72_u32 {
            push_flagged(&mut events, 0, time, SLIGHT, true, 1000.0, 10.0,
                         STANDARD_FLAG_DE_LAI);
        }
        let store = EventStore::new(events, 1, hoys.len() as u32, 1.0)
            .expect("store");
        let (analysis, extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_DE_LAI, false)
            .expect("lai");
        // The masked minute does not count; per-day maxima are 11/20/40.
        assert_eq!(analysis.detectors[0].rule_qualified_minutes, 71.0);
        assert_eq!(extras.max_daily_minutes, vec![40.0]);
        assert!((extras.annual_hours[0] - 71.0 / 60.0).abs() < 1.0e-12);
        assert!((analysis.targets[0].max_continuous_minutes - 40.0).abs() < 1.0e-12);
    }

    #[test]
    fn lai_candidate_flags_reach_annual_beyond_the_cn_window() {
        use crate::store::{
            candidate_fields, STANDARD_CN_NATIONAL, STANDARD_DE_LAI,
        };
        let catalog = catalog_for(&[9.0, 9.1, 9.2, 9.3]);
        let mut events = EventColumns::default();
        for (time, &elevation) in [-10.0_f64, 0.0, 45.0, 50.0].iter().enumerate() {
            let direction = [
                0.0,
                elevation.to_radians().cos(),
                elevation.to_radians().sin(),
            ];
            let sun = [
                0.0,
                (elevation + 20.0).to_radians().cos(),
                (elevation + 20.0).to_radians().sin(),
            ];
            let fields = candidate_fields(
                direction, [0.0, 1.0, 0.0], 100_000.0, 1.0, 1.0,
                WINDOW_TYPE, sun)
                .expect("candidate");
            push_flagged(
                &mut events, 0, time as u32, STRONG, true, 1000.0, 10.0, fields.4,
            );
        }
        let store = EventStore::new(events, 1, 4, 1.0).expect("store");
        let (lai, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_DE_LAI, false)
            .expect("LAI");
        assert_eq!(lai.detectors[0].rule_qualified_minutes, 4.0);
        let (cn, _) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_NATIONAL, false)
            .expect("CN");
        assert_eq!(cn.detectors[0].rule_qualified_minutes, 2.0);
    }

    #[test]
    fn r3_t14_daily_and_annual_boundaries_remain_exact() {
        use crate::store::{STANDARD_DE_LAI, STANDARD_FLAG_DE_LAI};
        // Exactly 30 minutes in one day is retained as an exact measurement.
        // No new daily compliance boolean or changed equality rule is implied.
        let hoys: Vec<f64> = (0..30)
            .map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..30_u32 {
            push_flagged(&mut events, 0, time, SLIGHT, true, 1000.0, 0.0,
                STANDARD_FLAG_DE_LAI);
        }
        let store = EventStore::new(events, 1, 30, 1.0).expect("daily store");
        let (_, extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_DE_LAI, false)
            .expect("daily boundary");
        assert_eq!(extras.max_daily_minutes, vec![30.0]);
        assert_eq!(extras.annual_hours, vec![0.5]);

        // Thirty distinct one-hour days total exactly the annual 30 h boundary.
        let hoys: Vec<f64> = (0..1_800)
            .map(|index| {
                let day = index / 60;
                let minute = index % 60;
                8.0 + day as f64 * 24.0 + minute as f64 / 60.0
            })
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..hoys.len() as u32 {
            push_flagged(&mut events, 0, time, SLIGHT, true, 1000.0, 0.0,
                STANDARD_FLAG_DE_LAI);
        }
        let store = EventStore::new(events, 1, hoys.len() as u32, 1.0)
            .expect("annual store");
        let (analysis, extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_DE_LAI, false)
            .expect("annual boundary");
        assert_eq!(analysis.detectors[0].rule_qualified_minutes, 1_800.0);
        assert_eq!(extras.annual_hours, vec![30.0]);
        assert_eq!(extras.max_daily_minutes, vec![60.0]);
    }

    // 1.9.8 S2 regression fixtures. The event flag is generated by the same
    // candidate_fields call used by the solver, so the annual test also checks
    // the elevation-tier boundary instead of manufacturing a new convention.
    fn push_s2_event(
        events: &mut EventColumns,
        detector: u32,
        time: u32,
        elevation_degrees: f64,
        luminance: f32,
    ) {
        let eye = [0.0, 1.0, 0.0];
        let direction = [
            0.0,
            elevation_degrees.to_radians().cos(),
            elevation_degrees.to_radians().sin(),
        ];
        let mut throughput = f64::from(luminance) * std::f64::consts::PI / 100_000.0;
        if (luminance - 2000.0).abs() < 1.0e-9
            || (luminance - 4000.0).abs() < 1.0e-9 {
            // The test wants the exact representable boundary, not a slightly
            // lower approximation produced by multiplying pi.
            throughput = f64::from_bits(throughput.to_bits() + 1);
        }
        let fields = crate::store::candidate_fields(
            direction, eye, 100_000.0, throughput, 1.0,
            crate::store::WINDOW_TYPE, [0.0, 1.0, 0.0])
            .expect("S2 candidate");
        let flags = fields.4;
        push_flagged(events, detector, time, STRONG, true, luminance, 0.0, flags);
        events.s2_evidence_available = true;
        events.s2_evidence.push(crate::store::S2EventEvidence::new(
            direction,
            fields.0,
            detector * 1_000 + time,
        ));
    }

    fn s2_extras(store: &EventStore, catalog: &SolarCatalog) -> AnnualStandardExtras {
        annual_analysis_standard(
            store, catalog, &[0], &[WINDOW_TYPE], crate::store::STANDARD_CN_SHANGHAI,
            false)
            .expect("corrected S2").1
    }

    #[test]
    fn s2_or_rule_covers_long_low_and_short_high() {
        let long = catalog_for(&(0..31).map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect::<Vec<_>>());
        let mut low = EventColumns::default();
        for time in 0..31_u32 {
            push_s2_event(&mut low, 0, time, 10.0, 1000.0);
        }
        let store = EventStore::new(low, 1, 31, 1.0).expect("store");
        let extras = s2_extras(&store, &long);
        assert_eq!(extras.s2_time_fail, vec![1]);
        assert_eq!(extras.s2_luminance_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![0]);
        assert!((extras.s2_time_max_cont_min[0] - 31.0).abs() < 1.0e-12);

        let mut high = EventColumns::default();
        push_s2_event(&mut high, 0, 0, 10.0, 2500.0);
        let store = EventStore::new(high, 1, 31, 1.0).expect("store");
        let extras = s2_extras(&store, &long);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_luminance_fail, vec![1]);
        assert_eq!(extras.s2_pass, vec![0]);
        assert_eq!(extras.s2_peak_b_violation, vec![2500.0]);

        let mut short_low = EventColumns::default();
        push_s2_event(&mut short_low, 0, 0, 10.0, 1000.0);
        let store = EventStore::new(short_low, 1, 31, 1.0).expect("store");
        let extras = s2_extras(&store, &long);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_luminance_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![1]);

        let mut both = EventColumns::default();
        for time in 0..31_u32 {
            push_s2_event(&mut both, 0, time, 10.0, 2500.0);
        }
        let store = EventStore::new(both, 1, 31, 1.0).expect("store");
        let extras = s2_extras(&store, &long);
        assert_eq!(extras.s2_time_fail, vec![1]);
        assert_eq!(extras.s2_luminance_fail, vec![1]);
        assert_eq!(extras.s2_pass, vec![0]);
        assert_eq!(extras.s2_peak_b_applicable, vec![2500.0]);
    }

    #[test]
    fn s2_signed_elevation_controls_both_channels_and_peaks() {
        let catalog = catalog_for(&(0..31).map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect::<Vec<_>>());
        for (elevation, time_fail, luminance_fail, applicable_peak) in [
            (-10.0, 0, 0, 0.0),
            (10.0, 1, 1, 2500.0),
            (35.0, 1, 0, 2500.0),
            (50.0, 0, 0, 0.0),
        ] {
            let mut events = EventColumns::default();
            for time in 0..31_u32 {
                push_s2_event(&mut events, 0, time, elevation, 2500.0);
            }
            let store = EventStore::new(events, 1, 31, 1.0).expect("store");
            let extras = s2_extras(&store, &catalog);
            assert_eq!(extras.s2_time_fail[0], time_fail, "elevation {elevation}");
            assert_eq!(extras.s2_luminance_fail[0], luminance_fail);
            assert_eq!(extras.s2_pass[0], u8::from(time_fail == 0 && luminance_fail == 0));
            assert_eq!(extras.s2_peak_b_applicable[0], applicable_peak);
            if luminance_fail != 0 {
                assert_eq!(extras.s2_peak_b_violation[0], 2500.0);
            } else {
                assert_eq!(extras.s2_peak_b_violation[0], 0.0);
            }
        }
    }

    #[test]
    fn r3_t09_angle_sides_and_f32_luminance_limits_are_exact() {
        let catalog = catalog_for(&[9.0]);
        let side = 1.0e-6_f64;
        // Both sides of every geometric boundary, with luminance chosen to
        // distinguish the near/mid/high tiers rather than merely checking B.
        for (elevation, luminance, time_qualified, luminance_fail) in [
            (-side, 2000.0, false, false),
            (0.0, 2000.0, true, true),
            (side, 2000.0, true, true),
            (15.0 - side, 2500.0, true, true),
            (15.0, 2500.0, true, false),
            (15.0 + side, 2500.0, true, false),
            (30.0 - side, 4000.0, true, true),
            (30.0, 4000.0, true, true),
            (30.0 + side, 4000.0, true, false),
            (45.0 - side, 100_000.0, true, false),
            (45.0, 100_000.0, true, false),
            (45.0 + side, 100_000.0, false, false),
        ] {
            let mut events = EventColumns::default();
            push_s2_event(&mut events, 0, 0, elevation, luminance);
            let store = EventStore::new(events, 1, 1, 1.0).expect("store");
            let extras = s2_extras(&store, &catalog);
            assert_eq!(extras.s2_time_max_cont_min[0],
                if time_qualified { 1.0 } else { 0.0 },
                "elevation {elevation}");
            assert_eq!(extras.s2_luminance_fail[0], u8::from(luminance_fail),
                "elevation {elevation}, luminance {luminance}");
            assert_eq!(extras.s2_peak_b_applicable[0],
                if time_qualified { luminance } else { 0.0 },
                "elevation {elevation}");
        }

        // These literals deliberately straddle f32 rounding: the first stays
        // below the limit, while the second rounds to the exact stored limit.
        assert!(1999.9999_f32 < 2000.0);
        assert_eq!(1999.99995_f32, 2000.0);
        assert!(3999.9995_f32 < 4000.0);
        assert_eq!(3999.99995_f32, 4000.0);
        for (elevation, luminance, expected_fail) in [
            (10.0, 1999.9999_f32, false),
            (10.0, 1999.99995_f32, true),
            (20.0, 3999.9995_f32, false),
            (20.0, 3999.99995_f32, true),
        ] {
            let mut events = EventColumns::default();
            push_s2_event(&mut events, 0, 0, elevation, luminance);
            let store = EventStore::new(events, 1, 1, 1.0).expect("f32 store");
            let extras = s2_extras(&store, &catalog);
            assert_eq!(extras.s2_luminance_fail[0], u8::from(expected_fail),
                "elevation {elevation}, stored luminance {luminance}");
        }
    }

    #[test]
    fn s2_boundaries_and_panels_are_exact() {
        let catalog = catalog_for(&[9.0]);
        for (elevation, luminance, luminance_fail) in [
            (10.0, 2000.0, true),
            (10.0, 1999.999, false),
            (15.0, 4000.0, true),
            (15.0, 2500.0, false),
            (30.0, 4000.0, true),
            (35.0, 100_000.0, false),
            (50.0, 100_000.0, false),
        ] {
            let mut events = EventColumns::default();
            push_s2_event(&mut events, 0, 0, elevation, luminance);
            let store = EventStore::new(events, 1, 1, 1.0).expect("store");
            let extras = s2_extras(&store, &catalog);
            assert_eq!(
                extras.s2_luminance_fail[0], u8::from(luminance_fail),
                "elevation {elevation}, luminance {luminance}");
            assert_eq!(extras.s2_time_fail[0], 0);
            assert_eq!(extras.s2_pass[0], u8::from(!luminance_fail));
        }

        // Two panels at the same instant: one violation is enough, but the
        // time interval is still only one minute.
        let mut events = EventColumns::default();
        push_s2_event(&mut events, 0, 0, 10.0, 1000.0);
        push_s2_event(&mut events, 0, 0, 10.0, 2500.0);
        push_s2_event(&mut events, 0, 0, 10.0, 4500.0);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_luminance_fail, vec![1]);
        assert_eq!(extras.s2_pass, vec![0]);
        assert_eq!(extras.s2_peak_b_violation, vec![4500.0]);
        assert!((extras.s2_time_max_cont_min[0] - 1.0).abs() < 1.0e-12);
    }

    #[test]
    fn s2_extended_evidence_preserves_tiers_source_and_worst_segment() {
        let catalog = catalog_for(&(0..31).map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect::<Vec<_>>());
        let mut events = EventColumns::default();
        for time in 0..31_u32 {
            let (elevation, luminance) = match time {
                5 => (10.0, 3000.0),
                6 => (20.0, 5000.0),
                _ => (10.0, 1000.0),
            };
            push_s2_event(&mut events, 0, time, elevation, luminance);
        }
        let store = EventStore::new(events, 1, 31, 1.0).expect("store");
        let extras = s2_extras(&store, &catalog);
        assert!(extras.s2_evidence_available);
        assert!((extras.s2_peak_b_0_15[0] - 3000.0).abs() < 1.0e-6);
        assert!((extras.s2_peak_b_15_30[0] - 5000.0).abs() < 1.0e-6);
        assert_eq!(extras.s2_peak_b_violation[0], 5000.0);
        let worst = extras.s2_worst_luminance[0].expect("worst ratio event");
        assert_eq!(worst.time_index, 5);
        assert_eq!(worst.first_face, 5);
        assert!((worst.luminance - 3000.0).abs() < 1.0e-6);
        assert_eq!(worst.limit, 2000.0);
        assert!((worst.excess_ratio - 1.5).abs() < 1.0e-9);
        let segment = extras.s2_worst_segment[0].expect("worst time segment");
        assert!((segment.minutes() - 31.0).abs() < 1.0e-12);
        assert_eq!(segment.start_microseconds, 9 * 3_600_000_000);
        assert_eq!(segment.end_microseconds, 9 * 3_600_000_000 + 31 * 60_000_000);
    }

    #[test]
    fn strided_annual_s2_channels_match_a_native_strided_catalog() {
        use crate::store::STANDARD_CN_SHANGHAI;
        // 1-minute catalog, 33 samples (09:00..09:32), events only on even
        // minutes. At stride 1 each event covers 1 minute and gaps split the
        // run; at stride 2 the selected even samples cover 2 minutes each and
        // form one continuous 34-minute run (> 30 min S2 time failure).
        let one_minute = catalog_for(
            &(0..33).map(|minute| 9.0 + f64::from(minute) / 60.0).collect::<Vec<_>>());
        let mut events = EventColumns::default();
        for time in (0..33_u32).step_by(2) {
            push_s2_event(&mut events, 0, time, 10.0, 1000.0);
        }
        let store = EventStore::new(events, 1, 33, 1.0).expect("1-min store");
        let (base, base_extras) = annual_analysis_standard(
            &store, &one_minute, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true)
            .expect("stride 1");
        assert!((base.detectors[0].rule_qualified_minutes - 17.0).abs() < 1.0e-9);
        assert!((base.targets[0].max_continuous_minutes - 1.0).abs() < 1.0e-9);
        assert_eq!(base.targets[0].over30_count, 0);
        assert_eq!(base.event_count, 17);
        assert!((base_extras.max_daily_minutes[0] - 17.0).abs() < 1.0e-9);
        assert!((base_extras.annual_hours[0] - 17.0 / 60.0).abs() < 1.0e-9);
        assert_eq!(base_extras.s2_time_fail, vec![0]);
        assert_eq!(base_extras.s2_pass, vec![1]);
        assert!((base_extras.s2_time_max_cont_min[0] - 1.0).abs() < 1.0e-9);

        let (strided, extras) = annual_analysis_standard_strided(
            &store, &one_minute, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true, 2)
            .expect("stride 2");
        assert!((strided.detectors[0].rule_qualified_minutes - 34.0).abs() < 1.0e-9);
        assert!((strided.targets[0].max_continuous_minutes - 34.0).abs() < 1.0e-9);
        assert_eq!(strided.targets[0].over30_count, 1);
        assert!((extras.max_daily_minutes[0] - 34.0).abs() < 1.0e-9);
        assert!((extras.annual_hours[0] - 34.0 / 60.0).abs() < 1.0e-9);
        assert_eq!(extras.s2_time_fail, vec![1]);
        assert_eq!(extras.s2_luminance_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![0]);
        assert!((extras.s2_time_max_cont_min[0] - 34.0).abs() < 1.0e-9);
        assert_eq!(extras.s2_pass[0], u8::from(
            extras.s2_time_fail[0] == 0 && extras.s2_luminance_fail[0] == 0));

        // The same selected even samples as a native 2-minute catalog.
        let two_minute = catalog_for(
            &(0..17).map(|index| 9.0 + f64::from(index) / 30.0).collect::<Vec<_>>());
        let mut native_events = EventColumns::default();
        for time in 0..17_u32 {
            push_s2_event(&mut native_events, 0, time, 10.0, 1000.0);
        }
        let native_store = EventStore::new(native_events, 1, 17, 2.0)
            .expect("native 2-min store");
        let (native, native_extras) = annual_analysis_standard(
            &native_store, &two_minute, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true)
            .expect("native 2-min");
        assert_eq!(strided, native);
        assert_eq!(extras, native_extras);
        assert!(extras.s2_evidence_available);
        assert!((extras.s2_peak_b_0_15[0] - 1000.0).abs() < 1.0e-6);
    }

    #[test]
    fn strided_s2_evidence_excludes_unselected_events() {
        use crate::store::STANDARD_CN_SHANGHAI;
        let catalog = catalog_for(
            &(0..12).map(|minute| 9.0 + f64::from(minute) / 60.0).collect::<Vec<_>>());
        let mut events = EventColumns::default();
        // Odd-time high events must disappear at stride 2; even-time events
        // provide the strided peaks/worst event/segment.
        for (time, elevation, luminance) in [
            (0_u32, 10.0, 1000.0),
            (1, 20.0, 5000.0),
            (2, 10.0, 3000.0),
            (3, 20.0, 7000.0),
            (4, 20.0, 2500.0),
        ] {
            push_s2_event(&mut events, 0, time, elevation, luminance);
        }
        let store = EventStore::new(events, 1, 12, 1.0).expect("store");
        let (base, base_extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true)
            .expect("stride 1");
        assert!(base_extras.s2_evidence_available);
        assert!((base_extras.s2_peak_b_0_15[0] - 3000.0).abs() < 1.0e-6);
        assert!((base_extras.s2_peak_b_15_30[0] - 7000.0).abs() < 1.0e-6);
        let worst = base_extras.s2_worst_luminance[0].expect("stride 1 worst");
        assert_eq!(worst.time_index, 3);
        assert_eq!(worst.first_face, 3);
        assert!((worst.excess_ratio - 1.75).abs() < 1.0e-9);
        let segment = base_extras.s2_worst_segment[0].expect("stride 1 segment");
        assert!((segment.minutes() - 5.0).abs() < 1.0e-9);

        let (strided, extras) = annual_analysis_standard_strided(
            &store, &catalog, &[0], &[WINDOW_TYPE], STANDARD_CN_SHANGHAI, true, 2)
            .expect("stride 2");
        assert!(extras.s2_evidence_available);
        assert!((extras.s2_peak_b_0_15[0] - 3000.0).abs() < 1.0e-6);
        assert!((extras.s2_peak_b_15_30[0] - 2500.0).abs() < 1.0e-6);
        assert_eq!(extras.s2_peak_b_violation[0], 3000.0);
        assert_eq!(extras.s2_luminance_fail, vec![1]);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![0]);
        let worst = extras.s2_worst_luminance[0].expect("stride 2 worst");
        assert_eq!(worst.time_index, 2);
        assert_eq!(worst.first_face, 2);
        assert_eq!(worst.tier, crate::store::S2_TIER_NEAR);
        assert!((worst.luminance - 3000.0).abs() < 1.0e-6);
        assert_eq!(worst.limit, 2000.0);
        assert!((worst.excess_ratio - 1.5).abs() < 1.0e-9);
        let segment = extras.s2_worst_segment[0].expect("stride 2 segment");
        assert!((segment.minutes() - 6.0).abs() < 1.0e-9);
        assert!((extras.s2_time_max_cont_min[0] - 6.0).abs() < 1.0e-9);
        assert!(strided.targets[0].max_continuous_minutes >= 6.0);
    }

    #[test]
    fn r3_t12_adjacent_windows_and_same_window_paths_do_not_overcount() {
        // Two adjacent windows are exposed for 20 minutes each. Their segments
        // touch at 09:20 but belong to different receptors and must not merge.
        let hoys: Vec<f64> = (0..40)
            .map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..40_u32 {
            let detector = if time < 20 { 0 } else { 1 };
            let luminance = if detector == 1 && time == 20 { 2500.0 } else { 1000.0 };
            push_s2_event(&mut events, detector, time, 10.0, luminance);
        }
        let store = EventStore::new(events, 2, 40, 1.0).expect("adjacent store");
        let (_, extras) = annual_analysis_standard(
            &store, &catalog, &[0, 1], &[WINDOW_TYPE, WINDOW_TYPE],
            crate::store::STANDARD_CN_SHANGHAI, true)
            .expect("adjacent windows");
        assert_eq!(extras.s2_time_max_cont_min, vec![20.0, 20.0]);
        assert_eq!(extras.s2_time_fail, vec![0, 0]);
        assert_eq!(extras.max_daily_minutes, vec![20.0, 20.0]);
        for (group, start_minute) in [(0_usize, 0_i64), (1, 20)] {
            let segment = extras.s2_worst_segment[group].expect("window segment");
            assert_eq!(segment.start_microseconds,
                9 * 3_600_000_000 + start_minute * 60_000_000);
            assert_eq!(segment.end_microseconds - segment.start_microseconds,
                20 * 60_000_000);
        }
        // The building-level worst source remains traceable to window/detector
        // 1 instead of being hidden in a single combined building boolean.
        assert!(extras.s2_worst_luminance[0].is_none());
        let worst = extras.s2_worst_luminance[1].expect("window 1 violation");
        assert_eq!(worst.detector, 1);
        assert_eq!(worst.time_index, 20);
        assert_eq!(worst.first_face, 1_020);
        assert_eq!(extras.s2_luminance_fail, vec![0, 1]);

        // Separate scenario: two physical faces on the same window overlap for
        // the same 20 minutes. Forty event rows still cover only 20 minutes.
        let hoys: Vec<f64> = (0..20)
            .map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..20_u32 {
            for (sequence, face) in [(0, 70), (1, 71)] {
                push_s2_event(&mut events, 0, time, 10.0, 1000.0);
                let row = events.len() - 1;
                events.sequence_index[row] = sequence;
                events.s2_evidence[row].first_face = face;
            }
        }
        let store = EventStore::new(events, 1, 20, 1.0).expect("overlap store");
        let (analysis, extras) = annual_analysis_standard(
            &store, &catalog, &[0], &[WINDOW_TYPE],
            crate::store::STANDARD_CN_SHANGHAI, true)
            .expect("same-window overlap");
        assert_eq!(analysis.event_count, 40);
        assert_eq!(analysis.detectors[0].rule_qualified_minutes, 20.0);
        assert_eq!(analysis.targets[0].max_continuous_minutes, 20.0);
        assert_eq!(extras.max_daily_minutes, vec![20.0]);
        assert_eq!(extras.s2_time_max_cont_min, vec![20.0]);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_worst_segment[0].expect("segment").minutes(), 20.0);
    }

    #[test]
    fn r3_t10_exact_duration_midnight_and_disconnected_daily_union() {
        // Exactly 30 minutes is legal.
        let hoys: Vec<f64> = (0..30)
            .map(|minute| 9.0 + f64::from(minute) / 60.0)
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..30_u32 {
            push_s2_event(&mut events, 0, time, 10.0, 1000.0);
        }
        let store = EventStore::new(events, 1, 30, 1.0).expect("30 minute store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![1]);
        assert_eq!(extras.s2_time_max_cont_min, vec![30.0]);
        assert_eq!(extras.s2_worst_segment[0]
            .expect("30 minute segment").end_microseconds
            - extras.s2_worst_segment[0].expect("30 minute segment").start_microseconds,
            1_800_000_000);

        // One additional microsecond is not rounded back to the legal limit.
        let catalog = catalog_for(&[9.0]);
        let mut events = EventColumns::default();
        push_s2_event(&mut events, 0, 0, 10.0, 1000.0);
        let store = EventStore::new(
            events, 1, 1, 1_800_000_001.0 / 60_000_000.0)
            .expect("30 minute plus 1 us store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_time_fail, vec![1]);
        assert_eq!(extras.s2_pass, vec![0]);
        let segment = extras.s2_worst_segment[0].expect("over-30 segment");
        assert_eq!(segment.end_microseconds - segment.start_microseconds,
            1_800_000_001);

        // Twenty minutes on each side of midnight form two 20-minute runs, not
        // one 40-minute run. Each day's cumulative total is exactly 20.
        let hoys: Vec<f64> = (0..20)
            .map(|minute| 23.0 + (40 + minute) as f64 / 60.0)
            .chain((0..20).map(|minute| 24.0 + minute as f64 / 60.0))
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..40_u32 {
            push_s2_event(&mut events, 0, time, 10.0, 1000.0);
        }
        let store = EventStore::new(events, 1, 40, 1.0).expect("midnight store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_time_max_cont_min, vec![20.0]);
        assert_eq!(extras.max_daily_minutes, vec![20.0]);
        assert_eq!(extras.annual_hours, vec![40.0 / 60.0]);
        assert_eq!(extras.s2_worst_segment[0].expect("midnight segment").minutes(),
            20.0);

        // A same-day gap also prevents continuous-run concatenation, while the
        // daily union still accumulates all 40 minutes.
        let hoys: Vec<f64> = (0..20)
            .map(|minute| 9.0 + minute as f64 / 60.0)
            .chain((0..20).map(|minute| 10.0 + minute as f64 / 60.0))
            .collect();
        let catalog = catalog_for(&hoys);
        let mut events = EventColumns::default();
        for time in 0..40_u32 {
            push_s2_event(&mut events, 0, time, 10.0, 1000.0);
        }
        let store = EventStore::new(events, 1, 40, 1.0)
            .expect("disconnected store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_time_fail, vec![0]);
        assert_eq!(extras.s2_pass, vec![1]);
        assert_eq!(extras.s2_time_max_cont_min, vec![20.0]);
        assert_eq!(extras.max_daily_minutes, vec![40.0]);
        assert_eq!(extras.annual_hours, vec![40.0 / 60.0]);
    }

    #[test]
    fn s2_sun_mask_is_not_an_exemption() {
        let catalog = catalog_for(&[9.0]);
        let mut events = EventColumns::default();
        push_s2_event(&mut events, 0, 0, 10.0, 2500.0);
        let last = events.standard_flags.len() - 1;
        events.standard_flags[last] |= crate::store::STANDARD_FLAG_SUN_MASK_10;
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        let extras = s2_extras(&store, &catalog);
        assert_eq!(extras.s2_luminance_fail, vec![1]);
        assert_eq!(extras.s2_pass, vec![0]);
    }
}
