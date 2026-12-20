"""Deterministic uniform-solid-angle hemisphere sampling.

The integer hash is lowbias32 by Chris Wellons (public domain). A stratified
first dimension and a base-2 radical-inverse second dimension provide a small,
backend-portable low-discrepancy sequence. Per-detector Cranley rotations use
stable IDs rather than object addresses or dispatch order.
"""

from __future__ import print_function

import math

# GH_IMPORTS_BEGIN
try:
    from .core import AnalysisCancelled
    from .contracts import Detector, RayBatch, RaySample, dot3, unit3
except (ImportError, ValueError):
    from core import AnalysisCancelled
    from contracts import Detector, RayBatch, RaySample, dot3, unit3
# GH_IMPORTS_END


UINT32_MASK = 0xFFFFFFFF
TWO_POW_32 = 4294967296.0


def mix32(value):
    value &= UINT32_MASK
    value ^= value >> 16
    value = (value * 0x7FEB352D) & UINT32_MASK
    value ^= value >> 15
    value = (value * 0x846CA68B) & UINT32_MASK
    return (value ^ (value >> 16)) & UINT32_MASK


def reverse_bits(value):
    value &= UINT32_MASK
    value = ((value >> 1) & 0x55555555) | ((value & 0x55555555) << 1)
    value = ((value >> 2) & 0x33333333) | ((value & 0x33333333) << 2)
    value = ((value >> 4) & 0x0F0F0F0F) | ((value & 0x0F0F0F0F) << 4)
    value = ((value >> 8) & 0x00FF00FF) | ((value & 0x00FF00FF) << 8)
    return ((value >> 16) | (value << 16)) & UINT32_MASK


def _unit_interval(value):
    return (float(value & UINT32_MASK) + 0.5) / TWO_POW_32


def _cross(first, second):
    return (first[1] * second[2] - first[2] * second[1],
            first[2] * second[0] - first[0] * second[2],
            first[0] * second[1] - first[1] * second[0])


def local_frame(axis):
    """Return tangent, bitangent, normal for any non-zero finite axis."""
    normal = unit3(axis, "hemisphere axis")
    helper = (0.0, 0.0, 1.0) if abs(normal[2]) < 0.999 else (1.0, 0.0, 0.0)
    tangent = unit3(_cross(helper, normal), "tangent")
    bitangent = _cross(normal, tangent)
    return tangent, bitangent, normal


def detectors_from_points(points, axes=None):
    points = list(points)
    if not points:
        raise ValueError("At least one detection point is required")
    if axes is None:
        axes = []
    axes = list(axes)
    if not axes:
        axes = [(0.0, 0.0, 1.0)]
    if len(axes) == 1 and len(points) > 1:
        axes = axes * len(points)
    if len(axes) != len(points):
        raise ValueError("Hemisphere axes need one value or one per point")
    return [Detector(point, axes[index], index)
            for index, point in enumerate(points)]


class HemisphereSampler(object):
    def __init__(self, detectors, samples_per_point, seed=0):
        self.detectors = list(detectors)
        if not self.detectors:
            raise ValueError("At least one detector is required")
        ids = [detector.detector_id for detector in self.detectors]
        if len(set(ids)) != len(ids):
            raise ValueError("detector_id values must be unique")
        self.samples_per_point = int(samples_per_point)
        if self.samples_per_point <= 0:
            raise ValueError("samples_per_point must be positive")
        self.seed = int(seed)
        if not 0 <= self.seed <= 0xFFFFFFFFFFFFFFFF:
            raise ValueError("seed must be an unsigned 64-bit integer")
        self.total_ray_count = len(self.detectors) * self.samples_per_point
        if self.total_ray_count > UINT32_MASK:
            raise ValueError("The total ray count exceeds the 32-bit contract")
        self.solid_angle_weight = 2.0 * math.pi / self.samples_per_point
        self.pdf = 1.0 / (2.0 * math.pi)
        self._frames = [local_frame(detector.axis) for detector in self.detectors]
        self._seed_low = self.seed & UINT32_MASK
        self._seed_high = (self.seed >> 32) & UINT32_MASK

    def direction(self, detector_index, sample_index):
        detector_index = int(detector_index)
        sample_index = int(sample_index)
        if not 0 <= detector_index < len(self.detectors):
            raise IndexError("detector_index out of range")
        if not 0 <= sample_index < self.samples_per_point:
            raise IndexError("sample_index out of range")
        detector = self.detectors[detector_index]
        detector_seed = mix32(
            self._seed_low ^ self._seed_high ^ detector.detector_id)
        jitter_z = _unit_interval(mix32(detector_seed ^ 0xA511E9B3))
        jitter_phi = _unit_interval(mix32(detector_seed ^ 0x63D83595))

        z = ((sample_index + 0.5) / self.samples_per_point + jitter_z) % 1.0
        azimuth_unit = (_unit_interval(reverse_bits(sample_index)) +
                        jitter_phi) % 1.0
        azimuth = 2.0 * math.pi * azimuth_unit
        radius = math.sqrt(max(0.0, 1.0 - z * z))
        local = (radius * math.cos(azimuth), radius * math.sin(azimuth), z)
        tangent, bitangent, normal = self._frames[detector_index]
        direction = tuple(
            tangent[component] * local[0] +
            bitangent[component] * local[1] +
            normal[component] * local[2]
            for component in range(3))
        direction = unit3(direction, "sampled direction")
        return direction, self.solid_angle_weight, self.pdf, z

    def sample(self, detector_index, sample_index):
        ray_id = detector_index * self.samples_per_point + sample_index
        detector = self.detectors[detector_index]
        direction, weight, pdf, cosine = self.direction(detector_index, sample_index)
        return RaySample(
            ray_id,
            detector_index,
            sample_index,
            detector.position,
            direction,
            weight,
            pdf,
            cosine,
            detector.detector_id,
        )

    def sample_from_ray_id(self, ray_id):
        detector_index, sample_index = divmod(int(ray_id), self.samples_per_point)
        return self.sample(detector_index, sample_index)

    def batch(self, start, count, batch_index=0):
        start = int(start)
        count = int(count)
        if start < 0 or count < 0 or start + count > self.total_ray_count:
            raise ValueError("Requested ray batch is outside the sample range")
        samples = [self.sample_from_ray_id(ray_id)
                   for ray_id in range(start, start + count)]
        return RayBatch(samples, batch_index, self.total_ray_count)

    def batches(self, batch_rays, cancel=None):
        batch_rays = int(batch_rays)
        if batch_rays <= 0:
            raise ValueError("batch_rays must be positive")
        start = 0
        batch_index = 0
        while start < self.total_ray_count:
            if cancel is not None and cancel():
                raise AnalysisCancelled()
            count = min(batch_rays, self.total_ray_count - start)
            yield self.batch(start, count, batch_index)
            start += count
            batch_index += 1


def axis_alignment_checks(sample):
    """Numerical diagnostics used by tests; no energy semantics are attached."""
    return {
        "ray_id": sample.ray_id,
        "axis_dot": sample.axis_cosine,
        "weight": sample.solid_angle_weight,
        "pdf": sample.pdf,
        "direction_dot": dot3(sample.direction, sample.direction),
    }
