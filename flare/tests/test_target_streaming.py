"""Streaming target generation must equal the full build, event by event.

Phase 2.1: the Solver no longer materializes every (detector, plane-sequence,
solar-time) TargetRay at once. Blocks are generated, traced, accepted and
compacted one at a time; only accepted unique paths survive. These tests pin
the equality contract against the full build, block-size invariance,
cancellation, the max_targets cap and the measured memory profile.
"""

import io
import json
import math
import os
import sys
import tracemalloc
from datetime import datetime, timedelta

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from native import create_native_scene, load_engine, trace_targets_native
from sampling import detectors_from_points
from targeting import (PlaneRegistry, build_targets, targeted_unique_paths,
                       stream_targeted_paths, trace_targets_cpu)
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
    } for path in paths),
        key=json.dumps)


def full_build(scene, detectors, catalog, options, trace):
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, summary = trace(scene, targets, detectors, options)
    paths, acceptance = targeted_unique_paths(records, targets, catalog, registry)
    return paths, acceptance, summary


def keys_summary(acceptance, streaming):
    names = ("targets", "accepted", "rejected_sequence", "rejected_angle",
             "unique_paths")
    return ({name: acceptance[name] for name in names},
            {name: streaming[name] for name in names})


@test
def test_cpu_streaming_equals_full_build():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    old_paths, old_acceptance = targeted_unique_paths(
        records, targets, catalog, registry)
    new_paths, streaming = stream_targeted_paths(
        scene, detectors, catalog, [], registry, options, time_block=3)
    if canonical(old_paths) != canonical(new_paths):
        raise AssertionError("Streamed CPU paths differ from the full build")
    eyes = [(0, 1, 0)] * 2
    old_events = build_events(old_paths, detectors, eyes, ["A", "B"],
                              ["window"] * 2, 1.0)
    new_events = build_events(new_paths, detectors, eyes, ["A", "B"],
                              ["window"] * 2, 1.0)
    if (sorted((e.to_dict() for e in old_events), key=json.dumps) !=
            sorted((e.to_dict() for e in new_events), key=json.dumps)):
        raise AssertionError("Streamed CPU events differ from the full build")
    full, stream = keys_summary(old_acceptance, streaming)
    if full != stream or full["unique_paths"] != 14:
        raise AssertionError("Streaming counters differ: %r vs %r" % (full, stream))
    if streaming["blocks"] == 0 or streaming["time_block"] != 3:
        summary_block = "streaming summary lost its block bookkeeping"
        raise AssertionError(summary_block)


@test
def test_gpu_streaming_equals_full_build():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)

    def trace(scene_arg, targets, detectors_arg, options_arg):
        return trace_targets_native(native, scene_arg, detectors_arg,
                                    targets, options_arg)

    old_paths, old_acceptance, _ = full_build(
        scene, detectors, catalog, options, trace)
    new_paths, streaming = stream_targeted_paths(
        scene, detectors, catalog, [], registry, options, time_block=3,
        trace_block=lambda block: trace_targets_native(
            native, scene, detectors, block, options))
    if canonical(old_paths) != canonical(new_paths):
        raise AssertionError("Streamed GPU paths differ from the full build")
    full, stream = keys_summary(old_acceptance, streaming)
    if full != stream or full["unique_paths"] != 14:
        raise AssertionError("GPU streaming counters differ: %r vs %r" %
                             (full, stream))
    if streaming["backend"] != "vulkan-targeted":
        raise AssertionError("GPU streaming backend label is wrong: %r" %
                             streaming["backend"])


@test
def test_block_size_invariance():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    reference = None
    for time_block in (None, 1, 9, 64):
        paths, streaming = stream_targeted_paths(
            scene, detectors, catalog, [], registry, options,
            time_block=time_block)
        current = canonical(paths)
        if reference is None:
            reference = current
        elif current != reference:
            raise AssertionError("time_block=%r changed the accepted paths" %
                                 time_block)


@test
def test_cancel_between_blocks():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    calls = {"n": 0}

    def cancel():
        calls["n"] += 1
        return calls["n"] > 2

    try:
        stream_targeted_paths(scene, detectors, catalog, [], registry, options,
                              time_block=1, cancel=cancel)
    except Exception as error:
        if type(error).__name__ != "AnalysisCancelled":
            raise AssertionError("Cancellation raised %r" % error)
        return
    raise AssertionError("Cancellation between blocks was ignored")


@test
def test_max_targets_cap_in_streaming():
    detectors, scene = setup()
    catalog = sun_catalog(7)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)
    try:
        stream_targeted_paths(scene, detectors, catalog, [], registry, options,
                              time_block=2, max_targets=5)
    except ValueError as error:
        if "max_targets=5" not in str(error):
            raise AssertionError("Unclear cap message: %s" % error)
        return
    raise AssertionError("max_targets=5 did not reject 14 targets")


@test
def test_peak_memory_is_recorded_and_reduced():
    detectors, scene = setup()
    minutes = 8000
    base = unit((0.4, 1.0, 0.25))
    catalog = SolarCatalog([SunSample(
        datetime(2023, 1, 1) + timedelta(minutes=index),
        math.degrees(math.asin(base.Z)), 0.0, base) for index in range(minutes)])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    registry = PlaneRegistry(scene)

    tracemalloc.start()
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    paths, acceptance = targeted_unique_paths(records, targets, catalog, registry)
    full_peak = tracemalloc.get_traced_memory()[1]
    tracemalloc.stop()
    reference = canonical(paths)
    del targets, records, paths

    tracemalloc.start()
    streamed, streaming = stream_targeted_paths(
        scene, detectors, catalog, [], registry, options, time_block=512)
    stream_peak = tracemalloc.get_traced_memory()[1]
    tracemalloc.stop()
    if canonical(streamed) != reference:
        raise AssertionError("Streamed results differ from the full build")
    if stream_peak >= full_peak:
        raise AssertionError(
            "Streaming peak %.3f MB is not below full-build peak %.3f MB" %
            (stream_peak / 1048576.0, full_peak / 1048576.0))
    output = os.path.join(HERE, "target_streaming_memory.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({
            "catalog_minutes": minutes,
            "targets": len(canonical(streamed)),
            "full_build_peak_mb": round(full_peak / 1048576.0, 3),
            "streamed_peak_mb": round(stream_peak / 1048576.0, 3),
            "time_block": streaming["time_block"],
            "scope": "tracemalloc peaks on one detector pair and two plane "
                     "groups; not a whole-solver memory benchmark",
        }, indent=2))
    print("memory: full %.3f MB vs streamed %.3f MB" %
          (full_peak / 1048576.0, stream_peak / 1048576.0))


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
    output = os.path.join(HERE, "target_streaming_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d target-streaming tests passed" % len(records))
    print(output)


main()
