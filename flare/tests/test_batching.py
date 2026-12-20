"""Small single-threaded tests for Flare contracts, sampling and CPU batching."""

import io
import json
import math
import os
import sys

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import SceneData, TraceOptions, dot3
from core import AnalysisCancelled, Material, Scene, SunSample
from cpu import RhinoCpuBackend, trace_hemisphere
from sampling import (HemisphereSampler, detectors_from_points, local_frame,
                      mix32, reverse_bits)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def close(actual, expected, tolerance=1.0e-9):
    if abs(actual - expected) > tolerance:
        raise AssertionError("%r != %r" % (actual, expected))


def quad(z=0.0, half=3.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(-half, -half, z)
    mesh.Vertices.Add(half, -half, z)
    mesh.Vertices.Add(half, half, z)
    mesh.Vertices.Add(-half, half, z)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def vertical_quad(y=1.0, half=1000.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(-half, y, -half)
    mesh.Vertices.Add(half, y, -half)
    mesh.Vertices.Add(half, y, half)
    mesh.Vertices.Add(-half, y, half)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def empty_scene():
    return Scene([], [], tolerance=1.0e-6)


@test
def test_flat_scene_contract_preserves_source_faces():
    triangle = rg.Mesh()
    triangle.Vertices.Add(10.0, 0.0, 0.0)
    triangle.Vertices.Add(11.0, 0.0, 0.0)
    triangle.Vertices.Add(10.0, 1.0, 0.0)
    triangle.Faces.AddFace(0, 1, 2)
    scene = Scene([quad(), triangle],
                  [Material.constant("a", 0.5), Material.constant("b", 0.6)],
                  [0, 1], tolerance=1.0e-6)
    data = SceneData.from_scene(scene)
    if len(data.vertices) != 9 or len(data.triangles) != 3:
        raise AssertionError("Unexpected flat scene shape")
    if data.triangle_faces != (0, 0, 1):
        raise AssertionError("Quad triangles lost their original face ID")
    if data.mesh_ranges != ((0, 2), (2, 1)):
        raise AssertionError("Mesh ranges are not deterministic")
    if data.triangle_materials != (0, 0, 1):
        raise AssertionError("Material mapping changed")
    if data.materials[1][1:] != ("constant", 0.6):
        raise AssertionError("Material contract is incomplete")


@test
def test_local_frames_and_integer_sequence():
    for axis in [(0, 0, 1), (1, 0, 0), (1, 2, 3), (0, 0, -1)]:
        tangent, bitangent, normal = local_frame(axis)
        close(dot3(tangent, normal), 0.0)
        close(dot3(bitangent, normal), 0.0)
        close(dot3(tangent, bitangent), 0.0)
        close(dot3(tangent, tangent), 1.0)
        close(dot3(bitangent, bitangent), 1.0)
    if [reverse_bits(index) for index in range(4)] != [
            0, 0x80000000, 0x40000000, 0xC0000000]:
        raise AssertionError("Base-2 radical inverse bit order changed")
    if mix32(42) != mix32(42) or mix32(42) == mix32(43):
        raise AssertionError("Stable integer hash failed")


@test
def test_uniform_hemisphere_weights_and_determinism():
    detectors = detectors_from_points(
        [(0, 0, 0), (1, 2, 3)], [(0, 0, 1)])
    sampler = HemisphereSampler(detectors, 32, seed=123456789)
    weight_sum = 0.0
    for detector_index, detector in enumerate(detectors):
        for sample_index in range(32):
            sample = sampler.sample(detector_index, sample_index)
            if sample.ray_id != detector_index * 32 + sample_index:
                raise AssertionError("Unstable ray ID")
            close(dot3(sample.direction, sample.direction), 1.0)
            if dot3(sample.direction, detector.axis) < -1.0e-12:
                raise AssertionError("Direction escaped its local hemisphere")
            close(sample.axis_cosine, dot3(sample.direction, detector.axis), 1.0e-12)
            close(sample.pdf, 1.0 / (2.0 * math.pi))
            weight_sum += sample.solid_angle_weight
            repeated = sampler.sample(detector_index, sample_index)
            if repeated.direction != sample.direction:
                raise AssertionError("Sampling is not deterministic")
    close(weight_sum, 4.0 * math.pi, 1.0e-12)
    other = HemisphereSampler(detectors, 32, seed=123456790)
    if all(sampler.sample(0, index).direction == other.sample(0, index).direction
           for index in range(32)):
        raise AssertionError("Seed did not change the sample sequence")


@test
def test_batch_layout_and_cpu_batch_invariance():
    detectors = detectors_from_points([(0, 0, 0), (1, 0, 0), (2, 0, 0)])
    sampler = HemisphereSampler(detectors, 32, seed=7)
    whole = [sampler.sample_from_ray_id(index).direction for index in range(96)]
    tiled = []
    for batch in sampler.batches(7):
        tiled.extend(sample.direction for sample in batch.samples)
    if tiled != whole:
        raise AssertionError("Batch boundaries changed directions")
    backend = RhinoCpuBackend()
    first, first_summary = backend.trace(
        empty_scene(), sampler, TraceOptions(batch_rays=7))
    second, second_summary = backend.trace(
        empty_scene(), sampler, TraceOptions(batch_rays=96))
    if first_summary["batches"] != 14 or second_summary["batches"] != 1:
        raise AssertionError("Unexpected batch counts")
    for left, right in zip(first, second):
        if (left.sample.ray_id != right.sample.ray_id or
                left.status != "escaped" or right.status != "escaped" or
                left.throughput != 1.0 or right.throughput != 1.0):
            raise AssertionError("CPU result changed across batches")


@test
def test_cpu_adapter_preserves_analytic_mirror_paths():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 16, seed=3)
    scene = Scene([vertical_quad()], [Material.constant("mirror", 0.5)],
                  tolerance=1.0e-6)
    records, summary = RhinoCpuBackend().trace(
        scene, sampler, TraceOptions(max_bounces=2, min_throughput=0.0))
    hits = [record for record in records if record.hit_faces]
    if not hits:
        raise AssertionError("Small analytic mirror test produced no hits")
    for record in hits:
        if record.hit_faces != ((0, 0),):
            raise AssertionError("Wrong source face sequence")
        close(record.throughput, 0.5)
        initial = record.sample.direction
        expected = (initial[0], -initial[1], initial[2])
        for actual_value, expected_value in zip(record.escape_direction, expected):
            close(actual_value, expected_value, 1.0e-9)
    if summary["rays"] != 16:
        raise AssertionError("The adapter dropped paths")


@test
def test_near_grazing_reflection_leaves_the_mirror():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 16, seed=3)
    grazing = sampler.sample(0, 4)
    if abs(grazing.direction[1]) >= 0.05:
        raise AssertionError("Fixture is no longer near-grazing")
    scene = Scene([vertical_quad()], [Material.constant("mirror", 0.5)],
                  tolerance=1.0e-6)
    records, _ = RhinoCpuBackend().trace(
        scene, sampler, TraceOptions(max_bounces=2, min_throughput=0.0))
    record = records[4]
    if record.status != "escaped" or record.hit_faces != ((0, 0),):
        raise AssertionError("Near-grazing reflection self-intersected")
    expected = (grazing.direction[0], -grazing.direction[1], grazing.direction[2])
    for actual_value, expected_value in zip(record.escape_direction, expected):
        close(actual_value, expected_value, 1.0e-9)


@test
def test_validation_and_cancellation():
    try:
        detectors_from_points([(0, 0, 0)], [(1, 0, 0), (0, 1, 0)])
        raise AssertionError("Invalid axis count accepted")
    except ValueError:
        pass
    try:
        HemisphereSampler(detectors_from_points([(0, 0, 0)]), 0)
        raise AssertionError("Zero samples accepted")
    except ValueError:
        pass
    sampler = HemisphereSampler(detectors_from_points([(0, 0, 0)]), 2)
    try:
        list(sampler.batches(1, cancel=lambda: True))
        raise AssertionError("Batch cancellation was ignored")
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
    output = os.path.join(HERE, "batch_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d batching tests passed" % len(records))
    print(output)


main()
