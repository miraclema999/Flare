"""Phase 4 semantics: representative HOY events, qualified minutes,
zero-event targets, and catalog-driven HOY coverage."""

import io
import json
import math
import os
import sys
from datetime import datetime, timedelta

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import RaySample, TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from events import (GlareEvent, event_qualifies, hoy_summary,
                    continuous_analysis)
from workflow import annual_analysis, hoy_analysis
from sampling import detectors_from_points


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def event(severity, B, hoy, elevation=30.0, target_type="window",
          detector_index=0, detector_id="d0", target_id="T",
          ray_id=7, theta=10.0):
    return GlareEvent(
        detector_index=detector_index, detector_id=detector_id,
        target_id=target_id, target_type=target_type, time_index=None,
        when=datetime(2023, 6, 1) + timedelta(hours=hoy), hoy=hoy,
        start_minute=hoy * 60.0, end_minute=hoy * 60.0 + 1.0, theta=theta,
        horizontal_elevation=elevation, B=B, severity=severity,
        visible_distance=1.0, driver_horizontal=None, driver_vertical=None,
        ray_id=ray_id, hit_faces=((0, 0),))


@test
def test_rule_qualified_minutes_differ_from_all_impact():
    in_rule = event(2, 3000.0, 10.0, elevation=30.0)
    out_rule = event(2, 3000.0, 12.0, elevation=60.0)  # above 45 deg
    analysis = continuous_analysis([in_rule, out_rule])
    entry = analysis["detectors"]["d0"]
    if entry["total_minutes"] != 2.0:
        raise AssertionError("All impact minutes should cover both events")
    if entry["rule_qualified_minutes"] != 1.0:
        raise AssertionError(
            "Only the in-rule event qualifies: %r" % entry)
    if not event_qualifies(in_rule) or event_qualifies(out_rule):
        raise AssertionError("event_qualifies disagrees with the union")


@test
def test_hoy_fields_come_from_one_representative_event():
    slight_bright = event(1, 3000.0, 10.0, ray_id=1)
    strong_dim = event(2, 2000.0, 10.0, ray_id=2)
    summary = hoy_summary([slight_bright, strong_dim], 1, [10.0])
    entry = summary[0]["detectors"][0]
    if entry["severity"] != 2 or entry["B_max"] != 2000.0 or \
            entry["ray_id"] != 2:
        raise AssertionError(
            "B_max, severity and ray_id must all come from the worst event: "
            "%r" % entry)
    if entry["hit_faces"] != ((0, 0),):
        raise AssertionError("Representative hit faces missing")


@test
def test_annual_includes_zero_event_targets():
    detectors = detectors_from_points([(0, 0, 0), (1, 0, 0)], [(0, 1, 0)])

    class FakeResult(object):
        pass

    result = FakeResult()
    result.detectors = detectors
    result.target_ids = ["window-A", "window-B"]
    result.target_types = ["window", "window"]
    result.sensor_mesh = None
    quiet = event(2, 3000.0, 10.0, detector_index=0, detector_id=0,
                  target_id="window-A")
    result.events = [quiet]
    analysis = annual_analysis(result, include_segments=False)
    if analysis["target_ids"] != ["window-A", "window-B"]:
        raise AssertionError("Zero-event target missing: %r" %
                             analysis["target_ids"])
    index_b = analysis["target_ids"].index("window-B")
    if analysis["over30_counts"][index_b] != 0 or \
            analysis["driver_prohibited"][index_b] or \
            analysis["max_continuous_minutes"][index_b] != 0.0:
        raise AssertionError("Zero-event target must report explicit zeros")
    if analysis["values"][0] != 1.0:
        raise AssertionError("Event target lost its minutes")


@test
def test_hoy_range_follows_the_analysis_year():
    # A sun-up catalog ends at about 17:00 on 31 December; HOYs later than
    # that are still valid and must come back as night or not_computed.
    class FakeResult(object):
        pass

    result = FakeResult()
    result.detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    result.sensor_mesh = None
    result.events = []
    result.catalog = SolarCatalog([SunSample(
        when, 20.0, 0.0, rg.Vector3d(*_unit((0.2, 0.9, 0.4))))
        for when in (datetime(2023, 1, 1, 12), datetime(2023, 1, 2, 0))])
    result.metadata = {"year": 2023, "latitude": 0.0, "longitude": 0.0,
                       "timezone": 0.0}
    rows = hoy_analysis(result, [12.0, 24.0, 4000.5, 8759.5])["rows"]
    statuses = [row["status"] for row in rows]
    if statuses[0] != "computed" or statuses[1] != "computed":
        raise AssertionError("Catalog-covered HOYs were not computed: %r" % statuses)
    # HOY 4000.5 is 16:30 on day 167 at the equator: sun up, not in the catalog.
    if statuses[2] != "not_computed":
        raise AssertionError("A sun-up uncovered HOY must be not_computed: %r" % statuses)
    if statuses[3] != "night":
        raise AssertionError("31 December 23:30 must be night: %r" % statuses)
    for bad in (8760.0, 8783.5, -0.1):
        try:
            hoy_analysis(result, [bad])
        except ValueError as error:
            if "analysis year" not in str(error):
                raise AssertionError("Unclear range error: %s" % error)
        else:
            raise AssertionError("HOY %r outside 2023 was accepted" % bad)
    result.metadata = {"year": 2024, "latitude": 0.0, "longitude": 0.0,
                       "timezone": 0.0}
    hoy_analysis(result, [8783.5])  # leap year: valid
    try:
        hoy_analysis(result, [8784.0])
    except ValueError:
        return
    raise AssertionError("HOY 8784 was accepted for the leap year 2024")


def _unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return tuple(vector)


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
            failure = error
            break
    output = os.path.join(HERE, "phase4_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d phase-4 tests passed" % len(records))
    print(output)


main()
