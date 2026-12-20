"""Plane grouping with signed offsets, and the target paths it must produce.

Regression for P0-1: PlaneRegistry used to compare abs(offset), so two
parallel planes mirrored about the origin (y=+1 and y=-1) collapsed into one
group. The group then kept only the first plane's point, every target for the
second plane failed the signed distance test, and its reflection paths were
never generated.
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

from contracts import TraceOptions
from core import BackwardRayTracer, Material, Scene, SolarCatalog, SunSample
from native import create_native_scene, load_engine, trace_targets_native
from sampling import detectors_from_points
from targeting import (PlaneRegistry, build_targets, targeted_unique_paths,
                       trace_targets_cpu)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


# Sun directions that reach a detector at the origin through exactly one of
# two half-planes mirrored about the origin.
SUN_THROUGH_LOWER = (0.5, 1.0, 0.25)
SUN_THROUGH_UPPER = (-0.5, -1.0, 0.25)


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0=-100.0, x1=100.0, z0=-100.0, z1=100.0, flip=False):
    """Vertical quad; the default winding gives a -Y geometric normal."""
    mesh = rg.Mesh()
    for x, z in ((x0, z0), (x1, z0), (x1, z1), (x0, z1)):
        mesh.Vertices.Add(x, y, z)
    if flip:
        mesh.Faces.AddFace(3, 2, 1, 0)
    else:
        mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def plane_quad(center, normal, half=100.0):
    plane = rg.Plane(rg.Point3d(*center), rg.Vector3d(*normal))
    mesh = rg.Mesh()
    for x, y in ((-half, -half), (half, -half), (half, half), (-half, half)):
        mesh.Vertices.Add(plane.Origin + plane.XAxis * x + plane.YAxis * y)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def catalog_for(directions):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12, index), math.degrees(math.asin(unit(direction).Z)),
        0.0, unit(direction)) for index, direction in enumerate(directions)])


def half_plane_scene(flip_lower=False):
    """Two half-planes on y=+/-1 that never block each other's sun path.

    The upper one covers x < 0, the lower one x > 0, so a ray reflected by
    either leaves without meeting the other. Both planes sit at distance 1
    from the origin, the case abs(offset) cannot tell apart.
    """
    upper = axis_quad(1.0, x0=-100.0, x1=-0.25)
    lower = axis_quad(-1.0, x0=0.25, x1=100.0, flip=flip_lower)
    return Scene([upper, lower],
                  [Material.constant("upper", 0.5), Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)


def partitions(registry):
    return {frozenset(face for face, group in registry.group_of_face.items()
                      if group == identifier)
            for identifier in range(len(registry.groups))}


def registry_of(meshes, materials=None, **tolerances):
    materials = materials or [Material.constant("mirror", 0.5)]
    scene = Scene(meshes, materials, tolerance=1.0e-6)
    return PlaneRegistry(scene, **tolerances), scene


@test
def test_parallel_symmetric_planes_form_two_groups_same_winding():
    registry, _ = registry_of([axis_quad(1.0), axis_quad(-1.0)])
    if len(registry.groups) != 2:
        raise AssertionError(
            "y=+1 and y=-1 were merged into %d group(s); expected 2" %
            len(registry.groups))
    if registry.group_of_face[(0, 0)] == registry.group_of_face[(1, 0)]:
        raise AssertionError("Symmetric planes share one group")
    if sorted(group.offset for group in registry.groups) != [-1.0, 1.0]:
        raise AssertionError("Group offsets must keep their signs: %r" %
                             [group.offset for group in registry.groups])


@test
def test_parallel_symmetric_planes_form_two_groups_opposite_winding():
    registry, _ = registry_of([axis_quad(1.0), axis_quad(-1.0, flip=True)])
    if len(registry.groups) != 2:
        raise AssertionError(
            "Opposite winding hid the plane separation: %d group(s)" %
            len(registry.groups))
    if partitions(registry) != {frozenset([(0, 0)]), frozenset([(1, 0)])}:
        raise AssertionError("Unexpected partition: %r" % partitions(registry))


@test
def test_same_physical_plane_flipped_normal_merges():
    # Two faces on y=+1, side by side in x, wound in opposite directions.
    left = axis_quad(1.0, x0=-100.0, x1=-0.5)
    right = axis_quad(1.0, x0=0.5, x1=100.0, flip=True)
    registry, _ = registry_of([left, right])
    if len(registry.groups) != 1:
        raise AssertionError("One physical plane was split into %d groups" %
                             len(registry.groups))
    if partitions(registry) != {frozenset([(0, 0), (1, 0)])}:
        raise AssertionError("Unexpected partition: %r" % partitions(registry))


@test
def test_non_coplanar_parallel_planes_do_not_merge():
    registry, _ = registry_of([axis_quad(1.0), axis_quad(1.5), axis_quad(-1.5)])
    if len(registry.groups) != 3:
        raise AssertionError("Distinct parallel planes were merged: %d groups" %
                             len(registry.groups))
    thin = registry_of([axis_quad(1.0), axis_quad(1.0001)])[0]
    if len(thin.groups) != 2:
        raise AssertionError("Planes 0.1 mm apart were merged by default")


@test
def test_coplanarity_tolerances_are_explicit_parameters():
    close_pair = [axis_quad(1.0), axis_quad(1.0001)]
    merged = registry_of(close_pair, offset_tolerance=1.0e-3)[0]
    if len(merged.groups) != 1:
        raise AssertionError("offset_tolerance did not merge a 0.1 mm pair")
    separate = registry_of(close_pair, offset_tolerance=1.0e-9)[0]
    if len(separate.groups) != 2:
        raise AssertionError("offset_tolerance did not separate a 0.1 mm pair")

    epsilon = 5.0e-4  # rad, about 0.029 deg
    tilted = [plane_quad((0.0, 1.0, 0.0), (0.0, 1.0, 0.0)),
              plane_quad((0.0, 1.0, 0.0), (math.sin(epsilon), math.cos(epsilon), 0.0))]
    if len(registry_of(tilted)[0].groups) != 1:
        raise AssertionError("Default normal tolerance rejected a 0.029 deg pair")
    strict = registry_of(tilted, normal_tolerance=1.0e-12)[0]
    if len(strict.groups) != 2:
        raise AssertionError("normal_tolerance did not separate the tilted pair")
    # An exactly matching pair is unaffected by a zero offset tolerance.
    exact = registry_of([axis_quad(1.0), axis_quad(1.0, flip=True)],
                        offset_tolerance=0.0)[0]
    if len(exact.groups) != 1:
        raise AssertionError("Zero offset tolerance split one physical plane")
    scene = registry_of([axis_quad(1.0)])[1]
    for keyword in ({"normal_tolerance": 1.0}, {"normal_tolerance": -1.0e-9},
                    {"offset_tolerance": -1.0e-9},
                    {"offset_tolerance": float("inf")}):
        try:
            PlaneRegistry(scene, **keyword)
        except ValueError:
            continue
        raise AssertionError("Invalid tolerance %r was accepted" % (keyword,))


@test
def test_group_ids_follow_first_appearance_and_partition_is_order_free():
    def build(heights):
        registry = registry_of([axis_quad(height) for height in heights])[0]
        if [registry.group_of_face[(index, 0)] for index in range(len(heights))] != \
                list(range(len(heights))):
            raise AssertionError(
                "Group ids must follow first appearance for %r" % (heights,))
        faces = sorted(registry.group_of_face)
        return {frozenset(height for height, face in zip(heights, faces)
                          if registry.group_of_face[face] == group)
                for group in range(len(registry.groups))}

    forward = build([1.0, -1.0, 3.0])
    backward = build([3.0, -1.0, 1.0])
    if forward != backward or any(len(member) != 1 for member in forward):
        raise AssertionError("Partition depends on face order: %r vs %r" %
                             (forward, backward))


@test
def test_symmetric_half_planes_yield_the_analytic_paths_cpu():
    # Reference path built by hand from the law of reflection and traced with
    # the golden RhinoCommon tracer; it never uses targeting.py.
    normal = (0.0, 1.0, 0.0)
    expected = {}
    for time_index, (sun_values, face, gain) in enumerate((
            (SUN_THROUGH_LOWER, (1, 0), 0.8),
            (SUN_THROUGH_UPPER, (0, 0), 0.5))):
        sun = unit(sun_values)
        projection = 2.0 * (sun.X * normal[0] + sun.Y * normal[1] + sun.Z * normal[2])
        direction = rg.Vector3d(sun.X - projection * normal[0],
                                sun.Y - projection * normal[1],
                                sun.Z - projection * normal[2])
        direction.Unitize()
        result = BackwardRayTracer(half_plane_scene(), 3, 0.0).trace(
            rg.Point3d.Origin, direction)
        if result.status != "escaped" or result.hit_faces != [face]:
            raise AssertionError(
                "Reference ray for time %d hit %r (%s), expected %r" %
                (time_index, result.hit_faces, result.status, [face]))
        if abs(result.escape_direction * sun - 1.0) > 1.0e-12:
            raise AssertionError("Reference ray does not leave towards the sun")
        if abs(result.throughput - gain) > 1.0e-12:
            raise AssertionError("Reference reflectance changed")
        expected[time_index] = (face, gain)

    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    for flip in (False, True):
        scene = half_plane_scene(flip_lower=flip)
        registry = PlaneRegistry(scene)
        targets, sequences = build_targets(scene, detectors, catalog, [], registry)
        if len(registry.groups) != 2 or len(targets) != 2:
            raise AssertionError(
                "flip=%r: %d groups and %d targets; expected 2 and 2" %
                (flip, len(registry.groups), len(targets)))
        if sorted(sequences) != [(0,), (1,)]:
            raise AssertionError("Unexpected sequences: %r" % sorted(sequences))
        records, _ = trace_targets_cpu(scene, targets, detectors, options)
        paths, summary = targeted_unique_paths(records, targets, catalog, registry)
        found = {path.key[1]: (path.hit_faces[0], path.path_gain) for path in paths}
        if found != expected:
            raise AssertionError(
                "Targeted paths differ from the analytic reference: %r != %r" %
                (found, expected))
        if summary["rejected_sequence"] or summary["rejected_angle"]:
            raise AssertionError("Analytic targets were rejected: %r" % summary)
        if max(path.angle_error for path in paths) > 1.0e-9:
            raise AssertionError("CPU target angle error is too large")


@test
def test_symmetric_half_planes_yield_the_same_paths_gpu():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    engine = load_engine(r"D:\Flare\dist")
    for flip in (False, True):
        scene = half_plane_scene(flip_lower=flip)
        registry = PlaneRegistry(scene)
        targets, _ = build_targets(scene, detectors, catalog, [], registry)
        if len(targets) != 2:
            raise AssertionError("flip=%r: %d targets; expected 2" % (flip, len(targets)))
        cpu_records, _ = trace_targets_cpu(scene, targets, detectors, options)
        native = create_native_scene(engine, scene)
        gpu_records, _ = trace_targets_native(
            native, scene, detectors, targets, options, compact_valid=False)
        if len(gpu_records) != len(cpu_records) or len(gpu_records) != 2:
            raise AssertionError("GPU/CPU target record counts differ")
        for cpu, gpu, target in zip(cpu_records, gpu_records, targets):
            if gpu.sample.ray_id != target.ray_id or cpu.sample.ray_id != target.ray_id:
                raise AssertionError("Target ray ids were not preserved")
            if cpu.status != gpu.status or cpu.hit_faces != gpu.hit_faces:
                raise AssertionError(
                    "Target %d differs: CPU %s/%r, GPU %s/%r" %
                    (target.ray_id, cpu.status, cpu.hit_faces, gpu.status, gpu.hit_faces))
            if abs(cpu.throughput - gpu.throughput) > 2.0e-6:
                raise AssertionError("Target throughput differs")
            for index in range(3):
                if abs(cpu.escape_direction[index] - gpu.escape_direction[index]) > 3.0e-5:
                    raise AssertionError("Target escape direction differs")
        paths, summary = targeted_unique_paths(gpu_records, targets, catalog, registry)
        found = {path.key[1]: path.hit_faces[0] for path in paths}
        if found != {0: (1, 0), 1: (0, 0)}:
            raise AssertionError("GPU targeted paths are wrong: %r" % (found,))
        if summary["accepted"] != 2 or summary["rejected_sequence"]:
            raise AssertionError("GPU acceptance counts are wrong: %r" % (summary,))


@test
def test_facing_mirrors_still_accept_no_cavity_path():
    # Two full facing planes form a cavity: every reflected ray meets the
    # other mirror, so no single-bounce path can reach the sun.
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    scene = Scene([axis_quad(1.0), axis_quad(-1.0)],
                  [Material.constant("upper", 0.5), Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    if len(registry.groups) != 2:
        raise AssertionError("Cavity planes were merged")
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    paths, summary = targeted_unique_paths(records, targets, catalog, registry)
    if paths:
        raise AssertionError("A cavity path was accepted: %r" %
                             [(path.key, path.hit_faces) for path in paths])
    # The mirrored partner intercepts every reflected ray, so no target ray
    # escapes at all; they drop out before the sequence check ever runs.
    if not targets or any(record.valid_escape for record in records):
        raise AssertionError(
            "Cavity rays must all terminate inside the cavity: targets=%d, "
            "escaped=%d" % (len(targets),
                            sum(1 for record in records if record.valid_escape)))


@test
def test_warped_quad_is_followed_triangle_by_triangle():
    # A warped quad: vertex 3 is lifted off y=1, so its two triangles lie in
    # different planes. A planar partner face lies in the first triangle's
    # plane. The lifted triangle is still an exact reflector of its own.
    warped = rg.Mesh()
    for point in ((-100.0, 1.0, -100.0), (100.0, 1.0, -100.0),
                  (100.0, 1.0, 100.0), (-100.0, 1.5, 100.0)):
        warped.Vertices.Add(*point)
    warped.Faces.AddFace(0, 1, 2, 3)
    partner = axis_quad(1.0, x0=200.0, x1=300.0, z0=-50.0, z1=50.0)
    scene = Scene([warped, partner],
                  [Material.constant("warped", 0.9), Material.constant("partner", 0.6)],
                  [0, 1], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    if registry.group_of_face.get((0, 0), "missing") is not None:
        raise AssertionError("A warped quad must not be reported as one plane")
    if registry.warped_face_count != 1 or registry.planar_face_count != 1:
        raise AssertionError("Expected one warped and one planar face")
    if registry.group_of_triangle[0] != registry.group_of_face[(1, 0)]:
        raise AssertionError("The flat triangle should share the partner's plane group")
    if registry.group_of_triangle[1] == registry.group_of_triangle[0]:
        raise AssertionError("The lifted triangle must be its own plane group")

    detectors = detectors_from_points([(0, 0, 0), (250, 0, 0)], [(0, 1, 0)])
    catalog = catalog_for([(0.0, -1.0, 0.2)])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if not targets:
        raise AssertionError("No targets were generated")
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    warped_hits = [record for record in records if (0, 0) in record.hit_faces]
    if not warped_hits:
        raise AssertionError("The test no longer exercises the warped face")
    paths, summary = targeted_unique_paths(records, targets, catalog, registry)
    accepted = sorted((path.detector_index, path.hit_faces, path.record.hit_triangles)
                      for path in paths)
    if accepted != [(0, ((0, 0),), (1,)), (1, ((1, 0),), (3,))]:
        raise AssertionError(
            "Expected one path through the lifted triangle and one through the "
            "partner: %r" % (accepted,))
    if summary["accepted"] != 2:
        raise AssertionError("Unexpected acceptance counts: %r" % (summary,))
    if any(path.angle_error > 1.0e-5 for path in paths):
        raise AssertionError("Triangle reflections are not analytic")

    # A warped quad on its own is two reflectors.
    alone = Scene([warped], [Material.constant("warped", 0.9)], tolerance=1.0e-6)
    alone_registry = PlaneRegistry(alone)
    alone_targets, alone_sequences = build_targets(
        alone, detectors, catalog, [], alone_registry)
    alone_records, _ = trace_targets_cpu(alone, alone_targets, detectors, options)
    alone_paths, _ = targeted_unique_paths(
        alone_records, alone_targets, catalog, alone_registry)
    if len(alone_sequences) != 2 or len(alone_paths) != 1:
        raise AssertionError("A lone warped quad must act as two triangle mirrors: %d paths"
                             % len(alone_paths))
    if alone_paths[0].hit_faces != ((0, 0),) or \
            alone_paths[0].record.hit_triangles != (1,):
        raise AssertionError("The lone path does not go through the lifted triangle")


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
    output = os.path.join(HERE, "target_groups_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d plane-group tests passed" % len(records))
    print(output)


main()
