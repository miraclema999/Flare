"""CPU solar matching and deterministic physical-path reduction."""

from __future__ import print_function

import time

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .core import BackwardRayTracer, SunMatch, SunMatcher
except (ImportError, ValueError):
    from core import BackwardRayTracer, SunMatch, SunMatcher
# GH_IMPORTS_END


class UniquePath(object):
    """One detector/time/source-face sequence, represented by its best sample."""

    def __init__(self, key, record, match):
        self.key = key
        self.detector_id = key[0]
        self.detector_index = record.sample.detector_index
        self.sun_sample_index = key[1]
        self.hit_faces = key[2]
        self.record = record
        self.match = match
        self.support_count = 1

    @property
    def representative_ray_id(self):
        return self.record.sample.ray_id

    @property
    def angle_error(self):
        return self.match.angle_error

    @property
    def path_gain(self):
        return self.match.path_gain

    @property
    def illuminance(self):
        return self.match.illuminance

    def add(self, record, match):
        self.support_count += 1
        current_rank = (self.match.angle_error, self.representative_ray_id)
        candidate_rank = (match.angle_error, record.sample.ray_id)
        if candidate_rank < current_rank:
            self.record = record
            self.match = match


def reduce_paths(records, catalog, angle_tolerance=1.0, matcher=None,
                 cancel=None):
    """Match escaped paths and deduplicate without multiplying by sample count."""
    started = time.perf_counter()
    matcher = matcher or SunMatcher(catalog, angle_tolerance)
    grouped = {}
    escaped = 0
    raw_matches = 0
    status_counts = {}
    direction_cache = {}
    rtree_calls = 0
    for index, record in enumerate(records):
        BackwardRayTracer._check_cancel(cancel)
        status_counts[record.status] = status_counts.get(record.status, 0) + 1
        if not record.valid_escape:
            continue
        escaped += 1
        direction = rg.Vector3d(*record.escape_direction)
        direction.Unitize()
        direction_key = (direction.X, direction.Y, direction.Z)
        templates = direction_cache.get(direction_key)
        if templates is None:
            templates = tuple(
                (match.sample_index, match.angle_error)
                for match in matcher.match(direction, 1.0))
            direction_cache[direction_key] = templates
            rtree_calls += 1
        matches = [
            SunMatch(sample_index, catalog[sample_index], angle_error,
                     record.throughput)
            for sample_index, angle_error in templates]
        raw_matches += len(matches)
        detector_id = record.sample.detector_id
        for match in matches:
            key = (detector_id, match.sample_index, record.hit_faces)
            existing = grouped.get(key)
            if existing is None:
                grouped[key] = UniquePath(key, record, match)
            else:
                existing.add(record, match)
    paths = list(grouped.values())
    paths.sort(key=lambda path: (
        path.detector_index, path.sun_sample_index, path.hit_faces))
    summary = {
        "rays": len(records),
        "escaped_rays": escaped,
        "raw_matches": raw_matches,
        "unique_paths": len(paths),
        "duplicate_matches": raw_matches - len(paths),
        "status_counts": status_counts,
        "rtree_calls": rtree_calls,
        "unique_escape_directions": len(direction_cache),
        "direction_cache_hits": escaped - rtree_calls,
        "matching_seconds": time.perf_counter() - started,
    }
    return paths, summary
