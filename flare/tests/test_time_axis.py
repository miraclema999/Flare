"""Minute-step and fractional-HOY tests for the Flare solar catalog."""

import io
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from core import SolarCatalog


TESTS = []


def test(function):
    TESTS.append(function)
    return function


@test
def test_one_minute_catalog_and_hoy_roundtrip():
    catalog = SolarCatalog.generate(
        2023, 0, 0, 0, months=[3], days=[21], hours=[12],
        time_step_minutes=1.0)
    if len(catalog) != 60:
        raise AssertionError("Expected 60 one-minute samples around equator noon")
    first = catalog[0]
    last = catalog[-1]
    expected = (80 - 1) * 24 + 12
    if abs(first.hoy - expected) > 1.0e-12:
        raise AssertionError("Incorrect first HOY")
    if abs(last.hoy - (expected + 59.0 / 60.0)) > 1.0e-9:
        raise AssertionError("Incorrect final HOY")
    if last.when.minute != 59:
        raise AssertionError("One-minute axis did not reach minute 59")
    if catalog.time_step_minutes != 1.0:
        raise AssertionError("Time-step metadata was lost")


@test
def test_fractional_minutes_and_half_minute_steps():
    catalog = SolarCatalog.generate(
        2023, 0, 0, 0, months=[3], days=[21], hours=[12], minutes=[0, 30])
    if len(catalog) != 2 or abs(catalog[1].hoy - catalog[0].hoy - 0.5) > 1.0e-12:
        raise AssertionError("Fractional HOY mapping failed")
    half = SolarCatalog.generate(
        2023, 0, 0, 0, months=[3], days=[21], hours=[12],
        time_step_minutes=0.5)
    if len(half) != 120:
        raise AssertionError("Half-minute catalog has wrong size")
    if abs(half[1].when.timestamp() - half[0].when.timestamp() - 30.0) > 1.0e-6:
        raise AssertionError("Half-minute step did not produce 30 seconds")


@test
def test_time_axis_validation():
    try:
        SolarCatalog.generate(2023, 0, 0, 0, time_step_minutes=0)
        raise AssertionError("Zero time step accepted")
    except ValueError:
        pass
    try:
        SolarCatalog.generate(2023, 0, 0, 0, minutes=[0], time_step_minutes=1)
        raise AssertionError("Ambiguous minute settings accepted")
    except ValueError:
        pass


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
            failure = error
            break
    output = os.path.join(HERE, "time_axis_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d time-axis tests passed" % len(records))
    print(output)


main()
