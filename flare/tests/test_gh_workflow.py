"""End-to-end GH test of Flare Solver -> Annual/HOY result readers."""

import io
import json
import math
import os
import sys

import Grasshopper as GH
import Rhino.Geometry as rg
from Grasshopper.Kernel.Types import (GH_Boolean, GH_Integer, GH_Mesh, GH_Number,
                                      GH_Point, GH_String, GH_Vector)

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CORE = os.path.join(ROOT, "flare")
if CORE not in sys.path:
    sys.path.insert(0, CORE)

from core import SolarCatalog
from events import continuous_analysis
from results import get_result
from sampling import HemisphereSampler, detectors_from_points
from workflow import annual_analysis


SAMPLES = 64
BACKEND = os.environ.get("FLARE_WORKFLOW_BACKEND", "gpu").lower()
os.environ.setdefault("FLARE_ALLOW_CPU", "1")
# Keep timing records of test solves apart from real-case history.
os.environ.setdefault("FLARE_TIMING_DIR",
                       os.path.join(os.path.dirname(os.path.dirname(HERE)),
                                    ".runs", "timing_test"))


def analytic_mirror(incoming, sun):
    normal = incoming - sun
    normal.Unitize()
    center = rg.Point3d.Origin + incoming
    plane = rg.Plane(center, normal)
    mesh = rg.Mesh()
    for x, y in [(-20, -20), (20, -20), (20, 20), (-20, 20)]:
        mesh.Vertices.Add(center + plane.XAxis * x + plane.YAxis * y)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def sensor_mesh():
    mesh = rg.Mesh()
    for point in [(-1, -1, -0.1), (1, -1, -0.1), (1, 1, -0.1), (-1, 1, -0.1)]:
        mesh.Vertices.Add(rg.Point3d(*point))
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def main():
    document = GH.Instances.ActiveCanvas.Document
    if document.ObjectCount != 0:
        raise RuntimeError("Run on an empty GH canvas")
    catalog = SolarCatalog.generate(
        2023, 31.23, 121.47, 8.0, months=[6], days=[1], hours=[12],
        time_step_minutes=1.0)
    sun = catalog[0].direction
    sampler = HemisphereSampler(
        detectors_from_points([rg.Point3d.Origin], [(0, 1, 0)]), SAMPLES, 0)
    incoming = None
    for index in range(SAMPLES):
        candidate = rg.Vector3d(*sampler.sample(0, index).direction)
        if (0.0 < candidate.Z <= math.sin(math.radians(45.0)) and
                candidate * sun < 0.95):
            incoming = candidate
            break
    if incoming is None:
        raise RuntimeError("No suitable sample for window-rule workflow test")
    mirror = analytic_mirror(incoming, sun)

    solver = GH.Kernel.GH_UserObject(os.path.join(
        ROOT, "dist", "Flare Reverse Glare Solver.ghuser")).InstantiateObject()
    annual = GH.Kernel.GH_UserObject(os.path.join(
        ROOT, "dist", "Flare Annual Glare.ghuser")).InstantiateObject()
    hoy = GH.Kernel.GH_UserObject(os.path.join(
        ROOT, "dist", "Flare HOY Glare.ghuser")).InstantiateObject()
    for component in (solver, annual, hoy):
        component.CreateAttributes()

    def inputs(component):
        return {parameter.Name: parameter for parameter in component.Params.Input}

    def outputs(component):
        return {parameter.Name: parameter for parameter in component.Params.Output}

    def set_values(component, name, values):
        parameter = inputs(component)[name]
        parameter.PersistentData.Clear()
        for value in values:
            parameter.PersistentData.Append(value, GH.Kernel.Data.GH_Path(0))

    set_values(solver, "_meshes", [GH_Mesh(mirror)])
    set_values(solver, "_points", [GH_Point(rg.Point3d.Origin)])
    set_values(solver, "_directions", [GH_Vector(rg.Vector3d(0, 1, 0))])
    set_values(solver, "_eye_directions", [GH_Vector(incoming)])
    set_values(solver, "_target_ids", [GH_String("window-A")])
    set_values(solver, "_target_types", [GH_String("window")])
    set_values(solver, "_sensor_mesh", [GH_Mesh(sensor_mesh())])
    set_values(solver, "samples_", [GH_Integer(SAMPLES)])
    set_values(solver, "seed_", [GH_Integer(0)])
    set_values(solver, "_materials", [GH_String("mirror|constant|0.5")])
    set_values(solver, "_face_materials", [GH_Integer(0)])
    set_values(solver, "_year", [GH_Integer(2023)])
    set_values(solver, "_latitude", [GH_Number(31.23)])
    set_values(solver, "_longitude", [GH_Number(121.47)])
    set_values(solver, "_timezone", [GH_Number(8.0)])
    set_values(solver, "months_", [GH_Integer(6)])
    set_values(solver, "days_", [GH_Integer(1)])
    set_values(solver, "hours_", [GH_Integer(12)])
    set_values(solver, "time_step_minutes_", [GH_Number(1.0)])
    set_values(solver, "max_bounces_", [GH_Integer(3)])
    set_values(solver, "min_throughput_", [GH_Number(0.0)])
    set_values(solver, "solar_disk_degrees_", [GH_Number(0.266)])
    set_values(solver, "batch_rays_", [GH_Integer(7)])
    set_values(solver, "backend_", [GH_String(BACKEND)])
    set_values(solver, "engine_", [GH_String(r"D:\Flare\dist")])
    set_values(solver, "_run", [GH_Boolean(True)])

    set_values(annual, "include_segments_", [GH_Boolean(True)])
    set_values(annual, "run_", [GH_Boolean(True)])
    set_values(hoy, "_hoys", [GH_Number(catalog[0].hoy)])
    set_values(hoy, "detail_", [GH_Boolean(True)])
    set_values(hoy, "detector_", [GH_Integer(0)])
    set_values(hoy, "top_n_", [GH_Integer(10)])
    set_values(hoy, "preview_limit_", [GH_Integer(10)])
    set_values(hoy, "run_", [GH_Boolean(True)])

    annual_run = inputs(annual)["_run_id"]
    annual_run.AddSource(outputs(solver)["run_id"])
    hoy_run = inputs(hoy)["_run_id"]
    hoy_run.AddSource(outputs(solver)["run_id"])
    for component in (solver, annual, hoy):
        document.AddObject(component, False)
    document.NewSolution(True)

    for component in (solver, annual, hoy):
        errors = list(component.RuntimeMessages(GH.Kernel.GH_RuntimeMessageLevel.Error))
        if errors:
            raise RuntimeError("%s: %s" % (component.Name, [str(e) for e in errors]))

    run_id = outputs(solver)["run_id"].VolatileData.Branches[0][0].Value
    if not run_id.startswith("FLR-"):
        raise RuntimeError("Solver did not publish a result handle")
    if outputs(solver)["event_count"].VolatileData.Branches[0][0].Value != len(catalog):
        raise RuntimeError("Expected one analytic event per catalog minute")
    stored = get_result(run_id)
    if getattr(stored, "native_event", None) is not None and not stored.events:
        # Native results keep events in the Rust store; use the same Annual
        # projection the component publishes as the reference.
        reference = annual_analysis(stored, include_segments=True)
        slot = [str(value) for value in reference["target_ids"]].index("window-A")
        expected_continuous = {
            "over30_count": int(reference["over30_counts"][slot]),
            "segments": [row for row in reference["segments"]
                         if row[0] == "window-A"],
        }
    else:
        expected_continuous = continuous_analysis(stored.events)["targets"]["window-A"]
    if (stored.unique_paths and
            stored.unique_paths[0].angle_error > 0.266 + 1.0e-5):
        raise RuntimeError("Target path did not terminate inside the solar disk")

    annual_values = outputs(annual)["values"].VolatileData.Branches[0]
    if len(annual_values) != 1 or abs(annual_values[0].Value - len(catalog)) > 1.0e-9:
        raise RuntimeError("Annual impact should equal the catalog minutes")
    if outputs(annual)["over30_counts"].VolatileData.Branches[0][0].Value != expected_continuous["over30_count"]:
        raise RuntimeError("Annual over-30 rule disagrees with event analysis")
    if len(outputs(annual)["segment_starts"].VolatileData.Branches[0]) != len(expected_continuous["segments"]):
        raise RuntimeError("Annual segment table was not produced")
    # rule_qualified_minutes must be a real output pin (it was once computed
    # but never registered on the component) and stay within values.
    qualified = outputs(annual)["rule_qualified_minutes"].VolatileData.Branches[0]
    if len(qualified) != len(annual_values):
        raise RuntimeError("rule_qualified_minutes is not aligned with values")
    for qualified_item, value_item in zip(qualified, annual_values):
        if not 0.0 <= qualified_item.Value <= value_item.Value + 1.0e-9:
            raise RuntimeError("rule_qualified_minutes is not a subset of values")

    expected_b = catalog[0].illuminance * 0.5 / math.pi
    native_result = getattr(stored, "native_event", None) is not None
    b_tolerance = 1.0e-5 * max(1.0, abs(expected_b)) if native_result else 1.0e-6
    hoy_values = outputs(hoy)["values"].VolatileData.Branches[0]
    if len(hoy_values) != 1 or abs(hoy_values[0].Value - expected_b) > b_tolerance:
        raise RuntimeError("HOY luminance is incorrect")
    if outputs(hoy)["severity_codes"].VolatileData.Branches[0][0].Value != 2:
        raise RuntimeError("Expected strong impact at theta near zero")
    if outputs(hoy)["statuses"].VolatileData.Branches[0][0].Value != "computed":
        raise RuntimeError("Computed HOY was not reported")
    detail_b = outputs(hoy)["detail_B"].VolatileData.Branches[0][0].Value
    if abs(detail_b - expected_b) > b_tolerance:
        raise RuntimeError("Detail luminance differs from HOY summary")
    if len(outputs(hoy)["paths"].VolatileData.Branches[0]) != 1:
        raise RuntimeError("Detail preview did not reconstruct the selected event")

    set_values(solver, "_run", [GH_Boolean(False)])
    set_values(annual, "run_", [GH_Boolean(False)])
    set_values(hoy, "run_", [GH_Boolean(False)])
    for component in (solver, annual, hoy):
        component.ExpireSolution(True)
    document.NewSolution(True)
    if outputs(solver)["run_id"].VolatileData.Branches[0][0].Value != run_id:
        raise RuntimeError("Idle solver did not preserve run_id")
    if outputs(annual)["values"].VolatileData.Branches[0][0].Value != len(catalog):
        raise RuntimeError("Idle annual reader did not preserve its lightweight output")
    if abs(outputs(hoy)["values"].VolatileData.Branches[0][0].Value - expected_b) > b_tolerance:
        raise RuntimeError("Idle HOY reader did not preserve its output")

    # The solver must have logged a complete, disjoint stage partition.
    # Grasshopper solves the component again in the same solution (the script
    # touches component properties); that pass is a cache hit and overwrites
    # the latest snapshot, so search the history for the cold pass.
    history = os.path.join(os.environ["FLARE_TIMING_DIR"],
                           "flare_timing_history.jsonl")
    if not os.path.isfile(history):
        raise RuntimeError("The Solver did not write a timing record")
    with io.open(history, "r", encoding="utf-8") as handle:
        rows = [json.loads(line) for line in handle.read().splitlines() if line.strip()]
    timing = None
    for row in reversed(rows):
        if (row.get("component") == "solver" and row.get("run_id") == run_id
                and not row["flags"].get("target_cache_hit", True)):
            timing = row
            break
    if timing is None:
        raise RuntimeError("The Solver did not log a cold timing record")
    if (sum(timing["stages"].values()) > timing["wall_seconds"] + 1.0e-6
            or timing.get("overlaps", 0)):
        # Keep the offending record so an overlap can be analysed afterwards.
        with io.open(os.path.join(os.environ["FLARE_TIMING_DIR"],
                                  "failed_solver_record.json"), "w",
                     encoding="utf-8") as handle:
            json.dump(timing, handle, indent=2, default=str)
        raise RuntimeError("Solver stage timings overlap or exceed the wall time")
    if timing["unattributed_seconds"] > 0.25 * timing["wall_seconds"] + 0.05:
        raise RuntimeError("More than a quarter of the solver wall time is unattributed")
    required = ["scene_fingerprint", "catalog", "registry", "target_generate",
                "events"]
    required += (["coarse_trace", "target_native"] if BACKEND == "gpu"
                 else ["target_trace_other"])
    for stage in required:
        if stage not in timing["stages"]:
            raise RuntimeError("Timing record lacks the %s stage" % stage)
    if timing["flags"].get("backend") != BACKEND:
        raise RuntimeError("Timing record has the wrong backend")
    # The report on display comes from the last pass, which reused every cache;
    # it must still show the first-pass table instead of a two-millisecond one.
    shown_report = str(outputs(solver)["report"].VolatileData.Branches[0][0])
    if "Stage seconds" not in shown_report:
        raise RuntimeError("The Solver report has no timing block")
    if "reused every cache" not in shown_report or "First pass of this run" not in shown_report:
        raise RuntimeError("The cache-hit pass did not keep the first-pass timing table")

    result_path = os.path.join(HERE, "workflow_end_to_end_%s.txt" % BACKEND)
    with io.open(result_path, "w", encoding="utf-8") as handle:
        handle.write("PASS\nrun_id=" + run_id + "\n")
        handle.write("annual_minutes=%d\nHOY_B=%.12f\n" % (len(catalog), expected_b))
        handle.write("severity=strong\nidle_preserved=true\n")
        handle.write(str(outputs(solver)["report"].VolatileData.Branches[0][0]))
    example = os.path.join(
        ROOT, "dist", "Flare Workflow %s Example.gh" % BACKEND.upper())
    GH.Kernel.GH_DocumentIO(document).SaveQuiet(example)
    print("PASS three-component %s workflow and idle behavior" % BACKEND.upper())
    print(result_path)
    print(example)


main()
