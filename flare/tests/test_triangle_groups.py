"""Plane groups per triangle: warped quads become reflectors, planar meshes do not change.

The Solver used to treat a quad as one reflector only when its two triangles
were coplanar within 1e-6, so a warped quad was dropped silently. Groups are
now formed per triangle: a planar quad still yields one group for both of its
triangles, a warped quad yields two exact planes.
"""

import io
import json
import math
import os
import random
import sys
from datetime import datetime

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import PathRecord, RaySample, TraceOptions
from core import BackwardRayTracer, Material, Scene, SolarCatalog, SunSample
from native import (create_native_scene, load_engine, pack_scene,
                    pack_triangle_groups, trace_native, trace_targets_native)
from sampling import HemisphereSampler, detectors_from_points
from targeting import (PlaneRegistry, _hit_sequence, build_targets,
                       targeted_unique_paths, trace_targets_cpu)


TESTS = []
NOTES = {}


def test(function):
    TESTS.append(function)
    return function


def dot(first, second):
    return first[0] * second[0] + first[1] * second[1] + first[2] * second[2]


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return (vector.X, vector.Y, vector.Z)


def scene_of(meshes):
    return Scene(meshes, [Material.constant("m%d" % index, 0.5)
                          for index in range(len(meshes))], tolerance=1.0e-6)


def triangle_parameters(scene, triangle_index):
    normal = scene.triangle_normal(triangle_index)
    point = scene.mesh.Vertices[scene.mesh.Faces[triangle_index].A]
    normal = (normal.X, normal.Y, normal.Z)
    return normal, dot(normal, (point.X, point.Y, point.Z))


def matches(normal, offset, candidate_normal, candidate_offset,
            normal_tolerance=1.0e-6, offset_tolerance=1.0e-6):
    """The plane-group membership rule, written out once for the references."""
    alignment = dot(normal, candidate_normal)
    if abs(alignment) < 1.0 - normal_tolerance:
        return False
    aligned = offset if alignment >= 0.0 else -offset
    return abs(aligned - candidate_offset) <= max(
        offset_tolerance, offset_tolerance * abs(aligned))


def first_match_registry(scene):
    """Definition of the grouping: full scan, first match in creation order."""
    groups, assignment = [], []
    for triangle_index in range(scene.triangle_count):
        normal, offset = triangle_parameters(scene, triangle_index)
        found = None
        for candidate in groups:
            if matches(normal, offset, candidate[0], candidate[1]):
                found = candidate[2]
                break
        if found is None:
            found = len(groups)
            groups.append((normal, offset, found))
        assignment.append(found)
    return assignment, groups


def legacy_face_registry(scene):
    """The 0.5.0 face-level algorithm, kept as the reference for planar meshes."""
    groups, group_of_face = [], {}
    for triangle_index, face in enumerate(scene.source_faces):
        normal, offset = triangle_parameters(scene, triangle_index)
        found = None
        for candidate in groups:
            if matches(normal, offset, candidate[0], candidate[1]):
                found = candidate[2]
                break
        if found is None:
            found = len(groups)
            groups.append((normal, offset, found))
        if face not in group_of_face:
            group_of_face[face] = found
        elif group_of_face[face] != found:
            group_of_face[face] = None
    return groups, group_of_face


def mesh_from(triangles):
    """A mesh with independent vertices; each entry is three corner points."""
    mesh = rg.Mesh()
    for corners in triangles:
        base = mesh.Vertices.Count
        for corner in corners:
            mesh.Vertices.Add(rg.Point3d(*corner))
        mesh.Faces.AddFace(base, base + 1, base + 2)
    return mesh


def triangles_on_plane(rng, normal, point, count):
    normal = unit(normal)
    helper = (0.0, 0.0, 1.0) if abs(normal[2]) < 0.9 else (1.0, 0.0, 0.0)
    first = unit((normal[1] * helper[2] - normal[2] * helper[1],
                  normal[2] * helper[0] - normal[0] * helper[2],
                  normal[0] * helper[1] - normal[1] * helper[0]))
    second = (normal[1] * first[2] - normal[2] * first[1],
              normal[2] * first[0] - normal[0] * first[2],
              normal[0] * first[1] - normal[1] * first[0])
    result = []
    for _ in range(count):
        corners = []
        for _ in range(3):
            u, v = rng.uniform(-4.0, 4.0), rng.uniform(-4.0, 4.0)
            corners.append(tuple(point[axis] + u * first[axis] + v * second[axis]
                                 for axis in range(3)))
        if rng.random() < 0.5:
            corners[1], corners[2] = corners[2], corners[1]  # opposite winding
        result.append(corners)
    return result


def area(corners):
    first, second, third = (rg.Point3d(*corner) for corner in corners)
    return rg.Vector3d.CrossProduct(second - first, third - first).Length


def random_plane_scene(seed):
    rng = random.Random(seed)
    triangles = []
    while len(triangles) < 120:
        kind = rng.random()
        normal = unit(tuple(rng.uniform(-1.0, 1.0) for _ in range(3)))
        point = tuple(rng.uniform(-40.0, 40.0) for _ in range(3))
        if kind < 0.55:
            triangles.extend(triangles_on_plane(rng, normal, point, rng.randint(1, 3)))
            if rng.random() < 0.5:
                # the same plane seen from the other side of the origin
                triangles.extend(triangles_on_plane(
                    rng, normal, tuple(-value for value in point), 1))
            if rng.random() < 0.5:
                # a near-parallel plane: inside or outside the tolerance
                angle = rng.choice((5.0e-4, 2.0e-3))
                tilted = (normal[0], normal[1] * math.cos(angle) - normal[2] * math.sin(angle),
                          normal[1] * math.sin(angle) + normal[2] * math.cos(angle))
                triangles.extend(triangles_on_plane(rng, tilted, point, 1))
        elif kind < 0.70:
            # normals close to a bucket boundary: almost parallel to an axis
            axis = rng.randrange(3)
            small = tuple(1.0 if index == axis else rng.uniform(-2.0e-3, 2.0e-3)
                          for index in range(3))
            triangles.extend(triangles_on_plane(rng, small, point, 2))
        else:
            corners = [tuple(rng.uniform(-50.0, 50.0) for _ in range(3))
                       for _ in range(3)]
            if area(corners) > 1.0e-3:
                triangles.append(corners)
    return scene_of([mesh_from(triangles)])


@test
def test_bucketed_groups_equal_the_first_match_definition():
    total_groups = 0
    for seed in range(16):
        scene = random_plane_scene(seed)
        registry = PlaneRegistry(scene)
        expected, groups = first_match_registry(scene)
        if registry.group_of_triangle != expected:
            raise AssertionError(
                "seed %d: group ids differ from the first-match definition" % seed)
        if [(group.normal, group.offset) for group in registry.groups] != \
                [(normal, offset) for normal, offset, _ in groups]:
            raise AssertionError("seed %d: group planes differ" % seed)
        for triangle_index, group_id in enumerate(registry.group_of_triangle):
            group = registry.groups[group_id]
            if not matches(*triangle_parameters(scene, triangle_index),
                           group.normal, group.offset):
                raise AssertionError("seed %d: triangle %d is not on its group's plane"
                                     % (seed, triangle_index))
        total_groups += len(groups)
    NOTES["bucket_equivalence"] = {"scenes": 16, "triangles_per_scene": 120,
                                  "groups_total": total_groups}


@test
def test_planar_meshes_group_exactly_as_faces_did():
    def quad(x0, x1, z0, z1, y):
        mesh = rg.Mesh()
        for x, z in ((x0, z0), (x1, z0), (x1, z1), (x0, z1)):
            mesh.Vertices.Add(x, y, z)
        return mesh

    def flipped(mesh):
        mesh.Faces.Clear()
        mesh.Faces.AddFace(3, 2, 1, 0)
        return mesh

    scenes = [
        [quad(-100.0, -0.25, -100.0, 100.0, 1.0),
         flipped(quad(0.25, 100.0, -100.0, 100.0, -1.0))],
        [quad(-100.0, 100.0, -100.0, 100.0, 1.0), quad(-100.0, 100.0, -100.0, 100.0, -1.0),
         quad(-100.0, 100.0, -100.0, 100.0, 3.0), quad(-100.0, 100.0, -100.0, 100.0, -3.0)],
        [flipped(quad(-100.0, 100.0, -100.0, 100.0, 1.0)), quad(-100.0, 100.0, -100.0, 100.0, 1.0)],
    ]
    rng = random.Random(7)
    for _ in range(8):
        triangles = []
        for _ in range(rng.randint(1, 4)):
            normal = unit(tuple(rng.uniform(-1.0, 1.0) for _ in range(3)))
            point = tuple(rng.uniform(-30.0, 30.0) for _ in range(3))
            triangles.extend(triangles_on_plane(rng, normal, point, rng.randint(2, 6)))
        scenes.append([mesh_from(triangles)])
    for index, meshes in enumerate(scenes):
        scene = scene_of(meshes)
        registry = PlaneRegistry(scene)
        groups, group_of_face = legacy_face_registry(scene)
        if registry.group_of_face != group_of_face:
            raise AssertionError(
                "scene %d: face assignment differs from the face-level rule" % index)
        if [(group.normal, group.offset) for group in registry.groups] != \
                [(normal, offset) for normal, offset, _ in groups]:
            raise AssertionError("scene %d: group planes differ" % index)
        if registry.warped_face_count:
            raise AssertionError("scene %d: a planar scene reported warped faces" % index)
        for triangle_index, face in enumerate(scene.source_faces):
            if registry.group_of_triangle[triangle_index] != group_of_face[face]:
                raise AssertionError("scene %d: triangle %d left its face's group"
                                     % (index, triangle_index))
    NOTES["planar_equivalence"] = {"scenes": len(scenes)}


@test
def test_membership_tolerances_are_unchanged():
    def pair(second_normal, second_point, first_point=(0.0, 5.0, 0.0)):
        first = triangles_on_plane(random.Random(1), (0.0, 0.0, 1.0), first_point, 1)
        second = triangles_on_plane(random.Random(2), second_normal, second_point, 1)
        return PlaneRegistry(scene_of([mesh_from(first + second)])).group_of_triangle

    inside = (math.sin(1.0e-3), 0.0, math.cos(1.0e-3))
    outside = (math.sin(2.0e-3), 0.0, math.cos(2.0e-3))
    if pair(inside, (0.0, 5.0, 0.0)) != [0, 0]:
        raise AssertionError("Normals within the tolerance must share a group")
    if pair(inside, (1.0, 0.0, 0.0), (1.0, 0.0, 0.0)) != [0, 1]:
        raise AssertionError("A tilted plane with a different offset must stay apart")
    if pair(outside, (0.0, 5.0, 0.0)) != [0, 1]:
        raise AssertionError("Normals beyond the tolerance must stay apart")
    if pair((0.0, 0.0, -1.0), (0.0, 5.0, 0.0)) != [0, 0]:
        raise AssertionError("Opposite winding on one plane must share a group")
    if pair((0.0, 0.0, -1.0), (0.0, 5.0, -2.0)) != [0, 1]:
        raise AssertionError("A parallel plane on the other side must stay apart")


def warped_wall(k, n=10, half=10.0, y0=1.0):
    """Vertical wall at y ~ y0 facing -Y; y = y0 + k * x * z (bilinear warp)."""
    mesh = rg.Mesh()
    for j in range(n + 1):
        for i in range(n + 1):
            x = -half + 2.0 * half * i / n
            z = -half + 2.0 * half * j / n
            mesh.Vertices.Add(rg.Point3d(x, y0 + k * x * z, z))
    for j in range(n):
        for i in range(n):
            a = j * (n + 1) + i
            mesh.Faces.AddFace(a, a + 1, a + n + 2, a + n + 1)
    return mesh


def sun_directions():
    values = []
    for yaw in (-40, -20, 0, 20, 40):
        for rise in (10, 30, 50):
            azimuth, altitude = math.radians(yaw), math.radians(rise)
            values.append(unit((math.sin(azimuth) * math.cos(altitude),
                                -math.cos(azimuth) * math.cos(altitude),
                                math.sin(altitude))))
    return values


def catalog_of(suns):
    return SolarCatalog([SunSample(datetime(2023, 6, 1, 12, index),
                                   math.degrees(math.asin(sun[2])), 0.0,
                                   rg.Vector3d(*sun))
                         for index, sun in enumerate(suns)])


def one_detector(position=(0.0, 0.0, 0.0), axis=(0, 1, 0)):
    return detectors_from_points([position], [axis])


EDGE_MARGIN = 1.0e-6


def barycentric_coordinates(point, corners):
    """(u, v) of a point in a triangle; inside means u, v, 1-u-v all positive."""
    a, b, c = (rg.Point3d(*corner) for corner in corners)
    first, second, offset = b - a, c - a, rg.Point3d(*point) - a
    dot00, dot01, dot02 = first * first, first * second, first * offset
    dot11, dot12 = second * second, second * offset
    denominator = dot00 * dot11 - dot01 * dot01
    if abs(denominator) <= 1.0e-18:
        return None
    return ((dot11 * dot02 - dot01 * dot12) / denominator,
            (dot00 * dot12 - dot01 * dot02) / denominator)


def strictly_inside(point, corners):
    """Well inside the triangle; points on or next to an edge are ambiguous,
    because a tracer must assign such a point to one of the neighbours."""
    coordinates = barycentric_coordinates(point, corners)
    if coordinates is None:
        return False
    u, v = coordinates
    return min(u, v, 1.0 - u - v) >= EDGE_MARGIN


def facet_specular_point(origin, corners, sun):
    """Independent geometry: where sunlight mirrors off this triangle to the point.

    Uses RhinoCommon vector arithmetic only. Returns None when the mirror image
    lies behind the point.
    """
    a, b, c = (rg.Point3d(*corner) for corner in corners)
    normal = rg.Vector3d.CrossProduct(b - a, c - a)
    normal.Unitize()
    sunlight = rg.Vector3d(*sun)
    direction = sunlight - 2.0 * (sunlight * normal) * normal
    denominator = direction * normal
    if abs(denominator) <= 1.0e-12:
        return None
    distance = ((a - rg.Point3d(*origin)) * normal) / denominator
    if distance <= 0.0:
        return None
    return rg.Point3d(*origin) + direction * distance


def triangle_corners(mesh):
    return [[mesh.Vertices[index] for index in (face.A, face.B, face.C)]
            for face in mesh.Faces]


def solve_wall(k, position=(0.0, 0.0, 0.0), **tolerances):
    scene = scene_of([warped_wall(k)])
    registry = PlaneRegistry(scene, **tolerances)
    detectors = one_detector(position)
    catalog = catalog_of(sun_directions())
    targets, sequences = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors,
                                   TraceOptions(max_bounces=3, min_throughput=0.0))
    paths, _ = targeted_unique_paths(records, targets, catalog, registry)
    return scene, registry, detectors, targets, paths


def check_wall_paths(label, paths, limit):
    for path in paths:
        # Each path reports exactly one face of the single wall mesh.
        if len(path.hit_faces) != 1 or path.hit_faces[0][0] != 0:
            raise AssertionError("%s: a path does not report exactly one face of the wall: %r"
                                 % (label, path.hit_faces))
        if len(path.record.hit_triangles) != 1:
            raise AssertionError("%s: a path does not record its hit triangle" % label)
        # Triangles whose normals differ by less than the tolerance share one
        # group, so the analytic direction is exact only for the group's
        # representative plane: the reflected ray may miss the sun centre by up
        # to twice that angle.
        if path.angle_error > limit:
            raise AssertionError("%s: angle error %.3g deg exceeds %.3g deg"
                                 % (label, path.angle_error, limit))


@test
def test_planar_wall_is_unchanged():
    scene, registry, detectors, targets, paths = solve_wall(0.0)
    if len(registry.groups) != 1 or registry.warped_face_count != 0:
        raise AssertionError("The planar wall must still be a single plane group")
    if len(targets) != 15 or sorted(path.key[1] for path in paths) != list(range(15)):
        raise AssertionError("The planar wall must give one target and one path per sun direction")
    check_wall_paths("exactly_planar", paths, 1.0e-5)
    NOTES["planar_wall"] = {"groups": 1, "targets": len(targets), "accepted": len(paths)}


@test
def test_slightly_warped_wall_finds_every_sun_path():
    # Warped by at most 3.6 mm. Nearly every quad counts as warped; which
    # few still pass the plane rule depends on the diagonal each was cut
    # along, so the counts are recorded rather than required.
    scene, registry, detectors, targets, paths = solve_wall(1.0e-4)
    if registry.warped_face_count < 90:
        raise AssertionError("Expected at least 90 warped quads, found %d"
                             % registry.warped_face_count)
    if sorted(path.key[1] for path in paths) != list(range(15)):
        raise AssertionError("Found paths at %r, expected one per sun direction"
                             % sorted(path.key[1] for path in paths))
    check_wall_paths("sub_millimetre_warp", paths, 0.17)
    NOTES["slightly_warped_wall"] = {
        "groups": len(registry.groups), "targets": len(targets), "accepted": len(paths),
        "planar_quads": registry.planar_face_count,
        "warped_quads": registry.warped_face_count,
        "max_angle_error_deg": max(path.angle_error for path in paths)}


@test
def test_warped_wall_matches_the_facet_specular_points():
    # Warped by at most 0.2: clearly not planar, and shallow enough that the
    # wall never hides itself from the detector or from the sun. With exact
    # grouping every triangle is its own plane, so the solver must find
    # exactly the (sun, triangle) pairs whose specular point lies inside the
    # triangle, with analytic accuracy. The detector sits off the wall's
    # lines of symmetry so that no specular point falls on a mesh edge.
    origin = (0.37, 0.0, 0.11)
    scene, registry, detectors, targets, paths = solve_wall(
        2.0e-3, position=origin, normal_tolerance=0.0, offset_tolerance=0.0)
    suns = sun_directions()
    corners = triangle_corners(scene.mesh)
    expected = set()
    for triangle, triangle_points in enumerate(corners):
        for time_index, sun in enumerate(suns):
            point = facet_specular_point(origin, triangle_points, sun)
            if point is not None and strictly_inside(point, triangle_points):
                expected.add((time_index, triangle))
    found = set()
    for path in paths:
        triangle = path.record.hit_triangles[0]
        if strictly_inside(path.record.points[1], corners[triangle]):
            found.add((path.key[1], triangle))
    if found != expected:
        raise AssertionError(
            "Solver paths differ from the facet specular points: only solver %r, only reference %r"
            % (sorted(found - expected)[:6], sorted(expected - found)[:6]))
    check_wall_paths("warped_2e-3", paths, 1.0e-5)
    instants = {pair[0] for pair in expected}
    NOTES["warped_wall_reference"] = {
        "groups": len(registry.groups), "targets": len(targets),
        "facet_specular_pairs": len(expected), "distinct_instants": len(instants)}


@test
def test_strongly_warped_wall_reports_only_real_reflections():
    # Warped by up to 5: several triangles can each mirror a sun direction to
    # the detector and some directions have none, so only the path properties
    # are checked here; the exact set is covered by the milder wall above.
    scene, registry, detectors, targets, paths = solve_wall(5.0e-2)
    if registry.planar_face_count != 0 or registry.warped_face_count != 100:
        raise AssertionError("The strongly warped wall must count as 100 warped faces")
    if not paths:
        raise AssertionError("The strongly warped wall produced no path at all")
    check_wall_paths("strong_warp", paths, 0.17)
    if len({path.key for path in paths}) != len(paths):
        raise AssertionError("Two different paths collapsed into one key")
    NOTES["strongly_warped_wall"] = {
        "groups": len(registry.groups), "targets": len(targets), "accepted": len(paths),
        "max_angle_error_deg": max(path.angle_error for path in paths)}


@test
def test_butterfly_quad_gives_two_paths_through_one_face():
    # One quad folded along its A-C diagonal like a shallow V; A-C is the
    # shorter diagonal (2 against 2.4), so it is the one the quad is cut
    # along. From a point above the fold, straight-up sunlight mirrors off
    # either wing: two paths, same detector, same instant, same original face,
    # different triangles. Either wing has the normal (0, 5, -2), so the
    # mirror direction from (0, 0, 0.5) is (0, 20, 21) and meets the wing at
    # (0, 10/29, 0.5 + 10.5/29), well inside it.
    mesh = rg.Mesh()
    for corner in ((-1.0, 0.0, 0.0), (0.0, 1.2, 3.0), (1.0, 0.0, 0.0), (0.0, -1.2, 3.0)):
        mesh.Vertices.Add(rg.Point3d(*corner))
    mesh.Faces.AddFace(0, 1, 2, 3)
    scene = scene_of([mesh])
    registry = PlaneRegistry(scene)
    if registry.warped_face_count != 1 or len(registry.groups) != 2:
        raise AssertionError("The folded quad must be two plane groups")
    detectors = one_detector((0.0, 0.0, 0.5), (0, 0, 1))
    catalog = catalog_of([(0.0, 0.0, 1.0)])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    records, _ = trace_targets_cpu(scene, targets, detectors, options)
    paths, _ = targeted_unique_paths(records, targets, catalog, registry)
    if len(paths) != 2:
        raise AssertionError("Expected one path per wing, found %d" % len(paths))
    if {path.hit_faces for path in paths} != {((0, 0),)}:
        raise AssertionError("Both paths must report the original quad")
    if sorted(path.record.hit_triangles for path in paths) != [(0,), (1,)]:
        raise AssertionError("The two paths must go through different triangles: %r" %
                             [path.record.hit_triangles for path in paths])
    if len({path.key for path in paths}) != 2:
        raise AssertionError("The two paths collapsed into one key")
    if max(path.angle_error for path in paths) > 1.0e-5:
        raise AssertionError("The wing reflections are not analytic")


def quad(corners, lift_direction, lift):
    """One quad whose fourth corner is lifted off the plane of the other three."""
    mesh = rg.Mesh()
    for index, corner in enumerate(corners):
        point = rg.Point3d(corner)
        if index == 3:
            point = point + rg.Vector3d(*lift_direction) * lift
        mesh.Vertices.Add(point)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def deflected(direction, normal):
    return direction - 2.0 * (direction * normal) * normal


def edge_distance(point, corners):
    """Distance from a point inside a triangle to the nearest edge."""
    distances = []
    for first, second in ((0, 1), (1, 2), (2, 0)):
        line = rg.Line(corners[first], corners[second])
        closest = line.ClosestPoint(point, True)
        distances.append(closest.DistanceTo(point))
    return min(distances)


def warped_mirrors(first_tilted, second_tilted, half=4.0, lift=0.05, clearance=0.5):
    """The two-mirror case of test_targeting.py with both mirrors warped.

    Light leaves the origin, mirrors off the quad at y = 1, then off the quad
    around (0, -1, 0.6), and leaves straight up. The quads are centred so that
    the planar solution passes `clearance` away from the crease that splits
    each of them, through the tilted triangle or the flat one as requested.
    """
    incoming = unit((0.0, 1.0, 0.2))
    first_hit = rg.Point3d(0.0, 1.0, incoming[2] / incoming[1])
    middle = unit((0.0, -1.0, 0.2))
    second_hit = first_hit + rg.Vector3d(*middle) * (2.0 / -middle[1])
    desired = (0.0, 0.0, 1.0)
    second_normal = rg.Vector3d(*unit((middle[0], middle[1] - desired[1],
                                       middle[2] - desired[2])))
    along = rg.Vector3d(1.0, 0.0, 0.0)
    across = rg.Vector3d.CrossProduct(second_normal, along)
    first_shift = -clearance * math.sqrt(2.0) if first_tilted else clearance * math.sqrt(2.0)
    # Off the crease by `clearance` towards the flat triangle or the tilted one.
    second_shift = clearance / math.sqrt(2.0)
    towards_tilted = along - across
    centre = second_hit + towards_tilted * (second_shift if second_tilted else -second_shift)
    first_corners = [rg.Point3d(x, 1.0, 0.2 + first_shift + z) for x, z in
                     ((-half, -half), (half, -half), (half, half), (-half, half))]
    second_corners = [centre + along * x + across * y for x, y in
                      ((-half, -half), (half, -half), (half, half), (-half, half))]
    mirrors = [quad(first_corners, (0.0, 1.0, 0.0), lift),
               quad(second_corners, second_normal, lift)]
    return mirrors, desired, (1 if first_tilted else 0, 3 if second_tilted else 2)


def two_bounce_reference(scene, origin, sun):
    """Independent of the solver: every triangle pair with an exact two-bounce
    path from the origin to the sun, with its distance to the nearest edge.

    Two reflections in a row only turn a direction, about the cross product of
    the two normals, so the starting direction is the sun direction turned
    back. The two planes then fix the hit points; a pair counts when both lie
    inside their triangle and the CPU tracer confirms the unobstructed path.
    """
    reference = {}
    corners = triangle_corners(scene.mesh)
    normals = [scene.triangle_normal(index) for index in range(scene.triangle_count)]
    tracer = BackwardRayTracer(scene, 3, 0.0)
    for first in range(scene.triangle_count):
        if scene.source_faces[first][0] != 0:
            continue
        for second in range(scene.triangle_count):
            if scene.source_faces[second][0] != 1:
                continue
            axis = rg.Vector3d.CrossProduct(normals[first], normals[second])
            if not axis.Unitize():
                raise AssertionError("The mirror normals must not be parallel")
            angle = 2.0 * rg.Vector3d.VectorAngle(normals[first], normals[second])
            direction = None
            for sign in (1.0, -1.0):
                candidate = rg.Vector3d(*sun)
                candidate.Rotate(sign * angle, axis)
                twice = deflected(deflected(candidate, normals[first]), normals[second])
                if twice.EpsilonEquals(rg.Vector3d(*sun), 1.0e-12):
                    direction = candidate
                    break
            if direction is None:
                raise AssertionError("The reference could not turn the sun back")
            start = rg.Point3d(*origin)
            first_step = (corners[first][0] - start) * normals[first] / (direction * normals[first])
            if first_step <= 0.0:
                continue
            first_point = start + direction * first_step
            bounce = deflected(direction, normals[first])
            second_step = ((corners[second][0] - first_point) * normals[second] /
                           (bounce * normals[second]))
            if second_step <= 0.0:
                continue
            second_point = first_point + bounce * second_step
            if not (strictly_inside(first_point, corners[first]) and
                    strictly_inside(second_point, corners[second])):
                continue
            traced = tracer.trace(start, direction)
            if (traced.status != "escaped" or traced.hit_triangles != [first, second] or
                    rg.Vector3d.VectorAngle(traced.escape_direction, rg.Vector3d(*sun)) > 1.0e-9):
                continue
            reference[(first, second)] = min(
                edge_distance(first_point, corners[first]),
                edge_distance(second_point, corners[second]))
    return reference


def check_specular_chain(scene, path, sun, label):
    """Law of reflection at every reported hit, read off the path alone.

    The tracer starts every new leg `scene.epsilon` (2e-6) off the surface, so
    a leg measured between two recorded hit points is off by about that much
    divided by its length; 1e-5 rad leaves room for legs of 0.2 and longer.
    """
    points = [rg.Point3d(*point) for point in path.record.points]
    triangles = tuple(path.record.hit_triangles)
    if path.record.escape_direction is None or len(points) != len(triangles) + 1:
        raise AssertionError("%s: the path does not run from the detector to the sky" % label)
    legs = [rg.Vector3d(points[index + 1] - points[index]) for index in range(len(triangles))]
    legs.append(rg.Vector3d(*path.record.escape_direction))
    for index, triangle in enumerate(triangles):
        bounce = deflected(legs[index], scene.triangle_normal(triangle))
        bounce.Unitize()
        if rg.Vector3d.VectorAngle(bounce, legs[index + 1]) > 1.0e-5:
            raise AssertionError("%s: hit %d does not obey the law of reflection" % (label, index))
    angle = math.degrees(rg.Vector3d.VectorAngle(legs[-1], rg.Vector3d(*sun)))
    if angle > 1.0e-5:
        raise AssertionError("%s: the path misses the sun by %.3g deg" % (label, angle))
    return angle


def check_two_bounce(label, first_tilted, second_tilted):
    mirrors, sun, expected = warped_mirrors(first_tilted, second_tilted)
    scene = scene_of(mirrors)
    registry = PlaneRegistry(scene)
    if registry.warped_face_count != 2:
        raise AssertionError("%s: both mirrors must count as warped" % label)
    origin = (0.0, 0.0, 0.0)
    reference = two_bounce_reference(scene, origin, sun)
    if set(reference) != {expected}:
        raise AssertionError("%s: the reference finds the triangle pairs %r, expected %r"
                             % (label, sorted(reference), [expected]))
    if reference[expected] < 0.1:
        raise AssertionError("%s: the exact path runs within %.3g of a triangle edge"
                             % (label, reference[expected]))

    # Mirror the coarse stage of the solver: a handful of rays around the
    # planar solution. Which triangles of a warped quad they cross decides
    # which sequences get discovered, so one ray alone proves nothing.
    tracer = BackwardRayTracer(scene, 3, 0.0)
    coarse_records, discovered = [], set()
    for dx in (-0.04, -0.02, 0.0, 0.02, 0.04):
        for dz in (-0.04, -0.02, 0.0, 0.02, 0.04):
            probe = unit((dx, 1.0, 0.2 + dz))
            traced = tracer.trace(rg.Point3d.Origin, rg.Vector3d(*probe))
            if traced.status != "escaped" or traced.hit_faces != [(0, 0), (1, 0)]:
                continue
            coarse_records.append(PathRecord.from_ray_result(
                RaySample(len(coarse_records), 0, 0, origin, probe, 0.0, 0.0, 1.0, 0), traced))
            discovered.add((traced.hit_triangles[0], traced.hit_triangles[1]))
    if expected not in discovered:
        raise AssertionError("%s: no probe ray crossed the exact triangle pair %r"
                             % (label, expected))
    detectors = one_detector()
    catalog = catalog_of([sun])
    targets, sequences = build_targets(scene, detectors, catalog, coarse_records, registry)
    double = [target for target in targets if len(target.sequence) == 2]
    expected_sequence = tuple(registry.group_of_triangle[triangle] for triangle in expected)
    # Probe rays may cross further triangle pairs; their targets are built too
    # and must be rejected below.
    if expected_sequence not in [target.sequence for target in double]:
        raise AssertionError("%s: no target for the exact triangle pair %r"
                             % (label, expected_sequence))
    records, _ = trace_targets_cpu(scene, double, detectors, TraceOptions(3, 0.0))
    paths, _ = targeted_unique_paths(records, double, catalog, registry)
    found = {tuple(path.record.hit_triangles) for path in paths}
    if found != set(reference):
        raise AssertionError("%s: the solver accepts the triangle pairs %r, the reference %r"
                             % (label, sorted(found), sorted(reference)))
    angles = []
    for path in paths:
        if path.hit_faces != ((0, 0), (1, 0)):
            raise AssertionError("%s: unexpected hit faces: %r" % (label, path.hit_faces))
        angles.append(check_specular_chain(scene, path, sun, label))
    NOTES["two_bounce"][label] = {
        "triangle_pair": list(expected), "edge_clearance": reference[expected],
        "probe_pairs": sorted(list(pair) for pair in discovered),
        "targets": len(double), "accepted": len(paths),
        "max_angle_error_deg": max(angles)}


@test
def test_two_bounce_path_through_warped_mirrors():
    # Four warped variants of the two-mirror case in test_targeting.py. In
    # each one exactly one triangle pair carries an exact path to the sun, and
    # the solver must accept that pair and no other, with analytic accuracy.
    NOTES["two_bounce"] = {}
    for label, first_tilted, second_tilted in (
            ("flat_flat", False, False), ("flat_tilted", False, True),
            ("tilted_flat", True, False), ("tilted_tilted", True, True)):
        check_two_bounce(label, first_tilted, second_tilted)


@test
def test_engine_receives_triangle_ids_and_reports_original_faces():
    scene = scene_of([warped_wall(5.0e-2, n=2, half=4.0)])
    if len(pack_scene(scene)["triangle_faces"]) != 4 * scene.triangle_count:
        raise AssertionError("triangle_faces is not one u32 per triangle")
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    sampler = HemisphereSampler(one_detector((0.0, 0.0, 0.0), (0, 1, 0)), 64, seed=5)
    records, _ = trace_native(native, scene, sampler,
                              TraceOptions(max_bounces=3, min_throughput=0.0),
                              compact_valid=False)
    hits = [record for record in records if record.hit_faces]
    if not hits:
        raise AssertionError("No coarse sample hit the warped wall")
    for record in hits:
        if len(record.hit_triangles) != len(record.hit_faces):
            raise AssertionError("GPU records must carry one triangle id per hit")
        for triangle, face in zip(record.hit_triangles, record.hit_faces):
            if scene.source_faces[triangle] != face:
                raise AssertionError("Triangle %d does not belong to reported face %r"
                                     % (triangle, face))


def corner_key(point):
    return (round(point.X, 9), round(point.Y, 9), round(point.Z, 9))


def triangle_set(mesh):
    """The triangles of a triangulated mesh as sorted corner coordinates."""
    return sorted(tuple(sorted(corner_key(mesh.Vertices[index])
                               for index in (face.A, face.B, face.C)))
                  for face in mesh.Faces)


def quad_mesh(corners):
    mesh = rg.Mesh()
    for corner in corners:
        mesh.Vertices.Add(rg.Point3d(*corner))
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def rhino_triangles(mesh):
    """What a user gets by triangulating the mesh in Rhino."""
    hand = mesh.Duplicate()
    if not hand.Faces.ConvertQuadsToTriangles() or hand.Faces.Count != 2 * mesh.Faces.Count:
        raise AssertionError("ConvertQuadsToTriangles() did not split every quad")
    return hand


@test
def test_quads_are_split_like_rhino_does():
    # The solver reflects on the triangles of a scene, so a warped quad is
    # only defined once it is split. The split must be the one Rhino makes
    # when a user triangulates the mesh by hand, or the same mesh would give
    # different paths depending on who triangulated it. Rhino cuts the
    # shorter diagonal and keeps A-C when both are equally long.
    rng = random.Random(20261125)
    kept = cut = near = near_differing = 0

    def squared(first, second):
        # Mesh vertices are Point3f; do not use its single-precision helpers.
        return ((first.X - second.X) ** 2 + (first.Y - second.Y) ** 2 +
                (first.Z - second.Z) ** 2)

    for trial in range(600):
        width, height = rng.uniform(0.2, 5.0), rng.uniform(0.2, 5.0)
        warp = rng.choice([0.0, 1.0e-5, 1.0e-3, 1.0e-2, 0.2, 1.0])
        mesh = rg.Mesh()
        for x, z in ((0.0, 0.0), (width, 0.0), (width, height), (0.0, height)):
            mesh.Vertices.Add(rg.Point3d(x, warp * rng.uniform(-1.0, 1.0), z))
        mesh.Faces.AddFace(0, 1, 2, 3)
        scene = scene_of([mesh])
        if scene.triangle_count != 2:
            raise AssertionError("A quad must become exactly two triangles, got %d"
                                 % scene.triangle_count)
        if scene.source_faces != [(0, 0), (0, 0)]:
            raise AssertionError("Both triangles of a quad must belong to its face")
        vertices = mesh.Vertices
        across = squared(vertices[0], vertices[2])
        between = squared(vertices[1], vertices[3])
        same = triangle_set(scene.mesh) == triangle_set(rhino_triangles(mesh))
        if abs(across - between) <= 2.5e-7 * max(across, between):
            # Vertices are stored in single precision (about 6e-8 relative),
            # so diagonals this close are equal for any practical purpose
            # and the comparison cannot tell them apart reliably.
            near += 1
            if not same:
                near_differing += 1
        elif not same:
            raise AssertionError("quad %d is split differently from Rhino" % trial)
        if across < between:
            kept += 1
        else:
            cut += 1
    if not (kept and cut):
        raise AssertionError("The random quads must exercise both diagonals")
    ties = 0
    for corners in (((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 0.0, 1.0), (0.0, 0.0, 1.0)),
                    ((0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (2.0, 0.0, 4.0), (0.0, 0.0, 4.0)),
                    ((0.0, 1.0, 0.0), (1.0, 0.0, 0.0), (2.0, 1.0, 0.0), (1.0, 0.0, 2.0))):
        mesh = quad_mesh(corners)
        scene = scene_of([mesh])
        if scene.triangle_count != 2:
            raise AssertionError("A quad with equal diagonals must become two triangles")
        if triangle_set(scene.mesh) != triangle_set(rhino_triangles(mesh)):
            raise AssertionError("A quad with equal diagonals is split differently from Rhino")
        corner_ids = [corner_key(point) for point in mesh.Vertices]
        for face in scene.mesh.Faces:
            used = sorted(corner_ids.index(corner_key(scene.mesh.Vertices[index]))
                          for index in (face.A, face.B, face.C))
            if used not in ([0, 1, 2], [0, 2, 3]):
                raise AssertionError("An exact tie must keep the A-C diagonal: %r" % used)
        ties += 1
    NOTES["quad_split"] = {
        "random_quads": 600, "cut_bd": cut, "kept_ac": kept,
        "near_ties_within_vertex_precision": near,
        "near_ties_split_differently_from_rhino": near_differing,
        "exact_ties": ties}


def triangle_edge(first, second):
    """The segment two triangles share, or None when they share no edge."""
    shared = []
    for corner in first:
        for other in second:
            if corner.DistanceTo(other) <= 1.0e-9:
                shared.append(corner)
                break
    return rg.Line(shared[0], shared[1]) if len(shared) == 2 else None


def compare_gpu_with_cpu(scene, registry, detectors, catalog, options, label,
                         allow_edge_ties):
    """Record by record, the GPU must trace every target exactly like the CPU.

    The one exception is an exact hit on the edge two triangles share: either
    triangle may then be reported. Such a record counts as a tie when the CPU
    hit point lies on that shared edge and the status and hit count agree;
    `allow_edge_ties` decides whether ties are tolerated at all.
    """
    engine = load_engine(r"D:\Flare\dist")
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    cpu_records, _ = trace_targets_cpu(scene, targets, detectors, options)
    native = create_native_scene(engine, scene)
    if len(pack_triangle_groups(registry, scene)) != 4 * scene.triangle_count:
        raise AssertionError("The triangle-group table is not one u32 per triangle")
    gpu_records, _ = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False)
    if len(gpu_records) != len(cpu_records) or len(gpu_records) != len(targets):
        raise AssertionError("%s: GPU returned %d records for %d targets"
                             % (label, len(gpu_records), len(targets)))
    corners = triangle_corners(scene.mesh)
    ties = {"records": 0, "instants": set()}
    for target, cpu, gpu in zip(targets, cpu_records, gpu_records):
        where = "%s: target %d" % (label, cpu.sample.ray_id)
        if gpu.sample.ray_id != cpu.sample.ray_id:
            raise AssertionError("%s: target order changed" % where)
        if cpu.status != gpu.status or len(cpu.hit_triangles) != len(gpu.hit_triangles):
            raise AssertionError("%s: CPU %s/%r, GPU %s/%r" % (
                where, cpu.status, cpu.hit_faces, gpu.status, gpu.hit_faces))
        if cpu.hit_triangles != gpu.hit_triangles:
            edge = triangle_edge(corners[cpu.hit_triangles[0]],
                                 corners[gpu.hit_triangles[0]])
            point = rg.Point3d(*cpu.points[1])
            on_edge = (edge is not None and
                       edge.ClosestPoint(point, True).DistanceTo(point) <= 1.0e-7)
            if not (allow_edge_ties and on_edge):
                raise AssertionError("%s: CPU hit %r, GPU hit %r%s" % (
                    where, cpu.hit_faces, gpu.hit_faces,
                    "" if on_edge else " away from a shared edge"))
            # Each side reflected off its own triangle, so direction and
            # throughput are not comparable on a tie.
            ties["records"] += 1
            ties["instants"].add(target.time_index)
            continue
        if abs(cpu.throughput - gpu.throughput) > 2.0e-6:
            raise AssertionError("%s: throughput differs" % where)
        if cpu.escape_direction is None or gpu.escape_direction is None:
            if (cpu.escape_direction is None) != (gpu.escape_direction is None):
                raise AssertionError("%s: escape availability differs" % where)
        elif max(abs(cpu.escape_direction[index] - gpu.escape_direction[index])
                 for index in range(3)) > 3.0e-5:
            raise AssertionError("%s: escape direction differs" % where)

    # Device-side acceptance must equal the Python decision on the same records.
    accepted, summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False,
        accept_sequences=True, registry=registry)
    _, reduction = targeted_unique_paths(gpu_records, targets, catalog, registry)
    if summary["acceptance_accepted"] != reduction["accepted"]:
        raise AssertionError("%s: device accepted %d, Python %d" % (
            label, summary["acceptance_accepted"], reduction["accepted"]))
    if summary["acceptance_sequence_rejected"] != reduction["rejected_sequence"]:
        raise AssertionError("%s: device rejected %d by sequence, Python %d" % (
            label, summary["acceptance_sequence_rejected"],
            reduction["rejected_sequence"]))
    expected_ids = set()
    for target, record in zip(targets, gpu_records):
        if record.valid_escape and record.hit_faces and \
                _hit_sequence(record, registry) == target.sequence:
            expected_ids.add(target.ray_id)
    if {record.sample.ray_id for record in accepted} != expected_ids:
        raise AssertionError("%s: the device kept different records" % label)
    gpu_paths, _ = targeted_unique_paths(accepted, targets, catalog, registry)
    cpu_paths, _ = targeted_unique_paths(cpu_records, targets, catalog, registry)
    return targets, gpu_paths, cpu_paths, ties


@test
def test_gpu_matches_cpu_path_by_path_on_warped_quads():
    # The detector sits off the wall's lines of symmetry. A specular point on
    # a triangle edge is a tie that either tracer may resolve its own way, so
    # the exact comparison keeps away from them (the tie test below covers
    # them). batch_rays=97 splits every wall into several batches, so the
    # device-side acceptance is checked beyond the first batch as well.
    detectors = one_detector((0.37, 0.0, 0.11))
    catalog = catalog_of(sun_directions())
    options = TraceOptions(max_bounces=3, min_throughput=0.0, batch_rays=97)
    compared = 0
    for k in (1.0e-4, 2.0e-3, 5.0e-2):
        scene = scene_of([warped_wall(k)])
        registry = PlaneRegistry(scene)
        targets, gpu_paths, cpu_paths, ties = compare_gpu_with_cpu(
            scene, registry, detectors, catalog, options, "k=%g" % k,
            allow_edge_ties=False)
        if sorted(path.key for path in gpu_paths) != sorted(path.key for path in cpu_paths):
            raise AssertionError("k=%g: final paths differ between GPU and CPU" % k)
        compared += len(targets)
    NOTES["gpu_cpu_compared_targets"] = compared


@test
def test_exact_hit_on_a_triangle_edge_is_a_tie_between_both_sides():
    # Detector and sun on the wall's line x = 0, where two columns of quads
    # meet: for the yaw-0 sun directions the specular point lies exactly on
    # the edge two triangles share. Either triangle may be reported, and a
    # target only counts when its own ray hits its own triangle, so at such
    # an instant a tracer may find the reflection once, twice or not at all.
    # This test pins down what must hold (differences only on shared edges,
    # and only at the instants of the ties) and records what does not.
    detectors = one_detector()
    catalog = catalog_of(sun_directions())
    options = TraceOptions(max_bounces=3, min_throughput=0.0, batch_rays=97)
    ties_by_wall = {}
    for k in (2.0e-3, 5.0e-2):
        scene = scene_of([warped_wall(k)])
        registry = PlaneRegistry(scene)
        targets, gpu_paths, cpu_paths, ties = compare_gpu_with_cpu(
            scene, registry, detectors, catalog, options, "k=%g" % k,
            allow_edge_ties=True)
        if not ties["records"]:
            raise AssertionError("k=%g: no edge tie occurred, so the test proves nothing" % k)
        if not ties["instants"] <= {6, 7, 8}:  # the yaw-0 sun directions
            raise AssertionError("k=%g: ties away from the yaw-0 sun directions: %r"
                                 % (k, sorted(ties["instants"])))
        # Away from the tied instants both tracers must agree completely.
        def settled(paths):
            return [path.key for path in paths if path.key[1] not in ties["instants"]]

        if sorted(settled(cpu_paths)) != sorted(settled(gpu_paths)):
            raise AssertionError("k=%g: paths differ away from the tied instants" % k)
        cpu_instants = {path.key[1] for path in cpu_paths}
        gpu_instants = {path.key[1] for path in gpu_paths}
        ties_by_wall["%g" % k] = {
            "targets": len(targets), "tied_records": ties["records"],
            "tied_instants": sorted(ties["instants"]),
            "cpu_paths": len(cpu_paths), "gpu_paths": len(gpu_paths),
            "instants_found_by_cpu_only": sorted(cpu_instants - gpu_instants),
            "instants_found_by_gpu_only": sorted(gpu_instants - cpu_instants),
            "instants_found_by_neither": sorted(
                set(ties["instants"]) - cpu_instants - gpu_instants)}
    NOTES["edge_ties"] = ties_by_wall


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
    output = os.path.join(HERE, "triangle_groups_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({"tests": records, "notes": NOTES},
                                indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d triangle-group tests passed" % len(records))
    print(output)


main()
