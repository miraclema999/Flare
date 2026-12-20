//! 1.6.0 `summary_only_`: O(D) per-detector aggregates for city-scale runs.
//!
//! A 50,000-detector full-year solve produces ~2.6e9 raw minute events
//! (~160 GB of columns). The summary path never materialises them: each
//! detector chunk is aggregated through the *existing* Annual and Disability
//! Glare cores on a chunk-local [`EventStore`], the rows are copied into this
//! fixed table, and the chunk is dropped.
//!
//! Numerical contract: the aggregation calls the same
//! [`annual_analysis_grouped`](crate::events::annual_analysis_grouped) and
//! [`disability_scan_with_rough`](crate::disability_glare::disability_scan_with_rough)
//! functions the FFI readers use on a full store, so `summary_only = true` and
//! `false` agree row by row (the gates compare them at `<= 1e-6`).

use crate::disability_glare::{
    disability_scan_with_rough, DetectorDisability, DisabilityParams,
    ADAPTATION_ROADWAY, ADAPTATION_URBAN_DAYTIME, DEFAULT_LV_THRESHOLD,
    DEFAULT_PIGMENTATION, DISABILITY_MODEL_CIE146, DISABILITY_MODEL_HOLLADAY,
};
use crate::events::{annual_analysis_grouped, Segment};
use crate::geom_metrics::DetectorGeomMetrics;
use crate::store::{EventStore, S2WorstEvent};
use crate::solar::SolarCatalog;
use crate::store::RoughMomentStore;
use crate::{Error, Result};

/// 1.8.0: one canonical Disability Glare preset the O(D) summary keeps.
///
/// The four S1–S4 columns of the city-scale experiments use the CIE 146
/// defaults with the urban-day adaptation (Lb = 1000 cd/m²); the driver TI
/// column uses the roadway adaptation (Lb = 5 cd/m²). The summary path must
/// therefore keep both adaptation tiers, unlike the 1.7.x stream which only
/// kept the single `DisabilityParams::default()` row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisabilityPreset {
    pub model: u32,
    pub age: f64,
    pub pigmentation_p: f64,
    pub lv_threshold: f64,
    pub adaptation_lb: f64,
    pub exempt_direct_sun: bool,
    pub label: &'static str,
}

/// The seven presets the 1.8.0 readers accept on a `summary_only` handle.
///
/// The first six are the exp4 S1–S4 table (CIE 20/40/60 at Lb 1000 plus the
/// no-exempt, Holladay and driver Lb 5 variants). The last one is the 1.7.x
/// default `DisabilityParams::default()` row, kept so an existing GH
/// Disability component (age 60, Lb 1000, no exemption) keeps working.
pub const DISABILITY_PRESETS: [DisabilityPreset; 7] = [
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 20.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: true,
        label: "CIE146 age20 Lb1000 exempt",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 40.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: true,
        label: "CIE146 age40 Lb1000 exempt",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 60.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: true,
        label: "CIE146 age60 Lb1000 exempt",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 40.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: false,
        label: "CIE146 age40 Lb1000 no-exempt",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_HOLLADAY,
        age: 40.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: true,
        label: "Holladay age40 Lb1000 exempt",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 40.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_ROADWAY,
        exempt_direct_sun: true,
        label: "CIE146 age40 Lb5 exempt (driver)",
    },
    DisabilityPreset {
        model: DISABILITY_MODEL_CIE146,
        age: 60.0,
        pigmentation_p: DEFAULT_PIGMENTATION,
        lv_threshold: DEFAULT_LV_THRESHOLD,
        adaptation_lb: ADAPTATION_URBAN_DAYTIME,
        exempt_direct_sun: false,
        label: "CIE146 age60 Lb1000 no-exempt (1.7 default)",
    },
];

impl DisabilityPreset {
    /// Exact preset match for the read-side query (1e-6 tolerance).
    pub fn matches(&self, model: u32, params: &DisabilityParams) -> bool {
        self.model == model
            && (self.age - params.age).abs() <= 1.0e-6
            && (self.pigmentation_p - params.pigmentation_p).abs() <= 1.0e-6
            && (self.lv_threshold - params.lv_threshold).abs() <= 1.0e-6
            && (self.adaptation_lb - params.adaptation_lb).abs() <= 1.0e-6
            && self.exempt_direct_sun == params.exempt_direct_sun
    }

    pub fn params(&self) -> DisabilityParams {
        DisabilityParams {
            age: self.age,
            pigmentation_p: self.pigmentation_p,
            lv_threshold: self.lv_threshold,
            adaptation_lb: self.adaptation_lb,
            exempt_direct_sun: self.exempt_direct_sun,
        }
    }
}

/// One detector's Annual row under one standard. The detector-level and
/// target-level (one target per detector) columns are flattened into a fixed
/// record so the summary does not allocate four `AnnualAnalysis` trees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SummaryAnnualRow {
    pub event_count: u64,
    pub total_minutes: f64,
    pub slight_minutes: f64,
    pub strong_minutes: f64,
    pub rule_qualified_minutes: f64,
    pub max_b: f32,
    pub over30_days: u32,
    pub max_continuous_minutes: f64,
    pub prohibited: u8,
    pub max_daily_minutes: f64,
    pub annual_hours: f64,
}

/// S2 channels that cannot be reconstructed from SummaryAnnualRow alone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SummaryS2Row {
    pub time_fail: u8,
    pub luminance_fail: u8,
    pub pass: u8,
    pub time_max_cont_min: f64,
    pub peak_b_applicable: f32,
    pub peak_b_violation: f32,
    pub peak_b_0_15: f64,
    pub peak_b_15_30: f64,
    pub worst_luminance: Option<S2WorstEvent>,
    pub worst_segment: Option<Segment>,
    pub evidence_available: bool,
}

/// Per-detector aggregates plus the run totals. Index arrays are all
/// `num_detectors` long; target-level outputs are stored per detector because
/// summary mode always runs one target per detector (`detector_<i>`).
#[derive(Clone, Debug, Default)]
pub struct SummaryStore {
    pub num_detectors: u32,
    pub total_sunlit_minutes: u32,
    pub total_specular_events: u64,
    pub total_rough_rows: u64,
    pub rough_face_count: u32,
    // Annual (national standard) per detector.
    pub annual_total_minutes: Vec<f64>,
    pub annual_slight_minutes: Vec<f64>,
    pub annual_strong_minutes: Vec<f64>,
    pub annual_rule_qualified_minutes: Vec<f64>,
    pub annual_max_b: Vec<f32>,
    pub annual_over30_days: Vec<u32>,
    pub annual_max_continuous: Vec<f64>,
    pub annual_driver_prohibited: Vec<u8>,
    // Disability Glare (international, default CIE 146 parameters).
    pub dg_max_lv: Vec<f64>,
    pub dg_max_ti: Vec<f64>,
    pub dg_peak_irradiance: Vec<f64>,
    pub dg_exceeded_minutes: Vec<f64>,
    pub dg_exceeded_pct: Vec<f64>,
    /// 1.7.1: largest one-day union of over-threshold minutes (CIE 146 path).
    pub dg_max_daily_exceeded_minutes: Vec<f64>,
    /// 1.8.0: per-detector geometry aggregate (the same 16 columns the
    /// full-store reader returns).
    pub geom_rows: Vec<DetectorGeomMetrics>,
    /// 1.8.0: Annual rows for standard 0 (legacy), 1 (CN), 2 (Shanghai),
    /// 3 (German LAI). Each inner vector is `num_detectors` long.
    pub annual_by_std: Vec<Vec<SummaryAnnualRow>>,
    /// 1.10.0: corrected S2 channels, one row per detector.
    pub s2_rows: Vec<SummaryS2Row>,
    /// Whether receiver_cosine data existed before chunk disposal.
    pub receiver_projection_available: bool,
    /// 1.8.0: Disability rows for [`DISABILITY_PRESETS`], same order.
    pub disability_by_preset: Vec<Vec<DetectorDisability>>,
    /// `num_detectors * faces` worst severity codes when the C battery fits the
    /// 16 M-cell guard, otherwise `None`.
    pub face_severity: Option<Vec<u8>>,
    pub params: DisabilityParams,
}

impl SummaryStore {
    pub fn new(
        num_detectors: u32,
        rough_face_count: u32,
        face_severity: Option<Vec<u8>>,
        params: DisabilityParams,
    ) -> Self {
        let detectors = num_detectors as usize;
        // 1.12.1: a detector skipped by the active prefilter never receives a
        // chunk row. Its Full-store counterpart has zero events, where the S2
        // window time/luminance channels are both false and pass = 1 under
        // complete coverage (coverage incomplete still turns PASS -> UNKNOWN
        // in the assessment). Initialize the summary row with that explicit
        // no-event meaning instead of the zero default byte, which the
        // assessment interpreted as FAIL. Evidence is available because every
        // solve collects the S2 evidence stream, even for empty chunks.
        let no_event_s2 = SummaryS2Row {
            pass: 1,
            evidence_available: true,
            ..SummaryS2Row::default()
        };
        Self {
            num_detectors,
            total_sunlit_minutes: 0,
            total_specular_events: 0,
            total_rough_rows: 0,
            rough_face_count,
            annual_total_minutes: vec![0.0; detectors],
            annual_slight_minutes: vec![0.0; detectors],
            annual_strong_minutes: vec![0.0; detectors],
            annual_rule_qualified_minutes: vec![0.0; detectors],
            annual_max_b: vec![0.0; detectors],
            annual_over30_days: vec![0; detectors],
            annual_max_continuous: vec![0.0; detectors],
            annual_driver_prohibited: vec![0; detectors],
            dg_max_lv: vec![0.0; detectors],
            dg_max_ti: vec![0.0; detectors],
            dg_peak_irradiance: vec![0.0; detectors],
            dg_exceeded_minutes: vec![0.0; detectors],
            dg_exceeded_pct: vec![0.0; detectors],
            dg_max_daily_exceeded_minutes: vec![0.0; detectors],
            geom_rows: vec![DetectorGeomMetrics::default(); detectors],
            annual_by_std: (0..4)
                .map(|_| vec![SummaryAnnualRow::default(); detectors])
                .collect(),
            s2_rows: vec![no_event_s2; detectors],
            receiver_projection_available: false,
            disability_by_preset: (0..DISABILITY_PRESETS.len())
                .map(|_| vec![DetectorDisability::default(); detectors])
                .collect(),
            face_severity,
            params,
        }
    }

    pub fn len(&self) -> usize {
        self.num_detectors as usize
    }

    pub fn is_empty(&self) -> bool {
        self.num_detectors == 0
    }

    /// Exact bytes held by the per-detector tables plus the optional face map.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        let legacy = self.len()
            * (4 * size_of::<f64>()          // total/slight/strong/qualified
                + size_of::<f32>()           // max_b
                + size_of::<f64>() * 7       // max_continuous + 6 dg values
                + size_of::<u32>()           // over30
                + size_of::<u8>());          // prohibited
        let geom = self.geom_rows.len() * size_of::<DetectorGeomMetrics>();
        let annual = self
            .annual_by_std
            .iter()
            .map(|rows| rows.len() * size_of::<SummaryAnnualRow>())
            .sum::<usize>();
        let disability = self
            .disability_by_preset
            .iter()
            .map(|rows| rows.len() * size_of::<DetectorDisability>())
            .sum::<usize>();
        legacy
            + geom
            + annual
            + disability
            + self.s2_rows.len() * size_of::<SummaryS2Row>()
            + self.face_severity.as_ref().map_or(0, |map| map.len())
    }

    /// Aggregate one detector chunk. `detectors[local]` is the global detector
    /// id of the chunk-local index `local` (the active detector list may skip
    /// detectors, so the chunk is not necessarily contiguous).
    pub fn push_chunk(
        &mut self,
        detectors: &[u32],
        store: &EventStore,
        catalog: &SolarCatalog,
        target_types: &[u8],
        rough: Option<&RoughMomentStore>,
    ) -> Result<()> {
        let count = store.detector_count as usize;
        if detectors.len() != count {
            return Err(Error::invalid(
                "summary_store",
                format!("{} detector ids for {count} chunk detectors", detectors.len()),
            ));
        }
        for &detector in detectors {
            if detector as usize >= self.len() {
                return Err(Error::invalid(
                    "summary_store",
                    format!("detector {detector} is outside {} detectors", self.len()),
                ));
            }
        }
        let types: Vec<u8> = if target_types.len() == count {
            target_types.to_vec()
        } else {
            vec![0_u8; count]
        };
        let groups: Vec<u32> = (0..count as u32).collect();
        let analysis = annual_analysis_grouped(store, catalog, &groups, &types, false)?;
        let scan = disability_scan_with_rough(
            store, catalog, &self.params, rough, false)?;
        for local in 0..count {
            let slot = detectors[local] as usize;
            let detector = &analysis.detectors[local];
            self.annual_total_minutes[slot] = detector.total_minutes;
            self.annual_slight_minutes[slot] = detector.slight_minutes;
            self.annual_strong_minutes[slot] = detector.strong_minutes;
            self.annual_rule_qualified_minutes[slot] = detector.rule_qualified_minutes;
            self.annual_max_b[slot] = detector.max_b;
            if let Some(target) = analysis.targets.get(local) {
                self.annual_over30_days[slot] = target.over30_count;
                self.annual_max_continuous[slot] = target.max_continuous_minutes;
                self.annual_driver_prohibited[slot] = u8::from(target.prohibited);
            }
            if let Some(row) = scan.detectors.get(local) {
                self.dg_max_lv[slot] = row.max_lv;
                self.dg_max_ti[slot] = row.max_ti;
                self.dg_peak_irradiance[slot] = row.peak_irradiance;
                self.dg_exceeded_minutes[slot] = row.exceeded_minutes;
                self.dg_exceeded_pct[slot] = row.exceeded_pct;
                self.dg_max_daily_exceeded_minutes[slot] =
                    row.max_daily_exceeded_minutes;
            }
        }
        self.total_specular_events += store.events.len() as u64;
        self.total_rough_rows += rough.map_or(0, |rows| rows.len() as u64);
        Ok(())
    }

    /// 1.8.0 streaming aggregation writes one geometry row per detector.
    pub fn set_geom_row(&mut self, detector: u32, row: DetectorGeomMetrics) {
        if let Some(slot) = self.geom_rows.get_mut(detector as usize) {
            *slot = row;
        }
    }

    /// 1.8.0 streaming aggregation writes one Annual row per (standard,
    /// detector). Unknown standards are ignored so a caller cannot panic.
    pub fn set_annual_row(&mut self, standard: usize, detector: u32, row: SummaryAnnualRow) {
        if let Some(rows) = self.annual_by_std.get_mut(standard) {
            if let Some(slot) = rows.get_mut(detector as usize) {
                *slot = row;
            }
        }
    }

    /// Store the corrected S2 channels before a chunk is discarded.
    pub fn set_s2_row(&mut self, detector: u32, row: SummaryS2Row) {
        if let Some(slot) = self.s2_rows.get_mut(detector as usize) {
            *slot = row;
        }
    }

    /// 1.8.0 streaming aggregation writes one Disability row per
    /// (preset, detector).
    pub fn set_disability_row(
        &mut self,
        preset: usize,
        detector: u32,
        row: DetectorDisability,
    ) {
        if let Some(rows) = self.disability_by_preset.get_mut(preset) {
            if let Some(slot) = rows.get_mut(detector as usize) {
                *slot = row;
            }
        }
    }

    /// Index of the canonical preset matching this read query.
    pub fn preset_index(model: u32, params: &DisabilityParams) -> Option<usize> {
        DISABILITY_PRESETS
            .iter()
            .position(|preset| preset.matches(model, params))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solar::{SolarCatalog, SolarSample, SkyGrid};
    use crate::store::EventColumns;

    fn catalog() -> SolarCatalog {
        let mut samples = Vec::new();
        for index in 0..4 {
            let altitude = 20.0 + f64::from(index) * 5.0;
            let radians = altitude.to_radians();
            samples.push(SolarSample {
                year: 2026,
                month: 6,
                day: 21,
                hour: 12,
                minute: f64::from(index) * 15.0,
                altitude_degrees: altitude,
                azimuth_degrees: 0.0,
                direction: [radians.cos(), 0.0, radians.sin()],
                illuminance: 90_000.0,
                dni_w_m2: 900.0,
                hoy: f64::from(index),
            });
        }
        let grid = SkyGrid::build(&samples);
        SolarCatalog { samples, grid }
    }

    fn store(events: Vec<(u32, u32, f32, f32)>, detectors: u32) -> EventStore {
        let mut columns = EventColumns::default();
        for (detector, time, luminance, theta) in events {
            columns.push(detector, 0, time, 1, true, luminance, theta);
        }
        EventStore::new(columns, detectors, 4, 1.0).expect("store")
    }

    #[test]
    fn summary_matches_the_full_store_scan() {
        let catalog = catalog();
        let params = DisabilityParams::default();
        let cases = vec![
            (0, 1, 100.0_f32, 5.0_f32),
            (0, 2, 900.0, 25.0),
            (1, 0, 300.0, 10.0),
            (1, 3, 1_500.0, 40.0),
            (2, 1, 50.0, 2.0),
        ];
        // Full store over all detectors: the reference readers.
        let full = store(cases.clone(), 3);
        let full_analysis = annual_analysis_grouped(
            &full, &catalog, &[0, 1, 2], &[0, 0, 0], false).expect("annual");
        let full_scan = disability_scan_with_rough(
            &full, &catalog, &params, None, false).expect("scan");

        // Two chunks: 0..2 then 2..3, each built from its own events.
        let mut summary = SummaryStore::new(3, 0, None, params.clone());
        for (base, end) in [(0_usize, 2_usize), (2, 3)] {
            let ids: Vec<u32> = (base as u32..end as u32).collect();
            let chunk_cases: Vec<(u32, u32, f32, f32)> = cases
                .iter()
                .filter(|(detector, _, _, _)| {
                    (*detector as usize) >= base && (*detector as usize) < end
                })
                .map(|(detector, time, luminance, theta)| {
                    (*detector - base as u32, *time, *luminance, *theta)
                })
                .collect();
            let chunk = store(chunk_cases, (end - base) as u32);
            summary.push_chunk(&ids, &chunk, &catalog, &[0; 3][..end - base], None)
                .expect("chunk");
        }
        for detector in 0..3 {
            assert_eq!(
                summary.annual_total_minutes[detector],
                full_analysis.detectors[detector].total_minutes);
            assert!((summary.annual_max_b[detector]
                - full_analysis.detectors[detector].max_b).abs() < 1e-12);
            let row = &full_scan.detectors[detector];
            assert!((summary.dg_max_lv[detector] - row.max_lv).abs() <= 1e-9);
            assert!((summary.dg_max_ti[detector] - row.max_ti).abs() <= 1e-9);
            assert!((summary.dg_peak_irradiance[detector] - row.peak_irradiance).abs() <= 1e-9);
            assert!((summary.dg_exceeded_minutes[detector] - row.exceeded_minutes).abs() <= 1e-12);
            assert!((summary.dg_exceeded_pct[detector] - row.exceeded_pct).abs() <= 1e-12);
            assert!((summary.dg_max_daily_exceeded_minutes[detector]
                - row.max_daily_exceeded_minutes).abs() <= 1e-12);
            assert_eq!(
                summary.annual_over30_days[detector],
                full_analysis.targets[detector].over30_count);
        }
        assert_eq!(summary.total_specular_events, 5);
    }

    #[test]
    fn the_1_7_default_disability_row_is_still_a_preset() {
        assert_eq!(
            SummaryStore::preset_index(0, &DisabilityParams::default()),
            Some(DISABILITY_PRESETS.len() - 1)
        );
        let custom = DisabilityParams {
            age: 55.0,
            ..DisabilityParams::default()
        };
        assert_eq!(SummaryStore::preset_index(0, &custom), None);
    }

    #[test]
    fn chunk_bounds_are_checked() {
        let mut summary = SummaryStore::new(1, 0, None, DisabilityParams::default());
        let chunk = store(vec![(0, 0, 1.0, 1.0)], 1);
        assert!(summary.push_chunk(&[1], &chunk, &catalog(), &[0], None).is_err());
        assert!(summary.push_chunk(&[0, 0], &chunk, &catalog(), &[0], None).is_err());
    }
}
