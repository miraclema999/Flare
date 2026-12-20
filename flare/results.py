"""In-memory Flare result registry shared by solver and lightweight readers."""

from __future__ import print_function

import time

# GH_IMPORTS_BEGIN
try:
    from .fingerprints import value_fingerprint
except (ImportError, ValueError):
    from fingerprints import value_fingerprint
# GH_IMPORTS_END


REGISTRY_KEY = "Flare.ResultStore.v1"


def _registry():
    import scriptcontext
    registry = scriptcontext.sticky.get(REGISTRY_KEY)
    if registry is None:
        registry = {}
        scriptcontext.sticky[REGISTRY_KEY] = registry
    return registry


class FlareResult(object):
    def __init__(self, run_id, detectors, catalog, events, unique_paths,
                 eye_directions, target_ids, target_types, time_step_minutes,
                 sensor_mesh=None, metadata=None, scene=None, sampler=None,
                 trace_options=None, native_event=None, native_candidates=None,
                 native_catalog=None, sequences=None):
        self.run_id = str(run_id)
        self.detectors = list(detectors)
        self.catalog = catalog
        self.events = list(events)
        self.unique_paths = list(unique_paths)
        self.eye_directions = list(eye_directions)
        self.target_ids = list(target_ids)
        self.target_types = list(target_types)
        self.time_step_minutes = float(time_step_minutes)
        self.sensor_mesh = sensor_mesh.Duplicate() if sensor_mesh is not None else None
        self.metadata = dict(metadata or {})
        self.scene = scene
        self.sampler = sampler
        self.trace_options = trace_options
        # Native M4 handles. The event store answers Annual/HOY, the candidate
        # store keeps solar_disk re-acceptance trace-free.
        self.native_event = native_event
        self.native_candidates = native_candidates
        self.native_catalog = native_catalog
        # Analytic target sequences of this solve; detail previews re-trace
        # only the selected (detector, time) pairs through them.
        self.sequences = list(sequences or [])
        self.created_unix = time.time()

    @property
    def detector_count(self):
        return len(self.detectors)

    @property
    def event_count(self):
        if self.native_event is not None:
            return int(self.native_event.count)
        return len(self.events)


def _native_bytes(result):
    total = 0
    for name in ("native_event", "native_candidates"):
        handle = getattr(result, name, None)
        if handle is not None:
            try:
                total += int(handle.memory_bytes)
            except (AttributeError, RuntimeError):
                pass
    return total


def _release_native(result):
    for name in ("native_event", "native_candidates"):
        handle = getattr(result, name, None)
        if handle is not None:
            try:
                handle.release()
            except (AttributeError, RuntimeError):
                pass


def _store_budget_bytes():
    import os
    try:
        megabytes = float(os.environ.get("FLARE_MAX_STORE_MB", "4096"))
    except ValueError:
        megabytes = 4096.0
    if megabytes <= 0.0:
        return None
    return int(megabytes * 1024.0 * 1024.0)


def make_run_id(trace_key, catalog_key, metadata):
    digest = value_fingerprint("flare.result", (trace_key, catalog_key, metadata))
    return "FLR-" + digest[:24]


def put_result(result):
    registry = _registry()
    registry[result.run_id] = result
    # Bound process memory without invalidating the most recent readers: at
    # most eight results and, when the native stores are present, a byte
    # budget covering candidates plus events (T3 runs about 2.2 GB each).
    budget = _store_budget_bytes()

    def over_budget():
        if budget is None:
            return False
        return sum(_native_bytes(item) for item in registry.values()) > budget

    while len(registry) > 8 or over_budget():
        if len(registry) <= 1:
            break
        oldest = min(registry.values(), key=lambda item: item.created_unix)
        if oldest.run_id == result.run_id:
            # Never evict the result that was just stored.
            others = [item for item in registry.values()
                      if item.run_id != result.run_id]
            oldest = min(others, key=lambda item: item.created_unix)
        _release_native(oldest)
        del registry[oldest.run_id]
    return result.run_id


def get_result(run_id):
    key = str(run_id).strip()
    result = _registry().get(key)
    if result is None:
        raise ValueError("Unknown or expired Flare run_id: %s" % key)
    return result


def sensor_mesh_or_none(result):
    return result.sensor_mesh.Duplicate() if result.sensor_mesh is not None else None
