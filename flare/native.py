"""CPython 3.9 binding and compact-buffer conversion for the Flare GPU backend.

Hits come back as triangle indices. Rhino renders a warped quad as two
triangles and the solver reflects on triangles, so the ids stay exact for
planar and warped faces alike; `scene.source_faces` maps a triangle to its
original face for reporting.
"""

from __future__ import print_function

import array
import importlib.util
import os
import struct
import sys
import time

# GH_IMPORTS_BEGIN
try:
    from .contracts import PathRecord, RaySample, dot3
    from .core import SolarCatalog, SunSample
except (ImportError, ValueError):
    from contracts import PathRecord, RaySample, dot3
    from core import SolarCatalog, SunSample
# GH_IMPORTS_END


MODULE_STEM = "_flare_engine"
# v8: device-side target acceptance keeps its sequence offsets right in
# every batch after the first (v7 read past its buffer there).
MODULE_SUFFIX = ".v26.cp39-win_amd64.pyd"
# Python-facing contract of the native module. load_engine refuses any
# other build already loaded in the process instead of silently calling
# into it (older builds lack timing fields or arguments).
NATIVE_ABI = 3
STATUS_NAMES = ("escaped", "max_bounces", "below_threshold", "invalid_reflection")
MATERIAL_KINDS = {"constant": 0, "fresnel_single": 1, "fresnel_plate": 2}
HEADER = struct.Struct("<4I5f")
# One native solar sample: year, month, day, hour, minute, altitude,
# azimuth, direction xyz, illuminance, hoy.
SOLAR_SAMPLE = struct.Struct("<4I8d")
# One culling candidate: detector, sequence, time, triangle, direction.
CULL_RECORD = struct.Struct("<4I3d")


def _bytes(values):
    if sys.byteorder != "little":
        values = array.array(values.typecode, values)
        values.byteswap()
    return values.tobytes()


def _floats(values):
    return _bytes(array.array("f", values))


def _doubles(values):
    """f64 table for the ABI 3 host-side culling (the GPU trace keeps f32)."""
    values = array.array("d", values)
    if sys.byteorder != "little":
        values.byteswap()
    return values.tobytes()


def _u32(values):
    values = array.array("I", values)
    if values.itemsize != 4:
        raise RuntimeError("The native contract requires 32-bit unsigned integers")
    return _bytes(values)


def _flat_vec3(values):
    return [component for value in values for component in value]


def pack_detectors(detectors):
    return b"".join(struct.pack(
        "<6f2I", detector.position[0], detector.position[1], detector.position[2],
        detector.axis[0], detector.axis[1], detector.axis[2],
        detector.detector_id, 0) for detector in detectors)


def pack_scene(scene):
    identity = (1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
                0.0, 0.0, 0.0, 1.0)
    instance_bytes = bytearray()
    for mesh_index in range(len(scene.mesh_ranges)):
        instance_bytes.extend(struct.pack(
            "<16f4I", *(identity + (mesh_index, 0xFFFFFFFF, 0, 0))))
    # Native Material is kind/value/padding[2], not three separate u32 arrays.
    material_bytes = bytearray()
    for material in scene.materials:
        material_bytes.extend(struct.pack(
            "<If2I", MATERIAL_KINDS[material.model], float(material.value), 0, 0))
    return {
        "vertices": _floats(_flat_vec3([
            (point.X, point.Y, point.Z) for point in scene.mesh.Vertices])),
        "triangles": _u32([index for face in scene.mesh.Faces
                           for index in (face.A, face.B, face.C)]),
        "triangle_materials": _u32(scene.triangle_materials),
        # The engine reports each hit as the value stored for its triangle.
        # Storing the triangle index itself lets a warped quad be followed
        # triangle by triangle; scene.source_faces maps it back to a face.
        "triangle_faces": _u32(range(len(scene.source_faces))),
        "source_faces": _u32([value for pair in scene.source_faces for value in pair]),
        "mesh_ranges": _u32([value for pair in scene.mesh_ranges for value in pair]),
        "face_offsets": _u32(scene.face_offsets),
        "instances": bytes(instance_bytes),
        "materials": bytes(material_bytes),
        "tolerance": float(scene.tolerance),
        "epsilon": float(scene.epsilon),
    }


def _same_file(first, second):
    if not first or not second:
        return False
    return (os.path.normcase(os.path.abspath(first)) ==
            os.path.normcase(os.path.abspath(second)))


def load_engine(engine_path=None):
    """The native Engine of this Rhino session.

    A session keeps one native build. The module is registered under a name
    without its version, so a rebuilt module with an unchanged ABI would
    otherwise keep being served from memory after the plug-in was updated;
    the loaded file itself is compared, and anything else asks for a restart.
    """
    candidates = []
    if engine_path:
        path = str(engine_path)
        if os.path.isdir(path):
            path = os.path.join(path, MODULE_STEM + MODULE_SUFFIX)
        candidates.append(path)
    candidates.append(os.path.join(r"D:\Flare\dist", MODULE_STEM + MODULE_SUFFIX))
    candidates.append(os.path.join(
        os.environ.get("APPDATA", ""), "Grasshopper", "UserObjects", "Flare",
        MODULE_STEM + MODULE_SUFFIX))
    for path in candidates:
        if not path or not os.path.isfile(path):
            continue
        loaded = sys.modules.get(MODULE_STEM)
        if loaded is not None:
            loaded_file = getattr(loaded, "__file__", None)
            if not _same_file(loaded_file, path):
                raise RuntimeError(
                    "A different %s build is already loaded in this Rhino session "
                    "(%s). This component needs %s; restart Rhino so the new module "
                    "can be loaded." % (
                        MODULE_STEM, loaded_file or "unknown location", path))
            if getattr(loaded, "FLARE_ABI", None) != NATIVE_ABI:
                raise RuntimeError(
                    "The %s build loaded in this Rhino session (%s) does not report "
                    "ABI %d; restart Rhino so the new module can be loaded." % (
                        MODULE_STEM, loaded_file, NATIVE_ABI))
            return loaded.Engine()
        specification = importlib.util.spec_from_file_location(MODULE_STEM, path)
        if specification is None or specification.loader is None:
            continue
        module = importlib.util.module_from_spec(specification)
        specification.loader.exec_module(module)
        sys.modules[MODULE_STEM] = module
        return module.Engine()
    raise RuntimeError(
        "Cannot find %s. Connect engine_ to the Flare dist directory or install the pyd beside the GPU user object." %
        (MODULE_STEM + MODULE_SUFFIX))


def create_native_scene_timed(engine, scene):
    """create_native_scene plus its (pack, engine create) wall split."""
    clock = time.perf_counter
    started = clock()
    packed = pack_scene(scene)
    pack_seconds = clock() - started
    started = clock()
    native = engine.create_scene(
        packed["vertices"], packed["triangles"], packed["triangle_materials"],
        packed["triangle_faces"], packed["source_faces"], packed["mesh_ranges"],
        packed["face_offsets"], packed["instances"], packed["materials"],
        packed["tolerance"], packed["epsilon"])
    return native, {"python_pack_seconds": pack_seconds,
                    "engine_create_seconds": clock() - started}


def create_native_scene(engine, scene):
    return create_native_scene_timed(engine, scene)[0]


def _check_triangle_ids(selected, triangle_count):
    if selected and max(selected) >= triangle_count:
        raise RuntimeError("Native hit id exceeds the scene's triangle count")


def decode_records(result, scene, sampler):
    started = time.perf_counter()
    headers = result.records_bytes()
    face_data = result.hit_faces_bytes()
    faces = array.array("I")
    faces.frombytes(face_data)
    if faces.itemsize != 4:
        raise RuntimeError("Native face IDs must be 32-bit")
    if sys.byteorder != "little":
        faces.byteswap()
    triangle_count = len(scene.source_faces)
    source_faces = scene.source_faces
    records = []
    for offset in range(0, len(headers), HEADER.size):
        ray_id, status, hit_count, hit_offset, x, y, z, throughput, visible_distance = (
            HEADER.unpack_from(headers, offset))
        selected = faces[hit_offset:hit_offset + hit_count]
        if len(selected) != hit_count:
            raise RuntimeError("Native hit-face slice exceeds the returned buffer")
        _check_triangle_ids(selected, triangle_count)
        hit_faces = tuple(source_faces[triangle] for triangle in selected)
        sample = sampler.sample_from_ray_id(ray_id)
        escape_direction = (x, y, z) if status == 0 else None
        records.append(PathRecord(
            sample, STATUS_NAMES[status], throughput, escape_direction, hit_faces,
            hit_triangles=tuple(selected),
            points=None, visible_distance=(visible_distance if hit_count else None)))
    return records, time.perf_counter() - started


def _rust_timing(timings):
    """Native-internal split of one trace call; zero on builds without it."""
    return {
        "buffer_seconds": float(timings.get("buffer_seconds", 0.0)),
        "dispatch_seconds": float(timings["tracing_seconds"]),
        "readback_seconds": float(timings["readback_seconds"]),
        "assemble_seconds": float(timings.get("assemble_seconds", 0.0)),
        "submit_count": int(timings.get("submit_count", 0)),
        "submit_wait_seconds": float(timings.get("submit_wait_seconds", 0.0)),
    }


def trace_native(native_scene, scene, sampler, options, compact_valid=True):
    started = time.perf_counter()
    clock = time.perf_counter
    mark = clock()
    detectors_packed = pack_detectors(sampler.detectors)
    pack_seconds = clock() - mark
    mark = clock()
    result = native_scene.trace(
        detectors_packed, sampler.samples_per_point,
        seed=sampler.seed, max_bounces=options.max_bounces,
        min_throughput=options.min_throughput, batch_rays=options.batch_rays,
        compact_valid=compact_valid)
    native_seconds = clock() - mark
    records, decode_seconds = decode_records(result, scene, sampler)
    timings = result.timings()
    counts = list(result.status_counts)
    status_counts = {STATUS_NAMES[index]: count
                     for index, count in enumerate(counts) if count}
    return records, {
        "backend": result.backend,
        "rays": int(result.total_ray_count),
        "batches": int(result.batches),
        "tracing_seconds": float(timings["tracing_seconds"]),
        "readback_seconds": float(timings["readback_seconds"]),
        "upload_seconds": float(timings["upload_seconds"]),
        "acceleration_seconds": float(timings["acceleration_seconds"]),
        "decode_seconds": decode_seconds,
        "native_seconds": time.perf_counter() - started,
        "status_counts": status_counts,
        "timing": {"pack": pack_seconds, "native": native_seconds,
                   "decode": decode_seconds},
        "rust": _rust_timing(timings),
    }


def pack_targets(targets):
    """Pack target rays plus their expected group sequences (per call)."""
    targets = list(targets)
    if len(targets) > 0xFFFFFFFF:
        raise ValueError(
            "Target count %d exceeds the 32-bit contract; reduce detection "
            "points, plane groups or solar instants" % len(targets))
    rows = bytearray()
    meta = array.array("I")
    flat = array.array("I")
    offset = 0
    for target in targets:
        sequence = tuple(target.sequence)
        meta.append(offset)
        meta.append(len(sequence))
        flat.extend(sequence)
        offset += len(sequence)
        rows += struct.pack(
            "<6f2I", target.origin[0], target.origin[1], target.origin[2],
            target.direction[0], target.direction[1], target.direction[2],
            target.ray_id, target.detector_index)
    if sys.byteorder != "little":
        meta.byteswap()
        flat.byteswap()
    return bytes(rows), meta.tobytes(), flat.tobytes()


def pack_cull_input(scene, registry, detectors, catalog, sequences):
    """Flat f64/u32 tables for the native culling entry point (ABI 3)."""
    started = time.perf_counter()
    detector_values = array.array("d")
    for detector in detectors:
        detector_values.extend(detector.position)
        detector_values.extend(detector.axis)
    group_values = array.array("d")
    for group in registry.groups:
        group_values.extend(group.normal)
        group_values.extend(group.point)
    triangles_by_group = [[] for _ in registry.groups]
    for triangle_index, group_id in enumerate(registry.group_of_triangle):
        triangles_by_group[group_id].append(triangle_index)
    group_meta = array.array("I")
    group_triangle_flat = array.array("I")
    offset = 0
    for group in registry.groups:
        members = triangles_by_group[group.id]
        group_meta.extend((offset, len(members)))
        group_triangle_flat.extend(members)
        offset += len(members)
    triangle_values = array.array("d")
    for face in scene.mesh.Faces:
        for index in (face.A, face.B, face.C):
            point = scene.mesh.Vertices[index]
            triangle_values.extend((point.X, point.Y, point.Z))
    if hasattr(catalog, "sun_bytes"):
        sun_values = catalog.sun_bytes()
    else:
        packed = array.array("d")
        for sample in catalog:
            direction = sample.direction
            packed.extend((direction.X, direction.Y, direction.Z))
        sun_values = _doubles(packed)
    sequence_meta = array.array("I")
    sequence_flat = array.array("I")
    offset = 0
    for sequence in sequences:
        sequence_meta.extend((offset, len(sequence)))
        sequence_flat.extend(sequence)
        offset += len(sequence)
    pack_seconds = time.perf_counter() - started
    return {
        "detectors": _doubles(detector_values),
        "groups": _doubles(group_values),
        "group_triangle_meta": _u32(group_meta),
        "group_triangle_flat": _u32(group_triangle_flat),
        "triangles": _doubles(triangle_values),
        "suns": sun_values if isinstance(sun_values, bytes) else _doubles(sun_values),
        "sequence_meta": _u32(sequence_meta),
        "sequence_flat": _u32(sequence_flat),
        "pack_seconds": pack_seconds,
    }


def solar_catalog_native(year, latitude, longitude, timezone, months, days,
                         hours, min_altitude, time_step_minutes):
    """Generate the ABI 3 native solar catalog; returns (handle, timing)."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "solar_catalog"):
        raise RuntimeError(
            "The loaded %s module has no solar_catalog; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    started = time.perf_counter()
    handle = module.solar_catalog(
        int(year), float(latitude), float(longitude), float(timezone),
        [int(value) for value in (months or [])],
        [int(value) for value in (days or [])],
        [int(value) for value in (hours or [])], [],
        float(min_altitude),
        None if time_step_minutes is None else float(time_step_minutes))
    return handle, {"native_seconds": time.perf_counter() - started,
                    "count": int(handle.count)}


class NativeSolarCatalog(object):
    """SolarCatalog-compatible view over a native ABI 3 catalog handle.

    SunSample objects are built on demand, so a solve that only touches its
    accepted instants never pays for hundreds of thousands of datetime and
    RhinoCommon objects. Full iterations (HOY lookup, culling tables) read the
    flat sample buffer instead of materializing samples.
    """

    def __init__(self, handle, time_step_minutes=None):
        self.handle = handle
        self.time_step_minutes = time_step_minutes
        self._buffer = handle.samples_bytes()
        self._count = int(handle.count)
        self._cache = {}
        self._hoy_values = None
        self._sun_bytes = None

    def __len__(self):
        return self._count

    def __getitem__(self, index):
        if index < 0:
            index += self._count
        if not 0 <= index < self._count:
            raise IndexError(index)
        sample = self._cache.get(index)
        if sample is None:
            sample = self._build(index)
            if len(self._cache) < 4096:
                self._cache[index] = sample
        return sample

    def __iter__(self):
        for index in range(self._count):
            yield self[index]

    def _build(self, index):
        from datetime import datetime, timedelta

        import Rhino.Geometry as rg

        (year, month, day, hour, minute, altitude, azimuth,
         dx, dy, dz, _illuminance, _hoy) = SOLAR_SAMPLE.unpack_from(
            self._buffer, index * SOLAR_SAMPLE.size)
        when = datetime(year, month, day, hour) + timedelta(minutes=minute)
        return SunSample(when, altitude, azimuth, rg.Vector3d(dx, dy, dz))

    def hoy_values(self):
        """Every sample HOY without building SunSample objects."""
        if self._hoy_values is None:
            values = []
            append = values.append
            for index in range(self._count):
                append(SOLAR_SAMPLE.unpack_from(
                    self._buffer, index * SOLAR_SAMPLE.size)[11])
            self._hoy_values = values
        return self._hoy_values

    def sun_bytes(self):
        """Flat f64 sun directions (3 per sample) for the culling tables."""
        if self._sun_bytes is None:
            values = array.array("d")
            extend = values.extend
            for index in range(self._count):
                record = SOLAR_SAMPLE.unpack_from(
                    self._buffer, index * SOLAR_SAMPLE.size)
                extend(record[7:10])
            if sys.byteorder != "little":
                values.byteswap()
            self._sun_bytes = values.tobytes()
        return self._sun_bytes


def catalog_from_native(handle, time_step_minutes=None):
    """Wrap a native catalog handle in the lazy SolarCatalog-compatible view."""
    started = time.perf_counter()
    catalog = NativeSolarCatalog(handle, time_step_minutes)
    return catalog, time.perf_counter() - started


def pack_cull_tables(scene, registry, detectors, sequences):
    """Detector/group/sequence/triangle tables for the culling entry points."""
    started = time.perf_counter()
    detector_values = array.array("d")
    for detector in detectors:
        detector_values.extend(detector.position)
        detector_values.extend(detector.axis)
    group_values = array.array("d")
    for group in registry.groups:
        group_values.extend(group.normal)
        group_values.extend(group.point)
    triangles_by_group = [[] for _ in registry.groups]
    for triangle_index, group_id in enumerate(registry.group_of_triangle):
        triangles_by_group[group_id].append(triangle_index)
    group_meta = array.array("I")
    group_triangle_flat = array.array("I")
    offset = 0
    for group in registry.groups:
        members = triangles_by_group[group.id]
        group_meta.extend((offset, len(members)))
        group_triangle_flat.extend(members)
        offset += len(members)
    triangle_values = array.array("d")
    for face in scene.mesh.Faces:
        for index in (face.A, face.B, face.C):
            point = scene.mesh.Vertices[index]
            triangle_values.extend((point.X, point.Y, point.Z))
    sequence_meta = array.array("I")
    sequence_flat = array.array("I")
    offset = 0
    for sequence in sequences:
        sequence_meta.extend((offset, len(sequence)))
        sequence_flat.extend(sequence)
        offset += len(sequence)
    return {
        "detectors": _doubles(detector_values),
        "groups": _doubles(group_values),
        "group_triangle_meta": _u32(group_meta),
        "group_triangle_flat": _u32(group_triangle_flat),
        "triangles": _doubles(triangle_values),
        "sequence_meta": _u32(sequence_meta),
        "sequence_flat": _u32(sequence_flat),
        "pack_seconds": time.perf_counter() - started,
    }


def _decode_cull_candidates(result):
    buffer = result.candidates_bytes()
    candidates = []
    for offset in range(0, len(buffer), CULL_RECORD.size):
        detector_index, sequence_index, time_index, triangle_index, dx, dy, dz = (
            CULL_RECORD.unpack_from(buffer, offset))
        candidates.append((detector_index, sequence_index, time_index,
                           triangle_index, (dx, dy, dz)))
    if len(candidates) != result.count:
        raise RuntimeError("CullResult count does not match its buffer")
    return candidates


def cull_targets_skygrid_native(scene, registry, detectors, catalog_handle, sequences,
                                bary_epsilon=1.0e-5, denominator_epsilon=1.0e-12):
    """Sky-grid culling directly against a native catalog handle."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "cull_targets_skygrid"):
        raise RuntimeError(
            "The loaded %s module has no cull_targets_skygrid; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    tables = pack_cull_tables(scene, registry, detectors, sequences)
    started = time.perf_counter()
    result = module.cull_targets_skygrid(
        tables["detectors"], tables["groups"],
        tables["sequence_meta"], tables["sequence_flat"],
        tables["group_triangle_meta"], tables["group_triangle_flat"],
        tables["triangles"], catalog_handle, bary_epsilon, denominator_epsilon)
    native_seconds = time.perf_counter() - started
    candidates = _decode_cull_candidates(result)
    return candidates, {"pack_seconds": tables["pack_seconds"],
                        "native_seconds": native_seconds,
                        "count": len(candidates)}


def cull_targets_native(scene, registry, detectors, catalog, sequences,
                        bary_epsilon=1.0e-5, denominator_epsilon=1.0e-12):
    """Run the ABI 3 host-side culling and decode (detector, sequence, time,
    triangle, direction) candidates."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "cull_targets"):
        raise RuntimeError(
            "The loaded %s module has no cull_targets; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    tables = pack_cull_input(scene, registry, detectors, catalog, sequences)
    started = time.perf_counter()
    result = module.cull_targets(
        tables["detectors"], tables["groups"],
        tables["sequence_meta"], tables["sequence_flat"],
        tables["group_triangle_meta"], tables["group_triangle_flat"],
        tables["triangles"], tables["suns"],
        bary_epsilon, denominator_epsilon)
    native_seconds = time.perf_counter() - started
    buffer = result.candidates_bytes()
    candidates = []
    for offset in range(0, len(buffer), CULL_RECORD.size):
        detector_index, sequence_index, time_index, triangle_index, dx, dy, dz = (
            CULL_RECORD.unpack_from(buffer, offset))
        candidates.append((detector_index, sequence_index, time_index,
                           triangle_index, (dx, dy, dz)))
    if len(candidates) != result.count:
        raise RuntimeError("CullResult count does not match its buffer")
    return candidates, {"pack_seconds": tables["pack_seconds"],
                        "native_seconds": native_seconds,
                        "count": len(candidates)}


def pack_triangle_groups(registry, scene):
    """Plane group id of every triangle, in scene triangle order."""
    groups = array.array("I", registry.group_of_triangle)
    if len(groups) != len(scene.source_faces):
        raise RuntimeError("The plane registry does not cover every scene triangle")
    if sys.byteorder != "little":
        groups.byteswap()
    return groups.tobytes()


def decode_target_records(result, scene, detectors, targets):
    started = time.perf_counter()
    headers = result.records_bytes()
    faces = array.array("I")
    faces.frombytes(result.hit_faces_bytes())
    if faces.itemsize != 4:
        raise RuntimeError("Native face IDs must be 32-bit")
    if sys.byteorder != "little":
        faces.byteswap()
    triangle_count = len(scene.source_faces)
    source_faces = scene.source_faces
    by_ray_id = {target.ray_id: target for target in targets}
    records = []
    for offset in range(0, len(headers), HEADER.size):
        ray_id, status, hit_count, hit_offset, x, y, z, throughput, visible_distance = (
            HEADER.unpack_from(headers, offset))
        target = by_ray_id.get(ray_id)
        if target is None:
            raise ValueError(
                "Native target record ray_id %d has no matching target" % ray_id)
        detector = detectors[target.detector_index]
        selected = faces[hit_offset:hit_offset + hit_count]
        if len(selected) != hit_count:
            raise RuntimeError("Native hit-face slice exceeds the returned buffer")
        _check_triangle_ids(selected, triangle_count)
        hit_faces = tuple(source_faces[triangle] for triangle in selected)
        sample = RaySample(
            ray_id, target.detector_index, target.time_index,
            target.origin, target.direction, 0.0, 0.0,
            dot3(target.direction, detector.axis), target.detector_id)
        records.append(PathRecord(
            sample, STATUS_NAMES[status], throughput,
            (x, y, z) if status == 0 else None, hit_faces,
            hit_triangles=tuple(selected),
            points=None, visible_distance=(visible_distance if hit_count else None)))
    return records, time.perf_counter() - started


def trace_targets_native(native_scene, scene, detectors, targets, options,
                         compact_valid=True, accept_sequences=False,
                         registry=None):
    started = time.perf_counter()
    clock = time.perf_counter
    mark = clock()
    packed, expected_meta, expected_flat = pack_targets(targets)
    pack_seconds = clock() - mark
    mark = clock()
    face_groups = (pack_triangle_groups(registry, scene)
                   if registry is not None else b"")
    face_group_seconds = clock() - mark
    mark = clock()
    result = native_scene.trace_targets(
        packed, expected_meta, expected_flat, face_groups,
        max_bounces=options.max_bounces,
        min_throughput=options.min_throughput, batch_rays=options.batch_rays,
        compact_valid=compact_valid, accept_sequences=accept_sequences)
    native_seconds = clock() - mark
    records, decode_seconds = decode_target_records(result, scene, detectors, targets)
    timings = result.timings()
    counts = list(result.status_counts)
    accepted_native, sequence_rejected_native = (
        int(value) for value in result.acceptance)
    return records, {
        "backend": result.backend,
        "targets": len(targets),
        "target_count": int(result.target_count),
        "record_count": int(result.record_count),
        "rays": int(result.total_ray_count),
        "batches": int(result.batches),
        "acceptance_accepted": accepted_native,
        "acceptance_sequence_rejected": sequence_rejected_native,
        "tracing_seconds": float(timings["tracing_seconds"]),
        "readback_seconds": float(timings["readback_seconds"]),
        "upload_seconds": float(timings["upload_seconds"]),
        "acceleration_seconds": float(timings["acceleration_seconds"]),
        "decode_seconds": decode_seconds,
        "native_seconds": time.perf_counter() - started,
        "status_counts": {STATUS_NAMES[index]: count
                          for index, count in enumerate(counts) if count},
        "timing": {"pack": pack_seconds + face_group_seconds,
                   "native": native_seconds, "decode": decode_seconds},
        "timing_split": {"pack_targets_seconds": pack_seconds,
                         "face_group_seconds": face_group_seconds},
        "rust": _rust_timing(timings),
    }


def annual_analysis_native(store, catalog_handle, target_types,
                           include_segments=False):
    """Native Annual projection over an EventStore handle."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "annual_analysis"):
        raise RuntimeError(
            "The loaded %s module has no annual_analysis; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    started = time.perf_counter()
    result = module.annual_analysis(
        store, catalog_handle, bytes(int(value) for value in target_types),
        bool(include_segments))
    result["seconds"] = time.perf_counter() - started
    return result


def hoy_analysis_native(store, catalog_handle, hoys):
    """Native HOY projection over an EventStore handle."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "hoy_analysis"):
        raise RuntimeError(
            "The loaded %s module has no hoy_analysis; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    started = time.perf_counter()
    result = module.hoy_analysis(store, catalog_handle,
                                 [float(value) for value in hoys])
    result["seconds"] = time.perf_counter() - started
    return result


# --- M4 closed loop (ABI 3, v18) -------------------------------------------
def retain_candidates_mode():
    """0 = stream (no candidate store), 1 = keep all, 2 = keep up to the cap."""
    value = os.environ.get("FLARE_RETAIN_CANDIDATES", "auto").strip().lower()
    if value in ("0", "off", "false", "no"):
        return 0
    if value in ("1", "on", "true", "yes"):
        return 1
    return 2


def solve_glare_native(native_scene, scene, registry, detectors, sequences,
                       catalog_handle, eye_directions, target_types, options,
                       solar_disk_degrees=0.266, time_step_minutes=1.0,
                       max_distance=0.0, chunk_detectors=128, cancel=None,
                       progress=None):
    """Cull, trace, evaluate and accept inside the native module.

    Returns (CandidateStore, EventStore, timing). The candidate store is empty
    when the run streamed chunks straight into events.
    """
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "solve_glare"):
        raise RuntimeError(
            "The loaded %s module has no solve_glare; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    tables = pack_cull_tables(scene, registry, detectors, sequences)
    mark = time.perf_counter()
    face_groups = pack_triangle_groups(registry, scene)
    face_seconds = time.perf_counter() - mark
    flat = []
    for direction in eye_directions:
        flat.extend((float(direction[0]), float(direction[1]), float(direction[2])))
    started = time.perf_counter()
    candidates, store, timing = module.solve_glare(
        native_scene, catalog_handle,
        tables["detectors"], tables["groups"],
        tables["sequence_meta"], tables["sequence_flat"],
        tables["group_triangle_meta"], tables["group_triangle_flat"],
        tables["triangles"], face_groups,
        _doubles(flat), bytes(int(value) for value in target_types),
        float(solar_disk_degrees), float(time_step_minutes), float(max_distance),
        int(retain_candidates_mode()), int(chunk_detectors),
        int(options.max_bounces), float(options.min_throughput),
        int(os.environ.get("FLARE_NATIVE_BATCH_RAYS", "4000000")),
        cancel, progress)
    timing["pack_seconds"] = tables["pack_seconds"]
    timing["face_group_seconds"] = face_seconds
    timing["python_seconds"] = time.perf_counter() - started
    return candidates, store, timing


def build_event_store_from_candidates(candidates, solar_disk_degrees=0.266):
    """Re-accept a retained CandidateStore for another solar disk (no trace)."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "build_event_store"):
        raise RuntimeError(
            "The loaded %s module has no build_event_store; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    started = time.perf_counter()
    store = module.build_event_store(candidates, float(solar_disk_degrees))
    return store, {"accept_seconds": time.perf_counter() - started,
                   "events": int(store.count),
                   "memory_bytes": int(store.memory_bytes)}


def event_details_native(store, catalog_handle, detector, hoys, top_n=20):
    """Top event rows for one detector at the requested HOYs (no faces)."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "event_details"):
        raise RuntimeError(
            "The loaded %s module has no event_details; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    return module.event_details(
        store, catalog_handle, int(detector),
        [float(value) for value in hoys], int(top_n))


def prepare_scene_native(native_scene, scene, detectors, samples_per_point=64,
                         seed=0, options=None):
    """Native plane registry and coarse sequences (0.7 front-end parity)."""
    module = sys.modules.get(MODULE_STEM)
    if module is None or not hasattr(module, "prepare_scene"):
        raise RuntimeError(
            "The loaded %s module has no prepare_scene; ABI %d (%s) is required"
            % (MODULE_STEM, NATIVE_ABI, MODULE_STEM + MODULE_SUFFIX))
    from contracts import TraceOptions
    options = options or TraceOptions()
    vertices = _floats([value for vertex in scene.mesh.Vertices
                        for value in (vertex.X, vertex.Y, vertex.Z)])
    triangles = _u32([value for face in scene.mesh.Faces
                      for value in (face.A, face.B, face.C)])
    values = array.array("d")
    for detector in detectors:
        values.extend(detector.position)
        values.extend(detector.axis)
        values.append(float(detector.detector_id))
    return module.prepare_scene(
        native_scene, vertices, triangles, _doubles(values),
        int(samples_per_point), int(seed), int(options.max_bounces),
        float(options.min_throughput), int(options.batch_rays))
