"""Bounded preview geometry for valid, already-deduplicated paths only."""

from __future__ import print_function

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .contracts import TraceOptions
    from .cpu import RhinoCpuBackend
except (ImportError, ValueError):
    from contracts import TraceOptions
    from cpu import RhinoCpuBackend
# GH_IMPORTS_END


def preview_selection(paths, limit):
    limit = int(limit)
    if limit < 0:
        raise ValueError("preview_limit must be non-negative")
    ordered = sorted(paths, key=lambda path: (
        -path.illuminance,
        path.detector_index,
        path.sun_sample_index,
        path.hit_faces,
        path.representative_ray_id,
    ))
    return set(path.key for path in ordered[:limit])


def polyline_for_path(path, scene, sampler, options=None, tail_length=1.0):
    if tail_length < 0.0:
        raise ValueError("tail_length must be non-negative")
    record = path.record
    if record.points is None:
        if getattr(path, "targeted", False):
            # Targeted paths carry their own analytic origin/direction in the
            # record sample; their ray_id is a target order id, never a
            # sampler ray id, so the sampler must not be consulted.
            sample = record.sample
        else:
            ray_id = int(path.representative_ray_id)
            if not 0 <= ray_id < sampler.total_ray_count:
                raise ValueError(
                    "Sampled preview ray id %d is outside the sampler range of %d rays" %
                    (ray_id, sampler.total_ray_count))
            sample = sampler.sample_from_ray_id(ray_id)
        result = RhinoCpuBackend().reconstruct(
            scene, sample, options or TraceOptions())
        points = [(float(point.X), float(point.Y), float(point.Z))
                  for point in result.points]
    else:
        points = list(record.points)
    if record.escape_direction is not None and tail_length > 0.0:
        last = points[-1]
        direction = record.escape_direction
        points.append((
            last[0] + direction[0] * tail_length,
            last[1] + direction[1] * tail_length,
            last[2] + direction[2] * tail_length,
        ))
    if len(points) < 2:
        return None
    return rg.Polyline([rg.Point3d(*point) for point in points])


def build_previews(paths, limit, scene, sampler, options=None, tail_length=1.0):
    selected = preview_selection(paths, limit)
    previews = {}
    for path in paths:
        if path.key not in selected:
            continue
        polyline = polyline_for_path(
            path, scene, sampler, options, tail_length)
        if polyline is not None:
            previews[path.key] = polyline
    return previews
