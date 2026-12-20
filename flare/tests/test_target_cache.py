"""Target candidate cache: hit counters, radius rebuilds, stable events.

Phase 2.2: candidates are collected disk-free during streaming and cached by
(scene, detectors, catalog, coarse trace, trace options). Re-acceptance for a
different solar-disk radius or re-eventing for different eye/target inputs
must not re-trace; a changed catalog must rebuild candidates without touching
the cached native scene.
"""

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

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from native import create_native_scene, load_engine, trace_targets_native
from runtime import AnalysisSession
from gpu_runtime import GpuAnalysisSession
from sampling import detectors_from_points
from targeting import (PlaneRegistry, acceptance_from_candidates,
                       build_targets, collect_target_candidates,
                       stream_target_candidates, targeted_unique_paths,
                       trace_targets_cpu)
from events import build_events


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0, x1):
    mesh = rg.Mesh()
    for x, z in ((x0, -100.0), (x1, -100.0), (x1, 100.0), (x0, 100.0)):
        mesh.Vertices.Add(x, y, z)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def sun_catalog(count):
    suns = [unit((0.5, 1.0, 0.25)) if index % 2 == 0 else unit((-0.5, -1.0, 0.25))
            for index in range(count)]
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12, index % 60) + timedelta(hours=index // 60),
        math.degrees(math.asin(s.Z)), 0.0, s) for index, s in enumerate(suns)])


def setup():
    detectors = detectors_from_points(
        [(0, 0, 0), (0.1, 0, 0.2)], [(0, 0, 1)])
    scene = Scene([axis_quad(1.0, -100.0, -0.25), axis_quad(-1.0, 0.25, 100.0)],
                  [Material.constant("upper", 0.5),
                   Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)
    return detectors, scene


def canonical(paths):
    return sorted(({
        "key": list(path.key), "ray_id": path.representative_ray_id,
        "gain": path.path_gain, "faces": [list(f) for f in path.hit_faces],
        "detector_index": path.detector_index, "time": path.sun_sample_index,
        "support": path.support_count,
    } for path in paths), key=json.dumps)


@test
def test_candidate_acceptance_equals_targeted_unique_paths():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    reference_paths, reference_summary = targeted_unique_paths(
        records, targets, catalog, registry)
    candidates, sequence_rejected = collect_target_candidates(
        records, targets, registry, catalog)
    paths, acceptance = acceptance_from_candidates(
        candidates, catalog, detectors, 0.266)
    if canonical(reference_paths) != canonical(paths):
        raise AssertionError("Candidate acceptance differs from the reference")
    if acceptance["accepted"] != reference_summary["accepted"] or \
            acceptance["rejected_angle"] != reference_summary["rejected_angle"] or \
            acceptance["unique_paths"] != reference_summary["unique_paths"] or \
            sequence_rejected != reference_summary["rejected_sequence"]:
        raise AssertionError("Candidate counters differ: %r vs %r" %
                             (acceptance, reference_summary))
    eyes = [(0, 1, 0)] * 2
    old_events = build_events(reference_paths, detectors, eyes, ["A", "B"],
                              ["window"] * 2, 1.0)
    new_events = build_events(paths, detectors, eyes, ["A", "B"],
                              ["window"] * 2, 1.0)
    if (sorted((e.to_dict() for e in old_events), key=json.dumps) !=
            sorted((e.to_dict() for e in new_events), key=json.dumps)):
        raise AssertionError("Candidate events differ from the reference")


@test
def test_session_cache_hit_and_radius_change():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    session = AnalysisSession()
    key = "unit-test-target-key"

    def build():
        targets, _ = build_targets(scene, detectors, catalog, [], registry)
        records, _ = trace_targets_cpu(scene, targets, detectors, options)
        return collect_target_candidates(records, targets, registry, catalog)

    (candidates, _), hit_one = session.candidates_for(key, build)
    (candidates_again, _), hit_two = session.candidates_for(key, build)
    if hit_one or not hit_two:
        raise AssertionError("Cache counters wrong: %r then %r" %
                             (hit_one, hit_two))
    if session.counters.get("target_candidates_builds") != 1 or \
            session.counters.get("target_candidates_hits") != 1:
        raise AssertionError("Session counters are wrong: %r" % session.counters)
    if candidates_again is not candidates:
        raise AssertionError("Cache did not return the same candidates object")
    paths_same, acceptance_same = acceptance_from_candidates(
        candidates, catalog, detectors, 0.266)
    # Synthetic candidates with a real angle spread exercise the radius logic
    # (analytic errors are exactly 0.0, so any radius accepts them).
    synthetic = {(0, 0, ((1, 0),)): [
        (0.0, 100, 0.5, 0.0, 1.0, 0.0, 0.2, -1.0, 0.0, 1.5),
        (0.5, 101, 0.4, 0.0, 1.0, 0.0, 0.2, -1.0, 0.0, 1.5),
    ]}
    for radius, expected_support in ((0.266, 1), (0.6, 2)):
        synthetic_paths, synthetic_acceptance = acceptance_from_candidates(
            synthetic, catalog, [detectors[0]], radius)
        if synthetic_acceptance["accepted"] != expected_support:
            raise AssertionError(
                "Radius %g acceptance is wrong: %r" % (radius, synthetic_acceptance))
        if synthetic_paths[0].support_count != expected_support or \
                synthetic_paths[0].representative_ray_id != 100:
            raise AssertionError(
                "Radius %g representative or support is wrong" % radius)
        if len(synthetic_paths) != 1:
            raise AssertionError("One key must merge into one path")


@test
def test_gpu_candidates_rebuild_catalog_but_keep_scene():
    detectors, scene = setup()
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    session = GpuAnalysisSession(r"D:\Flare\dist")
    engine = session.engine
    scene_key = "unit-scene-key"

    def solve(catalog):
        native = session.native_scene_for(scene, scene_key)

        def trace_block(block):
            return trace_targets_native(native, scene, detectors, block, options)

        target_key = "unit-target-key-%d" % len(catalog)

        def build():
            return stream_target_candidates(
                scene, detectors, catalog, [], registry, options,
                time_block=3, trace_block=trace_block)

        (candidates, summary), hit = session.candidates_for(target_key, build)
        paths, _ = acceptance_from_candidates(candidates, catalog, detectors, 0.266)
        return hit, summary, paths

    catalog = sun_catalog(7)
    hit_one, summary_one, paths_one = solve(catalog)
    hit_two, summary_two, paths_two = solve(catalog)
    if hit_one or not hit_two:
        raise AssertionError("GPU candidate cache counters wrong: %r %r" %
                             (hit_one, hit_two))
    if canonical(paths_one) != canonical(paths_two):
        raise AssertionError("Second solve changed the accepted paths")
    if session.counters.get("native_scene_builds") != 1 or \
            session.counters.get("native_scene_hits") != 1:
        raise AssertionError(
            "Native scene was rebuilt instead of reused: %r" % session.counters)

    other = sun_catalog(4)
    hit_three, _, paths_three = solve(other)
    if hit_three:
        raise AssertionError("A changed catalog must rebuild candidates")
    if session.counters.get("native_scene_builds") != 1:
        raise AssertionError("A catalog change rebuilt the native scene")
    if len(paths_three) == 0:
        raise AssertionError("Four-minute catalog produced no paths")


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
    output = os.path.join(HERE, "target_cache_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d target-cache tests passed" % len(records))
    print(output)


main()
