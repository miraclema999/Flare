"""Synthetic tests for the CPU reference backend; run inside Rhino Python 3."""

import io
import json
import math
import os
import sys
from datetime import datetime

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from core import (AnalysisCancelled, BackwardRayTracer, Material, Scene,
                  SolarCatalog, SunMatcher, SunSample, day_of_year, run_analysis,
                  sun_direct_normal_illuminance)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def close(actual, expected, tolerance=1.0e-8):
    if abs(actual - expected) > tolerance:
        raise AssertionError("%r != %r" % (actual, expected))


def vector_close(actual, expected, tolerance=1.0e-7):
    close(actual.X, expected.X, tolerance)
    close(actual.Y, expected.Y, tolerance)
    close(actual.Z, expected.Z, tolerance)


def horizontal_quad(z=0.0, half=3.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(-half, -half, z)
    mesh.Vertices.Add(half, -half, z)
    mesh.Vertices.Add(half, half, z)
    mesh.Vertices.Add(-half, half, z)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def vertical_quad(y, half=4.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(-half, y, -half)
    mesh.Vertices.Add(half, y, -half)
    mesh.Vertices.Add(half, y, half)
    mesh.Vertices.Add(-half, y, half)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def unit(x, y, z):
    value = rg.Vector3d(x, y, z)
    value.Unitize()
    return value


def sample(direction, when=None, altitude=None):
    direction = rg.Vector3d(direction)
    direction.Unitize()
    if altitude is None:
        altitude = math.degrees(math.asin(direction.Z))
    return SunSample(when or datetime(2023, 6, 1, 12, 0),
                     altitude, 0.0, direction)


def scene(meshes, materials, face_materials=None):
    return Scene(meshes, materials, face_materials, tolerance=1.0e-6)


@test
def test_dates_and_fresnel():
    if day_of_year(2023, 12, 31) != 365:
        raise AssertionError("Non-leap annual day")
    if day_of_year(2024, 12, 31) != 366:
        raise AssertionError("Leap annual day")
    try:
        day_of_year(2023, 2, 29)
        raise AssertionError("Invalid date accepted")
    except ValueError:
        pass

    ior = 1.52
    material = Material.fresnel("glass", ior)
    expected = ((1.0 - ior) / (1.0 + ior)) ** 2
    close(material.reflect(0.0), expected)
    plate = Material.fresnel("plate", ior, True)
    close(plate.reflect(0.0), 2.0 * expected / (1.0 + expected))
    close(material.reflect(math.pi * 0.5), 1.0)
    close(Material.constant("mirror", 0.8).reflect(0.3), 0.8)
    close(sun_direct_normal_illuminance(90.0),
          137000.0 * math.exp(-0.223))


@test
def test_scene_mapping_and_validation():
    triangle = rg.Mesh()
    triangle.Vertices.Add(10.0, 0.0, 0.0)
    triangle.Vertices.Add(11.0, 0.0, 0.0)
    triangle.Vertices.Add(10.0, 1.0, 0.0)
    triangle.Faces.AddFace(0, 1, 2)
    materials = [Material.constant("a", 0.5), Material.constant("b", 0.6)]
    built = scene([horizontal_quad(), triangle], materials, [0, 1])
    if built.triangle_count != 3 or built.source_face_count != 2:
        raise AssertionError("Quad triangulation or source mapping failed")
    if built.triangle_materials != [0, 0, 1]:
        raise AssertionError("Per-mesh material expansion failed")
    built = scene([horizontal_quad(), triangle], materials, [1, 0])
    if built.triangle_materials != [1, 1, 0]:
        raise AssertionError("Deterministic material assignment failed")
    try:
        scene([horizontal_quad()], materials, [0, 1, 0])
        raise AssertionError("Invalid material mapping length accepted")
    except ValueError:
        pass
    degenerate = rg.Mesh()
    degenerate.Vertices.Add(0.0, 0.0, 0.0)
    degenerate.Vertices.Add(1.0, 0.0, 0.0)
    degenerate.Vertices.Add(2.0, 0.0, 0.0)
    degenerate.Faces.AddFace(0, 1, 2)
    try:
        scene([degenerate], materials)
        raise AssertionError("Degenerate face accepted")
    except ValueError:
        pass


@test
def test_direct_sun_and_no_match():
    direction = unit(0.0, 0.0, 1.0)
    catalog = SolarCatalog([sample(direction)])
    empty = scene([], [])
    results, report = run_analysis(
        empty, catalog, [rg.Point3d.Origin], [direction], angle_tolerance=0.1)
    result = results[0]
    if result.status != "escaped" or len(result.matches) != 1:
        raise AssertionError("Direct sun path did not escape and match")
    close(result.throughput, 1.0)
    close(result.total_illuminance, catalog[0].illuminance)
    if report["matches"] != 1:
        raise AssertionError("Analysis report mismatch")
    results, _ = run_analysis(
        empty, catalog, [rg.Point3d.Origin], [unit(1.0, 0.0, 0.0)])
    if results[0].matches or results[0].total_illuminance != 0.0:
        raise AssertionError("Non-solar direction produced a match")


@test
def test_single_mirror_analytic():
    incoming = unit(0.0, 1.0, 1.0)
    outgoing = unit(0.0, -1.0, 1.0)
    mirror = scene([vertical_quad(1.0)], [Material.constant("mirror", 0.5)])
    tracer = BackwardRayTracer(mirror, max_bounces=4, min_throughput=0.0)
    result = tracer.trace(rg.Point3d.Origin, incoming)
    if result.status != "escaped" or len(result.reflectances) != 1:
        raise AssertionError("Single mirror path did not complete")
    vector_close(result.escape_direction, outgoing)
    close(result.throughput, 0.5)
    close(result.points[1].Y, 1.0)
    close(result.points[1].Z, 1.0)
    catalog = SolarCatalog([sample(outgoing, altitude=45.0)])
    results, _ = run_analysis(mirror, catalog, [rg.Point3d.Origin], [incoming])
    close(results[0].total_illuminance, catalog[0].illuminance * 0.5)


@test
def test_two_mirrors_and_nearest_hit():
    incoming = unit(0.0, 1.0, 1.0)
    materials = [Material.constant("first", 0.5),
                 Material.constant("second", 0.8)]
    mirrors = scene([vertical_quad(1.0), vertical_quad(-1.0)], materials, [0, 1])
    result = BackwardRayTracer(mirrors, 4, 0.0).trace(
        rg.Point3d.Origin, incoming)
    if len(result.reflectances) != 2:
        raise AssertionError("Two-mirror path did not reflect twice")
    close(result.throughput, 0.4)
    vector_close(result.escape_direction, incoming)
    if result.hit_faces != [(0, 0), (1, 0)]:
        raise AssertionError("Source face trace is incorrect")

    nearest = scene([vertical_quad(0.5), vertical_quad(1.0)], materials)
    result = BackwardRayTracer(nearest, 1, 0.0).trace(
        rg.Point3d.Origin, incoming)
    if result.hit_faces[0] != (0, 0):
        raise AssertionError("Nearest hit was not selected")


@test
def test_normal_incidence_occlusion_and_limits():
    catalog = SolarCatalog([sample(unit(0.0, 0.0, 1.0))])
    mirror = scene([horizontal_quad(1.0)], [Material.constant("mirror", 1.0)])
    result = BackwardRayTracer(mirror, 1, 0.0).trace(
        rg.Point3d.Origin, rg.Vector3d.ZAxis)
    vector_close(result.escape_direction, -rg.Vector3d.ZAxis)
    result.matches = SunMatcher(catalog, 1.0).match(
        result.escape_direction, result.throughput)
    if result.matches:
        raise AssertionError("Reflected downward ray matched the zenith sun")

    limited = BackwardRayTracer(mirror, 0, 0.0).trace(
        rg.Point3d.Origin, rg.Vector3d.ZAxis)
    if limited.status != "max_bounces" or limited.escape_direction is not None:
        raise AssertionError("Maximum bounce termination failed")

    weak = scene([horizontal_quad(1.0)], [Material.constant("weak", 0.01)])
    stopped = BackwardRayTracer(weak, 4, 0.02).trace(
        rg.Point3d.Origin, rg.Vector3d.ZAxis)
    if stopped.status != "below_threshold":
        raise AssertionError("Energy cutoff failed")


@test
def test_solar_catalog_metadata_and_low_sun():
    catalog = SolarCatalog.generate(
        2023, 0.0, 0.0, 0.0, months=[3], days=[21], hours=[12], minutes=[0])
    if len(catalog) != 1:
        raise AssertionError("Expected one equinox sample")
    value = catalog[0]
    if value.when != datetime(2023, 3, 21, 12, 0):
        raise AssertionError("Solar datetime metadata lost")
    # Local clock noon is shifted from apparent noon by the equation of time.
    if not 85.0 < value.altitude <= 90.0:
        raise AssertionError("Unexpected equinox altitude: %s" % value.altitude)

    all_day = SolarCatalog.generate(
        2023, 0.0, 0.0, 0.0, months=[3], days=[21],
        hours=list(range(24)), minutes=[0])
    above_ten = SolarCatalog.generate(
        2023, 0.0, 0.0, 0.0, months=[3], days=[21],
        hours=list(range(24)), minutes=[0], min_altitude=10.0)
    if not any(value.altitude < 10.0 for value in all_day):
        raise AssertionError("Low-sun samples missing")
    if len(above_ten) >= len(all_day):
        raise AssertionError("Altitude filter did not filter")


@test
def test_rtree_tolerance_and_multiple_matches():
    center = unit(0.0, -1.0, 1.0)
    rotated = rg.Vector3d(center)
    rotated.Rotate(math.radians(0.5), rg.Vector3d.XAxis)
    catalog = SolarCatalog([
        sample(center, datetime(2023, 6, 1, 12, 0), 45.0),
        sample(rotated, datetime(2023, 6, 1, 12, 5), 45.2),
    ])
    matches = SunMatcher(catalog, 1.0).match(center)
    if len(matches) != 2:
        raise AssertionError("RTree did not return both in-tolerance samples")
    if matches[0].sample_index != 0 or matches[0].angle_error > 1.0e-5:
        raise AssertionError("Matches are not ordered by angular error")
    close(matches[0].path_gain, 1.0)
    if len(SunMatcher(catalog, 0.25).match(center)) != 1:
        raise AssertionError("Exact angular post-check failed")
    if SunMatcher(catalog, 1.0).match(-center):
        raise AssertionError("Opposite direction matched")


@test
def test_determinism_and_cancellation():
    direction = unit(0.0, -1.0, 1.0)
    catalog = SolarCatalog([sample(direction)])
    built = scene([vertical_quad(1.0)], [Material.constant("mirror", 0.5)])
    arguments = (built, catalog, [rg.Point3d.Origin], [unit(0.0, 1.0, 1.0)])
    first, _ = run_analysis(*arguments)
    second, _ = run_analysis(*arguments)
    close(first[0].total_illuminance, second[0].total_illuminance)
    if first[0].matches[0].sample.iso_time != second[0].matches[0].sample.iso_time:
        raise AssertionError("Date output is not deterministic")
    try:
        BackwardRayTracer(built).trace(
            rg.Point3d.Origin, rg.Vector3d.YAxis, cancel=lambda: True)
        raise AssertionError("Cancellation callback was ignored")
    except AnalysisCancelled:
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
            print("FAIL %s: %s" % (function.__name__, error))
            failure = error
            break
    output = os.path.join(HERE, "last_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d CPU reference tests passed" % len(records))
    print(output)


main()
