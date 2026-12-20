"""Analytic target-path generation and solar-disk validation for planar mirrors.

A mesh is handled triangle by triangle: each triangle is an exact planar
reflector, so planar and warped faces alike can produce target paths while
results keep reporting the original face ids.
"""

from __future__ import print_function

import math
import time

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .contracts import PathRecord, RaySample, TraceOptions
    from .core import AnalysisCancelled, BackwardRayTracer, SunMatch
    from .reduction import UniquePath
except (ImportError, ValueError):
    from contracts import PathRecord, RaySample, TraceOptions
    from core import AnalysisCancelled, BackwardRayTracer, SunMatch
    from reduction import UniquePath
# GH_IMPORTS_END


class TargetRay(object):
    def __init__(self, ray_id, detector_index, detector_id, time_index,
                 origin, direction, sequence):
        self.ray_id = int(ray_id)
        self.detector_index = int(detector_index)
        self.detector_id = detector_id
        self.time_index = int(time_index)
        self.origin = origin
        self.direction = direction
        self.sequence = tuple(sequence)


class PlaneGroup(object):
    def __init__(self, identifier, normal, point, offset):
        self.id = identifier
        self.normal = normal
        self.point = point
        self.offset = offset


# Groups are bucketed by normal direction. Within the normal tolerance two
# unit normals differ by less than 1.5e-3 per component, so a cell ten times
# wider guarantees that every candidate lies in the 27 cells around the
# triangle's own cell (or the mirrored cell for the opposite winding).
_NORMAL_CELL = 1.0e-2


def _normal_cell(normal):
    return tuple(int(math.floor(component / _NORMAL_CELL)) for component in normal)


class PlaneRegistry(object):
    """Group coplanar triangles so one plane/time needs one inverse solve.

    Every triangle is planar and belongs to exactly one group. A triangle
    joins a group when its normal is parallel to the group normal, either
    winding, and the signed plane offsets agree once the triangle normal has
    been turned to the group normal's direction. The sign is kept: for a -Y
    normal the planes y=+1 and y=-1 have offsets -1 and +1.

    Working per triangle is what makes warped quads usable as reflectors: the
    two triangles of a non-planar quad simply lie in two groups, each an exact
    plane. A planar quad keeps one group for both triangles, as before.
    `group_of_face` still reports None for a face whose triangles disagree.
    """

    def __init__(self, scene, normal_tolerance=1.0e-6, offset_tolerance=1.0e-6):
        if not 0.0 <= normal_tolerance < 1.0:
            raise ValueError("normal_tolerance must be within [0, 1)")
        if not math.isfinite(offset_tolerance) or offset_tolerance < 0.0:
            raise ValueError("offset_tolerance must be a finite non-negative number")
        if normal_tolerance >= 0.5 * _NORMAL_CELL ** 2:
            raise ValueError("normal_tolerance is too large for the group index")
        self.normal_tolerance = float(normal_tolerance)
        self.offset_tolerance = float(offset_tolerance)
        self.groups = []
        self.group_of_triangle = []
        self.group_of_face = {}
        self._cells = {}
        for triangle_index, face in enumerate(scene.source_faces):
            normal = scene.triangle_normal(triangle_index)
            mesh_face = scene.mesh.Faces[triangle_index]
            point = scene.mesh.Vertices[mesh_face.A]
            normal = (normal.X, normal.Y, normal.Z)
            offset = _target_dot(normal, (point.X, point.Y, point.Z))
            group_id = self._find_group(normal, offset)
            if group_id is None:
                group_id = len(self.groups)
                self.groups.append(PlaneGroup(
                    group_id, normal, (point.X, point.Y, point.Z), offset))
                self._cells.setdefault(_normal_cell(normal), []).append(group_id)
            self.group_of_triangle.append(group_id)
            if face not in self.group_of_face:
                self.group_of_face[face] = group_id
            elif self.group_of_face[face] != group_id:
                # The face's triangles lie in different planes: not planar.
                # None never equals a group id, so the face stays unassigned.
                self.group_of_face[face] = None

    def _find_group(self, normal, offset):
        """The lowest-numbered group on the triangle's plane, or None."""
        matched = None
        for cell in self._nearby_cells(normal):
            for identifier in self._cells.get(cell, ()):
                if matched is not None and identifier >= matched:
                    continue
                candidate = self.groups[identifier]
                alignment = _target_dot(normal, candidate.normal)
                if abs(alignment) < 1.0 - self.normal_tolerance:
                    continue
                aligned = offset if alignment >= 0.0 else -offset
                if abs(aligned - candidate.offset) <= max(
                        self.offset_tolerance, self.offset_tolerance * abs(aligned)):
                    matched = identifier
        return matched

    @staticmethod
    def _nearby_cells(normal):
        for sign in (1.0, -1.0):
            base = _normal_cell(tuple(sign * component for component in normal))
            for dx in (-1, 0, 1):
                for dy in (-1, 0, 1):
                    for dz in (-1, 0, 1):
                        yield (base[0] + dx, base[1] + dy, base[2] + dz)

    @property
    def planar_face_count(self):
        return sum(1 for group in self.group_of_face.values() if group is not None)

    @property
    def warped_face_count(self):
        return len(self.group_of_face) - self.planar_face_count

    def sequence_key(self, faces):
        """Plane groups of hit faces; None unless every face is planar."""
        sequence = []
        for face in faces:
            group = self.group_of_face.get(face)
            if group is None:
                return None
            sequence.append(group)
        return tuple(sequence)

    def triangle_sequence_key(self, triangles):
        """Plane groups of a hit sequence given as triangle indices."""
        return tuple(self.group_of_triangle[triangle] for triangle in triangles)


def _target_dot(first, second):
    return first[0] * second[0] + first[1] * second[1] + first[2] * second[2]


def _unit_target(value):
    length = math.sqrt(_target_dot(value, value))
    if length <= 1.0e-15:
        return None
    return tuple(component / length for component in value)


def inverse_specular_direction(sun_direction, normals):
    direction = tuple(float(value) for value in sun_direction)
    for normal in reversed(normals):
        projection = 2.0 * _target_dot(direction, normal)
        direction = tuple(direction[index] - projection * normal[index]
                          for index in range(3))
    return _unit_target(direction)


def _hit_sequence(record, registry):
    """Plane-group sequence of a traced record.

    Triangle indices are exact for any face, warped or not. A record that
    only carries face ids falls back to the face-level key, which is None
    unless every hit face is planar.
    """
    hit_faces = record.hit_faces
    triangles = getattr(record, "hit_triangles", ())
    if hit_faces and len(triangles) == len(hit_faces):
        return registry.triangle_sequence_key(triangles)
    return registry.sequence_key(hit_faces)


def coarse_multi_sequences(records, registry):
    sequences = set()
    for record in records:
        if not record.valid_escape or len(record.hit_faces) < 2:
            continue
        sequence = _hit_sequence(record, registry)
        if sequence is not None:
            sequences.add(sequence)
    return sequences


def build_targets(scene, detectors, catalog, records, registry, max_targets=None,
                  sequences=None):
    """Build analytic target rays; max_targets bounds the materialized list.

    `sequences` overrides the coarse-record discovery so a detail query can
    reuse the exact sequence list of the solve without re-running it.
    """
    if max_targets is not None:
        max_targets = int(max_targets)
        if max_targets < 1:
            raise ValueError("max_targets must be positive when given")
    if sequences is None:
        sequences = set(_sequences_for(records, registry))
    else:
        sequences = set(tuple(value) for value in sequences)
    directions = {}
    for sequence in sequences:
        normals = [registry.groups[group_id].normal for group_id in sequence]
        directions[sequence] = [
            inverse_specular_direction(sample.direction, normals)
            for sample in catalog]

    targets = []
    for detector_index, detector in enumerate(detectors):
        origin = detector.position
        axis = detector.axis
        for sequence in sorted(sequences, key=lambda value: (len(value), value)):
            first_group = registry.groups[sequence[0]]
            for time_index, direction in enumerate(directions[sequence]):
                if direction is None or _target_dot(direction, axis) < 0.0:
                    continue
                denominator = _target_dot(direction, first_group.normal)
                if abs(denominator) <= 1.0e-12:
                    continue
                relative = tuple(first_group.point[index] - origin[index]
                                 for index in range(3))
                distance = _target_dot(relative, first_group.normal) / denominator
                if distance <= 0.0:
                    continue
                targets.append(TargetRay(
                    len(targets), detector_index, detector.detector_id,
                    time_index, origin, direction, sequence))
                if max_targets is not None and len(targets) > max_targets:
                    raise ValueError(
                        "Target count exceeds max_targets=%d; reduce detection "
                        "points, plane groups or solar instants" % max_targets)
    return targets, sequences


def _sample_for_target(target, detectors):
    detector = detectors[target.detector_index]
    axis_cosine = _target_dot(target.direction, detector.axis)
    return RaySample(
        target.ray_id, target.detector_index, target.time_index,
        target.origin, target.direction, 0.0, 0.0,
        axis_cosine, target.detector_id)


def trace_targets_cpu(scene, targets, detectors, options, cancel=None):
    tracer = BackwardRayTracer(scene, options.max_bounces, options.min_throughput)
    records = []
    started = time.perf_counter()
    for target in targets:
        BackwardRayTracer._check_cancel(cancel)
        result = tracer.trace(
            rg.Point3d(*target.origin), rg.Vector3d(*target.direction), cancel)
        records.append(PathRecord.from_ray_result(
            _sample_for_target(target, detectors), result))
    status_counts = {}
    for record in records:
        status_counts[record.status] = status_counts.get(record.status, 0) + 1
    return records, {
        "backend": "cpu-targeted",
        "targets": len(targets),
        "target_seconds": time.perf_counter() - started,
        "status_counts": status_counts,
    }


def targeted_unique_paths(records, targets, catalog, registry,
                          solar_disk_degrees=0.266):
    by_ray_id = {target.ray_id: target for target in targets}
    grouped = {}
    rejected_sequence = 0
    rejected_angle = 0
    accepted = 0
    for record in records:
        target = by_ray_id.get(record.sample.ray_id)
        if target is None or not record.valid_escape or not record.hit_faces:
            continue
        actual_sequence = _hit_sequence(record, registry)
        if actual_sequence != target.sequence:
            rejected_sequence += 1
            continue
        escape = record.escape_direction
        sun = catalog[target.time_index].direction
        cosine = max(-1.0, min(1.0, _target_dot(escape, (sun.X, sun.Y, sun.Z))))
        angle_error = math.degrees(math.acos(cosine))
        if angle_error > solar_disk_degrees + 1.0e-5:
            rejected_angle += 1
            continue
        match = SunMatch(
            target.time_index, catalog[target.time_index], angle_error,
            record.throughput)
        # Two triangles of one warped quad are different paths, so the key
        # carries the triangle-group sequence next to the reported faces.
        key = (target.detector_id, target.time_index, record.hit_faces,
               actual_sequence)
        existing = grouped.get(key)
        if existing is None:
            path = UniquePath(key, record, match)
            path.targeted = True
            path.refined = True
            path.discovery_angle_error = angle_error
            grouped[key] = path
        else:
            existing.add(record, match)
        accepted += 1
    return list(grouped.values()), {
        "targets": len(targets),
        "accepted": accepted,
        "rejected_sequence": rejected_sequence,
        "rejected_angle": rejected_angle,
        "unique_paths": len(grouped),
        "max_angle_error": max((path.angle_error for path in grouped.values()),
                               default=0.0),
        "solar_disk_degrees": solar_disk_degrees,
    }


DEFAULT_TIME_BLOCK = 1024


def _sequences_for(records, registry):
    """Deterministic plane-sequence list shared by production and streaming.

    Every plane group is a single-reflection candidate because each group
    is built from triangles, which are always planar.
    """
    sequences = set((group_id,) for group_id in range(len(registry.groups)))
    sequences.update(coarse_multi_sequences(records, registry))
    return sorted(sequences, key=lambda value: (len(value), value))


def iter_target_blocks(detectors, catalog, records, registry, time_block=None,
                       max_targets=None):
    """Yield bounded target blocks as (targets, units_done, total_units).

    Work units are (detector, sequence, time-range) tiles, so progress and the
    max_targets cap stay meaningful even when a tile produces no target. The
    ray_id counter and the iteration order (detector, sequence, time) match
    build_targets exactly, so block ray ids equal full-build ray ids.
    """
    time_block = DEFAULT_TIME_BLOCK if time_block is None else int(time_block)
    if time_block < 1:
        raise ValueError("time_block must be positive")
    ordered = _sequences_for(records, registry)
    tiles_per_detector = -(-len(catalog) // time_block) if len(catalog) else 0
    total_units = len(detectors) * len(ordered) * tiles_per_detector
    counter = 0
    units_done = 0
    for detector_index, detector in enumerate(detectors):
        origin = detector.position
        axis = detector.axis
        for sequence in ordered:
            normals = [registry.groups[group_id].normal for group_id in sequence]
            first_group = registry.groups[sequence[0]]
            for start in range(0, len(catalog), time_block):
                block = []
                stop = min(start + time_block, len(catalog))
                for time_index in range(start, stop):
                    direction = inverse_specular_direction(
                        catalog[time_index].direction, normals)
                    if direction is None or _target_dot(direction, axis) < 0.0:
                        continue
                    denominator = _target_dot(direction, first_group.normal)
                    if abs(denominator) <= 1.0e-12:
                        continue
                    relative = tuple(first_group.point[index] - origin[index]
                                     for index in range(3))
                    distance = _target_dot(relative, first_group.normal) / denominator
                    if distance <= 0.0:
                        continue
                    block.append(TargetRay(
                        counter, detector_index, detector.detector_id,
                        time_index, origin, direction, sequence))
                    counter += 1
                    if max_targets is not None and counter > max_targets:
                        raise ValueError(
                            "Target count exceeds max_targets=%d; reduce detection "
                            "points, plane groups or solar instants" % max_targets)
                units_done += 1
                yield block, units_done, total_units




def stream_target_candidates(scene, detectors, catalog, records, registry,
                             options, time_block=None, trace_block=None,
                             cancel=None, progress=None, max_targets=None):
    """Stream targets block by block and keep only compact candidates.

    Returns (candidates, summary). candidates maps
    (detector_id, time_index, hit_faces) to sorted compact candidate tuples;
    summary carries block/timing bookkeeping and the sequence-rejection count.
    This is the cacheable stage: it never sees the solar-disk radius.
    """
    started = time.perf_counter()
    time_block = DEFAULT_TIME_BLOCK if time_block is None else int(time_block)
    if time_block < 1:
        raise ValueError("time_block must be positive")
    if max_targets is not None:
        max_targets = int(max_targets)
        if max_targets < 1:
            raise ValueError("max_targets must be positive when given")
    if trace_block is None:
        def trace_block(block):
            return trace_targets_cpu(scene, block, detectors, options, cancel)
    candidates = {}
    sequence_rejected = 0
    counts = {"targets": 0}
    timings = {"target_seconds": 0.0, "readback_seconds": 0.0,
               "decode_seconds": 0.0, "upload_seconds": 0.0,
               "acceleration_seconds": 0.0}
    status_counts = {}
    backend_name = None
    blocks_with_targets = 0
    # Measurement only: disjoint pieces of the target stage.
    measured = {"generate": 0.0, "overhead": 0.0, "pack": 0.0, "native": 0.0,
                "decode": 0.0, "collect": 0.0, "trace_other": 0.0}
    detail = {}
    native_calls = 0
    units_total = 0
    clock = time.perf_counter
    blocks = iter(iter_target_blocks(
        detectors, catalog, records, registry, time_block, max_targets))
    while True:
        mark = clock()
        try:
            block, units_done, units_total = next(blocks)
        except StopIteration:
            measured["generate"] += clock() - mark
            break
        measured["generate"] += clock() - mark
        mark = clock()
        BackwardRayTracer._check_cancel(cancel)
        if progress is not None and units_total:
            progress(units_done, units_total)
        measured["overhead"] += clock() - mark
        if not block:
            continue
        blocks_with_targets += 1
        mark = clock()
        block_records, block_summary = trace_block(block)
        trace_seconds = clock() - mark
        native_calls += 1
        split = block_summary.get("timing") if isinstance(block_summary, dict) else None
        if split:
            measured["pack"] += split.get("pack", 0.0)
            measured["native"] += split.get("native", 0.0)
            measured["decode"] += split.get("decode", 0.0)
            measured["trace_other"] += max(0.0, trace_seconds - (
                split.get("pack", 0.0) + split.get("native", 0.0) +
                split.get("decode", 0.0)))
        else:
            measured["trace_other"] += trace_seconds
        if isinstance(block_summary, dict):
            for key, value in (block_summary.get("rust") or {}).items():
                detail[key] = detail.get(key, 0) + value
            for key, value in (block_summary.get("timing_split") or {}).items():
                detail[key] = detail.get(key, 0) + value
            detail["batches"] = detail.get("batches", 0) + int(
                block_summary.get("batches", 0) or 0)
        mark = clock()
        block_candidates, block_rejected = collect_target_candidates(
            block_records, block, registry, catalog)
        backend_name = backend_name or block_summary.get("backend")
        counts["targets"] += len(block)
        native_rejected = block_summary.get("acceptance_sequence_rejected")
        sequence_rejected += block_rejected if native_rejected is None else native_rejected
        timings["target_seconds"] += block_summary.get(
            "native_seconds", block_summary.get("target_seconds", 0.0))
        for key in ("readback_seconds", "decode_seconds", "upload_seconds",
                    "acceleration_seconds"):
            timings[key] += block_summary.get(key, 0.0)
        if "native_seconds" in block_summary:
            timings["native_seconds"] = (timings.get("native_seconds", 0.0) +
                                         block_summary["native_seconds"])
        for name, value in block_summary.get("status_counts", {}).items():
            status_counts[name] = status_counts.get(name, 0) + value
        for key, entries in block_candidates.items():
            existing = candidates.get(key)
            if existing is None:
                candidates[key] = entries
            else:
                merged = existing + entries
                merged.sort(key=lambda entry: (entry[0], entry[1]))
                candidates[key] = merged
        measured["collect"] += clock() - mark
    summary = {
        "backend": backend_name or "cpu-targeted",
        "sequence_count": len(_sequences_for(records, registry)),
        "targets": counts["targets"],
        "sequence_rejected": sequence_rejected,
        "blocks": blocks_with_targets,
        "time_block": time_block,
        "status_counts": status_counts,
        "streaming_seconds": time.perf_counter() - started,
    }
    summary.update(timings)
    summary["timing"] = measured
    summary["timing_detail"] = detail
    summary["native_calls"] = native_calls
    summary["work_units"] = units_total
    return candidates, summary


def stream_targeted_paths(scene, detectors, catalog, records, registry, options,
                          solar_disk_degrees=0.266, time_block=None,
                          trace_block=None, cancel=None, progress=None,
                          max_targets=None):
    """Compose candidate streaming with candidate acceptance for one radius.

    Equivalent, event by event, to build_targets + trace +
    targeted_unique_paths on the same inputs.
    """
    candidates, summary = stream_target_candidates(
        scene, detectors, catalog, records, registry, options,
        time_block=time_block, trace_block=trace_block, cancel=cancel,
        progress=progress, max_targets=max_targets)
    paths, acceptance = acceptance_from_candidates(
        candidates, catalog, detectors, solar_disk_degrees)
    summary["rejected_sequence"] = summary.pop("sequence_rejected")
    summary.update(acceptance)
    return paths, summary


def stream_culled_candidates(scene, detectors, catalog, registry, sequences,
                             options, cull, trace_block, cancel=None, progress=None,
                             precomputed_seconds=0.0):
    """M2a path: cull first, then trace only the surviving candidates.

    `cull(sequences)` returns (detector_index, sequence_index, time_index,
    triangle_index, direction) tuples ordered by (detector, sequence, time).
    Each candidate becomes one target ray whose ray_id is its index in that
    order, so the relative order of surviving candidates equals the legacy
    generator order and representative selection stays identical, while the
    ids are the small candidate count instead of the full D x S x T space.
    """
    started = time.perf_counter()
    culled = list(cull(sequences))
    cull_seconds = time.perf_counter() - started
    targets = []
    for ray_id, (detector_index, sequence_index, time_index, _triangle, direction) in \
            enumerate(culled):
        detector = detectors[detector_index]
        targets.append(TargetRay(
            ray_id, detector_index, detector.detector_id, time_index,
            detector.position, direction, tuple(sequences[sequence_index])))
    candidates = {}
    measured = {"generate": cull_seconds + precomputed_seconds, "overhead": 0.0, "pack": 0.0,
                "native": 0.0, "decode": 0.0, "collect": 0.0, "trace_other": 0.0}
    detail = {}
    status_counts = {}
    sequence_rejected = 0
    native_calls = 0
    blocks = 0
    backend_name = None
    batch = max(1, int(options.batch_rays))
    for start in range(0, len(targets), batch):
        if cancel is not None and cancel():
            raise AnalysisCancelled()
        block = targets[start:start + batch]
        mark = time.perf_counter()
        records, summary = trace_block(block)
        trace_seconds = time.perf_counter() - mark
        native_calls += 1
        blocks += 1
        native_rejected = None
        split = summary.get("timing") if isinstance(summary, dict) else None
        if split:
            for name in ("pack", "native", "decode"):
                measured[name] += split.get(name, 0.0)
            pieces = sum(split.get(name, 0.0) for name in ("pack", "native", "decode"))
            measured["trace_other"] += max(0.0, trace_seconds - pieces)
        else:
            measured["trace_other"] += trace_seconds
        if isinstance(summary, dict):
            for key, value in (summary.get("rust") or {}).items():
                detail[key] = detail.get(key, 0.0) + value
            for key, value in (summary.get("timing_split") or {}).items():
                detail[key] = detail.get(key, 0.0) + value
            detail["batches"] = detail.get("batches", 0) + int(
                summary.get("batches", 0) or 0)
            backend_name = backend_name or summary.get("backend")
            native_rejected = summary.get("acceptance_sequence_rejected")
            if native_rejected is not None:
                sequence_rejected += native_rejected
            for name, value in summary.get("status_counts", {}).items():
                status_counts[name] = status_counts.get(name, 0) + value
        mark = time.perf_counter()
        block_candidates, block_rejected = collect_target_candidates(
            records, block, registry, catalog)
        if native_rejected is None:
            sequence_rejected += block_rejected
        for key, entries in block_candidates.items():
            existing = candidates.get(key)
            if existing is None:
                candidates[key] = entries
            else:
                existing.extend(entries)
                existing.sort(key=lambda entry: (entry[0], entry[1]))
        measured["collect"] += time.perf_counter() - mark
        if progress is not None:
            progress(min(len(targets), start + len(block)), len(targets))
    for entries in candidates.values():
        entries.sort(key=lambda entry: (entry[0], entry[1]))
    summary = {
        "backend": backend_name or "cpu-targeted",
        "sequence_count": len(sequences),
        "targets": len(targets),
        "sequence_rejected": sequence_rejected,
        "blocks": blocks,
        "time_block": batch,
        "status_counts": status_counts,
        "native_calls": native_calls,
        "work_units": len(culled),
        "timing": measured,
        "timing_detail": detail,
        "streaming_seconds": time.perf_counter() - started,
        "target_seconds": sum(measured.values()),
        "culled_candidates": len(culled),
    }
    return candidates, summary


def collect_target_candidates(records, targets, registry, catalog):
    """Group sequence-valid escaped records into compact, disk-free candidates.

    Each key (detector_id, time_index, hit_faces, sequence) maps to a list of
    (angle_error, ray_id, throughput, dx, dy, dz, ex, ey, ez,
    visible_distance) tuples, where (dx, dy, dz) is the target's initial
    direction and (ex, ey, ez) the escape direction. The sequence holds the
    plane groups of the hit triangles, so two triangles of one warped quad
    stay distinct paths. Entries are
    sorted by (angle_error, ray_id). The solar-disk test is deliberately not
    applied, so a cached candidate set can be re-accepted for any disk radius
    without re-tracing. Returns (candidates, sequence_rejected).
    """
    by_ray_id = {target.ray_id: target for target in targets}
    candidates = {}
    sequence_rejected = 0
    for record in records:
        target = by_ray_id.get(record.sample.ray_id)
        if target is None or not record.valid_escape or not record.hit_faces:
            continue
        actual_sequence = _hit_sequence(record, registry)
        if actual_sequence != target.sequence:
            sequence_rejected += 1
            continue
        escape = record.escape_direction
        sun = catalog[target.time_index].direction
        cosine = max(-1.0, min(1.0, _target_dot(escape, (sun.X, sun.Y, sun.Z))))
        angle = math.degrees(math.acos(cosine))
        entry = (angle, record.sample.ray_id, record.throughput,
                 target.direction[0], target.direction[1], target.direction[2],
                 escape[0], escape[1], escape[2], record.visible_distance)
        entries = candidates.setdefault(
            (target.detector_id, target.time_index, record.hit_faces,
             actual_sequence), [])
        entries.append(entry)
    for entries in candidates.values():
        entries.sort(key=lambda entry: (entry[0], entry[1]))
    return candidates, sequence_rejected


def acceptance_from_candidates(candidates, catalog, detectors,
                               solar_disk_degrees=0.266):
    """Rebuild unique paths and counters from candidates for one disk radius.

    Reproduces targeted_unique_paths exactly: the representative is the
    rank-1 (angle_error, ray_id) entry among the disk-passing candidates and
    the support count is the number of disk-passing entries per key.
    """
    index_of_id = {}
    for index, detector in enumerate(detectors):
        index_of_id.setdefault(detector.detector_id, index)
    grouped = {}
    rejected_angle = 0
    accepted = 0
    target_count = 0
    for key, entries in candidates.items():
        target_count += len(entries)
        passing = [entry for entry in entries
                   if entry[0] <= solar_disk_degrees + 1.0e-5]
        rejected_angle += len(entries) - len(passing)
        if not passing:
            continue
        best = passing[0]
        detector_index = index_of_id.get(key[0])
        if detector_index is None:
            raise ValueError(
                "Candidate detector_id %r has no matching detector" % (key[0],))
        detector = detectors[detector_index]
        direction = (best[3], best[4], best[5])
        axis_cosine = _target_dot(direction, detector.axis)
        sample = RaySample(
            best[1], detector_index, key[1], detector.position, direction,
            0.0, 0.0, axis_cosine, key[0])
        record = PathRecord(
            sample, "escaped", best[2], (best[6], best[7], best[8]), key[2],
            points=None, visible_distance=best[9])
        match = SunMatch(key[1], catalog[key[1]], best[0], best[2])
        path = UniquePath(key, record, match)
        path.targeted = True
        path.refined = True
        path.discovery_angle_error = best[0]
        path.support_count = len(passing)
        grouped[key] = path
        accepted += len(passing)
    paths = sorted(grouped.values(),
                   key=lambda path: (path.detector_index, path.sun_sample_index,
                                     path.hit_faces))
    summary = {
        "targets": target_count,
        "accepted": accepted,
        "rejected_angle": rejected_angle,
        "unique_paths": len(paths),
        "max_angle_error": max((path.angle_error for path in paths),
                               default=0.0),
        "solar_disk_degrees": solar_disk_degrees,
    }
    return paths, summary
