"""Small tests for physical-path reduction, cache domains and previews."""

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

from contracts import PathRecord, RaySample, TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from cpu import RhinoCpuBackend
from preview import build_previews, preview_selection
from reduction import reduce_paths
from runtime import AnalysisSession
from sampling import HemisphereSampler, detectors_from_points


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def close(actual, expected, tolerance=1.0e-9):
    if abs(actual - expected) > tolerance:
        raise AssertionError("%r != %r" % (actual, expected))


def tuple_vector(vector):
    return (float(vector.X), float(vector.Y), float(vector.Z))


def sun(direction, minute=0):
    vector = rg.Vector3d(*direction)
    vector.Unitize()
    altitude = math.degrees(math.asin(vector.Z))
    return SunSample(datetime(2023, 6, 1, 12, minute), altitude, 0.0, vector)


def record(ray_id, direction, detector_index=0, detector_id=None,
           hit_faces=((0, 0),), throughput=0.5, status="escaped"):
    sample = RaySample(
        ray_id, detector_index, ray_id, (0, 0, 0), (0, 0, 1),
        1.0, 1.0, 1.0, detector_id)
    points = [(0.0, 0.0, 0.0)]
    if hit_faces:
        points.append((0.0, 1.0, 1.0))
    return PathRecord(sample, status, throughput, direction,
                      hit_faces, points=points)


@test
def test_duplicate_angular_samples_choose_closest_without_scaling_lux():
    center = (0.0, 0.0, 1.0)
    rotated = rg.Vector3d(0, 0, 1)
    rotated.Rotate(math.radians(0.5), rg.Vector3d.XAxis)
    records = [
        record(0, tuple_vector(rotated), throughput=0.1),
        record(1, center, throughput=0.5),
        record(2, tuple_vector(rotated), throughput=0.2),
    ]
    catalog = SolarCatalog([sun(center)])
    paths, summary = reduce_paths(records, catalog, 1.0)
    if len(paths) != 1:
        raise AssertionError("Duplicate physical path was not merged")
    path = paths[0]
    if path.representative_ray_id != 1 or path.support_count != 3:
        raise AssertionError("Wrong representative or support count")
    close(path.path_gain, 0.5)
    close(path.illuminance, catalog[0].illuminance * 0.5)
    if summary["raw_matches"] != 3 or summary["duplicate_matches"] != 2:
        raise AssertionError("Reduction diagnostics are inconsistent")
    if summary["rtree_calls"] != 2 or summary["direction_cache_hits"] != 1:
        raise AssertionError("Exact-direction match cache did not reuse a query")


@test
def test_reduction_key_separates_detector_time_and_face_sequence():
    center = (0.0, 0.0, 1.0)
    catalog = SolarCatalog([sun(center, 0), sun(center, 1)])
    records = [
        record(0, center, detector_index=0, detector_id=10,
               hit_faces=((0, 0),)),
        record(1, center, detector_index=0, detector_id=10,
               hit_faces=((0, 1),)),
        record(2, center, detector_index=1, detector_id=20,
               hit_faces=((0, 0),)),
    ]
    paths, summary = reduce_paths(records, catalog, 0.1)
    if len(paths) != 6 or summary["unique_paths"] != 6:
        raise AssertionError("Physical key collapsed distinct paths")
    if len(set(path.detector_id for path in paths)) != 2:
        raise AssertionError("Stable detector IDs were not retained")
    direct = record(3, center, hit_faces=(), throughput=1.0)
    stopped = record(4, center, hit_faces=(), status="max_bounces")
    direct_paths, direct_summary = reduce_paths(
        [direct, stopped], SolarCatalog([sun(center)]), 0.1)
    if len(direct_paths) != 1 or direct_paths[0].hit_faces != ():
        raise AssertionError("Direct empty-face path was lost")
    if direct_summary["status_counts"].get("max_bounces") != 1:
        raise AssertionError("Terminated path status was not counted")


@test
def test_trace_and_reduction_cache_domains():
    session = AnalysisSession()
    scene = Scene([], [], tolerance=1.0e-6)
    detectors = detectors_from_points([(0, 0, 0)])
    sampler = HemisphereSampler(detectors, 8, seed=5)
    catalog = SolarCatalog([sun(sampler.sample(0, 0).direction)])
    options = TraceOptions(batch_rays=3)
    arguments = (scene, catalog, detectors, 8, 5, options)
    first = session.trace_and_reduce(
        *arguments, scene_key="scene-a", catalog_key="catalog-a",
        angle_tolerance=0.001)
    second = session.trace_and_reduce(
        *arguments, scene_key="scene-a", catalog_key="catalog-a",
        angle_tolerance=0.001)
    if first[2]["trace_cache_hit"] or not second[2]["trace_cache_hit"]:
        raise AssertionError("Trace cache did not hit on identical input")
    if not second[3]["reduction_cache_hit"]:
        raise AssertionError("Reduction cache did not hit")
    third = session.trace_and_reduce(
        *arguments, scene_key="scene-a", catalog_key="catalog-a",
        angle_tolerance=0.002)
    if not third[2]["trace_cache_hit"] or third[3]["reduction_cache_hit"]:
        raise AssertionError("Tolerance change incorrectly retraced or reused reduction")
    changed = session.trace_and_reduce(
        scene, catalog, detectors, 8, 5, options,
        scene_key="scene-b", catalog_key="catalog-a", angle_tolerance=0.002)
    if changed[2]["trace_cache_hit"]:
        raise AssertionError("Scene change did not invalidate tracing")
    stats = session.stats()
    if stats.get("trace_builds") != 2 or stats.get("trace_hits") != 2:
        raise AssertionError("Cache counters are not reliable: %r" % stats)


@test
def test_traced_quad_samples_merge_without_multiplying_lux():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 32, seed=0)
    center = (0.0, 0.0, 1.0)
    sun_vector = rg.Vector3d(0, 0, 1)
    selected = None
    for index in range(32):
        candidate = rg.Vector3d(*sampler.sample(0, index).direction)
        normal = candidate - sun_vector
        if normal.Length > 1.0e-6:
            selected = index
            normal.Unitize()
            hit = rg.Point3d.Origin + candidate
            plane = rg.Plane(hit, normal)
            mesh = rg.Mesh()
            for x, y in [(-20, -20), (20, -20), (20, 20), (-20, 20)]:
                point = hit + plane.XAxis * x + plane.YAxis * y
                mesh.Vertices.Add(point)
            mesh.Faces.AddFace(0, 1, 2, 3)
            break
    scene = Scene([mesh], [Material.constant("mirror", 0.5)],
                  tolerance=1.0e-6)
    records, _ = RhinoCpuBackend().trace(
        scene, sampler, TraceOptions(max_bounces=1, min_throughput=0.0,
                                    batch_rays=7))
    catalog = SolarCatalog([sun(center)])
    paths, summary = reduce_paths(records, catalog, 180.0)
    mirrored = [path for path in paths if path.hit_faces == ((0, 0),)]
    if len(mirrored) != 1:
        raise AssertionError("Traced Quad paths did not merge by original face")
    path = mirrored[0]
    if path.support_count <= 1 or summary["duplicate_matches"] <= 0:
        raise AssertionError("Integration case did not exercise duplicate samples")
    if path.representative_ray_id != selected:
        raise AssertionError("Exact analytic sample was not selected")
    close(path.illuminance, catalog[0].illuminance * 0.5)


@test
def test_preview_is_bounded_and_only_for_unique_valid_paths():
    center = (0.0, 0.0, 1.0)
    records = [record(0, center), record(1, center)]
    paths, _ = reduce_paths(records, SolarCatalog([sun(center)]), 0.1)
    scene = Scene([], [], tolerance=1.0e-6)
    sampler = HemisphereSampler(detectors_from_points([(0, 0, 0)]), 2)
    if len(preview_selection(paths, 0)) != 0:
        raise AssertionError("Zero preview limit was ignored")
    previews = build_previews(
        paths, 1, scene, sampler, TraceOptions(), tail_length=1.0)
    if len(previews) != 1:
        raise AssertionError("Duplicate previews were created")
    if not isinstance(previews[paths[0].key], rg.Polyline):
        raise AssertionError("Preview is not a Rhino Polyline")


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
    output = os.path.join(HERE, "reduction_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d reduction tests passed" % len(records))
    print(output)


main()
