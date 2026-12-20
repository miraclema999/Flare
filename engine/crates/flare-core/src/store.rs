//! Native SoA candidate and event storage (M4/M3 memory pass).
//!
//! Every disk-dependent decision is made once, at trace time: a candidate
//! stores the precomputed luminance, theta, severity and rule qualification,
//! so a `solar_disk_degrees` change only re-filters `angle_error`. That keeps
//! the retained candidate row at 22 bytes and the event row at 22 bytes; the
//! event reader never needs the mirror direction, faces or driver angles.
//!
//! `EventStore` adds the two counting-sort indexes the readers need:
//! events-by-detector (Annual) and events-by-time (HOY). With the indexes the
//! event row costs 30 bytes; faces are not stored (HOY details are rebuilt
//! on demand for the few selected events).

use crate::{Error, Result};

pub const ACCEPTABLE: u8 = 0;
pub const SLIGHT: u8 = 1;
pub const STRONG: u8 = 2;
pub const WINDOW_TYPE: u8 = 0;
pub const DRIVER_TYPE: u8 = 1;

// Rules from flare/events.py; each rule is evaluated once per candidate.
pub const WINDOW_ELEVATION_MIN: f64 = 0.0;
pub const WINDOW_ELEVATION_MAX: f64 = 45.0;
pub const WINDOW_CONTINUOUS_MINUTES: f64 = 30.0;
pub const DRIVER_HORIZONTAL_LIMIT: f64 = 30.0;
pub const DRIVER_VERTICAL_LIMIT: f64 = 20.0;
pub const DRIVER_DISTANCE_MIN: f64 = 0.0;
pub const DRIVER_DISTANCE_MAX: f64 = 100.0;

// 1.7.1 multi-standard compliance. The legacy bool `rule_qualified` stays the
// authoritative 1.7.0 answer; the additional standards are pre-evaluated once
// at trace time into one byte per event, because the reader no longer sees the
// mirror direction, the signed driver vertical angle or the sun-mask angle.
pub const STANDARD_LEGACY: u8 = 0;
pub const STANDARD_CN_NATIONAL: u8 = 1;
pub const STANDARD_CN_SHANGHAI: u8 = 2;
pub const STANDARD_DE_LAI: u8 = 3;
/// CN GB 55016 / GB/T 18091 window geometry qualifies.
pub const STANDARD_FLAG_CN_NATIONAL: u8 = 1 << 0;
/// Shanghai 2024 geometry plus the 2000/4000 cd/m^2 two-tier luminance.
pub const STANDARD_FLAG_CN_SHANGHAI: u8 = 1 << 1;
/// German LAI geometry (sun-mask applied separately via the bit below).
pub const STANDARD_FLAG_DE_LAI: u8 = 1 << 2;
/// The reflected ray and the direct sun are within the LAI 10 deg mask.
pub const STANDARD_FLAG_SUN_MASK_10: u8 = 1 << 3;
/// Shanghai 2024 luminance violation in the window's applicable angle cone.
///
/// This is deliberately a separate bit from `STANDARD_FLAG_CN_SHANGHAI`, whose
/// historical meaning is "event eligible for the Shanghai duration filter".
/// S2 combines a duration violation with this luminance violation using OR;
/// the duration filter itself never uses this new bit. Stored only on new
/// solves, so a corrected reader cannot mistake an old event stream for the
/// new semantics.
pub const STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED: u8 = 1 << 4;
/// German LAI sun-masking threshold (degrees).
pub const SUN_MASK_DEGREES: f64 = 10.0;
/// Shanghai 2024 luminance limits (strictly-below is legal).
pub const SHANGHAI_NEAR_LUMINANCE: f64 = 2000.0;
pub const SHANGHAI_MID_LUMINANCE: f64 = 4000.0;
pub const SHANGHAI_NEAR_MAX_THETA: f64 = 15.0;
pub const SHANGHAI_MID_MAX_THETA: f64 = 30.0;

pub const S2_TIER_NOT_APPLICABLE: u8 = 0;
pub const S2_TIER_NEAR: u8 = 1;
pub const S2_TIER_MID: u8 = 2;
/// Time-qualified 30–45 degree events have no Shanghai luminance limit.
pub const S2_TIER_HIGH: u8 = 3;

/// Exact solve-time S2 evidence carried only through candidate acceptance.
/// The persistent EventStore reduces these rows to one fixed-size row per detector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct S2EventEvidence {
    pub luminance: f64,
    pub elevation_deg: f64,
    pub first_face: u32,
    pub tier: u8,
}

impl Default for S2EventEvidence {
    fn default() -> Self {
        Self {
            luminance: 0.0,
            elevation_deg: f64::NAN,
            first_face: u32::MAX,
            tier: S2_TIER_NOT_APPLICABLE,
        }
    }
}

impl S2EventEvidence {
    pub fn new(direction: [f64; 3], luminance: f64, first_face: u32) -> Self {
        let elevation_deg = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
        Self::new_with_elevation(luminance, first_face, elevation_deg)
    }

    /// 1.12.1: exact same tier rule with the elevation shared from
    /// `event_geom_angles` (same expression on the same rule direction).
    pub fn new_with_elevation(
        luminance: f64,
        first_face: u32,
        elevation_deg: f64,
    ) -> Self {
        let tier = if !(WINDOW_ELEVATION_MIN..=WINDOW_ELEVATION_MAX).contains(&elevation_deg) {
            S2_TIER_NOT_APPLICABLE
        } else if elevation_deg + 1.0e-9 < SHANGHAI_NEAR_MAX_THETA {
            S2_TIER_NEAR
        } else if elevation_deg <= SHANGHAI_MID_MAX_THETA + 1.0e-9 {
            S2_TIER_MID
        } else {
            S2_TIER_HIGH
        };
        Self { luminance, elevation_deg, first_face, tier }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct S2WorstEvent {
    pub detector: u32,
    pub time_index: u32,
    pub sequence_index: u32,
    pub first_face: u32,
    pub tier: u8,
    pub luminance: f64,
    pub limit: f64,
    pub excess_ratio: f64,
    pub elevation_deg: f64,
}

impl S2WorstEvent {
    /// Cross-tier severity is the excess ratio; absolute B is only the tie-break.
    /// Remaining ties use the earliest physical key for deterministic evidence.
    pub fn supersedes(&self, other: &Self) -> bool {
        if self.excess_ratio != other.excess_ratio {
            return self.excess_ratio > other.excess_ratio;
        }
        if self.luminance != other.luminance {
            return self.luminance > other.luminance;
        }
        (self.time_index, self.detector, self.sequence_index, self.first_face)
            < (other.time_index, other.detector, other.sequence_index, other.first_face)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct S2EvidenceRow {
    pub peak_b_0_15: f64,
    pub peak_b_15_30: f64,
    pub worst_luminance: Option<S2WorstEvent>,
}

impl S2EvidenceRow {
    pub fn merge(&mut self, other: &Self) {
        self.peak_b_0_15 = self.peak_b_0_15.max(other.peak_b_0_15);
        self.peak_b_15_30 = self.peak_b_15_30.max(other.peak_b_15_30);
        if let Some(candidate) = other.worst_luminance {
            if self.worst_luminance
                .is_none_or(|current| candidate.supersedes(&current))
            {
                self.worst_luminance = Some(candidate);
            }
        }
    }

    pub(crate) fn observe(
        &mut self,
        detector: u32,
        time_index: u32,
        sequence_index: u32,
        standard_flags: u8,
        evidence: &S2EventEvidence,
    ) {
        match evidence.tier {
            S2_TIER_NEAR => self.peak_b_0_15 = self.peak_b_0_15.max(evidence.luminance),
            S2_TIER_MID => self.peak_b_15_30 = self.peak_b_15_30.max(evidence.luminance),
            _ => {}
        }
        if standard_flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED == 0 {
            return;
        }
        let limit = match evidence.tier {
            S2_TIER_NEAR => SHANGHAI_NEAR_LUMINANCE,
            S2_TIER_MID => SHANGHAI_MID_LUMINANCE,
            _ => return,
        };
        let candidate = S2WorstEvent {
            detector,
            time_index,
            sequence_index,
            first_face: evidence.first_face,
            tier: evidence.tier,
            luminance: evidence.luminance,
            limit,
            excess_ratio: evidence.luminance / limit,
            elevation_deg: evidence.elevation_deg,
        };
        if self.worst_luminance
            .is_none_or(|current| candidate.supersedes(&current))
        {
            self.worst_luminance = Some(candidate);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct S2EvidenceStore {
    pub available: bool,
    pub rows: Vec<S2EvidenceRow>,
}

impl S2EvidenceStore {
    fn from_events(events: &EventColumns, detector_count: u32) -> Self {
        let mut store = Self {
            available: events.s2_evidence_available,
            rows: if events.s2_evidence_available {
                vec![S2EvidenceRow::default(); detector_count as usize]
            } else {
                Vec::new()
            },
        };
        if !store.available {
            return store;
        }
        let count = events.len();
        // 1.12.1: large event stores reduce S2 evidence in parallel. Each
        // shard visits its contiguous input range in order and merges its
        // per-detector rows in ascending shard order; S2WorstEvent::supersedes
        // is strict, so exact ties keep the earliest input event as before.
        let threads = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .clamp(1, 8)
            .min(count.div_ceil(250_000).max(1));
        if threads <= 1 || count < 500_000 {
            for index in 0..count {
                let detector = events.detector_index[index];
                store.rows[detector as usize].observe(
                    detector,
                    events.time_index[index],
                    events.sequence_index[index],
                    events.standard_flags[index],
                    &events.s2_evidence[index],
                );
            }
            return store;
        }
        let detectors = detector_count as usize;
        let shard_size = count.div_ceil(threads);
        let partials: Vec<Vec<S2EvidenceRow>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(threads);
            let mut start = 0;
            while start < count {
                let end = (start + shard_size).min(count);
                handles.push(scope.spawn(move || {
                    let mut rows = vec![S2EvidenceRow::default(); detectors];
                    for index in start..end {
                        let detector = events.detector_index[index];
                        rows[detector as usize].observe(
                            detector,
                            events.time_index[index],
                            events.sequence_index[index],
                            events.standard_flags[index],
                            &events.s2_evidence[index],
                        );
                    }
                    rows
                }));
                start = end;
            }
            handles
                .into_iter()
                .map(|handle| handle.join().expect("S2 evidence shard"))
                .collect()
        });
        for rows in partials {
            for (slot, row) in rows.iter().enumerate() {
                store.rows[slot].merge(row);
            }
        }
        store
    }

    pub fn memory_bytes(&self) -> usize {
        self.rows.len() * std::mem::size_of::<S2EvidenceRow>()
    }
}

/// 1.7.3: compact per-event geometry for the native metrics reader.
///
/// The patch group id and the bounce count share one word (30 + 2 bits) so the
/// row stays 28 bytes; `patch_group_id()` / `bounce_count()` are the accessors.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventGeomMeta {
    /// ||p_hit1 - p_obs|| in metres.
    pub first_hit_dist_m: f32,
    /// Signed elevation of the observer -> first-hit ray, degrees.
    pub theta_elev_deg: f32,
    /// Angle between that ray and the sun direction, degrees.
    pub theta_sun_deg: f32,
    /// Projected solid angle of the first-hit coplanar patch, steradians.
    pub omega_patch_sr: f32,
    /// min(1, omega_patch / omega_sun), 0..=1.
    pub fill_ratio: f32,
    /// Signed horizontal angle in the driver view frame, degrees.
    pub horizontal_deg: f32,
    /// Low 30 bits: coplanar patch group id; top 2 bits: bounce count.
    pub group_and_bounce: u32,
}

impl EventGeomMeta {
    pub const GROUP_MASK: u32 = 0x3FFF_FFFF;

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        first_hit_dist_m: f32,
        theta_elev_deg: f32,
        theta_sun_deg: f32,
        omega_patch_sr: f32,
        fill_ratio: f32,
        horizontal_deg: f32,
        patch_group_id: u32,
        bounce_count: u8,
    ) -> Self {
        Self {
            first_hit_dist_m,
            theta_elev_deg,
            theta_sun_deg,
            omega_patch_sr,
            fill_ratio,
            horizontal_deg,
            group_and_bounce: (patch_group_id & Self::GROUP_MASK)
                | (u32::from(bounce_count.min(3)) << 30),
        }
    }

    pub fn patch_group_id(&self) -> u32 {
        self.group_and_bounce & Self::GROUP_MASK
    }

    pub fn bounce_count(&self) -> u8 {
        (self.group_and_bounce >> 30) as u8
    }
}

/// Build one metadata row from the candidate's first-hit geometry.
///
/// `direction` is the unit observer -> first-hit ray, `sun` the unit vector
/// towards the sun, `normal` the first-hit coplanar patch normal and `area`
/// its connected patch area. Missing patch data keeps the legacy ideal-mirror
/// fill of 1.0 so the row never poisons the aggregate means with NaN.
/// 1.12.1: elevation and sun-angle pair shared by geometry metadata and S2
/// evidence for one already-evaluated rule direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeomAngles {
    pub elevation_deg: f64,
    pub theta_sun_deg: f64,
}

/// Compute the exact elevation and observer->first-hit angle to the sun.
pub fn event_geom_angles(direction: [f64; 3], sun: [f64; 3]) -> GeomAngles {
    let elevation_deg = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
    let sun_cosine = (direction[0] * sun[0]
        + direction[1] * sun[1]
        + direction[2] * sun[2])
        .clamp(-1.0, 1.0);
    GeomAngles {
        elevation_deg,
        theta_sun_deg: sun_cosine.acos().to_degrees(),
    }
}

/// Build geometry metadata from precomputed direction angles and horizontal
/// driver-frame angle. Every arithmetic operation matches `event_geom_meta`.
#[allow(clippy::too_many_arguments)]
pub fn event_geom_meta_with_angles(
    direction: [f64; 3],
    first_hit_dist_m: f64,
    patch_area_m2: Option<(f64, [f64; 3])>,
    patch_group_id: Option<u32>,
    bounce_count: u8,
    omega_sun: f64,
    angles: GeomAngles,
    horizontal_deg: f64,
) -> EventGeomMeta {
    let (omega, fill) = match patch_area_m2 {
        Some((area, normal)) if first_hit_dist_m.is_finite() && first_hit_dist_m > 0.0 => {
            let cosine = (normal[0] * direction[0]
                + normal[1] * direction[1]
                + normal[2] * direction[2])
                .abs();
            let omega = area * cosine / (first_hit_dist_m * first_hit_dist_m);
            let fill = if omega_sun > 0.0 {
                (omega / omega_sun).clamp(0.0, 1.0)
            } else {
                1.0
            };
            (omega, fill)
        }
        _ => (f64::NAN, 1.0),
    };
    EventGeomMeta::new(
        first_hit_dist_m as f32,
        angles.elevation_deg as f32,
        angles.theta_sun_deg as f32,
        omega as f32,
        fill as f32,
        horizontal_deg as f32,
        patch_group_id.unwrap_or(0),
        bounce_count,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn event_geom_meta(
    direction: [f64; 3],
    sun: [f64; 3],
    eye: [f64; 3],
    first_hit_dist_m: f64,
    patch_area_m2: Option<(f64, [f64; 3])>,
    patch_group_id: Option<u32>,
    bounce_count: u8,
    omega_sun: f64,
) -> EventGeomMeta {
    let angles = event_geom_angles(direction, sun);
    let horizontal_deg = DetectorViewFrame::new(eye).horizontal_deg(direction);
    event_geom_meta_with_angles(
        direction,
        first_hit_dist_m,
        patch_area_m2,
        patch_group_id,
        bounce_count,
        omega_sun,
        angles,
        horizontal_deg,
    )
}

/// Columnar candidates produced by the closed loop, before the disk filter.
///
/// Row: detector u32, time u32, angle f32, luminance f32, theta f32,
/// severity u8, rule_qualified u8 = 22 bytes plus the 4-byte solar-disk fill
/// ratio. No mirror direction, faces or driver angles: their outcomes are
/// already folded into the row.
#[derive(Clone, Debug, Default)]
pub struct CandidateColumns {
    pub detector_index: Vec<u32>,
    pub sequence_index: Vec<u32>,
    pub time_index: Vec<u32>,
    pub angle_error_degrees: Vec<f32>,
    pub luminance: Vec<f32>,
    pub theta: Vec<f32>,
    pub severity: Vec<u8>,
    pub rule_qualified: Vec<u8>,
    /// 1.7.1: pre-evaluated CN / Shanghai / LAI qualification + sun mask.
    pub standard_flags: Vec<u8>,
    /// Fraction of the solar disk the reflecting patch fills (0..=1).
    pub fill_ratio: Vec<f32>,
    /// 1.9.0: per-candidate acceptance limit in degrees. `-1` means the legacy
    /// `solar_disk + 1e-5`; fine-facet candidates set `solar + 2 beta`.
    pub accept_limit_deg: Vec<f32>,
    /// 1.7.3: one geometry row per candidate in full (non-summary) mode.
    /// Empty in `summary_only` solves and in legacy test fixtures.
    pub geom: Vec<EventGeomMeta>,
    /// Optional max(0, receiver_normal · direction) for projected irradiance.
    pub receiver_cosine: Vec<f32>,
    /// Temporary exact S2 evidence, reduced to O(D) by EventStore::new.
    pub s2_evidence: Vec<S2EventEvidence>,
    pub s2_evidence_available: bool,
}

impl CandidateColumns {
    pub fn len(&self) -> usize {
        self.detector_index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.detector_index.is_empty()
    }

    /// 1.12.1: reserve every column used by the production Stage 3 path once,
    /// avoiding repeated growth/reallocation across millions of events.
    pub fn reserve_production(
        &mut self,
        capacity: usize,
        include_geom: bool,
        include_receiver_cosine: bool,
        include_s2_evidence: bool,
    ) {
        self.detector_index.reserve(capacity);
        self.sequence_index.reserve(capacity);
        self.time_index.reserve(capacity);
        self.angle_error_degrees.reserve(capacity);
        self.luminance.reserve(capacity);
        self.theta.reserve(capacity);
        self.severity.reserve(capacity);
        self.rule_qualified.reserve(capacity);
        self.standard_flags.reserve(capacity);
        self.fill_ratio.reserve(capacity);
        self.accept_limit_deg.reserve(capacity);
        if include_geom {
            self.geom.reserve(capacity);
        }
        if include_receiver_cosine {
            self.receiver_cosine.reserve(capacity);
        }
        if include_s2_evidence {
            self.s2_evidence.reserve(capacity);
        }
    }

    /// Validate the column contract before any direct indexing in acceptance.
    /// Empty optional columns retain the legacy defaults; partially populated
    /// optional columns are rejected rather than silently mixed with defaults.
    pub fn validate(&self) -> Result<()> {
        let count = self.len();
        for (name, length) in [
            ("sequence_index", self.sequence_index.len()),
            ("time_index", self.time_index.len()),
            ("angle_error_degrees", self.angle_error_degrees.len()),
            ("luminance", self.luminance.len()),
            ("theta", self.theta.len()),
            ("severity", self.severity.len()),
            ("rule_qualified", self.rule_qualified.len()),
        ] {
            if length != count {
                return Err(Error::shape(
                    "candidates",
                    format!("{name} has {length} entries, detector_index has {count}"),
                ));
            }
        }
        for (name, length) in [
            ("standard_flags", self.standard_flags.len()),
            ("fill_ratio", self.fill_ratio.len()),
            ("accept_limit_deg", self.accept_limit_deg.len()),
            ("geom", self.geom.len()),
            ("receiver_cosine", self.receiver_cosine.len()),
            ("s2_evidence", self.s2_evidence.len()),
        ] {
            if length != 0 && length != count {
                return Err(Error::shape(
                    "candidates",
                    format!(
                        "{name} has {length} entries, expected 0 or detector_index length {count}"
                    ),
                ));
            }
        }
        if self.s2_evidence_available && count > 0 && self.s2_evidence.len() != count {
            return Err(Error::shape(
                "candidates",
                "enabled S2 evidence must have one row per candidate",
            ));
        }
        if !self.s2_evidence_available && !self.s2_evidence.is_empty() {
            return Err(Error::shape(
                "candidates",
                "S2 evidence rows require s2_evidence_available",
            ));
        }
        for (name, values) in [
            ("angle_error_degrees", &self.angle_error_degrees),
            ("luminance", &self.luminance),
        ] {
            if let Some((index, value)) = values
                .iter()
                .copied()
                .enumerate()
                .find(|(_, value)| !value.is_finite())
            {
                return Err(Error::invalid(
                    "candidates",
                    format!("{name}[{index}] must be finite, got {value}"),
                ));
            }
        }
        for (index, &value) in self.theta.iter().enumerate() {
            if value.is_infinite() {
                return Err(Error::invalid(
                    "candidates",
                    format!("theta[{index}] must be finite or NaN for gaze-independent window metrics"),
                ));
            }
        }
        for (index, &value) in self.fill_ratio.iter().enumerate() {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(Error::invalid(
                    "candidates",
                    format!("fill_ratio[{index}] must be finite and within [0, 1], got {value}"),
                ));
            }
        }
        for (index, &value) in self.receiver_cosine.iter().enumerate() {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(Error::invalid(
                    "candidates",
                    format!("receiver_cosine[{index}] must be finite and within [0, 1], got {value}"),
                ));
            }
        }
        for (index, &value) in self.accept_limit_deg.iter().enumerate() {
            if !value.is_finite() || (value < 0.0 && value != -1.0) {
                return Err(Error::invalid(
                    "candidates",
                    format!(
                        "accept_limit_deg[{index}] must be finite and nonnegative, or -1 for legacy, got {value}"
                    ),
                ));
            }
        }
        for (index, &value) in self.severity.iter().enumerate() {
            if value > STRONG {
                return Err(Error::invalid(
                    "candidates",
                    format!("severity[{index}] must be 0, 1 or 2, got {value}"),
                ));
            }
        }
        for (index, &value) in self.rule_qualified.iter().enumerate() {
            if value > 1 {
                return Err(Error::invalid(
                    "candidates",
                    format!("rule_qualified[{index}] must be 0 or 1, got {value}"),
                ));
            }
        }
        Ok(())
    }

    pub fn push(
        &mut self,
        detector_index: u32,
        sequence_index: u32,
        time_index: u32,
        angle_error_degrees: f64,
        luminance: f64,
        theta: f64,
        severity: u8,
        rule_qualified: bool,
        standard_flags: u8,
    ) {
        self.detector_index.push(detector_index);
        self.sequence_index.push(sequence_index);
        self.time_index.push(time_index);
        self.angle_error_degrees.push(angle_error_degrees as f32);
        self.luminance.push(luminance as f32);
        self.theta.push(theta as f32);
        self.severity.push(severity);
        self.rule_qualified.push(u8::from(rule_qualified));
        self.standard_flags.push(standard_flags);
        // Default: an ideal mirror shows the whole solar disk. The closed loop
        // overwrites this with the coplanar-patch fill ratio.
        self.fill_ratio.push(1.0);
        // 1.9.0: -1 keeps the legacy `solar_disk + 1e-5` acceptance limit.
        self.accept_limit_deg.push(-1.0);
    }

    pub fn append(&mut self, other: &mut CandidateColumns) {
        self.detector_index.append(&mut other.detector_index);
        self.sequence_index.append(&mut other.sequence_index);
        self.time_index.append(&mut other.time_index);
        self.angle_error_degrees.append(&mut other.angle_error_degrees);
        self.luminance.append(&mut other.luminance);
        self.theta.append(&mut other.theta);
        self.severity.append(&mut other.severity);
        self.rule_qualified.append(&mut other.rule_qualified);
        self.standard_flags.append(&mut other.standard_flags);
        self.fill_ratio.append(&mut other.fill_ratio);
        self.accept_limit_deg.append(&mut other.accept_limit_deg);
        self.geom.append(&mut other.geom);
        self.receiver_cosine.append(&mut other.receiver_cosine);
        self.s2_evidence.append(&mut other.s2_evidence);
        self.s2_evidence_available |= other.s2_evidence_available;
    }

    pub fn memory_bytes(&self) -> usize {
        self.detector_index.len() * 4
            + self.sequence_index.len() * 4
            + self.time_index.len() * 4
            + self.angle_error_degrees.len() * 4
            + self.luminance.len() * 4
            + self.theta.len() * 4
            + self.severity.len()
            + self.rule_qualified.len()
            + self.standard_flags.len()
            + self.fill_ratio.len() * 4
            + self.accept_limit_deg.len() * 4
            + self.geom.len() * std::mem::size_of::<EventGeomMeta>()
            + self.receiver_cosine.len() * 4
            + self.s2_evidence.len() * std::mem::size_of::<S2EventEvidence>()
    }
}

/// Columnar events consumed by the Annual and HOY readers.
///
/// Row: detector u32, time u32, severity u8, rule u8, luminance f32,
/// theta f32 = 22 bytes, plus 2 bytes of solar-disk fill ratio for the
/// CIE 146 reader (T3: 113.5M events -> 227 MB). `time_index` addresses the
/// catalog sample, which supplies `hoy` and the wall-clock instant.
#[derive(Clone, Debug, Default)]
pub struct EventColumns {
    pub detector_index: Vec<u32>,
    pub sequence_index: Vec<u32>,
    pub time_index: Vec<u32>,
    pub severity: Vec<u8>,
    pub rule_qualified: Vec<u8>,
    /// 1.7.1: per-event standard qualification bits (see STANDARD_FLAG_*).
    pub standard_flags: Vec<u8>,
    pub luminance: Vec<f32>,
    pub theta: Vec<f32>,
    /// Solar-disk fill ratio quantised to u16 (0..=65535 == 0..=1).
    pub fill_ratio_u16: Vec<u16>,
    /// 1.7.3: per-event geometry, one row per event in full solves. Empty in
    /// `summary_only` streaming and in the legacy test fixtures.
    pub geom: Vec<EventGeomMeta>,
    /// Optional receiver-plane projection carried through acceptance.
    pub receiver_cosine: Vec<f32>,
    /// Temporary exact S2 evidence, consumed by EventStore::new.
    pub s2_evidence: Vec<S2EventEvidence>,
    pub s2_evidence_available: bool,
}

impl EventColumns {
    pub fn len(&self) -> usize {
        self.detector_index.len()
    }

    /// Split the block at `at`, keeping `[..at]` here and returning `[at..]`.
    /// Used by the 1.6.0 summary stream to detach one chunk's rows.
    pub fn split_off(&mut self, at: usize) -> EventColumns {
        EventColumns {
            detector_index: self.detector_index.split_off(at),
            sequence_index: self.sequence_index.split_off(at),
            time_index: self.time_index.split_off(at),
            severity: self.severity.split_off(at),
            rule_qualified: self.rule_qualified.split_off(at),
            standard_flags: self.standard_flags.split_off(at),
            luminance: self.luminance.split_off(at),
            theta: self.theta.split_off(at),
            fill_ratio_u16: self.fill_ratio_u16.split_off(at),
            geom: self.geom.split_off(at.min(self.geom.len())),
            receiver_cosine: self.receiver_cosine.split_off(at.min(self.receiver_cosine.len())),
            s2_evidence: self.s2_evidence.split_off(at.min(self.s2_evidence.len())),
            s2_evidence_available: self.s2_evidence_available,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.detector_index.is_empty()
    }

    pub fn push(
        &mut self,
        detector_index: u32,
        sequence_index: u32,
        time_index: u32,
        severity: u8,
        rule_qualified: bool,
        luminance: f32,
        theta: f32,
    ) {
        self.push_with_fill(
            detector_index, sequence_index, time_index, severity,
            rule_qualified, luminance, theta, 1.0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_with_fill(
        &mut self,
        detector_index: u32,
        sequence_index: u32,
        time_index: u32,
        severity: u8,
        rule_qualified: bool,
        luminance: f32,
        theta: f32,
        fill_ratio: f64,
    ) {
        self.push_full(
            detector_index, sequence_index, time_index, severity,
            rule_qualified, luminance, theta, fill_ratio, 0,
        );
    }

    /// 1.7.1 acceptance path: fill ratio plus the pre-evaluated standard bits.
    #[allow(clippy::too_many_arguments)]
    pub fn push_with_standard(
        &mut self,
        detector_index: u32,
        sequence_index: u32,
        time_index: u32,
        severity: u8,
        rule_qualified: bool,
        luminance: f32,
        theta: f32,
        fill_ratio: f64,
        standard_flags: u8,
    ) {
        self.push_full(
            detector_index, sequence_index, time_index, severity,
            rule_qualified, luminance, theta, fill_ratio, standard_flags,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_full(
        &mut self,
        detector_index: u32,
        sequence_index: u32,
        time_index: u32,
        severity: u8,
        rule_qualified: bool,
        luminance: f32,
        theta: f32,
        fill_ratio: f64,
        standard_flags: u8,
    ) {
        self.detector_index.push(detector_index);
        self.sequence_index.push(sequence_index);
        self.time_index.push(time_index);
        self.severity.push(severity);
        self.rule_qualified.push(u8::from(rule_qualified));
        self.standard_flags.push(standard_flags);
        self.luminance.push(luminance);
        self.theta.push(theta);
        self.fill_ratio_u16.push(crate::disability_glare::quantize_fill_ratio(fill_ratio));
    }

    pub fn append(&mut self, other: &mut EventColumns) {
        self.detector_index.append(&mut other.detector_index);
        self.sequence_index.append(&mut other.sequence_index);
        self.time_index.append(&mut other.time_index);
        self.severity.append(&mut other.severity);
        self.rule_qualified.append(&mut other.rule_qualified);
        self.standard_flags.append(&mut other.standard_flags);
        self.luminance.append(&mut other.luminance);
        self.theta.append(&mut other.theta);
        self.fill_ratio_u16.append(&mut other.fill_ratio_u16);
        self.geom.append(&mut other.geom);
        self.receiver_cosine.append(&mut other.receiver_cosine);
        self.s2_evidence.append(&mut other.s2_evidence);
        self.s2_evidence_available |= other.s2_evidence_available;
    }

    pub fn memory_bytes(&self) -> usize {
        self.detector_index.len() * 4
            + self.sequence_index.len() * 4
            + self.time_index.len() * 4
            + self.severity.len()
            + self.rule_qualified.len()
            + self.standard_flags.len()
            + self.luminance.len() * 4
            + self.theta.len() * 4
            + self.fill_ratio_u16.len() * 2
            + self.geom.len() * std::mem::size_of::<EventGeomMeta>()
            + self.receiver_cosine.len() * 4
            + self.s2_evidence.len() * std::mem::size_of::<S2EventEvidence>()
    }

    fn validate(&self) -> Result<()> {
        let count = self.len();
        for (name, length) in [
            ("sequence_index", self.sequence_index.len()),
            ("time_index", self.time_index.len()),
            ("severity", self.severity.len()),
            ("rule_qualified", self.rule_qualified.len()),
            ("standard_flags", self.standard_flags.len()),
            ("luminance", self.luminance.len()),
            ("theta", self.theta.len()),
            ("fill_ratio_u16", self.fill_ratio_u16.len()),
        ] {
            if length != count {
                return Err(Error::shape(
                    "events",
                    format!("{name} has {length} entries, detector_index has {count}"),
                ));
            }
        }
        if !self.geom.is_empty() && self.geom.len() != count {
            return Err(Error::shape(
                "events",
                format!(
                    "geom has {} entries, detector_index has {count}",
                    self.geom.len()
                ),
            ));
        }
        if !self.receiver_cosine.is_empty() && self.receiver_cosine.len() != count {
            return Err(Error::shape(
                "events",
                format!(
                    "receiver_cosine has {} entries, detector_index has {count}",
                    self.receiver_cosine.len()
                ),
            ));
        }
        if self.s2_evidence_available && count > 0 && self.s2_evidence.len() != count {
            return Err(Error::shape(
                "events",
                "enabled S2 evidence must have one row per event",
            ));
        }
        if !self.s2_evidence_available && !self.s2_evidence.is_empty() {
            return Err(Error::shape(
                "events",
                "S2 evidence rows require s2_evidence_available",
            ));
        }
        Ok(())
    }
}

/// Events plus the two counting-sort indexes the Annual/HOY readers use.
#[derive(Clone, Debug, Default)]
pub struct EventStore {
    pub events: EventColumns,
    pub s2_evidence: S2EvidenceStore,
    pub detector_count: u32,
    pub time_count: u32,
    pub time_step_minutes: f64,
    pub by_detector_offset: Vec<u32>,
    pub by_detector_events: Vec<u32>,
    pub by_time_offset: Vec<u32>,
    pub by_time_events: Vec<u32>,
}

/// 1.12.1 opt-in build breakdown for Step 0 profiling.
#[derive(Clone, Copy, Debug, Default)]
pub struct EventStoreBuildTimings {
    pub validate_seconds: f64,
    pub range_seconds: f64,
    pub s2_seconds: f64,
    pub index_seconds: f64,
}

impl EventStore {
    pub fn new(
        events: EventColumns,
        detector_count: u32,
        time_count: u32,
        time_step_minutes: f64,
    ) -> Result<Self> {
        Self::new_with_timings(events, detector_count, time_count, time_step_minutes)
            .map(|(store, _)| store)
    }

    pub fn new_with_timings(
        events: EventColumns,
        detector_count: u32,
        time_count: u32,
        time_step_minutes: f64,
    ) -> Result<(Self, EventStoreBuildTimings)> {
        let build_started = std::time::Instant::now();
        events.validate()?;
        let validate_seconds = build_started.elapsed().as_secs_f64();
        if !time_step_minutes.is_finite() || time_step_minutes <= 0.0 {
            return Err(Error::invalid(
                "time_step_minutes",
                "must be a finite positive number",
            ));
        }
        let range_started = std::time::Instant::now();
        let count = events.len();
        let detector_buckets = detector_count as usize + 1;
        let time_buckets = time_count as usize + 1;
        let mut by_detector_offset = vec![0_u32; detector_buckets];
        let mut detector_sorted = true;
        let mut previous_detector = 0_u32;
        for (index, &detector) in events.detector_index.iter().enumerate() {
            if detector >= detector_count {
                return Err(Error::invalid(
                    "detector_index",
                    format!("{detector} is outside {detector_count} detectors"),
                ));
            }
            if index > 0 && detector < previous_detector {
                detector_sorted = false;
            }
            previous_detector = detector;
            by_detector_offset[detector as usize + 1] += 1;
        }
        let mut by_time_offset = vec![0_u32; time_buckets];
        let mut time_sorted = true;
        let mut previous_time = 0_u32;
        for (index, &time) in events.time_index.iter().enumerate() {
            if time >= time_count {
                return Err(Error::invalid(
                    "time_index",
                    format!("{time} is outside {time_count} times"),
                ));
            }
            if index > 0 && time < previous_time {
                time_sorted = false;
            }
            previous_time = time;
            by_time_offset[time as usize + 1] += 1;
        }
        for slot in 0..detector_count as usize {
            by_detector_offset[slot + 1] += by_detector_offset[slot];
        }
        for slot in 0..time_count as usize {
            by_time_offset[slot + 1] += by_time_offset[slot];
        }
        let range_seconds = range_started.elapsed().as_secs_f64();
        let s2_started = std::time::Instant::now();
        let s2_evidence = S2EvidenceStore::from_events(&events, detector_count);
        let s2_seconds = s2_started.elapsed().as_secs_f64();
        let index_started = std::time::Instant::now();
        let by_detector_events = if detector_sorted {
            // Detector order is already monotonic: the event ids per bucket
            // are simply the input positions in order.
            (0..count as u32).collect()
        } else {
            let mut cursor = by_detector_offset.clone();
            let mut ids = vec![0_u32; count];
            for (id, &detector) in events.detector_index.iter().enumerate() {
                let slot = cursor[detector as usize] as usize;
                ids[slot] = id as u32;
                cursor[detector as usize] += 1;
            }
            ids
        };
        let by_time_events = if time_sorted {
            (0..count as u32).collect()
        } else {
            let mut cursor = by_time_offset.clone();
            let mut ids = vec![0_u32; count];
            for (id, &time) in events.time_index.iter().enumerate() {
                let slot = cursor[time as usize] as usize;
                ids[slot] = id as u32;
                cursor[time as usize] += 1;
            }
            ids
        };
        let index_seconds = index_started.elapsed().as_secs_f64();
        Ok((Self {
            events,
            s2_evidence,
            detector_count,
            time_count,
            time_step_minutes,
            by_detector_offset,
            by_detector_events,
            by_time_offset,
            by_time_events,
        }, EventStoreBuildTimings {
            validate_seconds,
            range_seconds,
            s2_seconds,
            index_seconds,
        }))
    }

    /// Event ids of one detector, in input order.
    pub fn events_of_detector(&self, detector: u32) -> &[u32] {
        let slot = detector as usize;
        let start = self.by_detector_offset[slot] as usize;
        let end = self.by_detector_offset[slot + 1] as usize;
        &self.by_detector_events[start..end]
    }

    /// Event ids of one catalog instant, in input order.
    pub fn events_at_time(&self, time: u32) -> &[u32] {
        let slot = time as usize;
        let start = self.by_time_offset[slot] as usize;
        let end = self.by_time_offset[slot + 1] as usize;
        &self.by_time_events[start..end]
    }

    pub fn memory_bytes(&self) -> usize {
        self.events.memory_bytes()
            + self.s2_evidence.memory_bytes()
            + self.by_detector_offset.len() * 4
            + self.by_detector_events.len() * 4
            + self.by_time_offset.len() * 4
            + self.by_time_events.len() * 4
    }
}

fn dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn unit(value: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(value, value).sqrt();
    if !length.is_finite() || length <= 1.0e-15 {
        return None;
    }
    Some([value[0] / length, value[1] / length, value[2] / length])
}

fn cross(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

pub fn classify_glare(theta: f64, luminance: f64) -> u8 {
    let tolerance = 1.0e-12 * luminance.abs().max(1.0);
    if theta < 15.0 {
        if luminance < 1500.0 - tolerance {
            return ACCEPTABLE;
        }
        if luminance < 2000.0 - tolerance {
            return SLIGHT;
        }
        return STRONG;
    }
    if theta <= 30.0 {
        if luminance < 2000.0 - tolerance {
            return ACCEPTABLE;
        }
        if luminance < 4000.0 - tolerance {
            return SLIGHT;
        }
        return STRONG;
    }
    ACCEPTABLE
}

/// Precomputed right/up/forward basis of the driver view frame. The frame
/// depends only on the gaze vector; caching it per detector preserves the
/// exact `driver_view_angles` arithmetic while avoiding two vector units and
/// two cross products per event.
#[derive(Clone, Copy, Debug)]
pub struct DetectorViewFrame {
    forward: [f64; 3],
    horizontal_forward: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
}

impl DetectorViewFrame {
    pub fn new(forward: [f64; 3]) -> Self {
        let mut horizontal_forward = [forward[0], forward[1], 0.0];
        let length = (horizontal_forward[0] * horizontal_forward[0]
            + horizontal_forward[1] * horizontal_forward[1]).sqrt();
        if length <= 1.0e-15 {
            horizontal_forward = [1.0, 0.0, 0.0];
        } else {
            horizontal_forward = [
                horizontal_forward[0] / length,
                horizontal_forward[1] / length,
                0.0,
            ];
        }
        let right = unit(cross(horizontal_forward, [0.0, 0.0, 1.0]))
            .unwrap_or([1.0, 0.0, 0.0]);
        let up = unit(cross(right, forward)).unwrap_or([0.0, 0.0, 1.0]);
        Self { forward, horizontal_forward, right, up }
    }

    pub fn angles(&self, direction: [f64; 3]) -> (f64, f64) {
        let horizontal = dot(direction, self.right)
            .atan2(dot(direction, self.horizontal_forward));
        let vertical = dot(direction, self.up)
            .atan2(dot(direction, self.forward));
        (horizontal.to_degrees(), vertical.to_degrees())
    }

    pub fn horizontal_deg(&self, direction: [f64; 3]) -> f64 {
        dot(direction, self.right)
            .atan2(dot(direction, self.horizontal_forward))
            .to_degrees()
    }
}

/// Horizontal/vertical angles of a ray in the driver view frame;
/// mirrors events._driver_view_angles. Both values keep their sign (1.7.1):
/// the legacy rule takes their absolute value, while the CN standard needs
/// the upward-only `0 <= vertical <= 20` form.
pub fn driver_view_angles(direction: [f64; 3], forward: [f64; 3]) -> (f64, f64) {
    DetectorViewFrame::new(forward).angles(direction)
}

/// Mirror of events.driver_prohibited for one already classified candidate.
pub fn driver_prohibited(severity: u8, horizontal: f64, vertical: f64,
                         distance: f64) -> bool {
    if severity < SLIGHT {
        return false;
    }
    if !horizontal.is_finite() || !vertical.is_finite() {
        return false;
    }
    if horizontal.abs() > DRIVER_HORIZONTAL_LIMIT
        || vertical.abs() > DRIVER_VERTICAL_LIMIT {
        return false;
    }
    if !distance.is_finite() {
        return false;
    }
    (DRIVER_DISTANCE_MIN..=DRIVER_DISTANCE_MAX).contains(&distance)
}

/// Evaluate a candidate's disk-independent fields once: theta, luminance,
/// severity, the legacy rule outcome and the 1.7.1 multi-standard bits.
///
/// `direction` is the backward ray leaving the detector (detector -> first
/// mirror), exactly as in `events.py`; `sun` is the unit vector towards the
/// catalog sun. The CN/Shanghai/LAI decisions therefore happen once per
/// candidate, while the legacy `rule_qualified` bool keeps the 1.7.0 result.
#[allow(clippy::too_many_arguments)]
pub fn candidate_fields(
    direction: [f64; 3],
    eye: [f64; 3],
    illuminance: f64,
    throughput: f64,
    distance: f64,
    target_type: u8,
    sun: [f64; 3],
) -> Option<(f64, f64, u8, bool, u8)> {
    let eye_unit = unit(eye);
    let frame = if target_type == DRIVER_TYPE {
        eye_unit.map(DetectorViewFrame::new)
    } else {
        None
    };
    candidate_fields_with_context(
        direction,
        eye_unit,
        frame.as_ref(),
        illuminance,
        throughput,
        distance,
        target_type,
        sun,
    )
}

/// 1.12.1 hot-path variant: `eye_unit` is `unit(eye)` computed once per
/// detector, and `frame` is the driver view frame built from that same unit
/// eye. The direction is still normalized inside exactly as before so rule
/// bits and boundary rounding are unchanged.
#[allow(clippy::too_many_arguments)]
pub fn candidate_fields_with_context(
    direction: [f64; 3],
    eye_unit: Option<[f64; 3]>,
    frame: Option<&DetectorViewFrame>,
    illuminance: f64,
    throughput: f64,
    distance: f64,
    target_type: u8,
    sun: [f64; 3],
) -> Option<(f64, f64, u8, bool, u8)> {
    let direction = unit(direction)?;
    if eye_unit.is_none() && target_type == DRIVER_TYPE {
        return None;
    }
    let has_eye = eye_unit.is_some();
    // Window-only CN/S2/S3 geometry does not need a gaze vector. With a zero or
    // non-finite eye, keep those metrics available but do not invent a legacy
    // theta/severity classification. Driver evaluation still requires eye.
    let eye = eye_unit.unwrap_or(direction);
    let theta = if has_eye {
        dot(eye, direction).clamp(-1.0, 1.0).acos().to_degrees()
    } else {
        f64::NAN
    };
    let elevation = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
    let luminance = throughput * illuminance / std::f64::consts::PI;
    let severity = if has_eye {
        classify_glare(theta, luminance)
    } else {
        ACCEPTABLE
    };
    let (horizontal, vertical, driver_geometry) = if target_type == DRIVER_TYPE {
        let (horizontal, vertical) = match frame {
            Some(frame) => frame.angles(direction),
            None => DetectorViewFrame::new(eye).angles(direction),
        };
        let driver_geometry = severity >= SLIGHT
            && (0.0..=DRIVER_VERTICAL_LIMIT).contains(&vertical)
            && horizontal.abs() <= DRIVER_HORIZONTAL_LIMIT
            && distance.is_finite()
            && distance >= DRIVER_DISTANCE_MIN;
        (horizontal, vertical, driver_geometry)
    } else {
        // Window candidates never consume driver_view_angles: the legacy and
        // CN/S2/S3 geometry branches all use elevation/severity only.
        (0.0, 0.0, false)
    };
    let qualified = if !has_eye {
        false
    } else if target_type == DRIVER_TYPE {
        driver_prohibited(severity, horizontal, vertical, distance)
    } else {
        severity >= SLIGHT
            && (WINDOW_ELEVATION_MIN..=WINDOW_ELEVATION_MAX).contains(&elevation)
    };
    let window_geometry =
        (WINDOW_ELEVATION_MIN..=WINDOW_ELEVATION_MAX).contains(&elevation);
    // Shanghai 2024: use the elevation of the ray entering the detector, not
    // the observer's view angle. 0 <= elev < 15 -> B >= 2000, 15 <= elev <=
    // 30 -> B >= 4000; above 30 the table gives no luminance limit (duration
    // only). Equality with a limit is already a violation. The 1e-9 degree
    // epsilon only absorbs sin/asin round-off at the exact 15/30 boundaries.
    let shanghai_luminance_exceeded = window_geometry
        && if elevation + 1.0e-9 < SHANGHAI_NEAR_MAX_THETA {
            luminance >= SHANGHAI_NEAR_LUMINANCE
        } else if elevation <= SHANGHAI_MID_MAX_THETA + 1.0e-9 {
            luminance >= SHANGHAI_MID_LUMINANCE
        } else {
            false
        };
    // Preserve the historical flag as a high-luminance event marker. The
    // corrected S2 annual reader no longer uses this bit to select the time
    // channel; it uses the geometry-only CN_NATIONAL bit instead.
    let shanghai_window = shanghai_luminance_exceeded;
    // LAI sun masking: the reflected light and the direct sun are within
    // 10 deg in the observer's field of view, i.e. the angle between the
    // gaze-to-mirror ray and the sun direction.
    let mask_cosine = direction[0] * sun[0]
        + direction[1] * sun[1]
        + direction[2] * sun[2];
    // The exact 10 degree boundary must not depend on which side of the dot
    // product carries the rotation; f64 rounding can put the acos result a few
    // ulps above 10.0 for one orientation. 1e-12 of cosine is ~2.6e-9 degrees
    // at this boundary, far below any physical angle and below the 1e-6 degree
    // regression case.
    const SUN_MASK_COSINE_TOLERANCE: f64 = 1.0e-12;
    let sun_mask = mask_cosine + SUN_MASK_COSINE_TOLERANCE
        >= SUN_MASK_DEGREES.to_radians().cos();
    let mut standard_flags = 0_u8;
    if target_type == DRIVER_TYPE {
        if driver_geometry {
            standard_flags |= STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI;
        }
    } else {
        if window_geometry {
            standard_flags |= STANDARD_FLAG_CN_NATIONAL;
        }
        // LAI fixed-receptor exposure is not restricted to the CN 0..45 degree
        // window. The independent 10 degree sun mask still applies downstream.
        standard_flags |= STANDARD_FLAG_DE_LAI;
        if shanghai_window {
            standard_flags |= STANDARD_FLAG_CN_SHANGHAI;
        }
        if shanghai_luminance_exceeded {
            standard_flags |= STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED;
        }
    }
    if sun_mask {
        standard_flags |= STANDARD_FLAG_SUN_MASK_10;
    }
    Some((luminance, theta, severity, qualified, standard_flags))
}
fn validate_solar_disk(solar_disk_degrees: f64) -> Result<()> {
    if !solar_disk_degrees.is_finite()
        || !(0.0..=1.0).contains(&solar_disk_degrees)
    {
        return Err(Error::invalid(
            "solar_disk_degrees",
            "must be within (0, 1]",
        ));
    }
    Ok(())
}

/// Filter candidates by the solar disk and copy the survivors into events.
pub fn accept_candidates(
    candidates: &CandidateColumns,
    solar_disk_degrees: f64,
) -> Result<EventColumns> {
    accept_candidates_range(candidates, 0, candidates.len(), solar_disk_degrees)
}

/// Row-range form used by the parallel acceptance path. The per-row logic is
/// identical to `accept_candidates`, so concatenating ranges in ascending
/// order reproduces the sequential event columns exactly.
pub fn accept_candidates_range(
    candidates: &CandidateColumns,
    start: usize,
    end: usize,
    solar_disk_degrees: f64,
) -> Result<EventColumns> {
    validate_solar_disk(solar_disk_degrees)?;
    candidates.validate()?;
    accept_candidates_range_prevalidated(candidates, start, end, solar_disk_degrees)
}

/// 1.12.1: range acceptance for callers that already validated `candidates`
/// once (the parallel path validates once instead of once per thread).
pub fn accept_candidates_range_prevalidated(
    candidates: &CandidateColumns,
    start: usize,
    end: usize,
    solar_disk_degrees: f64,
) -> Result<EventColumns> {
    validate_solar_disk(solar_disk_degrees)?;
    let end = end.min(candidates.len());
    let start = start.min(end);
    let default_limit = solar_disk_degrees + 1.0e-5;
    let has_geom = !candidates.geom.is_empty();
    let has_receiver_cosine = !candidates.receiver_cosine.is_empty();
    let has_s2_evidence = candidates.s2_evidence_available;
    let mut events = EventColumns::default();
    events.s2_evidence_available = has_s2_evidence;
    let count = end - start;
    events.detector_index.reserve(count);
    events.sequence_index.reserve(count);
    events.time_index.reserve(count);
    events.severity.reserve(count);
    events.rule_qualified.reserve(count);
    events.standard_flags.reserve(count);
    events.luminance.reserve(count);
    events.theta.reserve(count);
    events.fill_ratio_u16.reserve(count);
    if has_geom {
        events.geom.reserve(count);
    }
    if has_receiver_cosine {
        events.receiver_cosine.reserve(count);
    }
    if has_s2_evidence {
        events.s2_evidence.reserve(count);
    }
    for index in start..end {
        let limit = candidates
            .accept_limit_deg
            .get(index)
            .copied()
            .filter(|value| *value >= 0.0)
            .map_or(default_limit, f64::from);
        if f64::from(candidates.angle_error_degrees[index]) > limit {
            continue;
        }
        events.push_with_standard(
            candidates.detector_index[index],
            candidates.sequence_index[index],
            candidates.time_index[index],
            candidates.severity[index],
            candidates.rule_qualified[index] != 0,
            candidates.luminance[index],
            candidates.theta[index],
            candidates.fill_ratio.get(index).copied().map_or(1.0, f64::from),
            candidates.standard_flags.get(index).copied().unwrap_or(0),
        );
        if has_geom {
            events.geom.push(candidates.geom[index]);
        }
        if has_receiver_cosine {
            events.receiver_cosine.push(candidates.receiver_cosine[index]);
        }
        if has_s2_evidence {
            events.s2_evidence.push(candidates.s2_evidence[index]);
        }
    }
    Ok(events)
}

// ---------------------------------------------------------------------------
// Rough-surface moments (1.0.0, 10_03 §1)

/// One reduced rough-surface `(detector, instant)` row.
///
/// The four values are the CIE 146 linear moments of the corneal illuminance
/// (`sum E_i * {10/theta^3, 5/theta^2, 0.1/theta, 0.0025}`); they do not depend
/// on the observer age or pigmentation, so `Flare Disability Glare` can rebuild
/// `Lv` exactly for any slider position without re-tracing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoughMomentRecord {
    pub detector: u32,
    pub time: u32,
    pub moments: [f32; 4],
    pub irradiance: f32,
    /// Independent Holladay/Hassall 10E/theta^2 moment (1.5..60 degrees).
    pub holladay: f32,
}

/// Compact CSR store of rough moments: 24 B per active `(detector, instant)`.
///
/// The four moments and the irradiance are `f32` on purpose: at `theta = 0.1°`
/// the first weight is 10/theta^3 = 10,000, so any `E_glare > 6.5 lux` already
/// overflows `f16` (10_03 §1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoughMomentStore {
    pub num_detectors: u32,
    /// Distinct rough faces in the scene (the scheme-A report counter).
    pub rough_face_count: u32,
    /// Prefix offsets, one more entry than detectors.
    pub by_detector_offsets: Vec<u32>,
    /// Instants, strictly ascending inside one detector.
    pub time_index: Vec<u32>,
    pub m0: Vec<f32>,
    pub m1: Vec<f32>,
    pub m2: Vec<f32>,
    pub m3: Vec<f32>,
    pub irradiance_w_m2: Vec<f32>,
    /// Optional independent Holladay moments; empty means a legacy 2*m1 store.
    pub holladay: Vec<f32>,
    /// 1.0.1: exact annual maximum of the rough reflected irradiance per
    /// detector. Pass C records it independently of the sparse moment rows, so
    /// the store can drop rows below `min_lv` without losing the peak.
    pub peak_irradiance: Vec<f32>,
}

impl RoughMomentStore {
    /// Resident bytes of one active row.
    pub const ROW_BYTES: usize = 24;

    pub fn new(num_detectors: u32, rough_face_count: u32) -> Self {
        Self {
            num_detectors,
            rough_face_count,
            by_detector_offsets: vec![0; num_detectors as usize + 1],
            peak_irradiance: vec![0.0; num_detectors as usize],
            ..Self::default()
        }
    }

    /// Build the CSR store from rows sorted by `(detector, time)`.
    pub fn from_records(
        num_detectors: u32,
        rough_face_count: u32,
        records: &[RoughMomentRecord],
    ) -> Result<Self> {
        let mut store = Self::new(num_detectors, rough_face_count);
        let mut previous: Option<(u32, u32)> = None;
        for record in records {
            if record.detector >= num_detectors {
                return Err(Error::invalid(
                    "rough_moment.detector",
                    format!("{} is outside {num_detectors} detectors", record.detector),
                ));
            }
            if let Some((detector, time)) = previous {
                if (record.detector, record.time) <= (detector, time) {
                    return Err(Error::shape(
                        "rough_moments",
                        "rows must be sorted by (detector, time) without duplicates",
                    ));
                }
            }
            previous = Some((record.detector, record.time));
        }
        store.time_index.reserve(records.len());
        store.m0.reserve(records.len());
        store.m1.reserve(records.len());
        store.m2.reserve(records.len());
        store.m3.reserve(records.len());
        store.irradiance_w_m2.reserve(records.len());
        let has_holladay = records.iter().any(|record| record.holladay != 0.0);
        if has_holladay {
            store.holladay.reserve(records.len());
        }
        let mut counts = vec![0_u32; num_detectors as usize];
        for record in records {
            counts[record.detector as usize] += 1;
            store.time_index.push(record.time);
            store.m0.push(record.moments[0]);
            store.m1.push(record.moments[1]);
            store.m2.push(record.moments[2]);
            store.m3.push(record.moments[3]);
            store.irradiance_w_m2.push(record.irradiance);
            if has_holladay {
                store.holladay.push(record.holladay);
            }
        }
        let mut running = 0_u32;
        for (slot, count) in counts.iter().enumerate() {
            store.by_detector_offsets[slot] = running;
            running += *count;
        }
        store.by_detector_offsets[num_detectors as usize] = running;
        Ok(store)
    }

    pub fn len(&self) -> usize {
        self.time_index.len()
    }

    /// Append the rows of a contiguous detector range `[base, base + count)`.
    ///
    /// The T3 rough track is reduced detector-chunk by detector-chunk so the
    /// full `(detector, instant)` set never exists twice on the host. Chunks
    /// must arrive in increasing detector order (the Pass C output is sorted
    /// by `(detector, time)` and each chunk covers the next detectors).
    pub fn append_detector_range(
        &mut self,
        base: u32,
        count: u32,
        records: &[RoughMomentRecord],
    ) -> Result<()> {
        self.append_detector_range_from(base, count, records.len(), |index| records[index])
    }

    /// Same contract as [`Self::append_detector_range`] but pulls the rows from
    /// a closure, so the 1.6.0 summary path can push the GPU readback straight
    /// into the CSRs without materialising a second 32 B/row block.
    pub fn append_detector_range_from<F>(
        &mut self,
        base: u32,
        count: u32,
        len: usize,
        mut row: F,
    ) -> Result<()>
    where
        F: FnMut(usize) -> RoughMomentRecord,
    {
        let end = base + count;
        if end > self.num_detectors {
            return Err(Error::invalid(
                "rough_moment.range",
                format!("detector range {base}..{end} is outside {} detectors",
                    self.num_detectors),
            ));
        }
        if self.by_detector_offsets[base as usize] as usize != self.time_index.len() {
            return Err(Error::shape(
                "rough_moment.range",
                format!("detector {base} must start at row {} (append out of order)",
                    self.time_index.len()),
            ));
        }
        let mut cursor = 0_usize;
        let mut previous: Option<(u32, u32)> = None;
        let previous_rows = self.time_index.len();
        let mut holladay_values = Vec::with_capacity(len);
        self.time_index.reserve(len);
        self.m0.reserve(len);
        self.m1.reserve(len);
        self.m2.reserve(len);
        self.m3.reserve(len);
        self.irradiance_w_m2.reserve(len);
        for detector in base..end {
            self.by_detector_offsets[detector as usize] = self.time_index.len() as u32;
            while cursor < len && row(cursor).detector == detector {
                let record = row(cursor);
                if let Some((last_detector, last_time)) = previous {
                    if (record.detector, record.time) <= (last_detector, last_time) {
                        return Err(Error::shape(
                            "rough_moments",
                            "rows must be sorted by (detector, time) without duplicates",
                        ));
                    }
                }
                previous = Some((record.detector, record.time));
                self.time_index.push(record.time);
                self.m0.push(record.moments[0]);
                self.m1.push(record.moments[1]);
                self.m2.push(record.moments[2]);
                self.m3.push(record.moments[3]);
                self.irradiance_w_m2.push(record.irradiance);
                holladay_values.push(record.holladay);
                cursor += 1;
            }
        }
        if cursor != len {
            return Err(Error::invalid(
                "rough_moment.range",
                format!("{} rows outside the {base}..{end} detector range",
                    len - cursor),
            ));
        }
        if !self.holladay.is_empty() || holladay_values.iter().any(|value| *value != 0.0) {
            if self.holladay.len() < previous_rows {
                self.holladay.resize(previous_rows, 0.0);
            }
            self.holladay.extend(holladay_values);
        }
        self.by_detector_offsets[end as usize] = self.time_index.len() as u32;
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.time_index.is_empty()
    }

    pub fn memory_bytes(&self) -> usize {
        // 24 B per row + 4 B per time index is included in the row, offsets
        // are (detectors + 1) * 4.
        self.time_index.len() * 4
            + (self.m0.len() + self.m1.len() + self.m2.len() + self.m3.len()
                + self.irradiance_w_m2.len())
                * 4
            + self.holladay.len() * 4
            + self.by_detector_offsets.len() * 4
            + self.peak_irradiance.len() * 4
    }

    /// `[start, end)` of one detector's rows.
    pub fn range(&self, detector: u32) -> (usize, usize) {
        let slot = detector as usize;
        if slot + 1 >= self.by_detector_offsets.len() {
            return (0, 0);
        }
        (
            self.by_detector_offsets[slot] as usize,
            self.by_detector_offsets[slot + 1] as usize,
        )
    }

    pub fn row(&self, index: usize) -> RoughMomentRecord {
        RoughMomentRecord {
            detector: 0,
            time: self.time_index[index],
            moments: [
                self.m0[index],
                self.m1[index],
                self.m2[index],
                self.m3[index],
            ],
            irradiance: self.irradiance_w_m2[index],
            holladay: self.holladay.get(index).copied().unwrap_or(0.0),
        }
    }

    /// Exact CIE 146 `Lv` from the stored moments (no approximation).
    pub fn lv(&self, index: usize, age: f64, pigmentation_p: f64) -> f64 {
        crate::ggx::lv_from_moments(
            [
                f64::from(self.m0[index]),
                f64::from(self.m1[index]),
                f64::from(self.m2[index]),
                f64::from(self.m3[index]),
            ],
            age,
            pigmentation_p,
        )
    }

    /// Exact independent Holladay moment when present; legacy 2*m1 otherwise.
    pub fn lv_holladay(&self, index: usize) -> f64 {
        if self.has_independent_holladay() {
            f64::from(self.holladay[index])
        } else {
            2.0 * f64::from(self.m1[index])
        }
    }

    pub fn has_independent_holladay(&self) -> bool {
        !self.time_index.is_empty() && self.holladay.len() == self.time_index.len()
    }

    /// Merge a second tile's rows (sorted by detector/time) into this store by
    /// adding the moments and the irradiance of the same `(detector, time)`.
    pub fn merge_tile(&mut self, records: &[RoughMomentRecord]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        for record in records {
            if record.detector >= self.num_detectors {
                return Err(Error::invalid(
                    "rough_moment.detector",
                    format!("{} is outside {} detectors", record.detector, self.num_detectors),
                ));
            }
        }
        let detectors = self.num_detectors as usize;
        let include_holladay = !self.holladay.is_empty()
            || records.iter().any(|record| record.holladay != 0.0);
        let mut merged = Self::new(self.num_detectors, self.rough_face_count);
        merged.time_index.reserve(self.len() + records.len());
        merged.m0.reserve(self.len() + records.len());
        merged.m1.reserve(self.len() + records.len());
        merged.m2.reserve(self.len() + records.len());
        merged.m3.reserve(self.len() + records.len());
        merged.irradiance_w_m2.reserve(self.len() + records.len());
        if include_holladay {
            merged.holladay.reserve(self.len() + records.len());
        }
        let mut cursor = 0_usize;
        for detector in 0..detectors {
            merged.by_detector_offsets[detector] = merged.time_index.len() as u32;
            let (start, end) = self.range(detector as u32);
            let tile_start = cursor;
            while cursor < records.len()
                && (records[cursor].detector as usize) <= detector
            {
                cursor += 1;
            }
            let tile = &records[tile_start..cursor];
            let mut existing = start;
            let mut added = 0_usize;
            while existing < end || added < tile.len() {
                let take_existing = if added >= tile.len() {
                    true
                } else if existing >= end {
                    false
                } else {
                    self.time_index[existing] <= tile[added].time
                };
                if take_existing {
                    let (slot, other) = if added < tile.len()
                        && self.time_index[existing] == tile[added].time
                    {
                        (existing, Some(&tile[added]))
                    } else {
                        (existing, None)
                    };
                    merged.time_index.push(self.time_index[slot]);
                    merged.m0.push(self.m0[slot] + other.map_or(0.0, |row| row.moments[0]));
                    merged.m1.push(self.m1[slot] + other.map_or(0.0, |row| row.moments[1]));
                    merged.m2.push(self.m2[slot] + other.map_or(0.0, |row| row.moments[2]));
                    merged.m3.push(self.m3[slot] + other.map_or(0.0, |row| row.moments[3]));
                    merged.irradiance_w_m2.push(
                        self.irradiance_w_m2[slot] + other.map_or(0.0, |row| row.irradiance),
                    );
                    if include_holladay {
                        merged.holladay.push(
                            self.holladay.get(slot).copied().unwrap_or(0.0)
                                + other.map_or(0.0, |row| row.holladay),
                        );
                    }
                    existing += 1;
                    if other.is_some() {
                        added += 1;
                    }
                } else {
                    let row = &tile[added];
                    merged.time_index.push(row.time);
                    merged.m0.push(row.moments[0]);
                    merged.m1.push(row.moments[1]);
                    merged.m2.push(row.moments[2]);
                    merged.m3.push(row.moments[3]);
                    merged.irradiance_w_m2.push(row.irradiance);
                    if include_holladay {
                        merged.holladay.push(row.holladay);
                    }
                    added += 1;
                }
            }
        }
        merged.by_detector_offsets[detectors] = merged.time_index.len() as u32;
        *self = merged;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_matches_the_python_thresholds() {
        assert_eq!(classify_glare(10.0, 1000.0), ACCEPTABLE);
        assert_eq!(classify_glare(10.0, 1600.0), SLIGHT);
        assert_eq!(classify_glare(10.0, 2500.0), STRONG);
        assert_eq!(classify_glare(20.0, 2100.0), SLIGHT);
        assert_eq!(classify_glare(20.0, 4100.0), STRONG);
        assert_eq!(classify_glare(40.0, 1.0e9), ACCEPTABLE);
        assert_eq!(classify_glare(30.0, 2500.0), SLIGHT);
    }

    #[test]
    fn candidate_fields_match_the_python_formulas() {
        let eye = [0.0, 1.0, 0.0];
        let direction = [0.0, 20.0_f64.to_radians().cos(), 20.0_f64.to_radians().sin()];
        let (luminance, theta, severity, qualified, _) =
            candidate_fields(
                direction, eye, 100_000.0, 0.5, 1.5, WINDOW_TYPE, [0.0, 0.0, 1.0])
                .expect("fields");
        assert!((theta - 20.0).abs() < 1.0e-6);
        assert!((luminance - 0.5 * 100_000.0 / std::f64::consts::PI).abs() < 1.0e-9);
        assert_eq!(severity, STRONG);
        assert!(qualified);
    }

    #[test]
    fn window_without_eye_keeps_only_gaze_independent_standards() {
        let (_, theta, severity, legacy, flags) = candidate_fields(
            ray_at(10.0), [0.0, 0.0, 0.0], 100_000.0, 1.0, 1.0,
            WINDOW_TYPE, [0.0, 1.0, 0.0])
            .expect("window fields without eye");
        assert!(theta.is_nan());
        assert_eq!(severity, ACCEPTABLE);
        assert!(!legacy);
        assert_ne!(flags & STANDARD_FLAG_CN_NATIONAL, 0);
        assert_ne!(flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, 0);
        assert_ne!(flags & STANDARD_FLAG_DE_LAI, 0);
        assert!(candidate_fields(
            ray_at(10.0), [0.0, 0.0, 0.0], 100_000.0, 1.0, 150.0,
            DRIVER_TYPE, [0.0, 1.0, 0.0]).is_none());

        let direction = [0.0, 20.0_f64.to_radians().cos(), 20.0_f64.to_radians().sin()];
        let scaled = candidate_fields(
            direction, [0.0, 7.0, 0.0], 100_000.0, 1.0, 1.0,
            WINDOW_TYPE, [0.0, 1.0, 0.0]).expect("scaled eye");
        assert!((scaled.1 - 20.0).abs() < 1.0e-6, "eye is normalized before theta");
    }

    #[test]
    fn driver_qualification_uses_view_angles_and_distance() {
        let eye = [1.0, 0.0, 0.0];
        let (_, _, _, near, near_flags) =
            candidate_fields(
                [1.0, 0.0, 0.0], eye, 100_000.0, 1.0, 50.0, DRIVER_TYPE,
                [1.0, 0.0, 0.0])
                .expect("near");
        let (_, _, _, far, far_flags) =
            candidate_fields(
                [1.0, 0.0, 0.0], eye, 100_000.0, 1.0, 150.0, DRIVER_TYPE,
                [1.0, 0.0, 0.0])
                .expect("far");
        assert!(near);
        assert!(!far, "legacy standard 0 keeps its independent 100 m rule");
        for flags in [near_flags, far_flags] {
            assert_ne!(flags & STANDARD_FLAG_CN_NATIONAL, 0);
            assert_ne!(flags & STANDARD_FLAG_CN_SHANGHAI, 0);
        }
        // R3 T13: all four first-hit distances survive for both S1/S2, for
        // unit and ten-unit gaze vectors. The geometry evidence must retain the
        // original distance rather than a value rescaled with the eye vector.
        for eye_length in [1.0, 10.0] {
            for distance in [99.9, 100.0, 100.1, 150.0] {
                let scaled_eye = [eye_length, 0.0, 0.0];
                let (_, _, _, _, flags) = candidate_fields(
                    [1.0, 0.0, 0.0], scaled_eye, 100_000.0, 1.0, distance,
                    DRIVER_TYPE, [1.0, 0.0, 0.0])
                    .expect("finite driver distance");
                assert_ne!(flags & STANDARD_FLAG_CN_NATIONAL, 0,
                    "eye length {eye_length}, distance {distance}");
                assert_ne!(flags & STANDARD_FLAG_CN_SHANGHAI, 0,
                    "eye length {eye_length}, distance {distance}");
                let meta = event_geom_meta(
                    [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], scaled_eye, distance,
                    None, None, 1, 1.0);
                assert_eq!(meta.first_hit_dist_m, distance as f32,
                    "eye length {eye_length}, distance {distance}");
            }
        }
        // Removing the distance cap must not remove the driver view cone.
        let outside_horizontal = [
            31.0_f64.to_radians().cos(),
            31.0_f64.to_radians().sin(),
            0.0,
        ];
        let (_, _, _, _, outside_flags) = candidate_fields(
            outside_horizontal, eye, 100_000.0, 1.0, 50.0, DRIVER_TYPE,
            [1.0, 0.0, 0.0]).expect("outside-view candidate");
        assert_eq!(outside_flags & STANDARD_FLAG_CN_NATIONAL, 0);
        assert_eq!(outside_flags & STANDARD_FLAG_CN_SHANGHAI, 0);
        for distance in [-0.1, f64::NAN, f64::INFINITY] {
            let (_, _, _, _, flags) = candidate_fields(
                [1.0, 0.0, 0.0], eye, 100_000.0, 1.0, distance, DRIVER_TYPE,
                [1.0, 0.0, 0.0])
                .expect("candidate fields");
            assert_eq!(flags & STANDARD_FLAG_CN_NATIONAL, 0, "distance {distance}");
            assert_eq!(flags & STANDARD_FLAG_CN_SHANGHAI, 0, "distance {distance}");
        }
        assert!(driver_prohibited(SLIGHT, 30.0, 20.0, 100.0));
        assert!(driver_prohibited(SLIGHT, 0.0, 0.0, 99.999_f32 as f64));
        assert!(!driver_prohibited(SLIGHT, 0.0, 0.0, 100.001_f32 as f64));
        assert!(!driver_prohibited(SLIGHT, 31.0, 0.0, 10.0));
        assert!(!driver_prohibited(SLIGHT, 0.0, 21.0, 10.0));
        assert!(!driver_prohibited(ACCEPTABLE, 0.0, 0.0, 10.0));
        assert!(!driver_prohibited(SLIGHT, 0.0, 0.0, f64::NAN));
    }

    fn ray_at(angle_degrees: f64) -> [f64; 3] {
        let radians = angle_degrees.to_radians();
        [0.0, radians.cos(), radians.sin()]
    }

    /// G171-03 (1): a -10 deg driver depression passes the legacy |v| rule but
    /// must be rejected by CN_National's upward 0..20 deg cone.
    #[test]
    fn cn_national_rejects_a_negative_driver_vertical_angle() {
        let eye = [0.0, 1.0, 0.0];
        let sun = [0.0, 1.0, 0.0];
        let (_, _, severity, legacy, flags) = candidate_fields(
            ray_at(-10.0), eye, 100_000.0, 1.0, 50.0, DRIVER_TYPE, sun)
            .expect("fields");
        assert_eq!(severity, STRONG);
        assert!(legacy, "legacy |v| <= 20 accepts -10 deg");
        assert_eq!(flags & STANDARD_FLAG_CN_NATIONAL, 0);
        let (_, _, _, _, flags) = candidate_fields(
            ray_at(10.0), eye, 100_000.0, 1.0, 50.0, DRIVER_TYPE, sun)
            .expect("fields");
        assert_ne!(flags & STANDARD_FLAG_CN_NATIONAL, 0);
    }

    /// G171-03 (2): Shanghai 2024 luminance tiers (strictly-below is legal).
    #[test]
    fn shanghai_luminance_tiers_match_the_2024_notice() {
        let eye = [0.0, 1.0, 0.0];
        let sun = [0.0, 1.0, 0.0];
        let throughput_for = |luminance: f64| {
            luminance * std::f64::consts::PI / 100_000.0
        };
        for (theta, luminance, expected) in [
            (10.0, 1800.0, false),
            (10.0, 2100.0, true),
            (20.0, 3500.0, false),
            (20.0, 4100.0, true),
            // Above 30 deg there is no luminance limit: no violation. The
            // corrected S2 time channel still includes this geometry.
            (40.0, 1.0, false),
        ] {
            let (_, _, _, _, flags) = candidate_fields(
                ray_at(theta), eye, 100_000.0, throughput_for(luminance), 1.0,
                WINDOW_TYPE, sun)
                .expect("fields");
            assert_eq!(
                flags & STANDARD_FLAG_CN_SHANGHAI != 0, expected,
                "elevation {theta}, B {luminance}"
            );
            assert_eq!(
                flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED != 0,
                expected,
                "S2 luminance elevation {theta}, B {luminance}"
            );
        }
    }

    /// S2 luminance uses elevation, not the observer's view angle. Both cases
    /// are deliberately constructed with different view/elevation bands.
    #[test]
    fn shanghai_luminance_uses_elevation_not_view_angle() {
        let eye = [1.0, 0.0, 0.0];
        let sun = [0.0, 1.0, 0.0];
        let direction_for = |elevation: f64, view: f64| {
            let x = view.to_radians().cos();
            let z = elevation.to_radians().sin();
            let y = (1.0 - x * x - z * z).max(0.0).sqrt();
            [x, y, z]
        };
        // view 20 deg, elevation 10 deg: 2000 tier, B=2500 violates. Using
        // the view angle would incorrectly select the 4000 tier.
        let (_, _, _, _, flags) = candidate_fields(
            direction_for(10.0, 20.0), eye, 100_000.0,
            2500.0 * std::f64::consts::PI / 100_000.0, 1.0, WINDOW_TYPE, sun)
            .expect("view/elevation case 1");
        assert_ne!(flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, 0);
        // view 5 deg, elevation 25 deg: 4000 tier, B=2500 passes. Using the
        // view angle would incorrectly select the 2000 tier.
        let (_, _, _, _, flags) = candidate_fields(
            direction_for(25.0, 5.0), eye, 100_000.0,
            2500.0 * std::f64::consts::PI / 100_000.0, 1.0, WINDOW_TYPE, sun)
            .expect("view/elevation case 2");
        assert_eq!(flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, 0);
    }

    #[test]
    fn s2_negative_elevation_clears_time_and_luminance_bits() {
        let (_, _, _, legacy, flags) = candidate_fields(
            ray_at(-10.0), [0.0, 1.0, 0.0], 100_000.0, 100.0, 1.0,
            WINDOW_TYPE, [0.0, 1.0, 0.0])
            .expect("fields");
        assert!(!legacy);
        assert_eq!(flags & STANDARD_FLAG_CN_NATIONAL, 0);
        assert_eq!(flags & STANDARD_FLAG_CN_SHANGHAI, 0);
        assert_eq!(flags & STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED, 0);
        assert_ne!(flags & STANDARD_FLAG_DE_LAI, 0, "S3 has no CN elevation cap");
    }

    #[test]
    fn lai_fixed_receptor_is_independent_of_cn_elevation_limits() {
        for (elevation, cn_expected) in [
            (-10.0, false),
            (0.0, true),
            (45.0, true),
            (50.0, false),
        ] {
            let direction = ray_at(elevation);
            let sun = ray_at(elevation + 20.0);
            let (_, _, _, _, flags) = candidate_fields(
                direction, [0.0, 1.0, 0.0], 100_000.0, 1.0, 1.0,
                WINDOW_TYPE, sun)
                .expect("fields");
            assert_ne!(flags & STANDARD_FLAG_DE_LAI, 0, "elevation {elevation}");
            assert_eq!(flags & STANDARD_FLAG_CN_NATIONAL != 0, cn_expected);
            assert_eq!(flags & STANDARD_FLAG_SUN_MASK_10, 0, "fixed 20 degree separation");
        }
        let (_, _, _, _, driver_flags) = candidate_fields(
            ray_at(10.0), [0.0, 1.0, 0.0], 100_000.0, 1.0, 150.0,
            DRIVER_TYPE, ray_at(30.0))
            .expect("driver fields");
        assert_eq!(driver_flags & STANDARD_FLAG_DE_LAI, 0);
    }

    /// G171-03 (3): the LAI 10 deg sun-mask bit uses the angle between the
    /// reflected ray and the direct sun.
    #[test]
    fn lai_sun_mask_includes_exact_ten_degrees() {
        let eye = [0.0, 1.0, 0.0];
        let sun = [0.0, 1.0, 0.0];
        for (separation, masked) in [
            (8.0, true),
            (10.0, true),
            (10.000001, false),
            (12.0, false),
        ] {
            let (_, _, _, _, flags) = candidate_fields(
                ray_at(separation), eye, 100_000.0, 1.0, 1.0, WINDOW_TYPE, sun)
                .expect("fields");
            assert_ne!(flags & STANDARD_FLAG_DE_LAI, 0);
            assert_eq!(flags & STANDARD_FLAG_SUN_MASK_10 != 0, masked,
                "sun separation {separation}");
        }
    }

    #[test]
    fn r3_t14_exact_ten_degree_mask_with_an_angled_sun() {
        // Minimal boundary regression: the companion test above puts the angle
        // on `direction` and passes. Keeping `direction` on the axis and putting
        // the same angle on `sun` must not change the existing <= 10 degree mask.
        let (_, _, _, _, flags) = candidate_fields(
            ray_at(0.0), [0.0, 1.0, 0.0], 100_000.0, 1.0, 1.0,
            WINDOW_TYPE, ray_at(10.0)).expect("exact 10 degree candidate");
        assert_eq!(flags & STANDARD_FLAG_SUN_MASK_10, STANDARD_FLAG_SUN_MASK_10,
            "the exact mask boundary is orientation-independent");
    }

    #[test]
    fn the_disk_filter_keeps_precomputed_fields() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        candidates.push(0, 0, 1, 0.5, 1000.0, 10.0, SLIGHT, false, 0);
        let events = accept_candidates(&candidates, 0.266).expect("accept");
        assert_eq!(events.len(), 1);
        assert_eq!(events.detector_index, vec![0]);
        assert_eq!(events.time_index, vec![0]);
        assert_eq!(events.severity, vec![STRONG]);
        assert_eq!(events.rule_qualified, vec![1]);
        assert_eq!(events.luminance, vec![5000.0]);
        assert_eq!(events.theta, vec![20.0]);
    }

    #[test]
    fn candidate_validation_rejects_nan_angle() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        candidates.angle_error_degrees[0] = f32::NAN;
        let error = accept_candidates(&candidates, 0.266).unwrap_err();
        assert!(error.to_string().contains("angle_error_degrees[0]"), "{error}");
    }

    #[test]
    fn candidate_validation_rejects_short_required_column() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        candidates.theta.pop();
        let error = accept_candidates(&candidates, 0.266).unwrap_err();
        assert!(error.to_string().contains("theta has 0 entries"), "{error}");
    }

    #[test]
    fn candidate_validation_preserves_legacy_empty_optional_columns() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        candidates.standard_flags.clear();
        candidates.fill_ratio.clear();
        candidates.accept_limit_deg.clear();
        let events = accept_candidates(&candidates, 0.266).expect("legacy defaults");
        assert_eq!(events.len(), 1);
        assert_eq!(events.standard_flags, vec![0]);
        assert_eq!(events.fill_ratio_u16, vec![u16::MAX]);
    }

    #[test]
    fn candidate_validation_allows_nan_theta_only_for_gaze_independent_metrics() {
        let (luminance, theta, severity, _, flags) = candidate_fields(
            ray_at(10.0), [0.0, 0.0, 0.0], 100_000.0, 1.0, 1.0,
            WINDOW_TYPE, [0.0, 1.0, 0.0]).expect("window fields");
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, luminance, theta, severity, false, flags);
        let events = accept_candidates(&candidates, 0.266).expect("NaN view angle is explicit");
        assert_eq!(events.len(), 1);
        assert!(events.theta[0].is_nan());
        candidates.theta[0] = f32::INFINITY;
        assert!(candidates.validate().is_err());
    }

    #[test]
    fn candidate_validation_rejects_partial_optional_and_bad_values() {
        let mut partial = CandidateColumns::default();
        partial.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        partial.fill_ratio.clear();
        partial.fill_ratio.push(1.0);
        partial.fill_ratio.push(0.5);
        assert!(partial.validate().unwrap_err().to_string().contains("expected 0 or"));

        let mut bad_fill = CandidateColumns::default();
        bad_fill.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        bad_fill.fill_ratio[0] = 1.01;
        assert!(bad_fill.validate().unwrap_err().to_string().contains("fill_ratio[0]"));

        let mut bad_limit = CandidateColumns::default();
        bad_limit.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        bad_limit.accept_limit_deg[0] = f32::INFINITY;
        assert!(bad_limit.validate().unwrap_err().to_string().contains("accept_limit_deg[0]"));

        let mut bad_severity = CandidateColumns::default();
        bad_severity.push(0, 0, 0, 0.05, 5000.0, 20.0, 9, true, 0);
        assert!(bad_severity.validate().unwrap_err().to_string().contains("severity[0]"));
    }

    #[test]
    fn the_store_builds_counting_sort_indexes_and_appends() {
        let mut first = EventColumns::default();
        for (detector, time) in [(2u32, 0u32), (0, 1)] {
            first.push(detector, 0, time, SLIGHT, true, 1000.0, 10.0);
        }
        let mut second = EventColumns::default();
        for (detector, time) in [(2u32, 1u32), (1, 0)] {
            second.push(detector, 0, time, SLIGHT, true, 1000.0, 10.0);
        }
        first.append(&mut second);
        let store = EventStore::new(first, 3, 2, 1.0).expect("store");
        assert_eq!(store.events_of_detector(0), &[1]);
        assert_eq!(store.events_of_detector(1), &[3]);
        assert_eq!(store.events_of_detector(2), &[0, 2]);
        assert_eq!(store.events_at_time(0), &[0, 3]);
        assert_eq!(store.events_at_time(1), &[1, 2]);
        assert!(EventStore::new(EventColumns::default(), 0, 0, 1.0).is_ok());
        let mut broken = EventColumns::default();
        broken.detector_index.push(5);
        broken.time_index.push(0);
        broken.severity.push(0);
        broken.rule_qualified.push(0);
        broken.standard_flags.push(0);
        broken.luminance.push(0.0);
        broken.theta.push(0.0);
        assert!(EventStore::new(broken, 1, 1, 1.0).is_err());
    }

    #[test]
    fn rough_moment_store_is_twenty_four_bytes_per_row() {
        let records = vec![
            RoughMomentRecord { detector: 0, time: 5, moments: [1.0, 2.0, 3.0, 4.0], holladay: 0.0, irradiance: 12.5 },
            RoughMomentRecord { detector: 0, time: 9, moments: [0.5, 1.0, 1.5, 2.0], holladay: 0.0, irradiance: 7.5 },
            RoughMomentRecord { detector: 2, time: 1, moments: [1.0, 0.0, 0.0, 0.0], holladay: 0.0, irradiance: 3.0 },
        ];
        let store = RoughMomentStore::from_records(3, 2, &records).expect("store");
        assert_eq!(store.len(), 3);
        assert_eq!(store.range(0), (0, 2));
        assert_eq!(store.range(1), (2, 2));
        assert_eq!(store.range(2), (2, 3));
        assert_eq!(store.row(1), records[1]);
        assert_eq!(store.memory_bytes(), 3 * 4 * 5 + 3 * 4 + 4 * 4 + 3 * 4);
        // 24 B per row plus the (detectors + 1) offsets and the per-detector peak.
        assert!(store.memory_bytes()
            < 3 * RoughMomentStore::ROW_BYTES + 5 * 4 + 3 * 4);
        // Lv matches the exact formula from the moments.
        let expected = crate::ggx::lv_from_moments([1.0, 2.0, 3.0, 4.0], 60.0, 0.5);
        assert!((store.lv(0, 60.0, 0.5) - expected).abs() < 1.0e-12);
        // Unsorted input is rejected instead of silently mis-indexed.
        let mut broken = records.clone();
        broken.swap(0, 1);
        assert!(RoughMomentStore::from_records(3, 2, &broken).is_err());
        assert!(RoughMomentStore::from_records(1, 0, &records).is_err());
    }

    #[test]
    fn rough_moment_store_appends_detector_ranges_in_order() {
        let records = vec![
            RoughMomentRecord { detector: 0, time: 5, moments: [1.0, 2.0, 3.0, 4.0], holladay: 0.0, irradiance: 12.5 },
            RoughMomentRecord { detector: 2, time: 1, moments: [1.0, 0.0, 0.0, 0.0], holladay: 0.0, irradiance: 3.0 },
            RoughMomentRecord { detector: 2, time: 4, moments: [0.5, 0.5, 0.5, 0.5], holladay: 0.0, irradiance: 1.5 },
        ];
        let whole = RoughMomentStore::from_records(3, 2, &records).expect("whole");
        // The T3 path appends one detector chunk at a time; detector 1 is empty.
        let mut chunked = RoughMomentStore::new(3, 2);
        chunked.append_detector_range(0, 1, &records[..1]).expect("chunk 0");
        chunked.append_detector_range(1, 2, &records[1..]).expect("chunk 1");
        assert_eq!(chunked, whole);
        assert_eq!(chunked.range(1), (1, 1));
        // Out-of-order or out-of-range appends are rejected.
        let mut late = RoughMomentStore::new(3, 2);
        late.append_detector_range(0, 1, &records[..1]).expect("first");
        assert!(late.append_detector_range(2, 1, &[]).is_err());
        let mut wrong = RoughMomentStore::new(2, 2);
        assert!(wrong.append_detector_range(0, 2, &records).is_err());
    }

    #[test]
    fn rough_moment_tiles_add_linearly() {
        let first = vec![
            RoughMomentRecord { detector: 0, time: 1, moments: [1.0, 1.0, 1.0, 1.0], holladay: 0.0, irradiance: 2.0 },
            RoughMomentRecord { detector: 0, time: 3, moments: [2.0, 2.0, 2.0, 2.0], holladay: 0.0, irradiance: 4.0 },
            RoughMomentRecord { detector: 1, time: 2, moments: [0.5, 0.5, 0.5, 0.5], holladay: 0.0, irradiance: 1.0 },
        ];
        let mut store = RoughMomentStore::from_records(2, 4, &first).expect("first tile");
        // Second tile: one shared instant (3) and one new instant (5).
        let second = vec![
            RoughMomentRecord { detector: 0, time: 3, moments: [0.5, 0.5, 0.5, 0.5], holladay: 0.0, irradiance: 1.0 },
            RoughMomentRecord { detector: 0, time: 5, moments: [0.25, 0.25, 0.25, 0.25], holladay: 0.0, irradiance: 0.5 },
            RoughMomentRecord { detector: 1, time: 4, moments: [1.0, 0.0, 0.0, 0.0], holladay: 0.0, irradiance: 0.0 },
        ];
        store.merge_tile(&second).expect("merge");
        assert_eq!(store.len(), 5);
        assert_eq!(store.range(0), (0, 3));
        assert_eq!(store.range(1), (3, 5));
        // t = 3 is 2.0 + 0.5 on every moment and 4.0 + 1.0 on the irradiance.
        assert_eq!(store.time_index[1], 3);
        assert!((store.m0[1] - 2.5).abs() < 1.0e-6);
        assert!((store.irradiance_w_m2[1] - 5.0).abs() < 1.0e-6);
        // The merged order stays ascending inside each detector.
        for detector in 0..2u32 {
            let (start, end) = store.range(detector);
            let times = &store.time_index[start..end];
            assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
        }
    }

    #[test]
    fn independent_holladay_moment_does_not_use_two_m1() {
        let records = vec![
            RoughMomentRecord {
                detector: 0,
                time: 1,
                moments: [1.0, 2.0, 3.0, 4.0],
                irradiance: 1.0,
                holladay: 7.5,
            },
        ];
        let store = RoughMomentStore::from_records(1, 1, &records).expect("store");
        assert!(store.has_independent_holladay());
        assert_eq!(store.lv_holladay(0), 7.5);
        assert_ne!(store.lv_holladay(0), 2.0 * f64::from(store.m1[0]));
        let legacy_records = vec![
            RoughMomentRecord {
                detector: 0,
                time: 2,
                moments: [1.0, 3.0, 0.0, 0.0],
                irradiance: 0.0,
                holladay: 0.0,
            },
        ];
        let legacy = RoughMomentStore::from_records(1, 1, &legacy_records)
            .expect("legacy store");
        assert!(!legacy.has_independent_holladay());
        assert_eq!(legacy.lv_holladay(0), 6.0);
    }

    fn push_s2_evidence_event(
        events: &mut EventColumns,
        time: u32,
        sequence: u32,
        elevation_deg: f64,
        luminance: f64,
        first_face: u32,
    ) {
        let direction = [
            0.0,
            elevation_deg.to_radians().cos(),
            elevation_deg.to_radians().sin(),
        ];
        events.push_with_standard(
            0,
            sequence,
            time,
            STRONG,
            true,
            luminance as f32,
            5.0,
            1.0,
            STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED,
        );
        events.s2_evidence_available = true;
        events.s2_evidence.push(S2EventEvidence::new(direction, luminance, first_face));
    }

    #[test]
    fn s2_worst_event_uses_excess_ratio_not_absolute_peak() {
        let mut events = EventColumns::default();
        push_s2_evidence_event(&mut events, 0, 0, 10.0, 3000.0, 11);
        push_s2_evidence_event(&mut events, 1, 1, 20.0, 5000.0, 22);
        let store = EventStore::new(events, 1, 2, 1.0).expect("evidence store");
        assert!(store.s2_evidence.available);
        let row = store.s2_evidence.rows[0];
        assert_eq!(row.peak_b_0_15, 3000.0);
        assert_eq!(row.peak_b_15_30, 5000.0);
        let worst = row.worst_luminance.expect("worst violation");
        assert_eq!(worst.first_face, 11);
        assert_eq!(worst.time_index, 0);
        assert_eq!(worst.luminance, 3000.0);
        assert_eq!(worst.limit, 2000.0);
        assert_eq!(worst.excess_ratio, 1.5);
        assert!(5000.0 > worst.luminance, "absolute peak is a different event");
    }

    #[test]
    fn s2_negative_and_high_elevations_do_not_create_luminance_evidence() {
        let mut events = EventColumns::default();
        push_s2_evidence_event(&mut events, 0, 0, -10.0, 9000.0, 1);
        push_s2_evidence_event(&mut events, 1, 1, 35.0, 8000.0, 2);
        let store = EventStore::new(events, 1, 2, 1.0).expect("evidence store");
        let row = store.s2_evidence.rows[0];
        assert_eq!(row.peak_b_0_15, 0.0);
        assert_eq!(row.peak_b_15_30, 0.0);
        assert!(row.worst_luminance.is_none());
    }

    #[test]
    fn empty_computed_store_keeps_evidence_availability_without_rows() {
        let events = EventColumns {
            s2_evidence_available: true,
            ..EventColumns::default()
        };
        let store = EventStore::new(events, 2, 1, 1.0).expect("empty computed store");
        assert!(store.s2_evidence.available);
        assert_eq!(store.s2_evidence.rows.len(), 2);
        assert!(store.s2_evidence.rows.iter().all(|row| row.worst_luminance.is_none()));
    }

    #[test]
    fn candidate_and_event_rows_keep_their_byte_budget() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 0, 0, 0.05, 5000.0, 20.0, STRONG, true, 0);
        // 26 B precomputed row + 4 B fill ratio + 1 B standard flags + 4 B
        // 1.9.0 per-candidate accept limit.
        assert_eq!(candidates.memory_bytes(), 35);
        let events = accept_candidates(&candidates, 0.266).expect("accept");
        // 24 B event row + 1 B standard flags (fill ratio is inside the 24).
        assert_eq!(events.memory_bytes(), 25);
        assert_eq!(events.fill_ratio_u16, vec![u16::MAX]);
        let store = EventStore::new(events, 1, 1, 1.0).expect("store");
        // 25 B event row + 8 B of indexes + offset tables.
        assert!(store.memory_bytes() <= 25 + 8 + 16);
    }
}


#[cfg(test)]
mod optimization_parity_tests {
    use super::*;

    // Pre-1.12.1 reference implementation for exact differential tests.
    fn reference_candidate_fields(
        direction: [f64; 3],
        eye: [f64; 3],
        illuminance: f64,
        throughput: f64,
        distance: f64,
        target_type: u8,
        sun: [f64; 3],
    ) -> Option<(f64, f64, u8, bool, u8)> {
        let direction = unit(direction)?;
        let eye = unit(eye);
        if eye.is_none() && target_type == DRIVER_TYPE {
            return None;
        }
        let has_eye = eye.is_some();
        let eye = eye.unwrap_or(direction);
        let theta = if has_eye {
            dot(eye, direction).clamp(-1.0, 1.0).acos().to_degrees()
        } else {
            f64::NAN
        };
        let elevation = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
        let luminance = throughput * illuminance / std::f64::consts::PI;
        let severity = if has_eye {
            classify_glare(theta, luminance)
        } else {
            ACCEPTABLE
        };
        let (horizontal, vertical) = driver_view_angles(direction, eye);
        let qualified = if !has_eye {
            false
        } else if target_type == DRIVER_TYPE {
            driver_prohibited(severity, horizontal, vertical, distance)
        } else {
            severity >= SLIGHT
                && (WINDOW_ELEVATION_MIN..=WINDOW_ELEVATION_MAX).contains(&elevation)
        };
        let window_geometry =
            (WINDOW_ELEVATION_MIN..=WINDOW_ELEVATION_MAX).contains(&elevation);
        let driver_geometry = severity >= SLIGHT
            && (0.0..=DRIVER_VERTICAL_LIMIT).contains(&vertical)
            && horizontal.abs() <= DRIVER_HORIZONTAL_LIMIT
            && distance.is_finite()
            && distance >= DRIVER_DISTANCE_MIN;
        let shanghai_luminance_exceeded = window_geometry
            && if elevation + 1.0e-9 < SHANGHAI_NEAR_MAX_THETA {
                luminance >= SHANGHAI_NEAR_LUMINANCE
            } else if elevation <= SHANGHAI_MID_MAX_THETA + 1.0e-9 {
                luminance >= SHANGHAI_MID_LUMINANCE
            } else {
                false
            };
        let shanghai_window = shanghai_luminance_exceeded;
        let mask_cosine = direction[0] * sun[0]
            + direction[1] * sun[1]
            + direction[2] * sun[2];
        const SUN_MASK_COSINE_TOLERANCE: f64 = 1.0e-12;
        let sun_mask = mask_cosine + SUN_MASK_COSINE_TOLERANCE
            >= SUN_MASK_DEGREES.to_radians().cos();
        let mut standard_flags = 0_u8;
        if target_type == DRIVER_TYPE {
            if driver_geometry {
                standard_flags |= STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI;
            }
        } else {
            if window_geometry {
                standard_flags |= STANDARD_FLAG_CN_NATIONAL;
            }
            standard_flags |= STANDARD_FLAG_DE_LAI;
            if shanghai_window {
                standard_flags |= STANDARD_FLAG_CN_SHANGHAI;
            }
            if shanghai_luminance_exceeded {
                standard_flags |= STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED;
            }
        }
        if sun_mask {
            standard_flags |= STANDARD_FLAG_SUN_MASK_10;
        }
        Some((luminance, theta, severity, qualified, standard_flags))
    }

    fn same_fields(
        first: Option<(f64, f64, u8, bool, u8)>,
        second: Option<(f64, f64, u8, bool, u8)>,
    ) -> bool {
        match (first, second) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.0.to_bits() == b.0.to_bits()
                    && a.1.to_bits() == b.1.to_bits()
                    && a.2 == b.2
                    && a.3 == b.3
                    && a.4 == b.4
            }
            _ => false,
        }
    }

    fn reference_geom_meta(
        direction: [f64; 3],
        sun: [f64; 3],
        eye: [f64; 3],
        distance: f64,
        patch: Option<(f64, [f64; 3])>,
        group: Option<u32>,
        bounce: u8,
        omega_sun: f64,
    ) -> EventGeomMeta {
        let theta_elev = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
        let sun_cosine = (direction[0] * sun[0]
            + direction[1] * sun[1]
            + direction[2] * sun[2])
            .clamp(-1.0, 1.0);
        let theta_sun = sun_cosine.acos().to_degrees();
        let (horizontal, _vertical) = driver_view_angles(direction, eye);
        let (omega, fill) = match patch {
            Some((area, normal)) if distance.is_finite() && distance > 0.0 => {
                let cosine = (normal[0] * direction[0]
                    + normal[1] * direction[1]
                    + normal[2] * direction[2])
                    .abs();
                let omega = area * cosine / (distance * distance);
                let fill = if omega_sun > 0.0 {
                    (omega / omega_sun).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (omega, fill)
            }
            _ => (f64::NAN, 1.0),
        };
        EventGeomMeta::new(
            distance as f32,
            theta_elev as f32,
            theta_sun as f32,
            omega as f32,
            fill as f32,
            horizontal as f32,
            group.unwrap_or(0),
            bounce,
        )
    }

    #[test]
    fn cached_candidate_fields_and_view_frame_match_reference_bits() {
        let directions = [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            normalize_for_test([1.0, 0.0, 1.0]),
            normalize_for_test([-0.3, 0.7, 0.2]),
            [0.0, 0.0, -1.0],
            [0.5, 0.5, 0.7071067811865476],
        ];
        let eyes = [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            normalize_for_test([0.2, -0.6, 0.4]),
            [f64::NAN, 0.0, 1.0],
        ];
        let suns = [
            [0.0, 0.0, 1.0],
            normalize_for_test([0.2, 0.3, 0.8]),
            normalize_for_test([-0.5, 0.5, 0.1]),
        ];
        // Exact threshold boundaries and near-boundary values.
        let throughputs = [0.0, 0.001, 0.05, 0.1, 0.2, 0.2049, 0.2051, 1.0, 5.0];
        let distances = [0.0, 1.0, 100.0, f64::NAN, f64::INFINITY];
        for direction in directions {
            for eye in eyes {
                for sun in suns {
                    for target_type in [WINDOW_TYPE, DRIVER_TYPE] {
                        for throughput in throughputs {
                            for distance in distances {
                                let expected = reference_candidate_fields(
                                    direction, eye, 100_000.0, throughput, distance,
                                    target_type, sun,
                                );
                                let actual = candidate_fields(
                                    direction, eye, 100_000.0, throughput, distance,
                                    target_type, sun,
                                );
                                assert!(
                                    same_fields(expected, actual),
                                    "direction {direction:?} eye {eye:?} sun {sun:?} \
                                     type {target_type} throughput {throughput} distance {distance}: \
                                     expected {expected:?} actual {actual:?}"
                                );
                                let eye_unit = unit(eye);
                                let frame = if target_type == DRIVER_TYPE {
                                    eye_unit.map(DetectorViewFrame::new)
                                } else {
                                    None
                                };
                                let cached = candidate_fields_with_context(
                                    direction, eye_unit, frame.as_ref(),
                                    100_000.0, throughput, distance, target_type, sun,
                                );
                                assert!(same_fields(expected, cached));
                            }
                        }
                    }
                }
            }
        }
        let direction = normalize_for_test([0.1, 0.2, 0.3]);
        for forward in [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            normalize_for_test([-0.2, 0.4, 0.1]),
        ] {
            let frame = DetectorViewFrame::new(forward);
            let (h, v) = driver_view_angles(direction, forward);
            let (ch, cv) = frame.angles(direction);
            assert_eq!(h.to_bits(), ch.to_bits());
            assert_eq!(v.to_bits(), cv.to_bits());
            assert_eq!(h.to_bits(), frame.horizontal_deg(direction).to_bits());
        }
    }

    fn normalize_for_test(value: [f64; 3]) -> [f64; 3] {
        unit(value).expect("unit vector")
    }

    #[test]
    fn geom_angles_and_s2_elevation_match_reference_bits() {
        let directions = [
            [0.0, 0.0, 1.0],
            normalize_for_test([1.0, 0.0, 1.0]),
            normalize_for_test([0.0, 0.5, 0.8660254037844386]),
            [0.0, 0.0, -1.0],
            [-0.2, 0.4, 0.1],
        ];
        let suns = [
            [0.0, 0.0, 1.0],
            normalize_for_test([0.3, -0.2, 0.7]),
        ];
        let eyes = [
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            normalize_for_test([-0.2, 0.4, 0.1]),
        ];
        for direction in directions {
            for sun in suns {
                for eye in eyes {
                    for distance in [0.0_f64, 2.5, 100.0, f64::NAN] {
                        for patch in [
                            None,
                            Some((10.0, [0.0, 0.0, 1.0])),
                            Some((0.5, [0.3, -0.4, 0.5])),
                        ] {
                            let expected = reference_geom_meta(
                                direction, sun, eye, distance, patch, Some(7), 2, 0.001,
                            );
                            let actual = event_geom_meta(
                                direction, sun, eye, distance, patch, Some(7), 2, 0.001,
                            );
                            compare_geom_meta(&expected, &actual);
                            let angles = event_geom_angles(direction, sun);
                            let horizontal = DetectorViewFrame::new(eye)
                                .horizontal_deg(direction);
                            let shared = event_geom_meta_with_angles(
                                direction, distance, patch, Some(7), 2, 0.001,
                                angles, horizontal,
                            );
                            compare_geom_meta(&expected, &shared);
                        }
                    }
                }
            }
        }
        let elevations: [f64; 11] = [
            0.0, 15.0 - 1.0e-8, 15.0, 15.0 + 1.0e-8,
            30.0 - 1.0e-8, 30.0, 30.0 + 1.0e-8,
            45.0, 45.0 + 1.0e-8, -1.0, 60.0,
        ];
        for elevation in elevations {
            let direction = [
                0.0,
                elevation.to_radians().cos(),
                elevation.to_radians().sin(),
            ];
            let expected = S2EventEvidence::new(direction, 2500.0, 9);
            let angle = direction[2].clamp(-1.0, 1.0).asin().to_degrees();
            let actual = S2EventEvidence::new_with_elevation(2500.0, 9, angle);
            assert_eq!(expected.elevation_deg.to_bits(), actual.elevation_deg.to_bits());
            assert_eq!(expected.tier, actual.tier);
            assert_eq!(expected.luminance.to_bits(), actual.luminance.to_bits());
            assert_eq!(expected.first_face, actual.first_face);
        }
    }

    fn compare_geom_meta(first: &EventGeomMeta, second: &EventGeomMeta) {
        assert_eq!(first.first_hit_dist_m.to_bits(), second.first_hit_dist_m.to_bits());
        assert_eq!(first.theta_elev_deg.to_bits(), second.theta_elev_deg.to_bits());
        assert_eq!(first.theta_sun_deg.to_bits(), second.theta_sun_deg.to_bits());
        assert_eq!(first.omega_patch_sr.to_bits(), second.omega_patch_sr.to_bits());
        assert_eq!(first.fill_ratio.to_bits(), second.fill_ratio.to_bits());
        assert_eq!(first.horizontal_deg.to_bits(), second.horizontal_deg.to_bits());
        assert_eq!(first.group_and_bounce, second.group_and_bounce);
    }

    #[test]
    fn event_store_parallel_s2_matches_sequential_reference() {
        let detectors = 5_usize;
        let count = 500_001_usize;
        let mut events = EventColumns::default();
        events.s2_evidence_available = true;
        events.detector_index.reserve(count);
        events.sequence_index.reserve(count);
        events.time_index.reserve(count);
        events.severity.reserve(count);
        events.rule_qualified.reserve(count);
        events.standard_flags.reserve(count);
        events.luminance.reserve(count);
        events.theta.reserve(count);
        events.fill_ratio_u16.reserve(count);
        events.s2_evidence.reserve(count);
        for index in 0..count {
            let detector = ((index * 7) % detectors) as u32;
            let elevation = [10.0_f64, 20.0, 35.0][index % 3];
            let luminance = [1000.0_f64, 2000.0, 2500.0, 4000.0, 5000.0][index % 5];
            let flags = if index % 2 == 0 {
                STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_CN_SHANGHAI_LUMINANCE_EXCEEDED
            } else {
                STANDARD_FLAG_CN_NATIONAL
            };
            events.push_with_standard(
                detector, 0, index as u32, STRONG, true,
                luminance as f32, 10.0, 1.0, flags,
            );
            events.s2_evidence.push(S2EventEvidence::new_with_elevation(
                luminance, (index % 97) as u32, elevation,
            ));
        }
        let mut expected_rows = vec![S2EvidenceRow::default(); detectors];
        for index in 0..count {
            let detector = events.detector_index[index];
            expected_rows[detector as usize].observe(
                detector,
                events.time_index[index],
                events.sequence_index[index],
                events.standard_flags[index],
                &events.s2_evidence[index],
            );
        }
        let (store, _) = EventStore::new_with_timings(
            events, detectors as u32, count as u32, 1.0,
        ).expect("parallel store");
        assert_eq!(store.s2_evidence.rows.len(), detectors);
        for detector in 0..detectors {
            assert_eq!(
                store.s2_evidence.rows[detector], expected_rows[detector],
                "detector {detector}"
            );
        }
    }

    #[test]
    fn event_store_indexes_match_reference_for_sorted_and_unsorted_inputs() {
        fn reference_index(keys: &[u32], buckets: usize) -> (Vec<u32>, Vec<u32>) {
            let mut offset = vec![0_u32; buckets + 1];
            for value in keys {
                offset[*value as usize + 1] += 1;
            }
            for slot in 0..buckets {
                offset[slot + 1] += offset[slot];
            }
            let mut ids = vec![0_u32; keys.len()];
            let mut cursor = offset.clone();
            for (id, value) in keys.iter().enumerate() {
                let slot = cursor[*value as usize] as usize;
                ids[slot] = id as u32;
                cursor[*value as usize] += 1;
            }
            (offset, ids)
        }
        for (detectors, times) in [
            (vec![1_u32, 0, 2, 0, 1], vec![2_u32, 0, 1, 0, 2]),
            (vec![0_u32, 0, 1, 2, 2], vec![1_u32, 2, 0, 1, 0]),
            (vec![], vec![]),
        ] {
            let mut events = EventColumns::default();
            for index in 0..detectors.len() {
                events.push(
                    detectors[index], 0, times[index],
                    SLIGHT, true, 1000.0, 10.0,
                );
            }
            let (store, _) = EventStore::new_with_timings(events, 3, 3, 1.0)
                .expect("store");
            let (det_offset, det_ids) = reference_index(&detectors, 3);
            let (time_offset, time_ids) = reference_index(&times, 3);
            assert_eq!(store.by_detector_offset, det_offset);
            assert_eq!(store.by_detector_events, det_ids);
            assert_eq!(store.by_time_offset, time_offset);
            assert_eq!(store.by_time_events, time_ids);
        }
    }

    #[test]
    fn prevalidated_accept_matches_public_accept() {
        let mut candidates = CandidateColumns::default();
        candidates.push(0, 1, 2, 0.1, 1500.0, 20.0, 1, true, 3);
        candidates.push(1, 0, 1, 0.26601, 2500.0, 15.0, 2, true, 7);
        candidates.push(0, 2, 0, 0.3, 900.0, 10.0, 0, false, 1);
        candidates.accept_limit_deg[1] = 0.5;
        candidates.fill_ratio[0] = 0.25;
        candidates.geom.push(EventGeomMeta::default());
        candidates.geom.push(EventGeomMeta::default());
        candidates.geom.push(EventGeomMeta::default());
        candidates.receiver_cosine = vec![0.5, 0.0, 1.0];
        candidates.s2_evidence_available = true;
        candidates.s2_evidence = vec![
            S2EventEvidence::default(),
            S2EventEvidence::default(),
            S2EventEvidence::default(),
        ];
        let expected = accept_candidates(&candidates, 0.266).expect("public");
        let actual = accept_candidates_range_prevalidated(
            &candidates, 0, candidates.len(), 0.266,
        ).expect("prevalidated");
        compare_event_columns(&expected, &actual);
        let range = accept_candidates_range_prevalidated(
            &candidates, 1, 3, 0.266,
        ).expect("range");
        assert_eq!(range.len(), 1);
        assert_eq!(range.detector_index, vec![1]);
    }

    fn compare_event_columns(first: &EventColumns, second: &EventColumns) {
        assert_eq!(first.detector_index, second.detector_index);
        assert_eq!(first.sequence_index, second.sequence_index);
        assert_eq!(first.time_index, second.time_index);
        assert_eq!(first.severity, second.severity);
        assert_eq!(first.rule_qualified, second.rule_qualified);
        assert_eq!(first.standard_flags, second.standard_flags);
        assert_eq!(first.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.luminance.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.theta.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.fill_ratio_u16, second.fill_ratio_u16);
        assert_eq!(first.geom, second.geom);
        assert_eq!(first.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            second.receiver_cosine.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(first.s2_evidence.len(), second.s2_evidence.len());
        for (left, right) in first.s2_evidence.iter().zip(second.s2_evidence.iter()) {
            assert_eq!(left.luminance.to_bits(), right.luminance.to_bits());
            assert_eq!(left.elevation_deg.to_bits(), right.elevation_deg.to_bits());
            assert_eq!(left.first_face, right.first_face);
            assert_eq!(left.tier, right.tier);
        }
        assert_eq!(first.s2_evidence_available, second.s2_evidence_available);
    }
}
