# GH_IMPORTS_BEGIN
try:
    from .results import get_result, sensor_mesh_or_none
    from .workflow import annual_analysis
    from .timing import (StageTimer, timing_log_status, write_timing_record)
except (ImportError, ValueError):
    from results import get_result, sensor_mesh_or_none
    from workflow import annual_analysis
    from timing import (StageTimer, timing_log_status, write_timing_record)
# GH_IMPORTS_END

import Grasshopper as gh


COMPONENT_VERSION = "0.5.0"


def _optional(name, default=None):
    value = globals().get(name, default)
    return default if value is None else value


def _publish(values):
    for name, value in values.items():
        globals()[name] = value


def _empty():
    return {"values": [], "slight_minutes": [], "strong_minutes": [],
            "rule_qualified_minutes": [],
            "max_B": [], "points": [], "mesh": None, "target_ids": [],
            "target_types": [], "over30_counts": [], "max_continuous_minutes": [],
            "driver_prohibited": [], "segment_targets": [], "segment_types": [],
            "segment_starts": [], "segment_ends": [], "segment_minutes": [],
            "report": "Connect _run_id and set run_=True."}


component = globals().get("ghenv")
if component is not None:
    component.Component.Name = "Flare Annual Glare"
    component.Component.NickName = "FlareAnnual"
    component.Component.Message = COMPONENT_VERSION
    component.Component.Category = "Flare"
    component.Component.SubCategory = "Results"
    component.Component.AdditionalHelpFromDocStrings = "2"

import scriptcontext
key = "Flare.Annual.%s:%s" % (
    COMPONENT_VERSION,
    str(component.Component.InstanceGuid) if component is not None else "standalone")
_last = scriptcontext.sticky.get(key)

if not bool(_optional("run_", False)):
    # Idle: keep the last output only while the recorded run_id still matches
    # the current input; anything else reports STALE instead of old numbers.
    cached = _last if isinstance(_last, dict) else None
    current = str(_optional("_run_id", ""))
    if cached is not None and cached.get("_cached_run_id") != current:
        stale = _empty()
        stale["report"] = (
            "STALE: run_id changed while run_=False; set run_=True to refresh.")
        _publish(stale)
    else:
        _publish(cached or _empty())
else:
    _timer = StageTimer("annual")
    _split = {}
    _timer.start("analysis")
    result = get_result(_optional("_run_id", ""))
    analysis = annual_analysis(result, bool(_optional("include_segments_", False)),
                               timing=_split)
    _timer.stop()
    _timer.merge("analysis.", _split)
    _timer.start("output")
    rows = analysis["segments"]
    output = {name: analysis[name] for name in (
        "values", "slight_minutes", "strong_minutes", "max_B",
        "rule_qualified_minutes", "points",
        "target_ids", "target_types", "over30_counts", "max_continuous_minutes",
        "driver_prohibited")}
    output["_cached_run_id"] = str(result.run_id)
    output.update({
        "mesh": sensor_mesh_or_none(result),
        "segment_targets": [row[0] for row in rows],
        "segment_types": [row[1] for row in rows],
        "segment_starts": [row[2] for row in rows],
        "segment_ends": [row[3] for row in rows],
        "segment_minutes": [row[4] for row in rows],
        "report": (
            "Flare Annual Glare %s\nRun: %s\nDetectors: %d; reflected events: %d\n"
            "values = union of slight+strong impact minutes per detector.\n"
            "slight_minutes and strong_minutes use separate interval unions.\n"
            "Window: slight/strong, source-ray elevation 0..45 deg, continuous >30 min.\n"
            "Driver: slight/strong within 30/20 deg and 100 m; any event prohibits."
        ) % (COMPONENT_VERSION, result.run_id, len(result.detectors), len(result.events)),
    })
    _timer.stop()
    _timer.count("events", len(result.events))
    _timer.count("detectors", len(result.detectors))
    _timer.count("targets", len(analysis["target_ids"]))
    _timer.count("segments", len(rows))
    _timer.flag("include_segments", bool(_optional("include_segments_", False)))
    _timer.merge("analysis.", _split)
    _log = write_timing_record(_timer.record(
        version=COMPONENT_VERSION, run_id=str(result.run_id)))
    output["report"] += "\n" + "\n".join(_timer.lines("Annual stage seconds"))
    output["report"] += "\nTiming log: %s" % timing_log_status(_log)
    scriptcontext.sticky[key] = output
    _publish(output)
