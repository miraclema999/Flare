"""Small, deterministic RhinoCommon CPU adapter used as the golden backend."""

from __future__ import print_function

import time

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .core import BackwardRayTracer
    from .contracts import PathBatch, PathRecord, TraceOptions
    from .sampling import HemisphereSampler
except (ImportError, ValueError):
    from core import BackwardRayTracer
    from contracts import PathBatch, PathRecord, TraceOptions
    from sampling import HemisphereSampler
# GH_IMPORTS_END


class RhinoCpuBackend(object):
    name = "rhinocommon-cpu-reference"

    def trace_batch(self, scene, batch, options=None, cancel=None, progress=None):
        options = options or TraceOptions()
        tracer = BackwardRayTracer(
            scene, options.max_bounces, options.min_throughput)
        records = []
        started = time.perf_counter()
        total = len(batch)
        for index, sample in enumerate(batch.samples):
            BackwardRayTracer._check_cancel(cancel)
            result = tracer.trace(
                rg.Point3d(*sample.origin), rg.Vector3d(*sample.direction), cancel)
            records.append(PathRecord.from_ray_result(sample, result))
            if progress is not None:
                progress(index + 1, total)
        return PathBatch(
            records,
            self.name,
            batch.batch_index,
            {"tracing_seconds": time.perf_counter() - started},
        )

    def trace(self, scene, sampler, options=None, cancel=None, progress=None):
        """Trace every sample; intended for correctness cases, not benchmarks."""
        options = options or TraceOptions()
        records = []
        batches = 0
        completed = 0
        started = time.perf_counter()
        for batch in sampler.batches(options.batch_rays, cancel):
            def batch_progress(done, total):
                if progress is not None:
                    progress(completed + done, sampler.total_ray_count)

            result = self.trace_batch(
                scene, batch, options, cancel, batch_progress)
            records.extend(result.records)
            completed += len(result)
            batches += 1
        return records, {
            "backend": self.name,
            "rays": len(records),
            "batches": batches,
            "tracing_seconds": time.perf_counter() - started,
        }

    def reconstruct(self, scene, sample, options=None):
        options = options or TraceOptions()
        tracer = BackwardRayTracer(
            scene, options.max_bounces, options.min_throughput)
        return tracer.trace(
            rg.Point3d(*sample.origin), rg.Vector3d(*sample.direction))


def trace_hemisphere(scene, detectors, samples_per_point, seed=0, options=None,
                     cancel=None, progress=None):
    """Convenience entry point sharing the exact production CPU adapter."""
    options = options or TraceOptions()
    sampler = HemisphereSampler(detectors, samples_per_point, seed)
    backend = RhinoCpuBackend()
    records, summary = backend.trace(scene, sampler, options, cancel, progress)
    summary["samples_per_point"] = sampler.samples_per_point
    summary["seed"] = sampler.seed
    return records, summary, sampler
