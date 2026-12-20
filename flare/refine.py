"""Inverse-specular refinement of discovered planar reflection paths."""

from __future__ import print_function

import math
import time

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .contracts import PathRecord, RaySample
    from .core import BackwardRayTracer, SunMatch, _dot
except (ImportError, ValueError):
    from contracts import PathRecord, RaySample
    from core import BackwardRayTracer, SunMatch, _dot
# GH_IMPORTS_END


def _face_normals(scene):
    """Original-face normals; reject non-planar quads instead of approximating."""
    normals = {}
    for triangle_index, face in enumerate(scene.source_faces):
        normal = scene.triangle_normal(triangle_index)
        if face in normals:
            if abs(_dot(normals[face], normal)) < 1.0 - 1.0e-8:
                normals[face] = None
        else:
            normals[face] = normal
    return normals


def refine_path(path, scene, options, face_normals=None, detectors=None):
    """Return (success, angle_error, discovery_angle_error)."""
    face_normals = face_normals or _face_normals(scene)
    if not path.hit_faces:
        return False, path.angle_error, path.angle_error
    normals = [face_normals.get(face) for face in path.hit_faces]
    if any(normal is None for normal in normals):
        return False, path.angle_error, path.angle_error

    direction = rg.Vector3d(path.match.sample.direction)
    for normal in reversed(normals):
        direction = direction - 2.0 * _dot(direction, normal) * normal
    if not direction.Unitize():
        return False, path.angle_error, path.angle_error
    origin = rg.Point3d(*path.record.sample.origin)
    tracer = BackwardRayTracer(scene, options.max_bounces, options.min_throughput)
    result = tracer.trace(origin, direction)
    if result.status != "escaped" or result.hit_faces != list(path.hit_faces):
        return False, path.angle_error, path.angle_error
    if result.throughput <= 0.0:
        return False, path.angle_error, path.angle_error

    escape = rg.Vector3d(result.escape_direction)
    escape.Unitize()
    sun = path.match.sample.direction
    angle_error = math.degrees(math.acos(max(-1.0, min(1.0, _dot(escape, sun)))))
    sample = path.record.sample
    axis_cosine = sample.axis_cosine
    if detectors is not None:
        axis = detectors[sample.detector_index].axis
        axis_cosine = _dot(direction, rg.Vector3d(*axis))
    corrected = RaySample(
        sample.ray_id, sample.detector_index, sample.sample_index,
        sample.origin, (direction.X, direction.Y, direction.Z),
        sample.solid_angle_weight, sample.pdf, axis_cosine, sample.detector_id)
    record = PathRecord.from_ray_result(corrected, result)
    discovery_ray = path.representative_ray_id
    discovery_error = path.angle_error
    path.record = record
    path.match = SunMatch(
        path.sun_sample_index, path.match.sample, angle_error, record.throughput)
    path.refined = True
    path.discovery_ray_id = discovery_ray
    path.discovery_angle_error = discovery_error
    return True, angle_error, discovery_error


def refine_paths(paths, scene, options, selected_keys=None, cancel=None,
                 detectors=None):
    started = time.perf_counter()
    face_normals = _face_normals(scene)
    refined = 0
    failed = 0
    max_error = 0.0
    for path in paths:
        BackwardRayTracer._check_cancel(cancel)
        if selected_keys is not None and path.key not in selected_keys:
            continue
        if getattr(path, "refined", False):
            refined += 1
            max_error = max(max_error, path.angle_error)
            continue
        success, error, _ = refine_path(
            path, scene, options, face_normals, detectors)
        if success:
            refined += 1
            max_error = max(max_error, error)
        else:
            failed += 1
    return {
        "selected": len(paths) if selected_keys is None else len(selected_keys),
        "refined": refined,
        "failed": failed,
        "max_refined_angle_error": max_error,
        "refinement_seconds": time.perf_counter() - started,
    }
