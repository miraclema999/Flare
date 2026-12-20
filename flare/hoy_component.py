# GH_IMPORTS_BEGIN
try:
    from .results import get_result, sensor_mesh_or_none
    from .workflow import event_details, hoy_analysis
    from .timing import (StageTimer, timing_log_status, write_timing_record)
except (ImportError, ValueError):
    from results import get_result, sensor_mesh_or_none
    from workflow import event_details, hoy_analysis
    from timing import (StageTimer, timing_log_status, write_timing_record)
# GH_IMPORTS_END

import Grasshopper as gh


COMPONENT_VERSION = "0.5.0"


def _optional(name, default=None):
    value = globals().get(name, default)
    return default if value is None else value


def _tree():
    return gh.DataTree[object]()


def _publish(values):
    for name, value in values.items():
        globals()[name] = value


def _empty():
    return {"values": _tree(), "severity_codes": _tree(), "thetas": _tree(),
            "event_counts": _tree(), "points": [], "mesh": None, "hoys": [],
            "sun_up": [], "statuses": [], "detail_times": [], "detail_B": [],
            "detail_theta": [], "detail_severity": [], "detail_distances": [],
            "detail_faces": [], "paths": [],
            "report": "Connect _run_id and _hoys, then set run_=True."}


component = globals().get("ghenv")
if component is not None:
    component.Component.Name = "Flare HOY Glare"
    component.Component.NickName = "FlareHOY"
    component.Component.Message = COMPONENT_VERSION
    component.Component.Category = "Flare"
    component.Component.SubCategory = "Results"
    component.Component.AdditionalHelpFromDocStrings = "2"

import scriptcontext
key = "Flare.HOY.%s:%s" % (
    COMPONENT_VERSION,
    str(component.Component.InstanceGuid) if component is not None else "standalone")
_last = scriptcontext.sticky.get(key)

if not bool(_optional("run_", False)):
    cached = _last if isinstance(_last, dict) else None
    current = (str(_optional("_run_id", "")),
               repr(list(_optional("_hoys", []))))
    if cached is not None and cached.get("_cached_inputs") != current:
        stale = _empty()
        stale["report"] = (
            "STALE: run_id or HOY inputs changed while run_=False; "
            "set run_=True to refresh.")
        _publish(stale)
    else:
        _publish(cached or _empty())
else:
    _timer = StageTimer("hoy")
    _split = {}
    _timer.start("analysis")
    result = get_result(_optional("_run_id", ""))
    hoys = [float(value) for value in list(_optional("_hoys", []))]
    analysis = hoy_analysis(result, hoys, timing=_split)
    cached_inputs = (str(result.run_id), repr(hoys))
    _timer.stop()
    _timer.merge("analysis.", _split)
    _timer.start("output")
    output = _empty()
    output["points"] = analysis["points"]
    output["mesh"] = sensor_mesh_or_none(result)
    for index, row in enumerate(analysis["rows"]):
        branch = gh.Kernel.Data.GH_Path(index)
        for name in ("values", "severity_codes", "thetas", "event_counts"):
            output[name].EnsurePath(branch)
            for value in row[name]:
                output[name].Add(value, branch)
        output["hoys"].append(row["hoy"])
        output["sun_up"].append(row["sun_up"])
        output["statuses"].append(row["status"])

    detail_count = 0
    _detail_split = {}
    if bool(_optional("detail_", False)):
        detector = _optional("detector_")
        if detector is None:
            raise ValueError("detail_=True needs detector_")
        _timer.stop()
        _timer.start("detail")
        detail = event_details(
            result, hoys, int(detector), int(_optional("top_n_", 20)),
            int(_optional("preview_limit_", 20)), timing=_detail_split)
        _timer.merge("detail.", _detail_split)
        events = detail["events"]
        detail_count = len(events)
        output["detail_times"] = [event.when.isoformat() for event in events]
        output["detail_B"] = [event.B for event in events]
        output["detail_theta"] = [event.theta for event in events]
        output["detail_severity"] = detail["severity_names"]
        output["detail_distances"] = [event.visible_distance for event in events]
        output["detail_faces"] = [
            ";".join("%d:%d" % (mesh, face) for mesh, face in event.hit_faces)
            for event in events]
        output["paths"] = detail["paths"]
        _timer.stop()
        _timer.start("detail_output")

    output["report"] = (
        "Flare HOY Glare %s\nRun: %s\nRequested HOYs: %d; detail events: %d\n"
        "values = max event B (cd/m2) per detector; severity 0/1/2 = acceptable/slight/strong.\n"
        "Night and computed-without-event return zeros; not_computed returns empty branches.\n"
        "Detail is limited to one detector and top_n; no full event tree is published."
    ) % (COMPONENT_VERSION, result.run_id, len(hoys), detail_count)
    _timer.stop()
    _timer.count("hoys", len(hoys))
    _timer.count("events", len(result.events))
    _timer.count("detectors", len(result.detectors))
    _timer.count("catalog_samples", len(result.catalog))
    _timer.count("detail_events", detail_count)
    _timer.flag("detail", bool(_optional("detail_", False)))
    _log = write_timing_record(_timer.record(
        version=COMPONENT_VERSION, run_id=str(result.run_id)))
    output["report"] += "\n" + "\n".join(_timer.lines("HOY stage seconds"))
    output["report"] += "\nTiming log: %s" % timing_log_status(_log)
    output["_cached_inputs"] = cached_inputs
    scriptcontext.sticky[key] = output
    _publish(output)
