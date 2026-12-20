"""Backend-neutral contracts for batched backward specular tracing.

The tuples in this module are plain Python numeric triples, not RhinoCommon
objects. Rhino conversion belongs to the CPU adapter or the GH boundary.
"""

from __future__ import print_function

import math


DEFAULT_BATCH_RAYS = 500000


def float3(value, name):
    try:
        result = (float(value[0]), float(value[1]), float(value[2]))
    except Exception:
        raise ValueError("%s must contain three numeric values" % name)
    if not all(math.isfinite(component) for component in result):
        raise ValueError("%s must be finite" % name)
    return result


def unit3(value, name):
    result = float3(value, name)
    length = math.sqrt(sum(component * component for component in result))
    if length <= 1.0e-15:
        raise ValueError("%s must be non-zero" % name)
    return tuple(component / length for component in result)


def dot3(first, second):
    return (first[0] * second[0] + first[1] * second[1] +
            first[2] * second[2])


class Detector(object):
    """One point and the axis of its automatically sampled hemisphere."""

    def __init__(self, position, axis=(0.0, 0.0, 1.0), detector_id=0):
        self.position = float3(position, "detector position")
        self.axis = unit3(axis, "detector axis")
        self.detector_id = int(detector_id)
        if self.detector_id < 0 or self.detector_id > 0xFFFFFFFF:
            raise ValueError("detector_id must be an unsigned 32-bit integer")


class SceneData(object):
    """Flat scene arrays shared by native backends and cache fingerprints."""

    def __init__(self, vertices, triangles, triangle_materials, source_faces,
                 triangle_faces, mesh_ranges, face_offsets, materials,
                 tolerance, epsilon):
        self.vertices = tuple(vertices)
        self.triangles = tuple(triangles)
        self.triangle_materials = tuple(triangle_materials)
        self.source_faces = tuple(source_faces)
        self.triangle_faces = tuple(triangle_faces)
        self.mesh_ranges = tuple(mesh_ranges)
        self.face_offsets = tuple(face_offsets)
        self.materials = tuple(materials)
        self.tolerance = float(tolerance)
        self.epsilon = float(epsilon)
        self.validate()

    def validate(self):
        if len(self.triangles) != len(self.triangle_materials):
            raise ValueError("triangle_materials must align with triangles")
        if len(self.triangles) != len(self.source_faces):
            raise ValueError("source_faces must align with triangles")
        if len(self.triangles) != len(self.triangle_faces):
            raise ValueError("triangle_faces must align with triangles")
        for triangle in self.triangles:
            if len(triangle) != 3:
                raise ValueError("triangles must contain index triples")
            if any(index < 0 or index >= len(self.vertices) for index in triangle):
                raise ValueError("triangle vertex index out of range")
        if not math.isfinite(self.tolerance) or self.tolerance <= 0.0:
            raise ValueError("tolerance must be positive")
        if not math.isfinite(self.epsilon) or self.epsilon <= 0.0:
            raise ValueError("epsilon must be positive")

    @classmethod
    def from_scene(cls, scene):
        vertices = [(float(point.X), float(point.Y), float(point.Z))
                    for point in scene.mesh.Vertices]
        triangles = []
        for face in scene.mesh.Faces:
            if face.IsQuad:
                raise ValueError("the internal scene mesh must be triangulated")
            triangles.append((int(face.A), int(face.B), int(face.C)))
        triangle_faces = tuple(
            scene.face_offsets[mesh_index] + face_index
            for mesh_index, face_index in scene.source_faces)
        materials = tuple((material.tag, material.model, float(material.value))
                          for material in scene.materials)
        return cls(
            vertices,
            triangles,
            scene.triangle_materials,
            scene.source_faces,
            triangle_faces,
            scene.mesh_ranges,
            scene.face_offsets,
            materials,
            scene.tolerance,
            scene.epsilon,
        )


class TraceOptions(object):
    def __init__(self, max_bounces=3, min_throughput=0.001,
                 batch_rays=DEFAULT_BATCH_RAYS):
        self.max_bounces = int(max_bounces)
        self.min_throughput = float(min_throughput)
        self.batch_rays = int(batch_rays)
        if self.max_bounces < 0:
            raise ValueError("max_bounces must be non-negative")
        if (not math.isfinite(self.min_throughput) or
                not 0.0 <= self.min_throughput <= 1.0):
            raise ValueError("min_throughput must be within [0, 1]")
        if self.batch_rays <= 0:
            raise ValueError("batch_rays must be positive")


class RaySample(object):
    """One deterministic angular sample and its quadrature metadata."""

    def __init__(self, ray_id, detector_index, sample_index, origin, direction,
                 solid_angle_weight, pdf, axis_cosine, detector_id=None):
        self.ray_id = int(ray_id)
        self.detector_index = int(detector_index)
        self.detector_id = (self.detector_index if detector_id is None
                            else int(detector_id))
        self.sample_index = int(sample_index)
        self.origin = origin
        self.direction = direction
        self.solid_angle_weight = float(solid_angle_weight)
        self.pdf = float(pdf)
        self.axis_cosine = float(axis_cosine)


class RayBatch(object):
    def __init__(self, samples, batch_index=0, total_ray_count=None):
        self.samples = list(samples)
        self.batch_index = int(batch_index)
        self.total_ray_count = (len(self.samples) if total_ray_count is None
                                else int(total_ray_count))

    def __len__(self):
        return len(self.samples)


class PathRecord(object):
    """Compact path result; points are optional and only used by the CPU."""

    def __init__(self, sample, status, throughput, escape_direction, hit_faces,
                 hit_triangles=(), reflectances=(), points=None,
                 visible_distance=None):
        self.sample = sample
        self.status = str(status)
        self.throughput = float(throughput)
        self.escape_direction = escape_direction
        self.hit_faces = tuple(hit_faces)
        self.hit_triangles = tuple(hit_triangles)
        self.reflectances = tuple(reflectances)
        self.points = points
        self.visible_distance = visible_distance

    @property
    def valid_escape(self):
        return (self.status == "escaped" and self.escape_direction is not None
                and self.throughput > 0.0)

    @classmethod
    def from_ray_result(cls, sample, result):
        origin = result.origin
        direction = result.initial_direction
        sample = RaySample(
            sample.ray_id,
            sample.detector_index,
            sample.sample_index,
            (float(origin.X), float(origin.Y), float(origin.Z)),
            (float(direction.X), float(direction.Y), float(direction.Z)),
            sample.solid_angle_weight,
            sample.pdf,
            sample.axis_cosine,
            sample.detector_id,
        )
        escape = result.escape_direction
        if escape is not None:
            escape = (float(escape.X), float(escape.Y), float(escape.Z))
        points = [(float(point.X), float(point.Y), float(point.Z))
                  for point in result.points]
        visible_distance = None
        if len(points) > 1:
            visible_distance = math.sqrt(sum(
                (points[1][axis] - points[0][axis]) ** 2 for axis in range(3)))
        return cls(
            sample,
            result.status,
            result.throughput,
            escape,
            result.hit_faces,
            result.hit_triangles,
            result.reflectances,
            points,
            visible_distance,
        )


class PathBatch(object):
    def __init__(self, records, backend, batch_index=0, timings=None):
        self.records = list(records)
        self.backend = str(backend)
        self.batch_index = int(batch_index)
        self.timings = dict(timings or {})

    def __len__(self):
        return len(self.records)

    @property
    def status_counts(self):
        counts = {}
        for record in self.records:
            counts[record.status] = counts.get(record.status, 0) + 1
        return counts
