"""Analytic tests for inverse-specular path refinement."""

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

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from cpu import RhinoCpuBackend
from refine import refine_paths
from reduction import reduce_paths
from sampling import HemisphereSampler, detectors_from_points


def vertical_quad(y):
    mesh = rg.Mesh()
    for x, z in [(-100, -100), (100, -100), (100, 100), (-100, 100)]:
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


def rotated(direction, degrees=0.05):
    value = rg.Vector3d(direction)
    value.Rotate(math.radians(degrees), rg.Vector3d.XAxis)
    return value


def catalog_for(direction):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12),
        math.degrees(math.asin(direction.Z)), 0.0, direction)])


def main():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 16, seed=3)
    initial = rg.Vector3d(*sampler.sample(0, 0).direction)
    single_escape = rg.Vector3d(initial.X, -initial.Y, initial.Z)
    target = rotated(single_escape)
    scene = Scene([vertical_quad(1)], [Material.constant("mirror", 0.5)],
                  tolerance=1.0e-6)
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    records, _ = RhinoCpuBackend().trace(scene, sampler, options)
    paths, _ = reduce_paths(records, catalog_for(target), 1.0)
    if len(paths) != 1:
        raise AssertionError("Single-mirror discovery fixture failed")
    before = paths[0].angle_error
    summary = refine_paths(paths, scene, options, detectors=detectors)
    if summary["refined"] != 1 or before <= 1.0e-3:
        raise AssertionError("Single-mirror refinement did not run")
    if paths[0].angle_error > 1.0e-5:
        raise AssertionError("Single-mirror angular correction failed: %r" %
                             paths[0].angle_error)
    single_error = paths[0].angle_error
    if paths[0].hit_faces != ((0, 0),) or abs(paths[0].path_gain - 0.5) > 1.0e-12:
        raise AssertionError("Single-mirror path contract changed")

    first_normal = rg.Vector3d(0, 1, 0)
    middle = initial - 2.0 * (initial * first_normal) * first_normal
    middle.Unitize()
    first_hit = rg.Point3d.Origin + initial * (1.0 / initial.Y)
    second_hit = first_hit + middle * (2.0 / -middle.Y)
    desired = rg.Vector3d.ZAxis
    second_normal = middle - desired
    second_normal.Unitize()
    second_mirror = plane_quad(second_hit, second_normal)
    two_scene = Scene(
        [vertical_quad(1), second_mirror],
        [Material.constant("first", 0.5), Material.constant("second", 0.8)],
        [0, 1], tolerance=1.0e-6)
    target = rotated(desired)
    records, _ = RhinoCpuBackend().trace(two_scene, sampler, options)
    paths, _ = reduce_paths(records, catalog_for(target), 1.0)
    two = [path for path in paths if path.hit_faces == ((0, 0), (1, 0))]
    if len(two) != 1:
        raise AssertionError("Two-mirror discovery fixture failed")
    before = two[0].angle_error
    summary = refine_paths(two, two_scene, options, detectors=detectors)
    if summary["refined"] != 1 or before <= 1.0e-3:
        raise AssertionError("Two-mirror refinement did not run")
    if two[0].angle_error > 1.0e-5:
        raise AssertionError("Two-mirror angular correction failed")
    if abs(two[0].path_gain - 0.4) > 1.0e-12:
        raise AssertionError("Two-mirror reflectance product changed")

    output = os.path.join(HERE, "refine_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({
            "status": "PASS",
            "single_mirror": True,
            "two_mirror": True,
            "max_angle_error_degrees": max(
                single_error, two[0].angle_error),
        }, indent=2))
    print("PASS inverse-specular single/two-mirror refinement")
    print(output)


main()
