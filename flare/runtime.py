"""Single-entry domain caches with explicit keys and instrumentation."""

from __future__ import print_function

# GH_IMPORTS_BEGIN
try:
    from .core import SunMatcher
    from .contracts import TraceOptions
    from .cpu import RhinoCpuBackend
    from .fingerprints import detector_fingerprint, value_fingerprint
    from .reduction import reduce_paths
    from .sampling import HemisphereSampler
except (ImportError, ValueError):
    from core import SunMatcher
    from contracts import TraceOptions
    from cpu import RhinoCpuBackend
    from fingerprints import detector_fingerprint, value_fingerprint
    from reduction import reduce_paths
    from sampling import HemisphereSampler
# GH_IMPORTS_END


class AnalysisSession(object):
    """Per-component state; only the latest value of each domain is retained."""

    def __init__(self):
        self._keys = {}
        self._values = {}
        self.counters = {}
        self.last_outputs = None
        self.geometry_key = None
        self.material_key = None

    def _get(self, domain, key, builder):
        hit = domain in self._values and self._keys[domain] == key
        counter = domain + ("_hits" if hit else "_builds")
        self.counters[counter] = self.counters.get(counter, 0) + 1
        if hit:
            return self._values[domain], True
        value = builder()
        self._keys[domain] = key
        self._values[domain] = value
        return value, False

    def scene_for(self, keys, builder):
        self.geometry_key = keys["geometry"]
        self.material_key = keys["material"]
        return self._get("scene", keys["scene"], builder)

    def catalog_for(self, key, builder):
        return self._get("catalog", key, builder)

    def candidates_for(self, key, builder):
        """Domain cache for compact target candidates (pre-solar-disk)."""
        return self._get("target_candidates", key, builder)

    def matcher_for(self, catalog_key, angle_tolerance, catalog):
        key = value_fingerprint("matcher", (catalog_key, float(angle_tolerance)))
        return self._get(
            "matcher", key, lambda: SunMatcher(catalog, angle_tolerance))

    def trace_for(self, scene, detectors, samples_per_point, seed, options,
                  scene_key, cancel=None, progress=None):
        options = options or TraceOptions()
        detector_key = detector_fingerprint(detectors)
        key = value_fingerprint("trace", (
            scene_key,
            detector_key,
            int(samples_per_point),
            int(seed),
            options.max_bounces,
            options.min_throughput,
        ))
        sampler = HemisphereSampler(detectors, samples_per_point, seed)

        def build():
            return RhinoCpuBackend().trace(
                scene, sampler, options, cancel, progress)

        (records, summary), hit = self._get("trace", key, build)
        summary = dict(summary)
        summary["trace_cache_hit"] = hit
        summary["detector_fingerprint"] = detector_key
        summary["samples_per_point"] = int(samples_per_point)
        summary["seed"] = int(seed)
        summary["current_tracing_seconds"] = (
            0.0 if hit else summary.get("tracing_seconds", 0.0))
        return records, summary, sampler, key

    def reduce(self, records, catalog, trace_key, catalog_key, angle_tolerance,
               matcher=None, cancel=None):
        if matcher is None:
            matcher, _ = self.matcher_for(catalog_key, angle_tolerance, catalog)
        key = value_fingerprint(
            "reduction", (trace_key, catalog_key, float(angle_tolerance)))
        (paths, summary), hit = self._get(
            "reduction", key,
            lambda: reduce_paths(records, catalog, angle_tolerance, matcher, cancel))
        summary = dict(summary)
        summary["reduction_cache_hit"] = hit
        summary["current_matching_seconds"] = (
            0.0 if hit else summary.get("matching_seconds", 0.0))
        return paths, summary

    def trace_and_reduce(self, scene, catalog, detectors, samples_per_point, seed,
                         options, scene_key, catalog_key, angle_tolerance,
                         cancel=None, progress=None):
        records, trace_summary, sampler, trace_key = self.trace_for(
            scene, detectors, samples_per_point, seed, options, scene_key,
            cancel, progress)
        matcher, _ = self.matcher_for(catalog_key, angle_tolerance, catalog)
        paths, reduction_summary = self.reduce(
            records, catalog, trace_key, catalog_key, angle_tolerance,
            matcher, cancel)
        return records, paths, trace_summary, reduction_summary, sampler

    def stats(self):
        return dict(self.counters)
