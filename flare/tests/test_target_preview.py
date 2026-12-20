"""Preview geometry for targeted paths must come from the record's own sample.

Regression for P0-2: polyline_for_path treated a targeted path's ray_id as a
sampler ray id and called sampler.sample_from_ray_id() with it. Targeted ray
ids are target order ids, so 59 of 60 preview polylines in the GPU workflow
started in a direction unrelated to the real reflection (up to 89 degrees off
in the baseline probe). The sampler is now only consulted for ordinary
sampled paths, with an explicit range check.
"""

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
from core import BackwardRayTracer, Material, Scene, SolarCatalog, SunSample
from cpu import RhinoCpuBackend
from events import build_events
from native import create_native_scene, load_engine, trace_targets_native
from preview import build_previews, polyline_for_path
from reduction import reduce_paths
from sampling import HemisphereSampler, detectors_from_points
from targeting import (PlaneRegistry, build_targets, targeted_unique_paths,
                       trace_targets_cpu)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0=-100.0, x1=100.0, z0=-100.0, z1=100.0, flip=False):
    mesh = rg.Mesh()
    for x, z in ((x0, z0), (x1, z0), (x1, z1), (x0, z1)):
        mesh.Vertices.Add(x, y, z)
    if flip:
        mesh.Faces.AddFace(3, 2, 1, 0)
    else:
        mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def catalog_for(directions):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12, index), math.degrees(math.asin(unit(direction).Z)),
        0.0, unit(direction)) for index, direction in enumerate(directions)])


SUN_THROUGH_LOWER = (0.5, 1.0, 0.25)
SUN_THROUGH_UPPER = (-0.5, -1.0, 0.25)


def half_plane_scene(flip_lower=False):
    upper = axis_quad(1.0, x0=-100.0, x1=-0.25)
    lower = axis_quad(-1.0, x0=0.25, x1=100.0, flip=flip_lower)
    return Scene([upper, lower],
                  [Material.constant("upper", 0.5), Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)


def targeted_gpu_paths():
    """Two analytically targeted paths traced on the GPU backend."""
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    scene = half_plane_scene()
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if len(targets) != 2:
        raise AssertionError("Expected two analytic targets")
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    records, _ = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False)
    paths, summary = targeted_unique_paths(records, targets, catalog, registry)
    if len(paths) != 2:
        raise AssertionError("Expected two accepted targeted paths")
    return scene, detectors, catalog, options, targets, paths, summary


@test
def test_targeted_previews_use_the_record_sample_and_ignore_the_sampler():
    scene, detectors, catalog, options, targets, paths, summary = targeted_gpu_paths()
    # A deliberately wrong decoy: one total ray. Any sampler consultation for
    # target ray id 0 or 1 would raise or return a foreign direction.
    decoy = HemisphereSampler(detectors, 1, 0)
    previews = build_previews(paths, 2, scene, decoy, options, tail_length=1.0)
    if len(previews) != 2:
        raise AssertionError("Expected both targeted previews")
    by_key = {path.key: path for path in paths}
    for key, polyline in previews.items():
        path = by_key[key]
        sample = path.record.sample
        points = [list(point) for point in polyline]
        if len(points) < 3:
            raise AssertionError("Targeted preview has no bounce and no tail")
        for axis in range(3):
            if abs(points[0][axis] - sample.origin[axis]) > 1.0e-9:
                raise AssertionError("Preview does not start at the detector")
        segment = rg.Vector3d(points[1][0] - points[0][0],
                              points[1][1] - points[0][1],
                              points[1][2] - points[0][2])
        segment.Unitize()
        expected = unit(sample.direction)
        if abs(segment * expected - 1.0) > 1.0e-9:
            raise AssertionError(
                "First segment direction %r differs from the target direction %r" %
                ([segment.X, segment.Y, segment.Z], [expected.X, expected.Y, expected.Z]))
        # The bounce point and escape tail must match the golden CPU trace of
        # the same analytic ray, including the face sequence.
        cpu_records, _ = trace_targets_cpu(scene, targets, detectors, options)
        reference = {record.sample.ray_id: record for record in cpu_records}
        record = reference[sample.ray_id]
        if len(points) != len(record.points) + 1:
            raise AssertionError("Preview point count differs from the CPU trace")
        for index, point in enumerate(record.points):
            for axis in range(3):
                if abs(points[index][axis] - point[axis]) > 1.0e-6:
                    raise AssertionError("Preview vertex %d differs from the CPU trace" % index)
        reconstructed = RhinoCpuBackend().reconstruct(scene, sample, options)
        if reconstructed.hit_faces != list(path.hit_faces):
            raise AssertionError(
                "Reconstructed faces %r differ from the event faces %r" %
                (reconstructed.hit_faces, list(path.hit_faces)))
        if path.hit_faces != reference[sample.ray_id].hit_faces:
            raise AssertionError("GPU and CPU face sequences differ")


@test
def test_targeted_events_carry_their_own_ray_ids_and_faces():
    scene, detectors, catalog, options, targets, paths, summary = targeted_gpu_paths()
    eye = (0.0, 1.0, 0.0)
    events = build_events(paths, detectors, [eye], ["window-A"], ["window"], 1.0)
    if len(events) != 2:
        raise AssertionError("Expected two events from two targeted paths")
    by_ray_id = {path.record.sample.ray_id: path for path in paths}
    for event in events:
        path = by_ray_id[event.ray_id]
        if event.hit_faces != path.hit_faces:
            raise AssertionError("Event faces differ from the path faces")
        if abs(event.B * math.pi - path.illuminance) > 1.0e-9 * max(1.0, path.illuminance):
            raise AssertionError("Event B does not correspond to the path illuminance")
        direction = unit(path.record.sample.direction)
        theta = math.degrees(math.acos(max(-1.0, min(1.0,
            direction.X * eye[0] + direction.Y * eye[1] + direction.Z * eye[2]))))
        if abs(event.theta - theta) > 1.0e-9:
            raise AssertionError("Event theta differs from the target direction")


@test
def test_sampled_previews_still_reconstruct_through_the_sampler():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 16, seed=3)
    scene = Scene([], [], tolerance=1.0e-6)
    records = [PathRecord(
        sampler.sample_from_ray_id(ray_id), "escaped", 1.0,
        tuple(unit(sampler.sample_from_ray_id(ray_id).direction)),
        ()) for ray_id in range(sampler.total_ray_count)]
    chosen = 3
    chosen_direction = sampler.sample(0, chosen).direction
    catalog = SolarCatalog([SunSample(datetime(2023, 6, 1, 12), 10.0, 0.0,
                                      unit(chosen_direction))])
    paths, summary = reduce_paths(records, catalog, 0.5)
    if len(paths) != 1 or paths[0].representative_ray_id != chosen:
        raise AssertionError("The sun-matched sampled path was not reduced")
    previews = build_previews(paths, 5, scene, sampler, TraceOptions(),
                              tail_length=2.0)
    if not previews:
        raise AssertionError("No sampled previews were generated")
    by_key = {path.key: path for path in paths}
    for key, polyline in previews.items():
        path = by_key[key]
        sample = sampler.sample_from_ray_id(path.representative_ray_id)
        points = [list(point) for point in polyline]
        segment = rg.Vector3d(points[1][0] - points[0][0],
                              points[1][1] - points[0][1],
                              points[1][2] - points[0][2])
        segment.Unitize()
        expected = unit(sample.direction)
        if abs(segment * expected - 1.0) > 1.0e-9:
            raise AssertionError("Sampled preview no longer follows its sample")


@test
def test_sampled_preview_ray_id_out_of_range_fails_explicitly():
    scene = Scene([], [], tolerance=1.0e-6)
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 4, seed=0)
    sample = RaySample(9, 0, 1, (0, 0, 0), (0, 1, 0), 0.0, 0.0, 1.0, 0)
    record = PathRecord(sample, "escaped", 0.5, (0, 1, 0), (), points=None)
    path = type("FakePath", (), {"record": record,
                                 "representative_ray_id": 9})()
    try:
        polyline_for_path(path, scene, sampler, TraceOptions(), tail_length=1.0)
    except ValueError as error:
        if "outside the sampler range" not in str(error):
            raise AssertionError("Unclear out-of-range message: %s" % error)
        return
    raise AssertionError("Out-of-range sampled ray id did not fail")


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
    output = os.path.join(HERE, "target_preview_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d target-preview tests passed" % len(records))
    print(output)


main()
