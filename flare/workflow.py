"""Lightweight annual, HOY and on-demand detail projections of FlareResult."""

from __future__ import print_function

import bisect
import math
import time
from datetime import datetime, timedelta

import Rhino.Geometry as rg

# GH_IMPORTS_BEGIN
try:
    from .core import (solar_declination, solar_hour_angle, solar_position,
                       equation_of_time)
    from .events import (SEVERITY_NAMES, WINDOW_TYPE, continuous_analysis,
                          hoy_summary)
    from .preview import build_previews
except (ImportError, ValueError):
    from core import (solar_declination, solar_hour_angle, solar_position,
                      equation_of_time)
    from events import (SEVERITY_NAMES, WINDOW_TYPE, continuous_analysis,
                         hoy_summary)
    from preview import build_previews
# GH_IMPORTS_END


def result_points(result):
    return [rg.Point3d(*detector.position) for detector in result.detectors]


def _native_module():
    try:
        from . import native as module
        return module
    except (ImportError, ValueError):
        pass
    try:
        import os
        import sys
        directory = os.path.dirname(os.path.abspath(__file__))
        if directory not in sys.path:
            sys.path.insert(0, directory)
        import native as module
        return module
    except ImportError:
        pass
    # Bundled .ghuser: every module is concatenated into one namespace, so
    # "import native" cannot resolve; expose the functions from globals().
    class _Bundle(object):
        pass
    module = _Bundle()
    for name in ("annual_analysis_native", "hoy_analysis_native",
                 "event_details_native", "solve_glare_native",
                 "build_event_store_from_candidates"):
        if name in globals():
            setattr(module, name, globals()[name])
    return module


def _target_type_name(code):
    return WINDOW_TYPE if int(code) == 0 else "driver"


def _annual_native(result, handle, include_segments=False, timing=None):
    """Annual projection over a native M4 event store.

    The native reader returns detector-order arrays. `workflow.annual_analysis`
    has always ordered the target arrays by `sorted(target_ids)` while the
    detector arrays stay in detector order, so the target arrays are mapped
    back here to keep the 18 pins byte-compatible with 0.5.0.
    """
    module = _native_module()
    types_int = [0 if str(value).lower() == WINDOW_TYPE else 1
                 for value in result.target_types]
    started = time.perf_counter()
    analysis = module.annual_analysis_native(
        handle, result.native_catalog, types_int, bool(include_segments))
    if timing is not None:
        timing["continuous_analysis_seconds"] = analysis["seconds"]

    values = [float(value) for value in analysis["total_minutes"]]
    slight = [float(value) for value in analysis["slight_minutes"]]
    strong = [float(value) for value in analysis["strong_minutes"]]
    max_b = [float(value) for value in analysis["max_B"]]
    rule_qualified = [float(value) for value in analysis["rule_qualified_minutes"]]

    position = {}
    for index, target_id in enumerate(result.target_ids):
        position.setdefault(str(target_id), index)
    segments_by_target = {}
    for index, detector in enumerate(analysis["segment_targets"]):
        segments_by_target.setdefault(int(detector), []).append(index)
    year = int(result.metadata.get("year", 2026))
    base = datetime(year, 1, 1)
    targets = []
    target_types = []
    over30 = []
    max_continuous = []
    prohibited = []
    segment_rows = []
    for target_id in sorted(result.target_ids, key=lambda value: str(value)):
        key = str(target_id)
        detector = position[key]
        target_type = _target_type_name(analysis["target_types"][detector])
        targets.append(key)
        target_types.append(target_type)
        over30.append(int(analysis["over30_counts"][detector])
                      if target_type == WINDOW_TYPE else 0)
        max_continuous.append(float(analysis["max_continuous_minutes"][detector]))
        prohibited.append(bool(analysis["driver_prohibited"][detector]))
        if include_segments:
            for index in segments_by_target.get(detector, ()):
                start = base + timedelta(
                    microseconds=int(analysis["segment_starts"][index]))
                end = base + timedelta(
                    microseconds=int(analysis["segment_ends"][index]))
                segment_rows.append((key, target_type, start.isoformat(),
                                     end.isoformat(),
                                     float(analysis["segment_minutes"][index])))
    return {
        "values": values,
        "slight_minutes": slight,
        "strong_minutes": strong,
        "max_B": max_b,
        "rule_qualified_minutes": rule_qualified,
        "points": result_points(result),
        "mesh": result.sensor_mesh,
        "target_ids": targets,
        "target_types": target_types,
        "over30_counts": over30,
        "max_continuous_minutes": max_continuous,
        "driver_prohibited": prohibited,
        "segments": segment_rows,
        "event_count": result.event_count,
        "detector_count": len(result.detectors),
    }


def annual_analysis(result, include_segments=False, timing=None):
    """Annual projection over the full input target table (phase 4.1/4.2).

    Targets with no events appear with explicit zeros, so "analysed and zero"
    is distinguishable from "not included". values stays the union of
    slight+strong impact minutes; rule_qualified_minutes adds the union of
    events that pass their target-type rule (window 0-45 deg elevation, or
    driver prohibition), so the two figures can no longer be confused.
    """
    native_event = getattr(result, "native_event", None)
    if native_event is not None and getattr(result, "native_catalog", None) is not None:
        return _annual_native(result, native_event, include_segments, timing)
    reduce_started = time.perf_counter()
    analysis = continuous_analysis(result.events)
    if timing is not None:
        timing["continuous_analysis_seconds"] = time.perf_counter() - reduce_started
    values = []
    slight = []
    strong = []
    max_b = []
    rule_qualified = []
    for detector in result.detectors:
        entry = analysis["detectors"].get(detector.detector_id, {})
        values.append(float(entry.get("total_minutes", 0.0)))
        slight.append(float(entry.get("slight_minutes", 0.0)))
        strong.append(float(entry.get("strong_minutes", 0.0)))
        max_b.append(float(entry.get("max_B", 0.0)))
        rule_qualified.append(float(entry.get("rule_qualified_minutes", 0.0)))

    targets = []
    over30 = []
    max_continuous = []
    prohibited = []
    target_types = []
    segment_rows = []
    # One dict instead of a linear scan per zero-event target (the 19,040-point
    # Annual case spent 4.8 s in that scan).
    type_lookup = {}
    for detector_index, candidate in enumerate(result.target_ids):
        if detector_index < len(result.target_types):
            type_lookup.setdefault(str(candidate), result.target_types[detector_index])
    for target_id in sorted(result.target_ids, key=lambda value: str(value)):
        entry = analysis["targets"].get(target_id)
        if entry is None:
            target_types.append(type_lookup.get(str(target_id), WINDOW_TYPE))
            targets.append(str(target_id))
            over30.append(0)
            max_continuous.append(0.0)
            prohibited.append(False)
            continue
        targets.append(str(target_id))
        target_types.append(entry["target_type"])
        over30.append(int(entry.get("over30_count", 0))
                      if entry["target_type"] == WINDOW_TYPE else 0)
        max_continuous.append(float(entry.get("max_continuous_minutes", 0.0)))
        prohibited.append(bool(entry.get("prohibited", False)))
        if include_segments:
            for start, end, minutes in entry["segments"]:
                segment_rows.append((str(target_id), entry["target_type"],
                                     start.isoformat(), end.isoformat(),
                                     float(minutes)))
    return {
        "values": values,
        "slight_minutes": slight,
        "strong_minutes": strong,
        "max_B": max_b,
        "rule_qualified_minutes": rule_qualified,
        "points": result_points(result),
        "mesh": result.sensor_mesh,
        "target_ids": targets,
        "target_types": target_types,
        "over30_counts": over30,
        "max_continuous_minutes": max_continuous,
        "driver_prohibited": prohibited,
        "segments": segment_rows,
        "event_count": len(result.events),
        "detector_count": len(result.detectors),
    }


def _type_of_target(result, target_id):
    """Target type for a zero-event target from the solver metadata."""
    types = result.target_types
    ids = result.target_ids
    for detector_index, candidate in enumerate(ids):
        if candidate == target_id and detector_index < len(types):
            return types[detector_index]
    return WINDOW_TYPE


def _solar_altitude(result, hoy):
    metadata = result.metadata
    when = datetime(int(metadata["year"]), 1, 1) + timedelta(hours=hoy)
    annual_day = when.timetuple().tm_yday
    declination = solar_declination(annual_day, when.year)
    et = equation_of_time(annual_day)
    local_time = (when.hour + when.minute / 60.0 + when.second / 3600.0 +
                  when.microsecond / 3.6e9)
    hour_angle = solar_hour_angle(
        local_time, float(metadata["longitude"]),
        15.0 * float(metadata["timezone"]), et)
    altitude, _, _ = solar_position(
        float(metadata["latitude"]), declination, hour_angle)
    return altitude


def _hoy_native(result, handle, hoys, timing=None):
    """HOY projection over a native M4 event store."""
    module = _native_module()
    clock = time.perf_counter
    summary_started = clock()
    analysis = module.hoy_analysis_native(handle, result.native_catalog, hoys)
    summary_seconds = clock() - summary_started
    altitude_seconds = 0.0
    rows = []
    for entry in analysis["rows"]:
        mark = clock()
        altitude = _solar_altitude(result, entry["hoy"])
        altitude_seconds += clock() - mark
        computed = bool(entry["computed"])
        status = "computed" if computed else ("night" if altitude <= 0.0
                                               else "not_computed")
        values = [float(value) for value in entry["values"]]
        severities = [int(value) for value in entry["severity_codes"]]
        thetas = [float(value) for value in entry["thetas"]]
        counts = [int(value) for value in entry["event_counts"]]
        rows.append({
            "hoy": entry["hoy"],
            "values": values if status != "not_computed" else [],
            "severity_codes": severities if status != "not_computed" else [],
            "thetas": thetas if status != "not_computed" else [],
            "event_counts": counts if status != "not_computed" else [],
            "status": status,
            "sun_up": altitude > 0.0,
        })
    if timing is not None:
        timing.update({
            "catalog_list_seconds": 0.0,
            "summary_seconds": summary_seconds,
            "catalog_lookup_seconds": 0.0,
            "solar_altitude_seconds": altitude_seconds,
            "native_summary_seconds": analysis["seconds"]})
    return {"rows": rows, "points": result_points(result), "mesh": result.sensor_mesh}


def _check_hoys(result, hoys):
    # The catalog keeps sun-up instants only, so its last sample is not the
    # end of the analysis period: with a one-minute catalog it sits near
    # 17:00 on 31 December and must not reject the rest of the year. Valid
    # HOYs span the analysis calendar year; instants outside the catalog
    # are reported as night or not_computed by the status logic.
    year = int(result.metadata.get("year", 0))
    leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
    upper = 8784.0 if leap else 8760.0
    for hoy in hoys:
        if not 0.0 <= hoy < upper:
            raise ValueError(
                "HOY values must be within the analysis year [0, %g)" % upper)


def hoy_analysis(result, hoys, timing=None):
    hoys = [float(value) for value in hoys]
    if not hoys:
        raise ValueError("Provide at least one HOY")
    _check_hoys(result, hoys)
    native_event = getattr(result, "native_event", None)
    if native_event is not None and getattr(result, "native_catalog", None) is not None:
        return _hoy_native(result, native_event, hoys, timing)
    clock = time.perf_counter
    list_started = clock()
    # Sorted once, then bisect: the old membership scan cost O(HOY x samples),
    # which was the 15-160 s HOY stage. A native catalog answers from its flat
    # buffer instead of materializing every SunSample.
    if hasattr(result.catalog, "hoy_values"):
        catalog_hoys = sorted(result.catalog.hoy_values())
    else:
        catalog_hoys = sorted(sample.hoy for sample in result.catalog)
    catalog_list_seconds = clock() - list_started
    summary_started = clock()
    summaries = hoy_summary(result.events, len(result.detectors), hoys)
    summary_seconds = clock() - summary_started
    lookup_seconds = 0.0
    altitude_seconds = 0.0
    rows = []
    for summary in summaries:
        hoy = summary["hoy"]
        mark = clock()
        position = bisect.bisect_left(catalog_hoys, hoy)
        computed = any(abs(catalog_hoys[candidate] - hoy) <= 1.0e-9
                       for candidate in (position - 1, position)
                       if 0 <= candidate < len(catalog_hoys))
        lookup_seconds += clock() - mark
        mark = clock()
        altitude = _solar_altitude(result, hoy)
        altitude_seconds += clock() - mark
        status = "computed" if computed else ("night" if altitude <= 0.0
                                               else "not_computed")
        values = []
        severities = []
        thetas = []
        counts = []
        for index in range(len(result.detectors)):
            entry = summary["detectors"][index]
            values.append(float(entry["B_max"] or 0.0))
            severities.append(int(entry["severity"]))
            thetas.append(float(entry["theta"] or 0.0))
            counts.append(int(entry["event_count"]))
        rows.append({
            "hoy": hoy,
            "values": values if status != "not_computed" else [],
            "severity_codes": severities if status != "not_computed" else [],
            "thetas": thetas if status != "not_computed" else [],
            "event_counts": counts if status != "not_computed" else [],
            "status": status,
            "sun_up": altitude > 0.0,
        })
    if timing is not None:
        timing.update({
            "catalog_list_seconds": catalog_list_seconds,
            "summary_seconds": summary_seconds,
            "catalog_lookup_seconds": lookup_seconds,
            "solar_altitude_seconds": altitude_seconds})
    return {"rows": rows, "points": result_points(result), "mesh": result.sensor_mesh}



def _native_event_details(result, handle, hoys, detector_index, top_n,
                          preview_limit, timing=None):
    """Detail events for a native result: pick the top rows natively, then
    re-trace only those (detector, time) pairs through the solve's own
    sequences. The returned events and preview paths match the Python path.
    """
    module = _native_module()
    try:
        from .contracts import TraceOptions
        from .core import SolarCatalog
        from .events import GlareEvent, _driver_view_angles
        from .preview import polyline_for_path, preview_selection
        from .targeting import (PlaneRegistry, build_targets,
                                targeted_unique_paths, trace_targets_cpu)
    except (ImportError, ValueError):
        try:
            from contracts import TraceOptions
            from core import SolarCatalog
            from events import GlareEvent, _driver_view_angles
            from preview import polyline_for_path, preview_selection
            from targeting import (PlaneRegistry, build_targets,
                                   targeted_unique_paths, trace_targets_cpu)
        except ImportError:
            # Bundled .ghuser: all module sources share one namespace.
            TraceOptions = globals()["TraceOptions"]
            SolarCatalog = globals()["SolarCatalog"]
            GlareEvent = globals()["GlareEvent"]
            _driver_view_angles = globals()["_driver_view_angles"]
            polyline_for_path = globals()["polyline_for_path"]
            preview_selection = globals()["preview_selection"]
            PlaneRegistry = globals()["PlaneRegistry"]
            build_targets = globals()["build_targets"]
            targeted_unique_paths = globals()["targeted_unique_paths"]
            trace_targets_cpu = globals()["trace_targets_cpu"]

    clock = time.perf_counter
    select_started = clock()
    rows = module.event_details_native(
        handle, result.native_catalog, detector_index, hoys,
        max(0, int(top_n)))
    detector = result.detectors[detector_index]
    target_id = result.target_ids[detector_index]
    target_type = result.target_types[detector_index]
    metadata = result.metadata
    step = result.time_step_minutes
    registry = PlaneRegistry(result.scene)
    sequences = list(getattr(result, "sequences", []) or [])
    options = result.trace_options or TraceOptions()
    by_time = {}
    for row in rows:
        by_time.setdefault(int(row["time_index"]), []).append(row)
    selected = []
    selected_paths = []
    for time_index in sorted(by_time):
        sample = result.catalog[time_index]
        catalog = SolarCatalog([sample], time_step_minutes=step)
        targets, _ = build_targets(
            result.scene, [detector], catalog, [], registry,
            sequences=sequences)
        if not targets:
            continue
        records, _ = trace_targets_cpu(
            result.scene, targets, [detector], options)
        paths, _ = targeted_unique_paths(
            records, targets, catalog, registry,
            solar_disk_degrees=float(metadata.get("solar_disk_degrees", 0.266)))
        raw_eye = result.eye_directions[detector_index]
        eye_length = math.sqrt(sum(value * value for value in raw_eye))
        eye = tuple(value / eye_length for value in raw_eye)
        candidates = []
        for path in paths:
            direction = path.record.sample.direction
            length = math.sqrt(sum(value * value for value in direction))
            direction = tuple(value / length for value in direction)
            cosine = max(-1.0, min(1.0, direction[0] * eye[0] +
                                   direction[1] * eye[1] + direction[2] * eye[2]))
            theta = math.degrees(math.acos(cosine))
            candidates.append((path.illuminance / math.pi, theta, path))
        used = set()
        for row in by_time[time_index]:
            wanted = None
            sequence_index = row.get("sequence_index")
            if sequence_index is not None and 0 <= int(sequence_index) < len(sequences):
                wanted = tuple(sequences[int(sequence_index)])
            best = None
            for index, (luminance, theta, path) in enumerate(candidates):
                if index in used:
                    continue
                if wanted is not None and tuple(path.key[3]) != wanted:
                    continue
                score = (abs(luminance - row["B"]), abs(theta - row["theta"]))
                if best is None or score < best[0]:
                    best = (score, index, path, luminance, theta)
            if best is None:
                continue
            used.add(best[1])
            path = best[2]
            path_luminance = best[3]
            path_theta = best[4]
            direction = path.record.sample.direction
            elevation = math.degrees(math.asin(max(-1.0, min(1.0, direction[2]))))
            hoy = float(sample.hoy)
            driver_horizontal = driver_vertical = None
            if str(target_type).lower() == "driver":
                driver_horizontal, driver_vertical = _driver_view_angles(
                    direction, eye)
            selected.append(GlareEvent(
                detector_index=detector_index,
                detector_id=detector.detector_id,
                target_id=target_id,
                target_type=str(target_type).lower(),
                time_index=time_index,
                when=sample.when,
                hoy=hoy,
                start_minute=hoy * 60.0,
                end_minute=hoy * 60.0 + step,
                theta=path_theta,
                horizontal_elevation=elevation,
                B=path_luminance,
                severity=int(row["severity"]),
                visible_distance=path.record.visible_distance,
                driver_horizontal=driver_horizontal,
                driver_vertical=driver_vertical,
                ray_id=path.record.sample.ray_id,
                hit_faces=path.hit_faces,
                source_path=path.key,
            ))
            selected_paths.append(path)
    order = sorted(range(len(selected)), key=lambda index: (
        -selected[index].severity, -selected[index].B, selected[index].when,
        -1 if selected[index].ray_id is None else selected[index].ray_id))
    selected = [selected[index] for index in order]
    selected_paths = [selected_paths[index] for index in order]
    selected = selected[:max(0, int(top_n))]
    selected_paths = selected_paths[:max(0, int(top_n))]
    select_seconds = clock() - select_started
    preview_started = clock()
    previews = {}
    if selected_paths and result.scene is not None and result.sampler is not None:
        chosen = preview_selection(selected_paths, preview_limit)
        for path in selected_paths:
            if path.key in chosen:
                previews[id(path)] = polyline_for_path(
                    path, result.scene, result.sampler, options,
                    tail_length=1.0)
    if timing is not None:
        timing.update({"select_seconds": select_seconds,
                       "preview_seconds": clock() - preview_started})
    return {
        "events": selected,
        "paths": [previews.get(id(path)) for path in selected_paths],
        "severity_names": [SEVERITY_NAMES[event.severity] for event in selected],
    }


def event_details(result, hoys, detector_index, top_n=20, preview_limit=20,
                  timing=None):
    detector_index = int(detector_index)
    if not 0 <= detector_index < len(result.detectors):
        raise ValueError("detail detector index is out of range")
    hoys = sorted(float(value) for value in hoys)
    native_event = getattr(result, "native_event", None)
    if native_event is not None and not result.events:
        return _native_event_details(
            result, native_event, hoys, detector_index, top_n, preview_limit,
            timing)
    select_started = time.perf_counter()

    def near_requested(value):
        position = bisect.bisect_left(hoys, value)
        return any(abs(hoys[candidate] - value) <= 1.0e-9
                   for candidate in (position - 1, position)
                   if 0 <= candidate < len(hoys))

    selected = [event for event in result.events
                if event.detector_index == detector_index and near_requested(event.hoy)]
    selected.sort(key=lambda event: (-event.severity, -event.B, event.when,
                                     -1 if event.ray_id is None else event.ray_id))
    selected = selected[:max(0, int(top_n))]
    select_seconds = time.perf_counter() - select_started
    by_key = {path.key: path for path in result.unique_paths}
    paths = [by_key.get(event.source_path) for event in selected]
    previews = {}
    valid_paths = [path for path in paths if path is not None]
    preview_started = time.perf_counter()
    if valid_paths and result.scene is not None and result.sampler is not None:
        previews = build_previews(
            valid_paths, preview_limit, result.scene, result.sampler,
            result.trace_options, tail_length=1.0)
    if timing is not None:
        timing.update({"select_seconds": select_seconds,
                       "preview_seconds": time.perf_counter() - preview_started})
    return {
        "events": selected,
        "paths": [previews.get(path.key) if path is not None else None
                  for path in paths],
        "severity_names": [SEVERITY_NAMES[event.severity] for event in selected],
    }
