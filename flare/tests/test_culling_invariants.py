"""High-risk boundary invariants for the culling pipelines (M0 baseline).

The sky-grid / native / GPU culling stages must not change any of these
behaviours. Each test runs against the current (legacy) pipeline, so M0 has a
verified baseline to compare M2/M3/M4 against.

T-EDGE-7 (adaptive GPU buffer overflow retry) is recorded as PENDING: v8 has
no such mechanism, and claiming it passed would be false.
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
from native import pack_targets
from sampling import detectors_from_points
from targeting import (PlaneRegistry, acceptance_from_candidates, build_targets,
                       collect_target_candidates, targeted_unique_paths, trace_targets_cpu)


def _helpers():
    """Geometry helpers of the triangle-group suite, without running its main."""
    path = os.path.join(HERE, "test_triangle_groups.py")
    source = io.open(path, "r", encoding="utf-8").read()
    cut = source.rindex("\nmain()\n")
    namespace = {"__name__": "triangle_helpers", "__file__": path}
    exec(compile(source[:cut], path, "exec"), namespace)
    return namespace


T = _helpers()
scene_of = T["scene_of"]
unit = T["unit"]
facet_specular_point = T["facet_specular_point"]
strictly_inside = T["strictly_inside"]
triangle_corners = T["triangle_corners"]
catalog_of = T["catalog_of"]
one_detector = T["one_detector"]

TESTS = []
NOTES = {}


def test(function):
    TESTS.append(function)
    return function


def solve(scene, detectors, catalog):
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, TraceOptions(3, 0.0))
    paths, summary = targeted_unique_paths(records, targets, catalog, registry)
    return registry, targets, paths, summary


def direction(azimuth_degrees, altitude_degrees):
    azimuth, altitude = math.radians(azimuth_degrees), math.radians(altitude_degrees)
    return unit((math.sin(azimuth) * math.cos(altitude),
                 -math.cos(azimuth) * math.cos(altitude),
                 math.sin(altitude)))



def specular_is_inside(origin, mesh, sun, triangle=0):
    face = mesh.Faces[triangle]
    corners = [mesh.Vertices[index] for index in (face.A, face.B, face.C)]
    point = facet_specular_point(origin, corners, sun)
    return point is not None and strictly_inside(point, corners)


@test
def test_edge1_near_coplanar_sibling_is_not_lost():
    # Two triangles of one quad, 0.07 degrees apart: inside one plane group.
    # The sun path goes through the second triangle, so a cull that only used
    # the group's representative plane would have to be exact to keep it.
    # The shared edge runs through the origin, so both planes have offset 0
    # and the 0.07-degree normal difference alone decides the grouping. The
    # representative (small) wing's specular point is outside its own
    # triangle, while the ray hits the large tilted sibling inside it: a cull
    # that only tested the representative plane would lose exactly this path.
    mesh = rg.Mesh()
    for point in ((0.0, 0.0, 0.0), (0.0, 0.0, 2.0), (0.2, 0.0, 1.0),
                  (-5.0, 0.006, 1.0)):
        mesh.Vertices.Add(rg.Point3d(*point))
    mesh.Faces.AddFace(0, 1, 2)
    mesh.Faces.AddFace(1, 3, 0)
    scene = scene_of([mesh])
    registry = PlaneRegistry(scene)
    if len(registry.groups) != 1:
        raise AssertionError("The two triangles must share one group")
    corners = triangle_corners(scene.mesh)
    # The registry compares |dot|, i.e. the acute angle between the planes.
    angle = math.degrees(math.acos(min(1.0, abs(
        scene.triangle_normal(0) * scene.triangle_normal(1)))))
    if not 0.06 < angle < 0.08:
        raise AssertionError("The dihedral angle should be 0.07 deg, got %.4f" % angle)
    origin, sun = (-0.5, -1.0, 0.3), unit((-0.3, -1.0, 0.4))
    if specular_is_inside(origin, mesh, sun, triangle=0):
        raise AssertionError("The representative specular point should be outside wing A")
    if not specular_is_inside(origin, mesh, sun, triangle=1):
        raise AssertionError("The test geometry no longer exercises the second triangle")
    registry, targets, paths, _ = solve(scene, one_detector(origin), catalog_of([sun]))
    if len(paths) != 1 or paths[0].record.hit_triangles != (1,):
        raise AssertionError("The near-coplanar sibling path was lost: %r"
                             % [path.record.hit_triangles for path in paths])
    NOTES["edge1"] = {"dihedral_deg": angle, "accepted": len(paths)}



def altitude_degrees(value):
    return math.degrees(math.asin(max(-1.0, min(1.0, value[2]))))


def wall_mesh(height=10.0):
    """Vertical wall at y = height facing -Y, one large triangle."""
    mesh = rg.Mesh()
    for point in ((-80.0, height, -40.0), (80.0, height, -40.0), (0.0, height, 80.0)):
        mesh.Vertices.Add(rg.Point3d(*point))
    mesh.Faces.AddFace(0, 1, 2)
    return mesh


@test
def test_edge2_great_circle_altitude_bulge():
    # Two suns at azimuth -20 and +20, both altitude 30, both reflect off the
    # wall. Their spherical midpoint sits at azimuth 0 with a HIGHER altitude
    # (the great-circle bulge). A cull that only bounded the altitude by the
    # endpoints would lose the midpoint sun; the legacy path must find it.
    wall = wall_mesh()
    first = direction(-20.0, 30.0)
    second = direction(20.0, 30.0)
    midpoint = unit(tuple(first[index] + second[index] for index in range(3)))
    if midpoint[2] <= max(first[2], second[2]):
        raise AssertionError("The midpoint should be higher than both suns")
    mesh_corners = [wall.Vertices[index] for index in (0, 1, 2)]
    for sun in (first, second, midpoint):
        point = facet_specular_point((0.0, 0.0, 0.0), mesh_corners, sun)
        if point is None or not strictly_inside(point, mesh_corners):
            raise AssertionError("A wall sun no longer reflects inside the wall")
    _, _, paths, _ = solve(scene_of([wall]), one_detector(),
                           catalog_of([first, second, midpoint]))
    if sorted(path.key[1] for path in paths) != [0, 1, 2]:
        raise AssertionError("The bulge sun or an endpoint sun was lost: %r"
                             % sorted(path.key[1] for path in paths))
    NOTES["edge2"] = {"endpoint_altitudes": [altitude_degrees(first), altitude_degrees(second)],
                      "midpoint_altitude": altitude_degrees(midpoint),
                      "paths": len(paths)}


@test
def test_edge3_azimuth_zero_crossing():
    # Suns at azimuth 359 and 1 degrees on the wall: a cull that computes the
    # azimuth interval naively as [359, 1] (an empty or full wrap) must still
    # find both. The legacy pipeline finds both.
    wall = wall_mesh()
    suns = [direction(-1.0, 20.0), direction(1.0, 20.0)]
    mesh_corners = [wall.Vertices[index] for index in (0, 1, 2)]
    for sun in suns:
        point = facet_specular_point((0.0, 0.0, 0.0), mesh_corners, sun)
        if point is None or not strictly_inside(point, mesh_corners):
            raise AssertionError("A wraparound sun no longer reflects inside the wall")
    _, _, paths, _ = solve(scene_of([wall]), one_detector(), catalog_of(suns))
    if sorted(path.key[1] for path in paths) != [0, 1]:
        raise AssertionError("The azimuth wraparound paths were not both found")
    NOTES["edge3"] = {"azimuths": [359.0, 1.0], "paths": len(paths)}


@test
def test_edge4_zenith_singularity():
    # A horizontal mirror below the detector (detector at z=10, mirror at z=0).
    # A sun near the zenith reflects straight down onto the mirror; the
    # reflected spherical triangle contains the zenith, which is the singular
    # azimuth case for a sky grid. Both suns must be found without NaN.
    mesh = rg.Mesh()
    half = 40.0
    for point in ((-half, -half, 0.0), (half, -half, 0.0),
                  (half, half, 0.0), (-half, half, 0.0)):
        mesh.Vertices.Add(rg.Point3d(*point))
    mesh.Faces.AddFace(0, 1, 2, 3)
    origin = (0.37, 0.0, 10.0)
    suns = [unit((0.02, -0.01, 0.99975)), unit((0.005, -0.002, 0.999985))]
    corners = [mesh.Vertices[index] for index in (0, 1, 2)]
    for sun in suns:
        point = facet_specular_point(origin, corners, sun)
        if point is None or not strictly_inside(point, corners):
            raise AssertionError("The zenith sun no longer reflects inside the mirror")
    # The hemisphere axis points at the mirror (down); the analytic direction
    # for a near-zenith sun is downward, so a +Z axis would filter it out.
    _, _, paths, summary = solve(scene_of([mesh]), one_detector(origin, (0, 0, -1)),
                                 catalog_of(suns))
    if len(paths) != 2:
        raise AssertionError("The zenith paths were not both found")
    if any(path.angle_error > 1.0e-5 for path in paths):
        raise AssertionError("Zenith reflections are not analytic")
    NOTES["edge4"] = {"max_angle_error_deg": summary["max_angle_error"],
                      "altitudes": [altitude_degrees(sun) for sun in suns]}


@test
def test_edge5_shared_edge_support_count_is_not_doubled():
    # One planar quad, plus a 24-face coplanar wall. Every plane group has one
    # target per detector/time, so support_count must stay 1 even when the
    # specular point lies on a shared edge of two triangles.
    wall = rg.Mesh()
    for row in range(2):
        for column in range(12):
            x0, x1 = -12.0 + 2.0 * column, -10.0 + 2.0 * column
            z0, z1 = 2.0 * row, 2.0 * (row + 1)
            base = wall.Vertices.Count
            for point in ((x0, 1.0, z0), (x1, 1.0, z0), (x1, 1.0, z1), (x0, 1.0, z1)):
                wall.Vertices.Add(rg.Point3d(*point))
            wall.Faces.AddFace(base, base + 1, base + 2, base + 3)
    scene = scene_of([wall])
    sun = unit((0.0, -1.0, 0.2))
    registry, targets, paths, _ = solve(scene, one_detector(), catalog_of([sun]))
    if len(registry.groups) != 1:
        raise AssertionError("A coplanar wall must be one group")
    if not paths:
        raise AssertionError("The shared-edge case produced no path")
    for path in paths:
        if path.support_count != 1:
            raise AssertionError("support_count was doubled: %r" % path.support_count)
    NOTES["edge5"] = {"targets": len(targets), "paths": len(paths),
                      "support_counts": sorted({path.support_count for path in paths})}


@test
def test_edge6_multi_bounce_cavities():
    # The two-mirror warped case of the triangle suite, plus an occluder that
    # must kill every path, plus a U-shaped cavity with no escaping path.
    from targeting import coarse_multi_sequences
    mirrors, sun, expected = T["warped_mirrors"](False, False)
    scene = scene_of(mirrors)
    reference = T["two_bounce_reference"](scene, (0.0, 0.0, 0.0), sun)
    if set(reference) != {expected}:
        raise AssertionError("The reference two-bounce pair changed")
    tracer = BackwardRayTracer(scene, 3, 0.0)
    coarse = []
    for dx in (-0.02, 0.0, 0.02):
        for dz in (-0.02, 0.0, 0.02):
            probe = unit((dx, 1.0, 0.2 + dz))
            traced = tracer.trace(rg.Point3d.Origin, rg.Vector3d(*probe))
            if traced.status == "escaped" and traced.hit_faces == [(0, 0), (1, 0)]:
                coarse.append(PathRecord.from_ray_result(
                    RaySample(len(coarse), 0, 0, (0.0, 0.0, 0.0), probe, 0.0, 0.0, 1.0, 0),
                    traced))
    registry = PlaneRegistry(scene)
    detectors = one_detector()
    catalog = catalog_of([sun])
    targets, _ = build_targets(scene, detectors, catalog, coarse, registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, TraceOptions(3, 0.0))
    paths, _ = targeted_unique_paths(records, targets, catalog, registry)
    if {tuple(path.record.hit_triangles) for path in paths} != set(reference):
        raise AssertionError("The two-bounce cavity result changed")

    cavity = rg.Mesh()
    for y in (-1.0, 1.0):
        base = cavity.Vertices.Count
        for point in ((-100.0, y, -100.0), (100.0, y, -100.0),
                      (100.0, y, 100.0), (-100.0, y, 100.0)):
            cavity.Vertices.Add(rg.Point3d(*point))
        cavity.Faces.AddFace(base, base + 1, base + 2, base + 3)
    _, _, cavity_paths, _ = solve(scene_of([cavity]), one_detector(), catalog_of([sun]))
    if cavity_paths:
        raise AssertionError("A fully enclosed cavity produced a path")
    NOTES["edge6"] = {"two_bounce_pairs": len(reference), "cavity_paths": len(cavity_paths)}


@test
def test_edge7_gpu_batch_budget_halving():
    # A tiny FLARE_GPU_BATCH_BYTES budget must halve the GPU batch until the
    # record+face buffers fit, and the halved run must return byte-identical
    # records. This is the adaptive overflow guard used when a large
    # batch_rays request cannot be allocated as one submission.
    from native import create_native_scene, load_engine, trace_targets_native
    from targeting import TargetRay

    mesh = rg.Mesh()
    for point in ((-2.0, -2.0, -1.0), (2.0, -2.0, -1.0),
                  (2.0, 2.0, -1.0), (-2.0, 2.0, -1.0)):
        mesh.Vertices.Add(rg.Point3d(*point))
    mesh.Faces.AddFace(0, 1, 2, 3)
    scene = scene_of([mesh])
    detectors = one_detector()
    engine = load_engine(None)
    native_scene = create_native_scene(engine, scene)
    origin = detectors[0].position
    targets = []
    for index in range(96):
        azimuth = math.radians(-40.0 + index * 0.8)
        altitude = math.radians(-70.0 + (index % 7) * 4.0)
        direction = (math.sin(azimuth) * math.cos(altitude),
                     math.cos(azimuth) * math.cos(altitude),
                     math.sin(altitude))
        targets.append(TargetRay(index, 0, 0, 0, origin, direction, (0,)))
    options = TraceOptions(3, 0.0, 32)
    previous = os.environ.pop("FLARE_GPU_BATCH_BYTES", None)
    try:
        records, summary = trace_targets_native(
            native_scene, scene, detectors, targets, options,
            compact_valid=False, accept_sequences=False)
        os.environ["FLARE_GPU_BATCH_BYTES"] = "1600"
        records_budget, summary_budget = trace_targets_native(
            native_scene, scene, detectors, targets, options,
            compact_valid=False, accept_sequences=False)
    finally:
        if previous is None:
            os.environ.pop("FLARE_GPU_BATCH_BYTES", None)
        else:
            os.environ["FLARE_GPU_BATCH_BYTES"] = previous
    if summary_budget["batches"] <= summary["batches"]:
        raise AssertionError("The tiny budget did not split the batch: %r vs %r" % (
            summary_budget["batches"], summary["batches"]))
    if len(records) != len(records_budget):
        raise AssertionError("Batch halving changed the record count")
    for first, second in zip(records, records_budget):
        if (first.sample.ray_id, first.status, first.throughput,
                first.escape_direction, first.hit_faces) != (
                second.sample.ray_id, second.status, second.throughput,
                second.escape_direction, second.hit_faces):
            raise AssertionError("Batch halving changed a record")
    return {"batches": summary["batches"],
            "budget_batches": summary_budget["batches"]}


@test
def test_edge8_u64_logical_ids_and_disk_hot_recompute():
    # Python-side logical indices are arbitrary precision, so the ordering key
    # cannot overflow at the T3 size; the native u32 pack guard must raise
    # loudly rather than truncate (u64 packing is an M1/M2 item).
    detectors, sequences, times = 2832, 1376, 263555
    if detectors * sequences * times <= 0xFFFFFFFF:
        raise AssertionError("The test should exceed the u32 range")
    keys = [((d * sequences) + s) * times + t
            for d, s, t in ((0, 0, 0), (1, 0, 0), (0, 1, 0), (2831, 1375, 263554))]
    if len(set(keys)) != len(keys):
        raise AssertionError("Logical ray ids collided beyond u32")
    if keys[-1] != ((2831 * sequences) + 1375) * times + 263554:
        raise AssertionError("The logical ray id formula changed")

    # An id beyond u32 must raise instead of being truncated (u64 packing is M1).
    from targeting import TargetRay
    try:
        pack_targets([TargetRay(0x100000000, 0, "0", 0, (0.0, 0.0, 0.0),
                                (0.0, 1.0, 0.0), (0,))])
    except Exception as error:
        if "32-bit" not in str(error) and "range" not in str(error):
            raise AssertionError("Unclear overflow message: %s" % error)
    else:
        raise AssertionError("A ray id beyond u32 was silently truncated")

    # I-07: re-accepting cached candidates for another solar disk equals a
    # fresh acceptance of the same records, without tracing again.
    scene, registry, detectors, targets, paths = T["solve_wall"](0.0)
    catalog = catalog_of(T["sun_directions"]())
    records, _ = trace_targets_cpu(scene, targets, detectors, TraceOptions(3, 0.0))
    candidates, _ = collect_target_candidates(records, targets, registry, catalog)
    for radius in (0.266, 0.5, 0.1):
        hot, _ = acceptance_from_candidates(candidates, catalog, detectors, radius)
        cold, _ = targeted_unique_paths(records, targets, catalog, registry, radius)
        if sorted(path.key for path in hot) != sorted(path.key for path in cold):
            raise AssertionError("Disk %.3g changed the accepted set on re-acceptance" % radius)
    NOTES["edge8"] = {"logical_ray_id_max": keys[-1], "disk_radii": [0.266, 0.5, 0.1]}


def main():
    records = []
    pending = []
    failure = None
    for function in TESTS:
        name = function.__name__
        try:
            result = function()
            if isinstance(result, dict) and result.get("status") == "PENDING":
                pending.append({"test": name, "reason": result["reason"]})
                print("PENDING %s: %s" % (name, result["reason"]))
                continue
            records.append({"test": name, "status": "PASS"})
            print("PASS %s" % name)
        except Exception as error:
            records.append({"test": name, "status": "FAIL", "error": str(error)})
            print("FAIL %s: %s" % (name, error))
            failure = error
            break
    output = os.path.join(HERE, "culling_invariants_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({"tests": records, "pending": pending, "notes": NOTES},
                                indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("%d boundary tests passed, %d pending" % (len(records), len(pending)))
    print(output)


main()
