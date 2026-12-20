"""Small tests for glare event rules and continuous-time impact statistics.

Pure Python 3: GlareEvent objects are built directly and UniquePath is
replaced by a light fake, so no RhinoCommon install is required.
"""

import io
import json
import math
import os
import sys
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from events import (ACCEPTABLE, SLIGHT, STRONG, DRIVER_TYPE, GlareEvent,
                    build_events, classify_glare, continuous_analysis,
                    driver_prohibited, hoy_summary, merge_intervals)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def close(actual, expected, tolerance=1.0e-9):
    if abs(actual - expected) > tolerance:
        raise AssertionError("%r != %r" % (actual, expected))


def at_hour(hour, minute=0, day=1):
    return datetime(2023, 6, day, hour, minute)


def annual_hoy(when):
    """Annual hour-of-year mirror of the events.py convention (Jan 1st = 0)."""
    return ((when.timetuple().tm_yday - 1) * 24.0 + when.hour +
            when.minute / 60.0 + when.second / 3600.0)


class FakeSample(object):
    """Mimics contracts.RaySample fields consumed by build_events."""

    def __init__(self, detector_index, detector_id, direction, ray_id,
                 origin=(0.0, 0.0, 0.0)):
        self.detector_index = detector_index
        self.detector_id = detector_id
        self.origin = origin
        self.direction = direction
        self.ray_id = ray_id


class FakeRecord(object):
    """Mimics contracts.PathRecord fields consumed by build_events."""

    def __init__(self, sample, hit_faces=((0, 0),), visible_distance=None):
        self.sample = sample
        self.hit_faces = tuple(hit_faces)
        self.visible_distance = visible_distance


class FakeSunSample(object):
    def __init__(self, when):
        self.when = when


class FakeMatch(object):
    """Mimics core.SunMatch: sample.when plus sample_index."""

    def __init__(self, when, sample_index):
        self.sample = FakeSunSample(when)
        self.sample_index = sample_index


class FakePath(object):
    """Mimics reduction.UniquePath for build_events."""

    def __init__(self, when, illuminance, direction=(1.0, 0.0, 0.0),
                 detector_index=0, detector_id=0, ray_id=0, sample_index=0,
                 hit_faces=((0, 0),), visible_distance=None, key=None):
        self.record = FakeRecord(
            FakeSample(detector_index, detector_id, direction, ray_id),
            hit_faces, visible_distance)
        self.match = FakeMatch(when, sample_index)
        self.illuminance = illuminance
        self.hit_faces = tuple(hit_faces)
        self.key = ((detector_id, sample_index, tuple(hit_faces))
                    if key is None else key)


def make_event(severity, when, minutes=30.0, target_type="window",
               target_id="facade", elevation=20.0, theta=10.0, B=1000.0,
               detector_index=0, detector_id=7, visible_distance=None,
               driver_horizontal=None, driver_vertical=None):
    """Directly construct one GlareEvent with consistent minute fields."""
    hoy = annual_hoy(when)
    start_minute = hoy * 60.0
    return GlareEvent(
        detector_index=detector_index,
        detector_id=detector_id,
        target_id=target_id,
        target_type=target_type,
        time_index=int(round(start_minute)),
        when=when,
        hoy=hoy,
        start_minute=start_minute,
        end_minute=start_minute + minutes,
        theta=theta,
        horizontal_elevation=elevation,
        B=B,
        severity=severity,
        visible_distance=visible_distance,
        driver_horizontal=driver_horizontal,
        driver_vertical=driver_vertical,
        ray_id=0,
        hit_faces=((0, 0),),
        source_path="fake",
    )


def window_report(events, target_id="facade"):
    return continuous_analysis(events)["targets"][target_id]


def expect_value_error(action, label):
    try:
        action()
    except ValueError:
        return
    raise AssertionError("expected ValueError from %s" % label)


@test
def test_classify_glare_boundaries():
    if (ACCEPTABLE, SLIGHT, STRONG) != (0, 1, 2):
        raise AssertionError("Severity constants changed meaning")
    cases = [
        # theta < 15: limits 1500/2000.
        (0.0, 0.0, ACCEPTABLE),
        (14.999, 1499.999, ACCEPTABLE),
        (14.999, 1500.0, SLIGHT),
        (14.999, 1999.999, SLIGHT),
        (14.999, 2000.0, STRONG),
        (14.999, 900000.0, STRONG),
        # 15 <= theta <= 30: limits 2000/4000.
        (15.0, 1999.999, ACCEPTABLE),
        (15.0, 2000.0, SLIGHT),
        (15.0, 3999.999, SLIGHT),
        (15.0, 4000.0, STRONG),
        (30.0, 1999.999, ACCEPTABLE),
        (30.0, 2000.0, SLIGHT),
        (30.0, 4000.0, STRONG),
        # theta > 30: any luminance is acceptable.
        (30.0001, 900000.0, ACCEPTABLE),
        (90.0, 900000.0, ACCEPTABLE),
    ]
    for theta, b, expected in cases:
        actual = classify_glare(theta, b)
        if actual != expected:
            raise AssertionError("classify_glare(%r, %r) = %r, expected %r" %
                                 (theta, b, actual, expected))


@test
def test_build_events_b_formula_and_fields():
    # path.illuminance is rho*E, so B must be illuminance/pi (=1600 cd/m2).
    path = FakePath(at_hour(10), math.pi * 1600.0, direction=(1.0, 0.0, 0.0),
                    detector_index=0, detector_id=42, ray_id=5,
                    sample_index=3, hit_faces=((2, 7),), visible_distance=55.0)
    events = build_events([path], [None], (1.0, 0.0, 0.0), "facade-a",
                          "window", 30.0)
    if len(events) != 1:
        raise AssertionError("One reflected path must yield one event")
    event = events[0]
    close(event.B, 1600.0, 1e-6)
    if event.severity != SLIGHT:
        raise AssertionError("B=1600 at theta=0 must be slight")
    close(event.theta, 0.0)
    close(event.horizontal_elevation, 0.0)
    expected_hoy = annual_hoy(at_hour(10))
    close(event.hoy, expected_hoy)
    close(event.start_minute, expected_hoy * 60.0)
    close(event.end_minute, expected_hoy * 60.0 + 30.0)
    close(event.duration_minutes, 30.0)
    if event.time_index != 3 or event.detector_index != 0:
        raise AssertionError("Time index or detector index was not carried")
    if event.detector_id != 42 or event.ray_id != 5:
        raise AssertionError("Detector or ray identity was not carried")
    if event.target_id != "facade-a" or event.target_type != "window":
        raise AssertionError("Broadcast target was not applied")
    if event.hit_faces != ((2, 7),):
        raise AssertionError("Hit faces were not carried")
    if event.visible_distance != 55.0:
        raise AssertionError("visible_distance was not read from the record")
    if event.source_path != path.key:
        raise AssertionError("source_path should fall back to path.key")
    if event.when != at_hour(10):
        raise AssertionError("Solar instant was not carried")
    if event.driver_horizontal is not None or event.driver_vertical is not None:
        raise AssertionError("Window events need no driver angles")
    dumped = event.to_dict()
    if dumped["hit_faces"] != [[2, 7]] or dumped["when"] != "2023-06-01T10:00:00":
        raise AssertionError("to_dict is not JSON ready: %r" % dumped)
    # Stronger reflectance path crosses the strong limit at theta < 15.
    hot = FakePath(at_hour(10), math.pi * 2100.0)
    strong_events = build_events([hot], [None], (1.0, 0.0, 0.0), "f",
                                 "window", 30.0)
    if strong_events[0].severity != STRONG:
        raise AssertionError("B=2100 at theta=0 must be strong")


@test
def test_build_events_geometry_angles():
    path = FakePath(at_hour(9), math.pi * 100.0, direction=(0.0, 0.6, 0.8))
    events = build_events([path], [None], (0.0, 0.0, 1.0), "f", "window", 30.0)
    close(events[0].theta, math.degrees(math.acos(0.8)))
    close(events[0].horizontal_elevation, math.degrees(math.asin(0.8)))

    cos20 = math.cos(math.radians(20.0))
    sin20 = math.sin(math.radians(20.0))
    cos30 = math.cos(math.radians(30.0))
    sin30 = math.sin(math.radians(30.0))
    slanted = (cos20 * cos30, cos20 * sin30, sin20)
    mirrored = (cos20 * cos30, -cos20 * sin30, sin20)
    paths = [
        FakePath(at_hour(9), math.pi * 100.0, direction=slanted),
        FakePath(at_hour(9), math.pi * 100.0, direction=mirrored),
        FakePath(at_hour(9), math.pi * 100.0, direction=(0.0, 0.0, -1.0)),
    ]
    events = build_events(paths, [None], (1.0, 0.0, 0.0), "driver-seat",
                          DRIVER_TYPE, 30.0)
    # Vertical angle is local to the gaze plane: an off-axis ray at 20 deg
    # world elevation reads deeper into the field than its elevation.
    expected_vertical = math.degrees(math.atan2(sin20, cos20 * cos30))
    for event in events[:2]:
        close(event.driver_horizontal, 30.0, 1e-6)
        close(event.driver_vertical, expected_vertical, 1e-6)
        close(event.horizontal_elevation, 20.0, 1e-6)
    # A vertical ray has no azimuth: the local frame reports it as fully
    # off the gaze plane (horizontal 0, vertical 90).
    close(events[2].driver_horizontal, 0.0, 1e-9)
    close(events[2].driver_vertical, 90.0, 1e-9)


@test
def test_driver_vertical_follows_gaze_pitch():
    pitch = math.radians(10.0)
    pitched = (math.cos(pitch), 0.0, math.sin(pitch))

    def one(direction, eye):
        return build_events(
            [FakePath(at_hour(9), math.pi * 100.0, direction=direction)],
            [None], eye, "driver-seat", DRIVER_TYPE, 30.0)[0]

    # Looking straight along the gaze stays centred whatever the pitch.
    centred = one(pitched, pitched)
    close(centred.driver_vertical, 0.0, 1e-9)
    close(centred.driver_horizontal, 0.0, 1e-9)
    # The same horizontal ray reads 0 deg under a level gaze but 10 deg
    # below a 10 deg raised gaze: vertical is local, not world elevation.
    level = one((1.0, 0.0, 0.0), (1.0, 0.0, 0.0))
    raised = one((1.0, 0.0, 0.0), pitched)
    close(level.driver_vertical, 0.0, 1e-9)
    close(raised.driver_vertical, 10.0, 1e-6)
    close(raised.driver_horizontal, 0.0, 1e-6)
    # The zenith under the raised gaze sits 80 deg off the gaze plane.
    close(one((0.0, 0.0, 1.0), pitched).driver_vertical, 80.0, 1e-6)


@test
def test_hoy_is_annual_across_dates_and_year_end():
    def one(path):
        return build_events([path], [None], (1.0, 0.0, 0.0), "f",
                            "window", 30.0)[0]

    first = one(FakePath(at_hour(9), math.pi * 100.0))
    second = one(FakePath(at_hour(9, day=2), math.pi * 100.0))
    close(first.hoy, annual_hoy(at_hour(9)))
    close(second.hoy, annual_hoy(at_hour(9, day=2)))
    close(second.hoy - first.hoy, 24.0)
    if second.start_minute <= first.start_minute:
        raise AssertionError("Annual minutes must advance across dates")

    new_year = one(FakePath(datetime(2024, 1, 1, 0), math.pi * 100.0))
    leap_day = one(FakePath(datetime(2024, 2, 29, 12), math.pi * 100.0))
    year_end = one(FakePath(datetime(2023, 12, 31, 23), math.pi * 100.0))
    close(new_year.hoy, 0.0)
    close(new_year.start_minute, 0.0)
    close(leap_day.hoy, 59.0 * 24.0 + 12.0)   # 2024-02-29 is day 60
    close(year_end.hoy, 364.0 * 24.0 + 23.0)  # 2023-12-31 is day 365
    close(year_end.hoy + 1.0, 8760.0)         # a common year holds 8760 hours
    summary = hoy_summary(
        [first, second], 1,
        [annual_hoy(at_hour(9)), annual_hoy(at_hour(9, day=2))])
    for entry in summary:
        if entry["detectors"][0]["event_count"] != 1:
            raise AssertionError("Same clock time on two dates must not collide")

    # Vertical gaze: the zero horizontal-forward vector falls back to +X
    # instead of being normalized.
    gaze = FakePath(at_hour(9), math.pi * 100.0, direction=(0.0, 1.0, 0.0))
    events = build_events([gaze], [None], (0.0, 0.0, 1.0), "driver-seat",
                          DRIVER_TYPE, 30.0)
    close(events[0].driver_horizontal, 90.0, 1e-9)
    close(events[0].driver_vertical, 0.0, 1e-9)


@test
def test_direct_paths_are_excluded_by_default():
    reflected = FakePath(at_hour(9), math.pi * 1600.0, ray_id=1,
                         hit_faces=((0, 0),))
    direct = FakePath(at_hour(9), math.pi * 1600.0, ray_id=2, hit_faces=())
    events = build_events([reflected, direct], [None], (1.0, 0.0, 0.0),
                          "f", "window", 30.0)
    if len(events) != 1 or events[0].ray_id != 1:
        raise AssertionError("Direct hit_faces=() path was not excluded")
    kept = build_events([direct], [None], (1.0, 0.0, 0.0), "f", "window",
                        30.0, include_direct=True)
    if len(kept) != 1 or kept[0].hit_faces != ():
        raise AssertionError("include_direct failed to keep the direct path")


@test
def test_window_thirty_exactly_passes_and_thirty_one_fails():
    base = at_hour(9)
    exact = window_report([make_event(SLIGHT, base, minutes=30.0)])
    if exact["over30_count"] != 0 or exact["max_continuous_minutes"] != 30.0:
        raise AssertionError("A 30 minute run must not exceed the limit")
    overrun = window_report([make_event(SLIGHT, base, minutes=31.0)])
    if overrun["over30_count"] != 1 or overrun["max_continuous_minutes"] != 31.0:
        raise AssertionError("A 31 minute run must exceed the limit")


@test
def test_same_instant_paths_do_not_double_count():
    paths = [
        FakePath(at_hour(9), math.pi * 2000.0, ray_id=1, hit_faces=((0, 0),)),
        FakePath(at_hour(9), math.pi * 2500.0, ray_id=2, hit_faces=((0, 1),)),
    ]
    events = build_events(paths, [None], (1.0, 0.0, 0.0), "facade",
                          "window", 30.0)
    report = continuous_analysis(events)
    detector = report["detectors"][0]
    # Two strong events at the same instant cover 30 minutes, not 60.
    close(detector["strong_minutes"], 30.0)
    close(detector["slight_minutes"], 0.0)
    close(detector["total_minutes"], 30.0)
    close(detector["max_B"], 2500.0, 1e-6)
    target = report["targets"]["facade"]
    if len(target["segments"]) != 1 or target["over30_count"] != 0:
        raise AssertionError("Same-instant paths produced separate segments")
    close(target["max_continuous_minutes"], 30.0)
    counted = hoy_summary(
        events, 1, [annual_hoy(at_hour(9))])[0]["detectors"][0]
    if counted["event_count"] != 2:
        raise AssertionError("Both paths must stay visible in the summary")


@test
def test_gaps_nights_and_touching_intervals():
    day = datetime(2023, 6, 1)
    first = make_event(SLIGHT, datetime(2023, 6, 1, 9), 30.0)
    late = make_event(SLIGHT, datetime(2023, 6, 1, 10), 30.0)
    gapped = window_report([first, late])
    if len(gapped["segments"]) != 2 or gapped["over30_count"] != 0:
        raise AssertionError("A one hour gap must split the window segments")
    close(gapped["max_continuous_minutes"], 30.0)

    touching = make_event(SLIGHT, datetime(2023, 6, 1, 9, 30), 30.0)
    merged = window_report([first, touching])
    if len(merged["segments"]) != 1 or merged["over30_count"] != 1:
        raise AssertionError("Touching intervals must merge to one segment")
    close(merged["max_continuous_minutes"], 60.0)

    # Cross-midnight adjacency stays split because merging is per date.
    evening = make_event(SLIGHT, datetime(2023, 6, 1, 23, 50), 10.0)
    morning = make_event(SLIGHT, at_hour(0, day=2), 10.0)
    across = window_report([evening, morning])
    if len(across["segments"]) != 2 or across["over30_count"] != 0:
        raise AssertionError("Night break must not merge across dates")
    close(across["max_continuous_minutes"], 10.0)

    # Acceptable events never form segments.
    quiet = make_event(ACCEPTABLE, datetime(2023, 6, 1, 12), 60.0)
    alone = window_report([quiet])
    if alone["segments"] or alone["max_continuous_minutes"] != 0.0:
        raise AssertionError("Acceptable severity leaked into window segments")


@test
def test_window_elevation_and_severity_filtering():
    in_band = make_event(SLIGHT, at_hour(9), minutes=40.0, elevation=20.0)
    too_high = make_event(STRONG, at_hour(9), minutes=200.0, elevation=50.0)
    below_horizon = make_event(STRONG, at_hour(9), minutes=200.0,
                               elevation=-5.0)
    horizon = make_event(SLIGHT, at_hour(0, day=2), minutes=30.0,
                         elevation=0.0)
    ceiling = make_event(STRONG, at_hour(10, day=2), minutes=31.0,
                         elevation=45.0)
    report = window_report([in_band, too_high, below_horizon, horizon,
                            ceiling])
    # Only the 0 <= elevation <= 45 events count: 40, 30 and 31 minutes.
    if len(report["segments"]) != 3:
        raise AssertionError("Elevation filter admitted out-of-band events")
    if report["over30_count"] != 2:
        raise AssertionError("Expected the 40 and 31 minute runs to exceed")
    close(report["max_continuous_minutes"], 40.0)


@test
def test_driver_any_slight_event_prohibits():
    seat = at_hour(9)
    slight = make_event(SLIGHT, seat, target_type=DRIVER_TYPE,
                        driver_horizontal=10.0, driver_vertical=5.0,
                        visible_distance=50.0)
    if not driver_prohibited(slight):
        raise AssertionError("Slight driver glare inside the view must prohibit")
    report = continuous_analysis([slight])["targets"]["facade"]
    if not report["prohibited"] or len(report["segments"]) != 1:
        raise AssertionError("Driver prohibition was not reported")
    acceptable = make_event(ACCEPTABLE, seat, target_type=DRIVER_TYPE,
                            driver_horizontal=0.0, driver_vertical=0.0,
                            visible_distance=10.0)
    if driver_prohibited(acceptable):
        raise AssertionError("Acceptable severity must never prohibit")
    wild = make_event(STRONG, seat, target_type=DRIVER_TYPE,
                      driver_horizontal=80.0, driver_vertical=5.0,
                      visible_distance=10.0)
    if driver_prohibited(wild):
        raise AssertionError("Glare outside the view must not prohibit")


@test
def test_driver_distance_and_fov_boundaries():
    def event(distance, horizontal=10.0, vertical=5.0):
        return make_event(SLIGHT, at_hour(9), target_type=DRIVER_TYPE,
                          driver_horizontal=horizontal,
                          driver_vertical=vertical, visible_distance=distance)

    if not driver_prohibited(event(100.0)):
        raise AssertionError("100 m is inside the distance limit")
    if driver_prohibited(event(100.0001)):
        raise AssertionError("Beyond 100 m must not prohibit")
    if not driver_prohibited(event(0.0)):
        raise AssertionError("0 m is inside the distance limit")
    if driver_prohibited(event(-0.001)):
        raise AssertionError("Negative distance must not prohibit")
    if driver_prohibited(event(None)):
        raise AssertionError("Unknown distance must not prohibit")

    if not driver_prohibited(event(50.0, horizontal=30.0)):
        raise AssertionError("+30 deg is inside the horizontal limit")
    if not driver_prohibited(event(50.0, horizontal=-30.0)):
        raise AssertionError("Absolute angles must count both sides")
    if driver_prohibited(event(50.0, horizontal=30.1)):
        raise AssertionError("Beyond 30 deg horizontal must not prohibit")
    if not driver_prohibited(event(50.0, vertical=20.0)):
        raise AssertionError("+20 deg is inside the vertical limit")
    if driver_prohibited(event(50.0, vertical=20.1)):
        raise AssertionError("Beyond 20 deg vertical must not prohibit")


@test
def test_merge_intervals_unions():
    if merge_intervals([]) != []:
        raise AssertionError("Empty input must stay empty")
    merged = merge_intervals([(5, 8), (1, 4), (2, 6)])
    if merged != [(1, 8)]:
        raise AssertionError("Unsorted overlaps must merge: %r" % (merged,))
    if merge_intervals([(0, 1), (1, 2)]) != [(0, 2)]:
        raise AssertionError("Touching intervals must merge")
    if merge_intervals([(0, 1), (3, 4)]) != [(0, 1), (3, 4)]:
        raise AssertionError("Disjoint intervals must stay separate")
    if merge_intervals([(1, 5), (2, 3)]) != [(1, 5)]:
        raise AssertionError("Contained intervals must collapse")
    datetimes = merge_intervals([(at_hour(9), at_hour(9, 30)),
                                 (at_hour(9, 30), at_hour(10))])
    if datetimes != [(at_hour(9), at_hour(10))]:
        raise AssertionError("Datetime intervals failed to merge")
    expect_value_error(lambda: merge_intervals([(2, 1)]), "reversed interval")


@test
def test_detector_minutes_use_interval_unions():
    events = [
        make_event(SLIGHT, at_hour(9), 30.0, target_id="w1", B=1500.0),
        make_event(SLIGHT, at_hour(9, 30), 30.0, target_id="w1", B=1600.0),
        make_event(STRONG, at_hour(9), 30.0, target_id="w2", B=5000.0),
        make_event(ACCEPTABLE, at_hour(12), 30.0, target_id="w3", B=800.0),
        make_event(SLIGHT, at_hour(9, day=2), 30.0, target_id="w1", B=1550.0),
    ]
    detector = continuous_analysis(events)["detectors"][7]
    # Three impacting events of 30 minutes cover only 90 union-minutes on
    # day one plus 30 on day two; annual time is a union, not a count.
    close(detector["slight_minutes"], 90.0)
    close(detector["strong_minutes"], 30.0)
    close(detector["total_minutes"], 90.0)
    close(detector["max_B"], 5000.0)
    if detector["detector_index"] != 0:
        raise AssertionError("Detector index was not reported")


@test
def test_hoy_summary_preserves_input_order():
    events = [
        make_event(SLIGHT, at_hour(10), B=1800.0, theta=12.0),
        make_event(STRONG, at_hour(10), B=4200.0, theta=25.0),
        make_event(SLIGHT, at_hour(9), B=2500.0, theta=20.0),
    ]
    ten = annual_hoy(at_hour(10))
    nine = annual_hoy(at_hour(9))
    summary = hoy_summary(events, 2, [ten, nine, ten, 8.0])
    if len(summary) != 4:
        raise AssertionError("Each input HOY needs one summary entry")
    if [entry["hoy"] for entry in summary] != [ten, nine, ten, 8.0]:
        raise AssertionError("Input HOY order was not preserved")
    first = summary[0]["detectors"]
    close(first[0]["B_max"], 4200.0)
    if first[0]["severity"] != STRONG or first[0]["theta"] != 25.0:
        raise AssertionError("Worst event must set severity and theta")
    if first[0]["event_count"] != 2:
        raise AssertionError("Duplicate HOY must count all events")
    if first[1] != {"B_max": None, "severity": ACCEPTABLE, "theta": None,
                    "event_count": 0, "ray_id": None, "hit_faces": ()}:
        raise AssertionError("Silent detectors need zero-impact entries")
    if summary[2] != summary[0]:
        raise AssertionError("Duplicated HOY entries must agree")
    if summary[3]["detectors"][0]["event_count"] != 0:
        raise AssertionError("Unrequested instants must stay empty")


@test
def test_broadcast_and_validation():
    paths = [
        FakePath(at_hour(9), math.pi * 1600.0, detector_index=0,
                 detector_id=0, direction=(1.0, 0.0, 0.0)),
        FakePath(at_hour(9), math.pi * 1600.0, detector_index=1,
                 detector_id=1, direction=(0.0, 1.0, 0.0)),
    ]
    shared = build_events(paths, [None, None], (1.0, 0.0, 0.0),
                          "same-window", "window", 15.0)
    close(shared[0].theta, 0.0)
    close(shared[1].theta, 90.0)
    if shared[0].target_id != "same-window":
        raise AssertionError("Shared target was not broadcast")
    per_detector = build_events(paths, [None, None],
                                [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0)],
                                ["w0", "w1"], "window", 15.0)
    close(per_detector[0].theta, 0.0)
    close(per_detector[1].theta, 0.0)
    if ([event.target_id for event in per_detector] != ["w0", "w1"] or
            [event.detector_id for event in per_detector] != [0, 1]):
        raise AssertionError("Per-detector lists were misaligned")

    expect_value_error(
        lambda: build_events([], [None], (1.0, 0.0, 0.0), "t", "window", 0.0),
        "zero time step")
    expect_value_error(
        lambda: build_events([], [None], (1.0, 0.0, 0.0), "t", "window", -5.0),
        "negative time step")
    expect_value_error(
        lambda: build_events([], [None], (0.0, 0.0, 0.0), "t", "window", 5.0),
        "zero eye direction")
    expect_value_error(
        lambda: build_events([], [None], (1.0, 0.0, 0.0), "t", "curb", 5.0),
        "unknown target type")
    expect_value_error(
        lambda: build_events([], [None], [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0)],
                             "t", "window", 5.0),
        "eye list longer than detectors")
    expect_value_error(
        lambda: build_events([], [None], (1.0, 0.0, 0.0), ["a", "b"],
                             "window", 5.0),
        "target list longer than detectors")
    stray = [FakePath(at_hour(9), math.pi, detector_index=3)]
    expect_value_error(
        lambda: build_events(stray, [None], (1.0, 0.0, 0.0), "t",
                             "window", 5.0),
        "detector index out of range")


def json_report(report):
    """Convert analysis segments into JSON-safe iso tuples."""
    targets = {}
    for target_id, entry in report["targets"].items():
        converted = dict(entry)
        converted["segments"] = [
            [start.isoformat(), end.isoformat(), minutes]
            for start, end, minutes in entry["segments"]]
        targets[str(target_id)] = converted
    return {
        "detectors": {str(key): value
                      for key, value in report["detectors"].items()},
        "targets": targets,
    }


def main():
    records = []
    failure = None
    for function in TESTS:
        try:
            function()
            records.append({"test": function.__name__, "status": "PASS"})
            print("PASS %s" % function.__name__)
        except Exception as error:
            records.append({"test": function.__name__, "status": "FAIL",
                            "error": str(error)})
            print("FAIL %s: %s" % (function.__name__, error))
            if failure is None:
                failure = error
    passed = sum(1 for record in records if record["status"] == "PASS")

    # Same-instant double paths: 30 union-minutes although two events exist.
    sample_paths = [
        FakePath(at_hour(9), math.pi * 2600.0, ray_id=1, hit_faces=((0, 0),)),
        FakePath(at_hour(9), math.pi * 1600.0, ray_id=2, hit_faces=((0, 1),)),
    ]
    sample_events = build_events(sample_paths, [None], (1.0, 0.0, 0.0),
                                 "sample-facade", "window", 30.0)
    output = os.path.join(HERE, "event_results.json")
    payload = {
        "scope": "glare event rules; continuous minutes are interval unions",
        "totals": {"tests": len(records), "passed": passed,
                   "failed": len(records) - passed},
        "results": records,
        "sample": {
            "events": [event.to_dict() for event in sample_events],
            "continuous_analysis": json_report(continuous_analysis(sample_events)),
            "hoy_summary": hoy_summary(
                sample_events, 1,
                [annual_hoy(at_hour(9)), annual_hoy(at_hour(10))]),
        },
    }
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(payload, indent=2, ensure_ascii=False))
    print("%d/%d event tests passed" % (passed, len(records)))
    print(output)
    if failure is not None:
        raise failure


main()
