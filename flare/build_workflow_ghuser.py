"""Build Flare Solver, Annual and HOY user objects inside Rhino 8."""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import build_ghuser as base


SOLVER_INPUTS = [
    ("_meshes", "list", False, "Reflective/occluding meshes."),
    ("_points", "list", True, "Sensitive receivers/detection points."),
    ("_directions", "list", False, "Sampling hemisphere axes: one global or per point."),
    ("_eye_directions", "list", False, "Required for classification: gaze forward, one global or per point."),
    ("_target_ids", "list", False, "Sensitive target IDs used to merge continuous events; default one per point."),
    ("_target_types", "list", False, "window or driver; one global or per point."),
    ("_sensor_mesh", "item", False, "Optional mesh whose face order aligns with detection points."),
    ("samples_", "item", False, "Coarse topology samples per point. Default 64."),
    ("seed_", "item", False, "Sampling seed. Default 0."),
    ("_materials", "list", False, "constant/fresnel_single/fresnel_plate definitions."),
    ("_face_materials", "list", False, "Material indices per global/mesh/original face."),
    ("_year", "item", True, "Calendar year."),
    ("_latitude", "item", True, "Latitude, north positive."),
    ("_longitude", "item", True, "Longitude, east positive."),
    ("_timezone", "item", True, "Standard-time UTC offset; no daylight saving."),
    ("months_", "list", False, "Optional month filter."),
    ("days_", "list", False, "Optional day-of-month filter."),
    ("hours_", "list", False, "Optional local-hour filter."),
    ("time_step_minutes_", "item", False, "Continuous analysis step in (0,1] minutes. Default 1."),
    ("max_bounces_", "item", False, "Maximum specular reflections per path. Default 3."),
    ("min_throughput_", "item", False, "Cumulative reflectance cutoff. Default 0.001."),
    ("solar_disk_degrees_", "item", False, "Final solar-disk angular radius in degrees. Default 0.266."),
    ("min_altitude_", "item", False, "Minimum solar altitude. Default 0."),
    ("max_distance_", "item", False, "Skip detectors farther than this distance from the nearest mesh triangle (point-to-triangle); 0 = no limit."),
    ("max_targets_", "item", False, "Optional cap on generated target rays; exceeding it raises instead of truncating. 0 keeps the default (u32 contract only)."),
    ("batch_rays_", "item", False, "Maximum paths per batch. Default 500000."),
    ("backend_", "item", False, "gpu (default) or explicit cpu golden reference."),
    ("engine_", "item", False, "Optional native module path or directory."),
    ("_run", "item", False, "True computes; False keeps lightweight solver statistics."),
]

SOLVER_OUTPUTS = [
    ("run_id", "ResultStore handle consumed by Annual and HOY readers."),
    ("detector_count", "Number of detection points."),
    ("ray_count", "Total sampled paths."),
    ("match_count", "Unique detector/time/face-sequence matches."),
    ("event_count", "Reflected events after direct-path exclusion."),
    ("status_counts", "Path termination counts."),
    ("report", "Solver summary and separated timings."),
]

ANNUAL_INPUTS = [
    ("_run_id", "item", True, "Flare Solver result handle."),
    ("include_segments_", "item", False, "Publish continuous segment tables. Default False."),
    ("run_", "item", False, "True reads/reduces; False keeps the last lightweight output."),
]

ANNUAL_OUTPUTS = [
    ("values", "Union of slight+strong impact minutes per detector; aligned with points/mesh."),
    ("slight_minutes", "Slight-impact interval-union minutes per detector."),
    ("strong_minutes", "Strong-impact interval-union minutes per detector."),
    ("max_B", "Maximum event luminance per detector, cd/m2."),
    ("rule_qualified_minutes", "Minutes per detector covered only by events that pass their target rule (window elevation 0-45 deg, or driver field and distance). A subset of values."),
    ("points", "Detection points in value order."),
    ("mesh", "Optional sensor mesh with face order aligned to values."),
    ("target_ids", "Sensitive targets with continuous-rule summaries."),
    ("target_types", "window or driver per target."),
    ("over30_counts", "Window continuous events strictly longer than 30 minutes."),
    ("max_continuous_minutes", "Longest qualifying window interval per target."),
    ("driver_prohibited", "True for any qualifying slight/strong driver event."),
    ("segment_targets", "Optional segment target IDs."),
    ("segment_types", "Optional segment target types."),
    ("segment_starts", "Optional segment ISO start times."),
    ("segment_ends", "Optional segment ISO end times."),
    ("segment_minutes", "Optional segment durations in minutes."),
    ("report", "Metric and continuous-rule definitions."),
]

HOY_INPUTS = [
    ("_run_id", "item", True, "Flare Solver result handle."),
    ("_hoys", "list", True, "Ladybug fractional HOY values in [0,8760)."),
    ("detail_", "item", False, "If True, inspect one detector; default False."),
    ("detector_", "item", False, "Zero-based detector index for detail."),
    ("top_n_", "item", False, "Maximum detail events. Default 20."),
    ("preview_limit_", "item", False, "Maximum detail Polylines. Default 20."),
    ("run_", "item", False, "True reads; False keeps the last lightweight output."),
]

HOY_OUTPUTS = [
    ("values", "HOY branches of per-detector maximum event B, cd/m2."),
    ("severity_codes", "HOY branches: 0 acceptable, 1 slight, 2 strong."),
    ("thetas", "HOY branches of theta for the worst/highest-B event."),
    ("event_counts", "HOY branches of reflected event counts per detector."),
    ("points", "Detection points in value order."),
    ("mesh", "Optional sensor mesh."),
    ("hoys", "Requested HOYs in input order."),
    ("sun_up", "Whether the geometric sun is above the horizon."),
    ("statuses", "computed, night, or not_computed per HOY."),
    ("detail_times", "Selected detail event ISO times."),
    ("detail_B", "Selected event luminance, cd/m2."),
    ("detail_theta", "Selected event viewing angle, degrees."),
    ("detail_severity", "Selected event severity names."),
    ("detail_distances", "Visible first-hit distance in model units."),
    ("detail_faces", "Ordered mesh:face sequence per event."),
    ("paths", "Bounded detail Polylines only."),
    ("report", "HOY semantics and detail summary."),
]


base.build(component="solver_component", name="Flare Reverse Glare Solver",
           nick="FlareSolver", subcategory="Engine", inputs=SOLVER_INPUTS,
           outputs=SOLVER_OUTPUTS,
           extra_modules=("timing", "native", "gpu_runtime", "targeting", "events",
                           "results", "workflow"))
base.build(component="annual_component", name="Flare Annual Glare",
           nick="FlareAnnual", subcategory="Results", inputs=ANNUAL_INPUTS,
           outputs=ANNUAL_OUTPUTS,
           extra_modules=("timing", "events", "results", "workflow",
                          "native", "targeting"))
base.build(component="hoy_component", name="Flare HOY Glare",
           nick="FlareHOY", subcategory="Results", inputs=HOY_INPUTS,
           outputs=HOY_OUTPUTS,
           extra_modules=("timing", "events", "results", "workflow",
                          "native", "targeting"))
