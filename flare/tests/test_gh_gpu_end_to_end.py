"""Run the packaged Flare user object through a small analytic GH case."""

import io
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
from sampling import HemisphereSampler, detectors_from_points


SAMPLES = 64


def analytic_mirror(incoming, sun):
    """Plane through origin+incoming that reflects incoming exactly to sun."""
    normal = incoming - sun
    if not normal.Unitize():
        raise RuntimeError("Cannot construct a mirror for parallel directions")
    center = rg.Point3d.Origin + incoming
    plane = rg.Plane(center, normal)
    half = 20.0
    corners = [(-half, -half), (half, -half),
               (half, half), (-half, half)]
    mesh = rg.Mesh()
    for x, y in corners:
        point = center + plane.XAxis * x + plane.YAxis * y
        mesh.Vertices.Add(point)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def main():
    document = GH.Instances.ActiveCanvas.Document
    if document.ObjectCount != 0:
        raise RuntimeError("Run this test on an empty Grasshopper canvas")

    catalog = SolarCatalog.generate(
        2023, 31.23, 121.47, 8.0,
        months=[6], days=[1], hours=[12], minutes=[0])
    if len(catalog) != 1:
        raise RuntimeError("Expected one solar sample")
    sun = catalog[0].direction
    detectors = detectors_from_points([rg.Point3d.Origin], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, SAMPLES, seed=0)
    incoming = None
    for index in range(SAMPLES):
        candidate = rg.Vector3d(*sampler.sample(0, index).direction)
        if (candidate * sun) < 0.95 and (candidate - sun).Length > 1.0e-6:
            incoming = candidate
            break
    if incoming is None:
        raise RuntimeError("No suitable deterministic sample for analytic mirror")
    mesh = analytic_mirror(incoming, sun)

    user_object_path = os.path.join(
        ROOT, "dist", "Flare Reverse Glare GPU.ghuser")
    user_object = GH.Kernel.GH_UserObject(user_object_path)
    component = user_object.InstantiateObject()
    component.CreateAttributes()
    if component.Params.Input.Count != 24 or component.Params.Output.Count != 13:
        raise RuntimeError("Packaged parameter counts are incorrect")

    def set_values(name, values):
        index = [p.Name for p in component.Params.Input].index(name)
        parameter = component.Params.Input[index]
        parameter.PersistentData.Clear()
        path = GH.Kernel.Data.GH_Path(0)
        for value in values:
            parameter.PersistentData.Append(value, path)

    def solve():
        component.ExpireSolution(True)
        document.NewSolution(True)
        errors = list(component.RuntimeMessages(
            GH.Kernel.GH_RuntimeMessageLevel.Error))
        if errors:
            raise RuntimeError("GH component error: %s" %
                               [str(error) for error in errors])

    outputs = None

    def values(name):
        parameter = outputs[name]
        return [item for branch in parameter.VolatileData.Branches
                for item in branch]

    def first(name):
        items = values(name)
        if not items:
            raise RuntimeError("Output %s is empty; component message: %s" %
                               (name, component.Message))
        return items[0]

    set_values("_meshes", [GH_Mesh(mesh)])
    set_values("_points", [GH_Point(rg.Point3d.Origin)])
    set_values("_directions", [GH_Vector(rg.Vector3d(0, 1, 0))])
    set_values("samples_", [GH_Integer(SAMPLES)])
    set_values("seed_", [GH_Integer(0)])
    set_values("_materials", [GH_String("mirror|constant|0.5")])
    set_values("_face_materials", [GH_Integer(0)])
    set_values("_year", [GH_Integer(2023)])
    set_values("_latitude", [GH_Number(31.23)])
    set_values("_longitude", [GH_Number(121.47)])
    set_values("_timezone", [GH_Number(8.0)])
    set_values("months_", [GH_Integer(6)])
    set_values("days_", [GH_Integer(1)])
    set_values("hours_", [GH_Integer(12)])
    set_values("minutes_", [GH_Integer(0)])
    set_values("angle_tolerance_", [GH_Number(0.01)])
    set_values("min_throughput_", [GH_Number(0.0)])
    set_values("batch_rays_", [GH_Integer(7)])
    set_values("preview_limit_", [GH_Integer(10)])
    set_values("engine_", [GH_String(r"D:\Flare\dist")])
    set_values("_run", [GH_Boolean(True)])

    document.AddObject(component, False)
    if component.Name != "Flare Reverse Glare GPU":
        raise RuntimeError("Flare component name was not packaged")
    if component.Category != "Flare" or component.SubCategory != "GPU":
        raise RuntimeError("Flare category was not packaged")
    document.NewSolution(False)
    outputs = {p.Name: p for p in component.Params.Output}

    expected_illuminance = catalog[0].illuminance * 0.5
    if len(values("sun_times")) != 1:
        raise RuntimeError("Angular duplicates were not reduced to one path")
    if first("sun_times").Value != catalog[0].iso_time:
        raise RuntimeError("Wrong solar datetime")
    if abs(first("path_gains").Value - 0.5) > 1.0e-10:
        raise RuntimeError("Wrong path gain")
    if abs(first("illuminances").Value - expected_illuminance) > 1.0e-6:
        raise RuntimeError("Wrong illuminance")
    if first("hit_faces").Value != "0:0":
        raise RuntimeError("Wrong source face")
    if first("detector_ids").Value != 0:
        raise RuntimeError("Wrong detector ID")
    if first("support_counts").Value < 1:
        raise RuntimeError("Invalid angular support count")
    if len(values("paths")) != 1:
        raise RuntimeError("Expected one valid preview Polyline")
    status_total = sum(int(str(item).split(":")[-1])
                       for item in values("status_counts"))
    if status_total != SAMPLES:
        raise RuntimeError("Status counts do not sum to the sampled ray count")
    initial_report = str(first("report"))
    if "Backend: vulkan" not in initial_report:
        raise RuntimeError("GH component did not report the Vulkan backend")

    solve()
    cached_report = str(first("report"))
    if "Cache scene/catalog/trace/reduction: hit/hit/hit/hit" not in cached_report:
        raise RuntimeError("Unchanged solve did not reuse all cache domains")

    set_values("_run", [GH_Boolean(False)])
    solve()
    if len(values("sun_times")) != 1:
        raise RuntimeError("Idle solve did not preserve the last result")
    if not str(first("report")).startswith("IDLE (last successful result kept)"):
        raise RuntimeError("Idle report did not describe preserved output")

    set_values("_run", [GH_Boolean(True)])
    set_values("angle_tolerance_", [GH_Number(0.02)])
    solve()
    tolerance_report = str(first("report"))
    if "Cache scene/catalog/trace/reduction: hit/hit/hit/build" not in tolerance_report:
        raise RuntimeError("Tolerance change caused an unnecessary retrace")

    set_values("preview_limit_", [GH_Integer(0)])
    solve()
    if len(values("paths")) != 0 or len(values("sun_times")) != 1:
        raise RuntimeError("Preview-only change altered values or left Polylines")
    preview_report = str(first("report"))
    if "Cache scene/catalog/trace/reduction: hit/hit/hit/hit" not in preview_report:
        raise RuntimeError("Preview-only change invalidated numerical caches")

    set_values("preview_limit_", [GH_Integer(10)])
    solve()
    result_path = os.path.join(HERE, "gh_gpu_end_to_end.txt")
    with io.open(result_path, "w", encoding="utf-8") as handle:
        handle.write("PASS\n")
        handle.write("samples=%d\n" % SAMPLES)
        handle.write("time=" + catalog[0].iso_time + "\n")
        handle.write("gain=0.5\n")
        handle.write("illuminances=%.12f\n" % first("illuminances").Value)
        handle.write(str(first("report")))
    example_path = os.path.join(
        ROOT, "dist", "Flare Reverse Glare GPU Example.gh")
    GH.Kernel.GH_DocumentIO(document).SaveQuiet(example_path)
    print("PASS GH end-to-end, cache, reduction, preview and idle behavior")
    print(result_path)
    print(example_path)


main()
