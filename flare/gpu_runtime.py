"""GPU session sharing Flare's CPU solar matching and physical-path reduction."""

from __future__ import print_function

# GH_IMPORTS_BEGIN
try:
    from .core import BackwardRayTracer
    from .fingerprints import detector_fingerprint, value_fingerprint
    from .native import create_native_scene_timed, load_engine, trace_native
    from .runtime import AnalysisSession
    from .sampling import HemisphereSampler
except (ImportError, ValueError):
    from core import BackwardRayTracer
    from fingerprints import detector_fingerprint, value_fingerprint
    from native import create_native_scene_timed, load_engine, trace_native
    from runtime import AnalysisSession
    from sampling import HemisphereSampler
# GH_IMPORTS_END


class GpuAnalysisSession(AnalysisSession):
    def __init__(self, engine_path=None):
        super(GpuAnalysisSession, self).__init__()
        self.engine_path = engine_path
        self._engine = None
        self._native_scene = None
        self._native_scene_key = None
        # Wall split of the last resident scene build; diagnostic only.
        self.last_native_scene_timing = {}

    @property
    def engine(self):
        if self._engine is None:
            self._engine = load_engine(self.engine_path)
        return self._engine

    def native_scene_for(self, scene, scene_key):
        hit = self._native_scene is not None and self._native_scene_key == scene_key
        counter = "native_scene_hits" if hit else "native_scene_builds"
        self.counters[counter] = self.counters.get(counter, 0) + 1
        if not hit:
            self._native_scene, self.last_native_scene_timing = \
                create_native_scene_timed(self.engine, scene)
            self._native_scene_key = scene_key
        return self._native_scene

    def trace_for(self, scene, detectors, samples_per_point, seed, options,
                  scene_key, cancel=None, progress=None):
        detector_key = detector_fingerprint(detectors)
        key = value_fingerprint("trace.gpu", (
            scene_key, detector_key, int(samples_per_point), int(seed),
            options.max_bounces, options.min_throughput,
        ))
        sampler = HemisphereSampler(detectors, samples_per_point, seed)

        def build():
            BackwardRayTracer._check_cancel(cancel)
            if progress is not None:
                progress(0, sampler.total_ray_count)
            native_scene = self.native_scene_for(scene, scene_key)
            result = trace_native(native_scene, scene, sampler, options)
            BackwardRayTracer._check_cancel(cancel)
            if progress is not None:
                progress(sampler.total_ray_count, sampler.total_ray_count)
            return result

        (records, summary), hit = self._get("trace", key, build)
        summary = dict(summary)
        summary["trace_cache_hit"] = hit
        summary["detector_fingerprint"] = detector_key
        summary["samples_per_point"] = int(samples_per_point)
        summary["seed"] = int(seed)
        summary["current_tracing_seconds"] = (
            0.0 if hit else summary.get("tracing_seconds", 0.0))
        summary["current_decode_seconds"] = (
            0.0 if hit else summary.get("decode_seconds", 0.0))
        return records, summary, sampler, key
