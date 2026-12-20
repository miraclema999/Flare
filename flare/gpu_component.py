# GH_IMPORTS_BEGIN
try:
    from .core import (AnalysisCancelled, Material, Scene, SolarCatalog,
                       _model_tolerance)
    from .contracts import TraceOptions
    from .fingerprints import scene_fingerprints, value_fingerprint
    from .preview import build_previews
    from .gpu_runtime import GpuAnalysisSession
    from .sampling import detectors_from_points
except (ImportError, ValueError):
    from core import (AnalysisCancelled, Material, Scene, SolarCatalog,
                      _model_tolerance)
    from contracts import TraceOptions
    from fingerprints import scene_fingerprints, value_fingerprint
    from preview import build_previews
    from gpu_runtime import GpuAnalysisSession
    from sampling import detectors_from_points
# GH_IMPORTS_END

import time

import Grasshopper as gh
import Rhino.Geometry as rg


COMPONENT_VERSION = "0.2.0"


def _optional(name, default=None):
    value = globals().get(name, default)
    return default if value is None else value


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
        raise ValueError(
            "Material definitions use 'model|value' or 'tag|model|value': %s" %
            definition)
    try:
        value = float(value)
    except Exception:
        raise ValueError("Material value is not numeric: %s" % definition)
    return Material(tag, model, value)


def _material_mapping(value):
    if value is None:
        return None
    if hasattr(value, "Branches"):
        return [list(branch) for branch in value.Branches]
    return list(value)


def _int_filter(name):
    value = _optional(name)
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return [int(value)]
    return [int(item) for item in value]


def _new_tree():
    return gh.DataTree[object]()


def _cancelled():
    try:
        import scriptcontext
        return bool(scriptcontext.escape_test(False))
    except (ImportError, AttributeError):
        return False


def _set_message(text):
    component = globals().get("ghenv")
    if component is not None:
        component.Component.Message = text


def _session():
    import scriptcontext
    component = globals().get("ghenv")
    identity = (str(component.Component.InstanceGuid)
                if component is not None else "standalone")
    key = "Flare.ReverseGlareGPU.%s:%s" % (COMPONENT_VERSION, identity)
    session = scriptcontext.sticky.get(key)
    if session is None:
        session = GpuAnalysisSession(_optional("engine_", None))
        scriptcontext.sticky[key] = session
    return session


def _empty_outputs():
    return {
        "paths": _new_tree(),
        "detector_ids": _new_tree(),
        "sun_times": _new_tree(),
        "sun_altitudes": _new_tree(),
        "angle_errors": _new_tree(),
        "path_gains": _new_tree(),
        "illuminances": _new_tree(),
        "hit_faces": _new_tree(),
        "support_counts": _new_tree(),
        "representative_rays": _new_tree(),
        "status_counts": [],
        "report": "Set _run to True to execute the GPU reference analysis.",
    }


def _publish(values):
    for name, value in values.items():
        globals()[name] = value


component = globals().get("ghenv")
if component is not None:
    component.Component.Name = "Flare Reverse Glare GPU"
    component.Component.NickName = "FlareRevGlare"
    component.Component.Message = COMPONENT_VERSION
    component.Component.Category = "Flare"
    component.Component.SubCategory = "GPU"
    if hasattr(component.Component, "AdditionalHelpFromDocStrings"):
        component.Component.AdditionalHelpFromDocStrings = "2"


session = _session()
_publish(_empty_outputs())

if not bool(_optional("_run", False)):
    if session.last_outputs is not None:
        idle_values = dict(session.last_outputs)
        idle_values["report"] = (
            "IDLE (last successful result kept)\n" +
            session.last_outputs["report"])
        _publish(idle_values)
else:
    started = time.time()
    point_values = list(_optional("_points", []))
    detectors = detectors_from_points(
        point_values, list(_optional("_directions", [])))
    samples_per_point = int(_optional("samples_", 256))
    seed = int(_optional("seed_", 0))

    material_values = list(_optional("_materials", []))
    if not material_values:
        material_values = ["fresnel_single|1.52"]
    material_objects = [
        _parse_material(definition, index)
        for index, definition in enumerate(material_values)
    ]
    mesh_values = list(_optional("_meshes", []))
    mapping = _material_mapping(_optional("_face_materials"))
    tolerance = _model_tolerance()

    fingerprint_started = time.time()
    scene_keys = scene_fingerprints(
        mesh_values, material_objects, mapping, tolerance)
    fingerprint_seconds = time.time() - fingerprint_started
    scene_build_seconds = [0.0]

    def build_scene():
        build_started = time.time()
        value = Scene(mesh_values, material_objects, mapping, tolerance)
        scene_build_seconds[0] = time.time() - build_started
        return value

    scene, scene_cache_hit = session.scene_for(scene_keys, build_scene)

    required_location = [_optional(name) for name in
                         ("_year", "_latitude", "_longitude", "_timezone")]
    if any(value is None for value in required_location):
        raise ValueError("Connect _year, _latitude, _longitude and _timezone")
    year = int(required_location[0])
    latitude = float(required_location[1])
    longitude = float(required_location[2])
    timezone = float(required_location[3])
    months = _int_filter("months_")
    days = _int_filter("days_")
    hours = _int_filter("hours_")
    minutes = _int_filter("minutes_")
    min_altitude = float(_optional("min_altitude_", 0.0))
    catalog_key = value_fingerprint("solar.catalog", (
        year, latitude, longitude, timezone, months, days, hours, minutes,
        min_altitude))
    catalog_build_seconds = [0.0]

    def build_catalog():
        build_started = time.time()
        value = SolarCatalog.generate(
            year, latitude, longitude, timezone,
            months=months, days=days, hours=hours, minutes=minutes,
            min_altitude=min_altitude, cancel=_cancelled,
            progress=lambda done, total: _set_message(
                "Solar catalog %d/%d" % (done, total)))
        catalog_build_seconds[0] = time.time() - build_started
        return value

    catalog, catalog_cache_hit = session.catalog_for(catalog_key, build_catalog)
    options = TraceOptions(
        max_bounces=int(_optional("max_bounces_", 3)),
        min_throughput=float(_optional("min_throughput_", 0.001)),
        batch_rays=int(_optional("batch_rays_", 500000)),
    )
    angle_tolerance = float(_optional("angle_tolerance_", 1.0))
    session.engine_path = _optional("engine_", None)

    try:
        records, unique_paths, trace_summary, reduction_summary, sampler = (
            session.trace_and_reduce(
                scene, catalog, detectors, samples_per_point, seed, options,
                scene_keys["scene"], catalog_key, angle_tolerance,
                cancel=_cancelled,
                progress=lambda done, total: _set_message(
                    "GPU rays %d/%d" % (done, total))))
    except AnalysisCancelled:
        cancelled_values = (dict(session.last_outputs)
                            if session.last_outputs is not None else _empty_outputs())
        previous_report = cancelled_values["report"]
        cancelled_values["report"] = (
            ("CANCELLED (last successful result kept)\n" + previous_report)
            if session.last_outputs is not None else
            "Analysis cancelled by user; no result was produced.")
        _publish(cancelled_values)
        _set_message(cancelled_values["report"])
    else:
        tail_length = float(_optional("tail_length_", 1.0))
        preview_limit = int(_optional("preview_limit_", 200))
        preview_started = time.time()
        previews = build_previews(
            unique_paths, preview_limit, scene, sampler, options, tail_length)
        preview_seconds = time.time() - preview_started

        output_values = _empty_outputs()
        path_trees = [output_values[name] for name in (
            "paths", "detector_ids", "sun_times", "sun_altitudes",
            "angle_errors", "path_gains", "illuminances", "hit_faces",
            "support_counts", "representative_rays")]
        per_detector_counts = {}
        for path in unique_paths:
            local_index = per_detector_counts.get(path.detector_index, 0)
            per_detector_counts[path.detector_index] = local_index + 1
            branch = gh.Kernel.Data.GH_Path(path.detector_index, local_index)
            for tree in path_trees:
                tree.EnsurePath(branch)
            polyline = previews.get(path.key)
            if polyline is not None:
                output_values["paths"].Add(polyline, branch)
            output_values["detector_ids"].Add(path.detector_id, branch)
            output_values["sun_times"].Add(path.match.sample.iso_time, branch)
            output_values["sun_altitudes"].Add(path.match.sample.altitude, branch)
            output_values["angle_errors"].Add(path.angle_error, branch)
            output_values["path_gains"].Add(path.path_gain, branch)
            output_values["illuminances"].Add(path.illuminance, branch)
            output_values["support_counts"].Add(path.support_count, branch)
            output_values["representative_rays"].Add(
                path.representative_ray_id, branch)
            for mesh_index, face_index in path.hit_faces:
                output_values["hit_faces"].Add(
                    "%d:%d" % (mesh_index, face_index), branch)

        counts = trace_summary.get(
            "status_counts", reduction_summary["status_counts"])
        output_values["status_counts"] = [
            "%s:%d" % (name, counts[name]) for name in sorted(counts)]
        cache_stats = session.stats()
        report_values = {
            "source_faces": scene.source_face_count,
            "triangles": scene.triangle_count,
            "sun_samples": len(catalog),
            "rays": trace_summary["rays"],
            "batches": trace_summary["batches"],
            "raw_matches": reduction_summary["raw_matches"],
            "unique_paths": len(unique_paths),
            "duplicates": reduction_summary["duplicate_matches"],
            "previews": len(previews),
            "preview_limit": preview_limit,
            "fingerprint_seconds": fingerprint_seconds,
            "scene_seconds": 0.0 if scene_cache_hit else scene_build_seconds[0],
            "catalog_seconds": (0.0 if catalog_cache_hit else
                                catalog_build_seconds[0]),
            "trace_seconds": trace_summary["current_tracing_seconds"],
            "readback_seconds": (0.0 if trace_summary["trace_cache_hit"] else
                                 trace_summary.get("readback_seconds", 0.0)),
            "decode_seconds": trace_summary.get("current_decode_seconds", 0.0),
            "upload_seconds": (0.0 if trace_summary["trace_cache_hit"] else
                               trace_summary.get("upload_seconds", 0.0)),
            "acceleration_seconds": (0.0 if trace_summary["trace_cache_hit"] else
                                     trace_summary.get("acceleration_seconds", 0.0)),
            "native_builds": cache_stats.get("native_scene_builds", 0),
            "native_hits": cache_stats.get("native_scene_hits", 0),
            "backend": trace_summary.get("backend", "vulkan"),
            "matching_seconds": reduction_summary["current_matching_seconds"],
            "preview_seconds": preview_seconds,
            "elapsed_seconds": time.time() - started,
            "scene_cache": "hit" if scene_cache_hit else "build",
            "catalog_cache": "hit" if catalog_cache_hit else "build",
            "trace_cache": "hit" if trace_summary["trace_cache_hit"] else "build",
            "reduction_cache": ("hit" if reduction_summary["reduction_cache_hit"]
                                else "build"),
            "trace_builds": cache_stats.get("trace_builds", 0),
            "trace_hits": cache_stats.get("trace_hits", 0),
        }
        output_values["report"] = (
            "Flare Reverse Glare GPU " + COMPONENT_VERSION + "\n"
            "Source faces: %(source_faces)d\n"
            "Triangles: %(triangles)d\n"
            "Sun samples: %(sun_samples)d\n"
            "Sampled rays: %(rays)d in %(batches)d batches\n"
            "Raw matches: %(raw_matches)d; unique physical paths: %(unique_paths)d\n"
            "Angular duplicates removed: %(duplicates)d\n"
            "Preview polylines: %(previews)d (cap %(preview_limit)d)\n"
            "Cache scene/catalog/trace/reduction: %(scene_cache)s/%(catalog_cache)s/"
            "%(trace_cache)s/%(reduction_cache)s\n"
            "Trace builds/hits: %(trace_builds)d/%(trace_hits)d\n"
            "Backend: %(backend)s\n"
            "Native scene builds/hits: %(native_builds)d/%(native_hits)d\n"
            "Seconds upload/acceleration: %(upload_seconds).6f/%(acceleration_seconds).6f\n"
            "Seconds readback/decode: %(readback_seconds).6f/%(decode_seconds).6f\n"
            "Seconds fingerprint/scene/catalog: %(fingerprint_seconds).6f/"
            "%(scene_seconds).6f/%(catalog_seconds).6f\n"
            "Seconds trace/match/preview/total: %(trace_seconds).6f/"
            "%(matching_seconds).6f/%(preview_seconds).6f/%(elapsed_seconds).6f\n"
            "Illuminance is per-unique-path direct-normal-equivalent lux; "
            "not luminance, DGP/DGI/UGR, or annual energy."
        ) % report_values
        session.last_outputs = output_values
        _publish(output_values)
        _set_message("%d rays / %d unique paths" %
                     (trace_summary["rays"], len(unique_paths)))
