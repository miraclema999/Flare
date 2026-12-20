# GH_IMPORTS_BEGIN
try:
    from .core import AnalysisCancelled, Material, Scene, SolarCatalog, _model_tolerance
    from .contracts import TraceOptions
    from .events import build_events
    from .fingerprints import (detector_fingerprint, scene_fingerprints,
                               value_fingerprint)
    from .native import (STATUS_NAMES, build_event_store_from_candidates,
                         catalog_from_native, cull_targets_native,
                         cull_targets_skygrid_native, solar_catalog_native,
                         solve_glare_native, trace_targets_native)
    from .targeting import (PlaneRegistry, acceptance_from_candidates,
                            stream_culled_candidates, stream_target_candidates,
                            _sequences_for, trace_targets_cpu)
    from .results import FlareResult, make_run_id, put_result
    from .runtime import AnalysisSession
    from .gpu_runtime import GpuAnalysisSession
    from .sampling import HemisphereSampler, detectors_from_points
    from .timing import (StageTimer, process_working_set_mb, timing_log_status,
                         write_timing_record)
except (ImportError, ValueError):
    from core import AnalysisCancelled, Material, Scene, SolarCatalog, _model_tolerance
    from contracts import TraceOptions
    from events import build_events
    from fingerprints import (detector_fingerprint, scene_fingerprints,
                              value_fingerprint)
    from native import (STATUS_NAMES, build_event_store_from_candidates,
                        catalog_from_native, cull_targets_native,
                        cull_targets_skygrid_native, solar_catalog_native,
                        solve_glare_native, trace_targets_native)
    from targeting import (PlaneRegistry, acceptance_from_candidates,
                           stream_culled_candidates, stream_target_candidates,
                           _sequences_for, trace_targets_cpu)
    from results import FlareResult, make_run_id, put_result
    from runtime import AnalysisSession
    from gpu_runtime import GpuAnalysisSession
    from sampling import HemisphereSampler, detectors_from_points
    from timing import (StageTimer, process_working_set_mb, timing_log_status,
                        write_timing_record)
# GH_IMPORTS_END

import math
import os
import time

import Grasshopper as gh
import Rhino.Geometry as rg


COMPONENT_VERSION = "0.5.0"


def _optional(name, default=None):
    value = globals().get(name, default)
    return default if value is None else value


# ESC is polled through scriptcontext.escape_test, which costs about 0.3 ms
# per call in Rhino. Polling every work block added 9.4 s (5.5%) to the T0
# case, so the check is throttled to a wall-clock interval; cancellation is
# still noticed within that interval (80 ms by default).
_ESC_INTERVAL = max(0.0, float(os.environ.get("FLARE_ESC_INTERVAL_MS", "80"))) / 1000.0
_esc_state = {"next": 0.0, "value": False}


def _cancelled():
    if _ESC_INTERVAL > 0.0:
        now = time.perf_counter()
        if now < _esc_state["next"]:
            return _esc_state["value"]
        _esc_state["next"] = now + _ESC_INTERVAL
    try:
        import scriptcontext
        value = bool(scriptcontext.escape_test(False))
    except (ImportError, AttributeError):
        value = False
    _esc_state["value"] = value
    return value


_cancel_meter = {"calls": 0, "seconds": 0.0}
_stage_cancel = [0.0, ""]


def _begin(name):
    """Open a stage and remember the ESC polling spent so far."""
    _stage_cancel[0] = _cancel_meter["seconds"]
    _stage_cancel[1] = name
    _timer.start(name)


def _end():
    """Close the stage; file its ESC polling time as a nested detail."""
    _timer.stop()
    _timer.detail("esc_poll_in_" + _stage_cancel[1],
                  _cancel_meter["seconds"] - _stage_cancel[0])


def _timed_cancel():
    """_cancelled with call count and wall time; same result, never numeric."""
    started = time.perf_counter()
    try:
        return _cancelled()
    finally:
        _cancel_meter["calls"] += 1
        _cancel_meter["seconds"] += time.perf_counter() - started


def _timing_lines(timer, log):
    """Report block: stage partition, native split of the target stage, caches."""
    rows = timer.lines()
    details = timer.details
    rows.append(
        "Target stage native calls: %d in %d GPU batches; GPU submissions %d "
        "(fence wait %.6f s); Rust buffer/dispatch/readback/assemble "
        "%.6f/%.6f/%.6f/%.6f s" % (
            timer.counts.get("target_native_calls", 0),
            int(details.get("target_native.batches", 0)),
            int(details.get("target_native.submit_count", 0)),
            details.get("target_native.submit_wait_seconds", 0.0),
            details.get("target_native.buffer_seconds", 0.0),
            details.get("target_native.dispatch_seconds", 0.0),
            details.get("target_native.readback_seconds", 0.0),
            details.get("target_native.assemble_seconds", 0.0)))
    rows.append(
        "Per-call Python tables: pack_targets %.6f s, triangle-group table "
        "%.6f s" % (
            details.get("target_native.pack_targets_seconds", 0.0),
            details.get("target_native.face_group_seconds", 0.0)))
    rows.append(
        "Work: %d detectors x %d sequences x %d catalog samples = %d time blocks; "
        "%d target rays; %d paths; %d events" % (
            timer.counts.get("detectors", 0),
            timer.counts.get("sequences", 0),
            timer.counts.get("catalog_samples", 0),
            timer.counts.get("work_units", 0),
            timer.counts.get("targets", 0),
            timer.counts.get("paths", 0),
            timer.counts.get("events", 0)))
    rows.append("Cache: scene %s, catalog %s, coarse %s, native scene %s, targets %s"
                % tuple("hit" if timer.flags.get(name + "_cache_hit") else "build"
                        for name in ("scene", "catalog", "coarse", "native_scene",
                                     "target")))
    rows.append(
        "ESC polling: %d checks in %.6f s (inside catalog %.6f s, coarse trace "
        "%.6f s)" % (
            details.get("cancel_checks", 0),
            details.get("cancel_check_seconds", 0.0),
            details.get("esc_poll_in_catalog", 0.0),
            details.get("esc_poll_in_coarse_trace", 0.0)))
    rows.append("Timing log: %s" % timing_log_status(log))
    return rows


def _message(text):
    component = globals().get("ghenv")
    if component is not None:
        component.Component.Message = text


def _parse_material(definition, index):
    if isinstance(definition, Material):
        return definition
    parts = [part.strip() for part in str(definition).split("|")]
    if len(parts) == 2:
        tag = "material_%d" % index
        model, value = parts
    elif len(parts) == 3:
        tag, model, value = parts
    else:
        raise ValueError("Material definitions use model|value or tag|model|value")
    return Material(tag, model, float(value))


def _mapping(value):
    if value is None:
        return None
    if hasattr(value, "Branches"):
        return [list(branch) for branch in value.Branches]
    return list(value)


def _ints(name):
    value = _optional(name)
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return [int(value)]
    return [int(item) for item in value]


def _broadcast(values, count, default, name):
    values = list(values or [])
    if not values:
        values = [default]
    if len(values) == 1 and count > 1:
        values = values * count
    if len(values) != count:
        raise ValueError("%s needs one value or one per detection point" % name)
    return values


def _session(backend):
    import scriptcontext
    component = globals().get("ghenv")
    identity = str(component.Component.InstanceGuid) if component is not None else "standalone"
    key = "Flare.Solver.%s.%s:%s" % (COMPONENT_VERSION, backend, identity)
    session = scriptcontext.sticky.get(key)
    if session is None:
        session = (GpuAnalysisSession(_optional("engine_", None))
                   if backend == "gpu" else AnalysisSession())
        scriptcontext.sticky[key] = session
    return session


def _empty():
    return {"run_id": "", "detector_count": 0, "ray_count": 0,
            "match_count": 0, "event_count": 0, "status_counts": [],
            "report": "Set _run=True to execute Flare."}


def _publish(values):
    for name, value in values.items():
        globals()[name] = value


component = globals().get("ghenv")
if component is not None:
    component.Component.Name = "Flare Reverse Glare Solver"
    component.Component.NickName = "FlareSolver"
    component.Component.Message = COMPONENT_VERSION
    component.Component.Category = "Flare"
    component.Component.SubCategory = "Engine"
    component.Component.AdditionalHelpFromDocStrings = "2"


backend = str(_optional("backend_", "gpu")).strip().lower()
if backend not in ("cpu", "gpu"):
    raise ValueError("backend_ must be 'cpu' or 'gpu'")
if backend == "cpu" and os.environ.get("FLARE_ALLOW_CPU") != "1":
    raise ValueError(
        "The CPU backend is a test-only RhinoCommon reference path and is far "
        "slower; use backend_='gpu'. Set FLARE_ALLOW_CPU=1 only for minimal "
        "golden-reference comparisons.")
session = _session(backend)

if not bool(_optional("_run", False)):
    _publish(session.last_outputs if getattr(session, "last_outputs", None) else _empty())
else:
    started = time.perf_counter()
    _timer = StageTimer("solver")
    _memory_before = process_working_set_mb()
    _cancel_meter["calls"] = 0
    _cancel_meter["seconds"] = 0.0
    _timer.flag("backend", backend)
    _timer.flag("cold_build", True)  # cleared if every cache domain hits
    _begin("inputs")
    session.engine_path = _optional("engine_", None)
    points = list(_optional("_points", []))
    detectors = detectors_from_points(points, list(_optional("_directions", [])))
    count = len(detectors)
    eye_directions = _broadcast(
        list(_optional("_eye_directions", [])), count, None, "_eye_directions")
    if any(value is None for value in eye_directions):
        raise ValueError("Connect _eye_directions for glare classification")
    eye_directions = [(float(value[0]), float(value[1]), float(value[2]))
                      for value in eye_directions]
    target_ids = _broadcast(
        list(_optional("_target_ids", [])), count, None, "_target_ids")
    target_ids = [("detector_%d" % index if value is None else str(value))
                  for index, value in enumerate(target_ids)]
    target_types = [str(value).lower() for value in _broadcast(
        list(_optional("_target_types", [])), count, "window", "_target_types")]
    samples = int(_optional("samples_", 64))
    seed = int(_optional("seed_", 0))
    time_step = float(_optional("time_step_minutes_", 1.0))
    if not 0.0 < time_step <= 1.0:
        raise ValueError("Continuous glare analysis requires 0 < time_step_minutes_ <= 1")

    material_values = list(_optional("_materials", [])) or ["fresnel_single|1.52"]
    materials = [_parse_material(value, index)
                 for index, value in enumerate(material_values)]
    meshes = list(_optional("_meshes", []))
    mapping = _mapping(_optional("_face_materials"))
    tolerance = _model_tolerance()
    _end()
    _begin("scene_fingerprint")
    scene_keys = scene_fingerprints(meshes, materials, mapping, tolerance)
    _end()
    _begin("scene_build")
    scene, _scene_hit = session.scene_for(
        scene_keys, lambda: Scene(meshes, materials, mapping, tolerance))
    _end()
    _timer.flag("scene_cache_hit", bool(_scene_hit))
    _timer.count("meshes", len(meshes))
    if backend == "gpu":
        # First use of a session creates the Vulkan device and pipelines;
        # before the catalog so a native catalog can use the module.
        _begin("engine_init")
        session.engine
        _end()
    _begin("catalog")

    location = [_optional(name) for name in
                ("_year", "_latitude", "_longitude", "_timezone")]
    if any(value is None for value in location):
        raise ValueError("Connect year, latitude, longitude and timezone")
    year, latitude, longitude = int(location[0]), float(location[1]), float(location[2])
    timezone = float(location[3])
    months, days, hours = _ints("months_"), _ints("days_"), _ints("hours_")
    min_altitude = float(_optional("min_altitude_", 0.0))
    catalog_key = value_fingerprint("catalog.minutes", (
        year, latitude, longitude, timezone, months, days, hours,
        min_altitude, time_step))
    # 0.6.0 defaults: GPU runs use the native pipeline and its native catalog;
    # FLARE_PIPELINE=legacy or FLARE_NATIVE_SOLAR=0 remain explicit A/B
    # switches. A CPU backend keeps the RhinoCommon golden path.
    pipeline_env = os.environ.get("FLARE_PIPELINE", "").strip().lower()
    pipeline = pipeline_env or ("native" if backend == "gpu" else "legacy")
    native_env = os.environ.get("FLARE_NATIVE_SOLAR")
    native_solar = ((native_env.strip() == "1") if native_env is not None
                    else pipeline == "native")
    if pipeline == "native" and not native_solar:
        pipeline = "legacy"
    if native_solar:
        _catalog_handle, _catalog_native = solar_catalog_native(
            year, latitude, longitude, timezone, months, days, hours,
            min_altitude, time_step)
        catalog, _catalog_objects = catalog_from_native(_catalog_handle, time_step)
        _catalog_hit = False
        _timer.detail("catalog.native_seconds", _catalog_native["native_seconds"])
        _timer.detail("catalog.object_seconds", _catalog_objects)
    else:
        catalog, _catalog_hit = session.catalog_for(catalog_key, lambda: SolarCatalog.generate(
            year, latitude, longitude, timezone, months=months, days=days, hours=hours,
            min_altitude=min_altitude, time_step_minutes=time_step,
            cancel=_timed_cancel))
    _end()
    _timer.flag("catalog_cache_hit", bool(_catalog_hit))
    _timer.count("catalog_samples", len(catalog))
    _timer.count("detectors", count)
    options = TraceOptions(
        max_bounces=int(_optional("max_bounces_", 3)),
        min_throughput=float(_optional("min_throughput_", 0.001)),
        batch_rays=int(_optional("batch_rays_", 500000)))
    solar_disk_degrees = float(_optional("solar_disk_degrees_", 0.266))
    if not 0.0 < solar_disk_degrees <= 1.0:
        raise ValueError("solar_disk_degrees_ must be within (0, 1]")
    max_distance = float(_optional("max_distance_", 0.0))
    if not math.isfinite(max_distance) or max_distance < 0.0:
        raise ValueError("max_distance_ must be a finite non-negative number")

    try:
        _begin("registry")
        registry = PlaneRegistry(scene)
        _end()
        _timer.count("source_faces", scene.source_face_count)
        _timer.count("triangles", scene.triangle_count)
        _timer.count("plane_groups", len(registry.groups))
        _timer.count("planar_faces", registry.planar_face_count)
        _timer.count("warped_faces", registry.warped_face_count)
        if options.max_bounces >= 2:
            _scene_builds = session.counters.get("native_scene_builds", 0)
            _begin("coarse_trace")
            coarse_records, trace_summary, sampler, trace_key = session.trace_for(
                scene, detectors, samples, seed, options, scene_keys["scene"],
                cancel=_timed_cancel,
                progress=lambda done, total: _message("%s topology %d/%d" %
                                                       (backend.upper(), done, total)))
            _end()
            _timer.flag("coarse_cache_hit", bool(trace_summary.get("trace_cache_hit")))
            _timer.count("coarse_rays", trace_summary["rays"])
            _timer.merge("coarse_trace.", trace_summary.get("timing", {}))
            _timer.merge("coarse_trace.", trace_summary.get("rust", {}))
            if session.counters.get("native_scene_builds", 0) > _scene_builds:
                # The first trace built the resident scene (BLAS): account it
                # under native_scene rather than inside the coarse trace.
                _scene_timing = session.last_native_scene_timing
                _timer.relocate("coarse_trace", "native_scene",
                                sum(_scene_timing.values()))
                _timer.merge("native_scene.", _scene_timing)
                _timer.detail("native_scene.rust_acceleration_seconds",
                              trace_summary.get("acceleration_seconds", 0.0))
                _timer.detail("native_scene.rust_scene_upload_seconds",
                              trace_summary.get("upload_seconds", 0.0))
                _timer.flag("native_scene_cache_hit", False)
        else:
            # One reflection cannot exceed the single-plane sequences the
            # registry already enumerates, so the coarse discovery trace would
            # be dead work; skip it and keep the deterministic trace key.
            detector_key = detector_fingerprint(detectors)
            trace_key = value_fingerprint("trace", (
                scene_keys["scene"], detector_key, samples, seed,
                options.max_bounces, options.min_throughput))
            sampler = HemisphereSampler(detectors, samples, seed)
            trace_summary = {
                "backend": "skipped-coarse", "rays": 0, "batches": 0,
                "tracing_seconds": 0.0, "trace_cache_hit": False,
                "detector_fingerprint": detector_key,
                "samples_per_point": samples, "seed": seed,
                "current_tracing_seconds": 0.0,
            }
        if backend == "gpu":
            _scene_builds = session.counters.get("native_scene_builds", 0)
            _begin("native_scene")
            native_scene = session.native_scene_for(scene, scene_keys["scene"])
            _end()
            if session.counters.get("native_scene_builds", 0) > _scene_builds:
                _timer.merge("native_scene.", session.last_native_scene_timing)
                _timer.flag("native_scene_cache_hit", False)
            elif "native_scene_cache_hit" not in _timer.flags:
                _timer.flag("native_scene_cache_hit", True)

            def trace_block(block):
                return trace_targets_native(
                    native_scene, scene, detectors, block, options,
                    accept_sequences=True, registry=registry)
        else:
            def trace_block(block):
                return trace_targets_cpu(
                    scene, block, detectors, options, cancel=_timed_cancel)
        max_targets = _optional("max_targets_", None)
        if max_targets is not None:
            max_targets = int(max_targets)
            if max_targets <= 0:
                max_targets = None

        def target_progress(done, total):
            _message("%s targets %d/%d" % (backend.upper(), done, total))

        target_key = value_fingerprint("target.candidates", (
            scene_keys["scene"], detector_fingerprint(detectors), catalog_key,
            trace_key, options.max_bounces, options.min_throughput,
            float(max_distance)))

        if pipeline not in ("legacy", "cpu_cull", "skygrid", "native"):
            raise ValueError(
                "FLARE_PIPELINE must be 'legacy', 'cpu_cull', 'skygrid' or 'native'")
        if pipeline in ("cpu_cull", "skygrid", "native") and backend != "gpu":
            raise ValueError(
                "FLARE_PIPELINE=%s requires backend_='gpu' (ABI 3 module)" % pipeline)
        if pipeline in ("skygrid", "native") and not native_solar:
            raise ValueError(
                "FLARE_PIPELINE=%s requires FLARE_NATIVE_SOLAR=1 (catalog handle)"
                % pipeline)
        native_events = None

        def build_candidates():
            if pipeline in ("cpu_cull", "skygrid", "native"):
                sequences = _sequences_for(coarse_records, registry)
                if pipeline == "native":
                    target_type_codes = [
                        0 if str(value).lower() == "window" else 1
                        for value in target_types]
                    native_candidates, native_events, loop = solve_glare_native(
                        native_scene, scene, registry, detectors, sequences,
                        _catalog_handle, eye_directions, target_type_codes,
                        options, solar_disk_degrees, time_step, max_distance,
                        int(os.environ.get("FLARE_CHUNK_DETECTORS", "128")),
                        cancel=_timed_cancel, progress=target_progress)
                    _timer.detail("cull.native_seconds", loop["cull_seconds"])
                    _timer.detail("trace.native_seconds", loop["tracing_seconds"])
                    _timer.detail("trace.readback_seconds", loop["readback_seconds"])
                    _timer.detail("trace.assemble_seconds", loop["assemble_seconds"])
                    _timer.detail("trace.upload_seconds", loop["upload_seconds"])
                    _timer.detail("trace.acceleration_seconds",
                                  loop["acceleration_seconds"])
                    _timer.detail("target.build_seconds", loop["build_seconds"])
                    _timer.detail("candidate.store_bytes",
                                  loop["candidate_memory_bytes"])
                    _timer.detail("event.store_bytes", loop["event_memory_bytes"])
                    _timer.flag("candidates_retained", bool(loop["retained"]))
                    _timer.count("culled_candidates", loop["candidates"])
                    status_counts = {}
                    for index, count in enumerate(loop["status_counts"]):
                        if count:
                            status_counts[STATUS_NAMES[index]] = count
                    summary = {
                        "backend": "vulkan-native-loop",
                        "sequence_count": len(sequences),
                        "targets": loop["candidates"],
                        "accepted": loop["accepted"],
                        "sequence_rejected": loop["sequence_rejected"],
                        "rejected_angle": 0,
                        "max_angle_error": loop["max_angle_error"],
                        "status_counts": status_counts,
                        "target_seconds": loop["total_seconds"],
                        "timing": {
                            "generate": loop["cull_seconds"] + loop["build_seconds"],
                            "native": (loop["tracing_seconds"] +
                                       loop["readback_seconds"] +
                                       loop["assemble_seconds"]),
                            "decode": 0.0, "collect": 0.0, "overhead": 0.0,
                            "pack": loop["pack_seconds"] + loop["face_group_seconds"],
                            "trace_other": 0.0},
                        "timing_detail": {
                            "chunks": loop["chunks"],
                            "candidate_memory_bytes": loop["candidate_memory_bytes"]},
                        "native_calls": loop["chunks"],
                        "blocks": loop["chunks"],
                        "work_units": loop["candidates"],
                        "streaming_seconds": loop["total_seconds"],
                        "culled_candidates": loop["candidates"],
                        "native_events": native_events,
                        "detectors_skipped": int(loop["detectors_skipped"]),
                        "retained": bool(loop["retained"]),
                        "solar_disk": float(solar_disk_degrees),
                        "sequences": sequences,
                    }
                    return native_candidates, summary
                if pipeline == "skygrid":
                    candidates_culled, cull_timing = cull_targets_skygrid_native(
                        scene, registry, detectors, _catalog_handle, sequences)
                else:
                    candidates_culled, cull_timing = cull_targets_native(
                        scene, registry, detectors, catalog, sequences)
                _timer.detail("cull.pack_seconds", cull_timing["pack_seconds"])
                _timer.detail("cull.native_seconds", cull_timing["native_seconds"])
                _timer.count("culled_candidates", cull_timing["count"])
                return stream_culled_candidates(
                    scene, detectors, catalog, registry, sequences, options,
                    cull=lambda _sequences: candidates_culled,
                    trace_block=trace_block, cancel=_timed_cancel,
                    progress=target_progress,
                    precomputed_seconds=(cull_timing["pack_seconds"] +
                                         cull_timing["native_seconds"]))
            return stream_target_candidates(
                scene, detectors, catalog, coarse_records, registry, options,
                trace_block=trace_block, cancel=_timed_cancel,
                progress=target_progress, max_targets=max_targets)

        _mark = time.perf_counter()
        (candidates, target_summary), target_cache_hit = session.candidates_for(
            target_key, build_candidates)
        _lookup_seconds = time.perf_counter() - _mark
        # Copy before mutating: the cached dict must stay pristine for reuse.
        target_summary = dict(target_summary)
        _timer.flag("target_cache_hit", bool(target_cache_hit))
        _timer.flag("cold_build", not target_cache_hit)
        # Wall time of the whole candidate lookup/build call and of the
        # streaming inside it, to check the per-piece split against. On a
        # cache hit the cached streaming time describes an older solve.
        _timer.detail("target_call_seconds", _lookup_seconds)
        _timer.detail("target_streaming_seconds",
                      0.0 if target_cache_hit else
                      target_summary.get("streaming_seconds", 0.0))
        _timer.count("sequences", target_summary.get("sequence_count", 0))
        _timer.count("targets", target_summary.get("targets", 0))
        _timer.count("work_units", target_summary.get("work_units", 0))
        _timer.count("target_native_calls", target_summary.get("native_calls", 0))
        if target_cache_hit:
            # The cached timing describes the build run, not this solve.
            _timer.add("target_cache_lookup", _lookup_seconds)
        else:
            _stage_timing = target_summary.get("timing", {})
            for _name in ("generate", "overhead", "pack", "native", "decode",
                          "collect", "trace_other"):
                _timer.add("target_" + _name, _stage_timing.get(_name, 0.0))
            _timer.merge("target_native.", target_summary.get("timing_detail", {}))
        _begin("acceptance")
        if pipeline == "native":
            native_events = target_summary.get("native_events")
            previous_disk = float(target_summary.get("solar_disk", solar_disk_degrees))
            retained = bool(target_summary.get("retained", False))
            if target_cache_hit and abs(previous_disk - solar_disk_degrees) > 0.0:
                if retained:
                    native_events, accept_info = build_event_store_from_candidates(
                        candidates, solar_disk_degrees)
                    _timer.detail("native_accept_seconds",
                                  accept_info["accept_seconds"])
                else:
                    # Streamed candidates are gone; the new disk needs a trace.
                    candidates, target_summary = build_candidates()
                    target_summary = dict(target_summary)
                    target_cache_hit = False
                    native_events = target_summary.get("native_events")
            if native_events is None:
                raise RuntimeError("native solve returned no event store")
            paths = []
            accepted_events = int(native_events.count)
            acceptance = {
                "targets": target_summary["targets"],
                "accepted": accepted_events,
                "rejected_angle": target_summary["targets"] - accepted_events,
                "unique_paths": accepted_events,
                "max_angle_error": target_summary["max_angle_error"],
                "solar_disk_degrees": solar_disk_degrees,
            }
            _timer.detail("event_memory_bytes", int(native_events.memory_bytes))
            _timer.detail("candidates_retained", retained)
        else:
            paths, acceptance = acceptance_from_candidates(
                candidates, catalog, detectors, solar_disk_degrees)
        _end()
        _timer.count("paths", acceptance["unique_paths"])
        target_summary["rejected_sequence"] = target_summary.pop("sequence_rejected")
        target_summary.update(acceptance)
        target_summary["target_cache_hit"] = target_cache_hit
        target_summary["current_target_seconds"] = (
            0.0 if target_cache_hit else
            target_summary.get("target_seconds", 0.0))
    except AnalysisCancelled:
        _publish(session.last_outputs or _empty())
    else:
        metadata = {
            "year": year, "latitude": latitude, "longitude": longitude,
            "timezone": timezone, "time_step_minutes": time_step,
            "backend": backend, "solver_version": COMPONENT_VERSION,
            "eye_directions": eye_directions, "target_ids": target_ids,
            "target_types": target_types, "max_bounces": options.max_bounces,
            "solar_disk_degrees": solar_disk_degrees,
            "targeting_mode": "analytic-target-paths",
        }
        if max_distance > 0.0:
            # Only present when the user sets a cutoff, so default runs keep
            # the 0.5.0 run_id fingerprints.
            metadata["max_distance"] = max_distance
        sensor_mesh = _optional("_sensor_mesh")
        sensor_offsets = []
        sensor_spread = None
        sensor_max_offset = None
        if sensor_mesh is not None:
            if sensor_mesh.Faces.Count != count:
                raise ValueError(
                    "_sensor_mesh face count must equal detection point count")
            for face_index in range(sensor_mesh.Faces.Count):
                centroid = sensor_mesh.Faces.GetFaceCenter(face_index)
                sensor_offsets.append(
                    centroid.DistanceTo(rg.Point3d(*detectors[face_index].position)))
            # A deliberate uniform offset is fine; a scattered one suggests the
            # face order does not match the point order. Report, do not fail:
            # the distances themselves are the diagnostic.
            sensor_spread = max(sensor_offsets) - min(sensor_offsets)
            sensor_max_offset = max(sensor_offsets)
        _begin("events")
        if pipeline == "native":
            events = []
            event_count = int(native_events.count)
        else:
            events = build_events(paths, detectors, eye_directions, target_ids,
                                  target_types, time_step)
            event_count = len(events)
        _end()
        _begin("result")
        run_id = make_run_id(trace_key, catalog_key, metadata)
        result = FlareResult(
            run_id, detectors, catalog, events, paths, eye_directions,
            target_ids, target_types, time_step,
            sensor_mesh=sensor_mesh, metadata=metadata,
            scene=scene, sampler=sampler, trace_options=options,
            native_event=native_events,
            native_candidates=(candidates if pipeline == "native" else None),
            native_catalog=_catalog_handle if pipeline == "native" else None,
            sequences=target_summary.get("sequences"))
        put_result(result)
        _end()
        counts = target_summary.get("status_counts", {})
        output = {
            "run_id": run_id,
            "detector_count": count,
            "ray_count": trace_summary["rays"],
            "match_count": acceptance["unique_paths"],
            "event_count": event_count,
            "status_counts": ["%s:%d" % (name, counts[name])
                              for name in sorted(counts)],
            "report": (
                "Flare Reverse Glare Solver %s\nBackend: %s\nPipeline: %s (ABI 3)\n"
                "Detectors: %d; coarse topology rays: %d; reflected events: %d\n"
                "Target sequences: %d; target rays: %d; accepted paths: %d\n"
                "Source faces: %d; plane groups: %d\n"
                "Planar faces: %d; warped faces handled per triangle: %d\n"
                "Solar disk radius: %.9g deg; max accepted angle: %.9g deg\n"
                "Rejected by sequence: %d; rejected by solar disk: %d\n"
                "Detectors skipped by max_distance_: %d\n"
                "Target candidates cache: %s\n"
                "Time step: %.6g min; max bounces: %d\n"
                "Sensor mesh: max face-to-point offset %.6g; spread %.6g\n"
                "No RTree angular matching is used in this mode. B=rho*E/pi; "
                "window and driver rules use slight+strong events."
            ) % (
                COMPONENT_VERSION, target_summary.get("backend", backend),
                pipeline, count, trace_summary["rays"], event_count,
                target_summary["sequence_count"], target_summary["targets"],
                target_summary["accepted"], scene.source_face_count,
                len(registry.groups), registry.planar_face_count,
                registry.warped_face_count, solar_disk_degrees,
                target_summary["max_angle_error"],
                target_summary["rejected_sequence"], target_summary["rejected_angle"],
                target_summary.get("detectors_skipped", 0),
                "hit" if target_summary["target_cache_hit"] else "build",
                time_step, options.max_bounces,
                (sensor_max_offset if sensor_max_offset is not None else -1.0),
                (sensor_spread if sensor_spread is not None else -1.0)),
        }
        _timer.count("events", event_count)
        _timer.detail("cancel_checks", _cancel_meter["calls"])
        _timer.detail("cancel_check_seconds", _cancel_meter["seconds"])
        _memory_after = process_working_set_mb()
        _timer.detail("process_working_set_mb_after", _memory_after)
        _timer.detail("process_working_set_delta_mb",
                      None if _memory_before is None or _memory_after is None
                      else _memory_after - _memory_before)
        _timing_record = _timer.record(
            version=COMPONENT_VERSION, run_id=run_id,
            time_step_minutes=time_step, max_bounces=options.max_bounces,
            # The model tolerance enters the scene fingerprint and the ray
            # epsilon, so records are only comparable when it is equal.
            model_tolerance=tolerance, samples_per_point=samples, seed=seed,
            time_block=target_summary.get("time_block"),
            batch_rays=options.batch_rays)
        _timing_log = write_timing_record(_timing_record)
        _rows = _timing_lines(_timer, _timing_log)
        _previous = getattr(session, "first_pass_rows", None)
        if (target_cache_hit and _previous is not None
                and _previous.get("run_id") == run_id):
            # Grasshopper solves the component again in the same solution and
            # that pass reuses every cache. Keep the first-pass table on display
            # so the report does not suggest the solve took two milliseconds.
            _rows = [
                "This pass reused every cache: %.6f s. "
                "First pass of this run (%s):" % (
                    _timer.wall(), _previous.get("written"))]
            _rows += _previous["rows"]
        else:
            session.first_pass_rows = {
                "run_id": run_id, "rows": _rows,
                "written": _timing_record["written"]}
        output["report"] += "\n" + "\n".join(_rows)
        output["report"] += "\nTotal solver seconds: %.6f" % (time.perf_counter() - started)
        session.last_outputs = output
        _publish(output)
        _message("%s / %d events" % (run_id, event_count))
