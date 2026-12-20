//! 1.7.3 G173-03/G173-04/G173-05 core gates: geometry aggregation, no-event
//! semantics, FBA/S3 formulas and the stride equivalence at reader level.

use flare_core::{
    annual_analysis_standard, annual_analysis_standard_strided,
    detector_geometry_metrics, disability_scan_model, disability_scan_model_strided,
    solar_disk_solid_angle, DisabilityParams, EventColumns, EventGeomMeta, EventStore,
    SkyGrid, SolarCatalog, SolarSample, STANDARD_FLAG_CN_NATIONAL,
    STANDARD_FLAG_DE_LAI, STANDARD_LEGACY,
};

const STEP: f64 = 1.0;

fn sample(index: u32, minutes: f64) -> SolarSample {
    SolarSample {
        year: 2026,
        month: 6,
        day: 21,
        hour: 12,
        minute: minutes,
        altitude_degrees: 30.0,
        azimuth_degrees: 0.0,
        direction: [0.0, 0.0, 1.0],
        illuminance: 100_000.0,
        dni_w_m2: 100_000.0 / 94.0,
        hoy: minutes / 60.0 + f64::from(index) * 0.0,
    }
}

fn catalog(minutes: &[f64]) -> SolarCatalog {
    let samples: Vec<SolarSample> = minutes
        .iter()
        .enumerate()
        .map(|(index, minute)| sample(index as u32, *minute))
        .collect();
    let grid = SkyGrid::build(&samples);
    SolarCatalog { samples, grid }
}

fn meta(
    dist: f32,
    elev: f32,
    sun: f32,
    omega: f64,
    fill: f32,
    horizontal: f32,
    group: u32,
    bounce: u8,
) -> EventGeomMeta {
    EventGeomMeta::new(dist, elev, sun, omega as f32, fill, horizontal, group, bounce)
}

#[test]
fn geom_meta_formula_and_signs() {
    assert_eq!(std::mem::size_of::<EventGeomMeta>(), 28);
    let omega_sun = solar_disk_solid_angle(0.266);
    // Upward ray on a 2 m^2 facing patch 10 m away: omega = 2/100.
    let up = flare_core::event_geom_meta(
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [2.0, 0.0, 0.0],
        10.0,
        Some((2.0, [0.0, 0.0, 1.0])),
        Some(7),
        2,
        omega_sun,
    );
    assert!((up.theta_elev_deg - 90.0).abs() < 1.0e-5);
    assert!(up.theta_sun_deg.abs() < 1.0e-5);
    assert!((up.omega_patch_sr as f64 - 0.02).abs() < 1.0e-7);
    assert!((up.fill_ratio as f64 - 1.0).abs() < 1.0e-7);
    assert_eq!(up.patch_group_id(), 7);
    assert_eq!(up.bounce_count(), 2);
    // Looking right of a +X forward: -90 degrees, keeping the sign.
    let sideways = flare_core::event_geom_meta(
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [2.0, 0.0, 0.0],
        1.0,
        None,
        None,
        1,
        omega_sun,
    );
    assert!((f64::from(sideways.horizontal_deg) - (-90.0)).abs() < 1.0e-5);

    let down = flare_core::event_geom_meta(
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        4.0,
        Some((1.0, [0.0, 0.0, 1.0])),
        Some(9),
        1,
        omega_sun,
    );
    assert!((down.theta_elev_deg + 90.0).abs() < 1.0e-5);
    assert!((down.theta_sun_deg - 180.0).abs() < 1.0e-5);
    assert_eq!(down.bounce_count(), 1);
    assert_eq!(down.patch_group_id(), 9);
}

/// One detector with three events at t0/t0/t2 and a second detector whose only
/// event is filtered out by stride 2.
fn geometry_store() -> (EventStore, SolarCatalog) {
    let times = [0.0, 1.0, 2.0, 3.0];
    let samples = catalog(&times);
    let omega_sun = solar_disk_solid_angle(0.266);
    let mut events = EventColumns::default();
    let push = |events: &mut EventColumns, detector, time, luminance, theta, meta| {
        events.push_with_standard(
            detector, 0, time, 1, true, luminance, theta, 1.0,
            STANDARD_FLAG_CN_NATIONAL,
        );
        events.geom.push(meta);
    };
    push(&mut events, 0, 0, 1000.0, 5.0,
        meta(5.0, 10.0, 20.0, 2.0 * omega_sun, 1.0, 0.0, 3, 1));
    push(&mut events, 0, 0, 2000.0, 10.0,
        meta(8.0, -20.0, 5.0, 0.5 * omega_sun, 0.5, 40.0, 4, 2));
    push(&mut events, 0, 2, 500.0, 70.0,
        meta(12.0, 50.0, 2.0, 0.25 * omega_sun, 0.25, 10.0, 3, 1));
    push(&mut events, 1, 1, 9000.0, 5.0,
        meta(1.0, -90.0, 20.0, omega_sun, 1.0, 0.0, 8, 1));
    let store = EventStore::new(events, 2, 4, STEP).expect("store");
    (store, samples)
}

#[test]
fn geometry_metrics_aggregate_and_no_event_are_exact() {
    let (store, catalog) = geometry_store();
    let rows = detector_geometry_metrics(&store, &catalog, &[1, 0], 2)
        .expect("metrics");
    assert_eq!(rows.len(), 2);
    let row = &rows[0];
    assert_eq!(row.event_count, 3);
    assert_eq!(row.two_bounce_event_count, 1);
    assert_eq!(row.neg_elev_event_count, 1);
    assert_eq!(row.max_n_panels, 2);
    assert!((row.min_dist_m - 5.0).abs() < 1.0e-6);
    assert!((row.mean_f_fill - (1.0 + 0.5 + 0.25) / 3.0).abs() < 1.0e-6);
    assert!((row.min_theta_view_deg - 5.0).abs() < 1.0e-6);
    assert!((row.mean_theta_elev_deg - (10.0 - 20.0 + 50.0) / 3.0).abs() < 1.0e-5);
    assert!((row.min_theta_elev_deg + 20.0).abs() < 1.0e-5);
    assert!((row.min_theta_sun_deg - 2.0).abs() < 1.0e-5);
    // L_spec = B * pi / Omega_sun * fill, only |horizontal| <= 30.
    let omega_sun = solar_disk_solid_angle(0.266);
    let expected = 1000.0 * std::f64::consts::PI / omega_sun;
    assert!((row.s3_max_lspec_cdm2 - expected).abs() / expected < 1.0e-12);
    assert_eq!(row.s3_road_fail, 1); // detector 0 is a driver
    // Selected instants t0 and t2 -> two minutes per day, annual two minutes.
    assert!((row.s3_noexempt_max_daily_min - 4.0).abs() < 1.0e-12);
    assert!((row.s3_noexempt_annual_hr - 4.0 / 60.0).abs() < 1.0e-12);
    assert_eq!(row.s3_noexempt_pass, 1);
    // Detector 1's only event is at t1, removed by stride 2.
    let empty = &rows[1];
    assert_eq!(empty.event_count, 0);
    assert_eq!(empty.max_n_panels, 0);
    assert!(empty.min_dist_m.is_nan());
    assert!(empty.mean_f_fill.is_nan());
    assert!(empty.mean_log10_omega_ratio.is_nan());
    assert!(empty.min_theta_view_deg.is_nan());
    assert!(empty.mean_theta_elev_deg.is_nan());
    assert!(empty.min_theta_elev_deg.is_nan());
    assert!(empty.min_theta_sun_deg.is_nan());
    assert_eq!(empty.s3_road_fail, 0);
}

#[test]
fn geometry_metrics_mean_log10_and_missing_side_table() {
    let (store, catalog) = geometry_store();
    let omega_sun = solar_disk_solid_angle(0.266);
    let rows = detector_geometry_metrics(&store, &catalog, &[0, 1], 1)
        .expect("metrics");
    // The reader averages log10(omega / Omega_sun), not log10(omega).
    let _ = omega_sun;
    let expected = (2.0_f64.log10() + 0.5_f64.log10() + 0.25_f64.log10()) / 3.0;
    assert!(
        (rows[0].mean_log10_omega_ratio - expected).abs() < 1.0e-6,
        "actual {} expected {expected}", rows[0].mean_log10_omega_ratio);

    let (mut legacy, catalog) = geometry_store();
    legacy.events.geom.clear();
    let error = detector_geometry_metrics(&legacy, &catalog, &[0, 1], 1)
        .expect_err("a store without geometry must be rejected");
    assert!(error.to_string().contains("geometry side table"), "{error}");
}

fn stride_stores() -> (EventStore, SolarCatalog, EventStore, SolarCatalog) {
    // A 5-minute catalog and the same instants inside a 1-minute catalog.
    let one_minutes: Vec<f64> = (0..15).map(|value| value as f64).collect();
    let five_minutes = [0.0, 5.0, 10.0];
    let one_catalog = catalog(&one_minutes);
    let five_catalog = catalog(&five_minutes);
    let mut one_events = EventColumns::default();
    let mut five_events = EventColumns::default();
    for (time, luminance, theta, flags) in [
        (0_u32, 1200.0_f32, 10.0_f32, STANDARD_FLAG_CN_NATIONAL | 2),
        (2, 2500.0, 20.0, STANDARD_FLAG_CN_NATIONAL),
        (4, 500.0, 40.0, STANDARD_FLAG_CN_NATIONAL),
        (7, 3000.0, 15.0, 0),
        (8, 900.0, 80.0, STANDARD_FLAG_CN_NATIONAL),
        (10, 1500.0, 5.0, STANDARD_FLAG_CN_NATIONAL | 2),
    ] {
        one_events.push_with_standard(
            0, 0, time, 1, true, luminance, theta, 0.5, flags);
        if time % 5 == 0 {
            five_events.push_with_standard(
                0, 0, time / 5, 1, true, luminance, theta, 0.5, flags);
        }
    }
    let one = EventStore::new(one_events, 1, 15, 1.0).expect("1-minute store");
    let five = EventStore::new(five_events, 1, 3, 5.0).expect("5-minute store");
    (one, one_catalog, five, five_catalog)
}

#[test]
fn stride_one_matches_the_legacy_core_readers_exactly() {
    let (store, catalog) = geometry_store();
    let groups = [0_u32, 1];
    let types = [0_u8, 0];
    for standard in [STANDARD_LEGACY, 1, 2, 3] {
        let legacy = annual_analysis_standard(
            &store, &catalog, &groups, &types, standard, true)
            .expect("legacy annual");
        let strided = annual_analysis_standard_strided(
            &store, &catalog, &groups, &types, standard, true, 1)
            .expect("strided annual");
        assert_eq!(legacy, strided);
    }
    let params = DisabilityParams::default();
    for model in [0_u32, 1] {
        let legacy = disability_scan_model(
            &store, &catalog, &params, model, true)
            .expect("legacy scan");
        let strided = disability_scan_model_strided(
            &store, &catalog, &params, model, true, 1)
            .expect("strided scan");
        assert_eq!(legacy, strided);
    }
}

/// Regression for the 1.7.3 strided day-bucket bug: five days of 8:00-18:00
/// samples with two qualifying windows per day. The grid snap must stop at
/// real gaps, otherwise every day merges into one calendar day and
/// `max_daily_minutes` grows roughly fivefold (270 -> 795 min in the field).
#[test]
fn strided_max_daily_never_merges_days() {
    const DAYS: usize = 365;
    const PER_DAY: usize = 600; // 8:00..18:00 at 1-minute steps
    let time_count = DAYS * PER_DAY;
    let mut samples = Vec::with_capacity(time_count);
    for day in 0..DAYS {
        for minute in 0..PER_DAY {
            samples.push(SolarSample {
                year: 2026,
                month: 6,
                day: 1 + day as u32,
                hour: 8 + (minute / 60) as u32,
                minute: (minute % 60) as f64,
                altitude_degrees: 90.0,
                azimuth_degrees: 0.0,
                direction: [0.0, 0.0, 1.0],
                illuminance: 100_000.0,
                dni_w_m2: 100_000.0 / 94.0,
                hoy: day as f64 * 24.0 + 8.0 + minute as f64 / 60.0,
            });
        }
    }
    let grid = SkyGrid::build(&samples);
    let catalog = SolarCatalog { samples, grid };
    let mut events = EventColumns::default();
    let flags = STANDARD_FLAG_CN_NATIONAL | STANDARD_FLAG_DE_LAI;
    for day in 0..DAYS {
        let base = day * PER_DAY;
        // 9:00-10:00 and 14:00-15:00 every day, one event per minute.
        for minute in 60..120 {
            events.push_with_standard(
                0, 0, (base + minute) as u32, 1, true, 1500.0, 10.0, 1.0,
                flags);
        }
        for minute in 360..420 {
            events.push_with_standard(
                0, 0, (base + minute) as u32, 1, true, 1500.0, 10.0, 1.0,
                flags);
        }
    }
    let store = EventStore::new(events, 1, time_count as u32, 1.0).expect("store");
    let groups = [0_u32];
    let types = [0_u8];
    let expected_annual_hours = 120.0 * DAYS as f64 / 60.0;
    for standard in [STANDARD_LEGACY, 3] {
        let (_, base) = annual_analysis_standard_strided(
            &store, &catalog, &groups, &types, standard, true, 1)
            .expect("stride 1");
        assert!((base.max_daily_minutes[0] - 120.0).abs() < 1.0e-9);
        assert!((base.annual_hours[0] - expected_annual_hours).abs() < 1.0e-9);
        for stride in [5_u32, 15, 60] {
            let (analysis, extras) = annual_analysis_standard_strided(
                &store, &catalog, &groups, &types, standard, true, stride)
                .expect("strided");
            // Every selected minute covers `stride` minutes, so each 60-minute
            // window contributes exactly 60 minutes and the daily max stays
            // 120. The old global-anchor snap turned this into ~600.
            assert!(
                (extras.max_daily_minutes[0] - 120.0).abs() < 1.0e-9,
                "standard {standard} stride {stride}: max daily {}",
                extras.max_daily_minutes[0]);
            assert!(
                (extras.annual_hours[0] - expected_annual_hours).abs() < 1.0e-9,
                "standard {standard} stride {stride}: annual {}",
                extras.annual_hours[0]);
            assert!(
                (analysis.targets[0].max_continuous_minutes - 60.0).abs() < 1.0e-9,
                "standard {standard} stride {stride}: continuous {}",
                analysis.targets[0].max_continuous_minutes);
        }
    }
}

#[test]
fn stride_5_reader_matches_a_native_5_minute_catalog() {
    let (one, one_catalog, five, five_catalog) = stride_stores();
    let groups = [0_u32];
    let types = [0_u8];
    for standard in [STANDARD_LEGACY, 1, 2, 3] {
        let (native, native_extras) = annual_analysis_standard(
            &five, &five_catalog, &groups, &types, standard, true)
            .expect("native annual");
        let (strided, strided_extras) = annual_analysis_standard_strided(
            &one, &one_catalog, &groups, &types, standard, true, 5)
            .expect("strided annual");
        assert_eq!(native.detectors[0].total_minutes, strided.detectors[0].total_minutes);
        assert_eq!(native.detectors[0].max_b, strided.detectors[0].max_b);
        assert_eq!(native.detectors[0].rule_qualified_minutes,
            strided.detectors[0].rule_qualified_minutes);
        assert_eq!(native.targets[0].over30_count, strided.targets[0].over30_count);
        assert_eq!(native.targets[0].max_continuous_minutes,
            strided.targets[0].max_continuous_minutes);
        assert_eq!(native_extras.max_daily_minutes[0],
            strided_extras.max_daily_minutes[0]);
        assert_eq!(native_extras.annual_hours[0], strided_extras.annual_hours[0]);
        assert_eq!(native.event_count, strided.event_count);
    }
    let params = DisabilityParams::default();
    for model in [0_u32, 1] {
        let native = disability_scan_model(&five, &five_catalog, &params, model, false)
            .expect("native scan");
        let strided = disability_scan_model_strided(
            &one, &one_catalog, &params, model, false, 5)
            .expect("strided scan");
        assert!((native.detectors[0].max_lv - strided.detectors[0].max_lv).abs()
            < 1.0e-9);
        assert!((native.detectors[0].max_ti - strided.detectors[0].max_ti).abs()
            < 1.0e-9);
        assert!((native.detectors[0].exceeded_minutes
            - strided.detectors[0].exceeded_minutes).abs() < 1.0e-9);
        assert!((native.detectors[0].max_daily_exceeded_minutes
            - strided.detectors[0].max_daily_exceeded_minutes).abs() < 1.0e-9);
        assert!((native.detectors[0].exceeded_pct
            - strided.detectors[0].exceeded_pct).abs() < 1.0e-9);
    }
}
