"""Analytic tests for target-path generation and solar-disk validation."""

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
from native import create_native_scene, load_engine, trace_targets_native
from sampling import HemisphereSampler, detectors_from_points
from targeting import (PlaneRegistry, TargetRay, build_targets,
                       inverse_specular_direction, targeted_unique_paths,
                       trace_targets_cpu)


def vertical_quad(y=1.0, half=100.0):
    mesh = rg.Mesh()
    for x, z in [(-half, -half), (half, -half), (half, half), (-half, half)]:
        mesh.Vertices.Add(x, y, z)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def plane_quad(center, normal, half=100.0):
    plane = rg.Plane(center, normal)
    mesh = rg.Mesh()
    for x, y in [(-half, -half), (half, -half), (half, half), (-half, half)]:
        mesh.Vertices.Add(center + plane.XAxis * x + plane.YAxis * y)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def unit(x, y, z):
    value = rg.Vector3d(x, y, z)
    value.Unitize()
    return value


def catalog_for(direction):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12), math.degrees(math.asin(direction.Z)),
        0.0, direction)])


def main():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    sun = unit(0, -1, 0.2)
    catalog = catalog_for(sun)
    scene = Scene([vertical_quad()], [Material.constant("mirror", 0.5)],
                  tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if len(targets) != 1:
        raise AssertionError("Single plane should generate one target")
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    paths, summary = targeted_unique_paths(
        records, targets, catalog, registry)
    if len(paths) != 1 or paths[0].angle_error > 1.0e-5:
        raise AssertionError("Single-mirror target path failed")
    if paths[0].hit_faces != ((0, 0),) or abs(paths[0].path_gain - 0.5) > 1.0e-12:
        raise AssertionError("Single-mirror target contract changed")

    first_normal = rg.Vector3d(0, 1, 0)
    middle = unit(0, -1, 0.2)
    first_hit = rg.Point3d.Origin + unit(0, 1, 0.2) * (1.0 / unit(0, 1, 0.2).Y)
    second_hit = first_hit + middle * (2.0 / -middle.Y)
    desired = rg.Vector3d.ZAxis
    second_normal = middle - desired
    second_normal.Unitize()
    two_scene = Scene(
        [vertical_quad(1), plane_quad(second_hit, second_normal)],
        [Material.constant("first", 0.5), Material.constant("second", 0.8)],
        [0, 1], tolerance=1.0e-6)
    two_registry = PlaneRegistry(two_scene)
    approximate = unit(0, 1, 0.2)
    coarse = BackwardRayTracer(two_scene, 3, 0.0).trace(rg.Point3d.Origin, approximate)
    two_targets, _ = build_targets(
        two_scene, detectors, catalog_for(desired), [PathRecord.from_ray_result(
            RaySample(0, 0, 0, (0, 0, 0), (approximate.X, approximate.Y, approximate.Z),
                      0.0, 0.0, 1.0, 0), coarse)], two_registry)
    two_records, _ = trace_targets_cpu(two_scene, two_targets, detectors, options)
    two_paths, _ = targeted_unique_paths(
        two_records, two_targets, catalog_for(desired), two_registry)
    if len(two_paths) != 1 or two_paths[0].angle_error > 1.0e-5:
        raise AssertionError("Two-mirror target path failed")
    if abs(two_paths[0].path_gain - 0.4) > 1.0e-12:
        raise AssertionError("Two-mirror reflectance changed")

    rejected = PathRecord(
        RaySample(0, 0, 0, (0, 0, 0), (0, 1, 0.2), 0.0, 0.0, 1.0, 0),
        "escaped", 0.5, (0, -1, 0), ((0, 0),))
    rejected_target = TargetRay(0, 0, 0, 0, (0, 0, 0), (0, 1, 0.2), (0,))
    rejected_paths, rejected_summary = targeted_unique_paths(
        [rejected], [rejected_target], catalog, registry)
    if rejected_paths or rejected_summary["rejected_angle"] != 1:
        raise AssertionError("Ray outside solar disk was accepted")

    direct = PathRecord(
        RaySample(1, 0, 0, (0, 0, 0), (0, 1, 0), 0.0, 0.0, 1.0, 0),
        "escaped", 1.0, (0, 1, 0), ())
    direct_target = TargetRay(1, 0, 0, 0, (0, 0, 0), (0, 1, 0), ())
    direct_paths, _ = targeted_unique_paths(
        [direct], [direct_target], catalog, registry)
    if direct_paths:
        raise AssertionError("Direct path was accepted as a reflection event")

    engine = load_engine(r"D:\Flare\dist")
    native_scene = create_native_scene(engine, scene)
    gpu_records, _ = trace_targets_native(
        native_scene, scene, detectors, targets, options, compact_valid=False)
    gpu_paths, _ = targeted_unique_paths(gpu_records, targets, catalog, registry)
    if len(gpu_paths) != 1 or gpu_paths[0].angle_error > 1.0e-5:
        raise AssertionError("GPU target path did not match CPU")
    native_two = create_native_scene(engine, two_scene)
    gpu_two_records, _ = trace_targets_native(
        native_two, two_scene, detectors, two_targets, options, compact_valid=False)
    gpu_two_paths, _ = targeted_unique_paths(
        gpu_two_records, two_targets, catalog_for(desired), two_registry)
    if len(gpu_two_paths) != 1 or gpu_two_paths[0].angle_error > 1.0e-5:
        raise AssertionError("GPU two-mirror target path did not match CPU")

    output = os.path.join(HERE, "targeting_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({
            "status": "PASS",
            "single_mirror": True,
            "two_mirror": True,
            "solar_disk_rejection": True,
            "direct_exclusion": True,
            "cpu_gpu_target_paths": True,
        }, indent=2))
    print("PASS analytic target paths and solar-disk validation")
    print(output)


main()
