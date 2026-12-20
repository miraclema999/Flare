"""Build the self-contained GH Python 3 source and user object inside Rhino."""

import io
import os
import re

import Grasshopper as GH
import System
from RhinoCodePluginGH.Parameters import ScriptVariableParam
from Rhino.Runtime.Code import RhinoCode
from Rhino.Runtime.Code.Languages import LanguageSpec
from System.Reflection import BindingFlags


HERE = os.path.dirname(os.path.abspath(__file__))
DIST = os.path.abspath(os.path.join(HERE, "..", "dist"))
NAME = "Flare Reverse Glare CPU"
NICK = "FlareRevGlare"
PY3 = System.Guid("719467e6-7cf5-4848-99b0-c5dd57e5442c")


INPUTS = [
    ("_meshes", "list", False, "Meshes. Empty is allowed for direct-sun tests."),
    ("_points", "list", True, "Detection points; each point receives an automatic local hemisphere."),
    ("_directions", "list", False, "Hemisphere axes: one global value or one per point. Default: +Z."),
    ("samples_", "item", False, "Uniform-solid-angle samples per detection point. Default: 256."),
    ("seed_", "item", False, "Unsigned 64-bit sampling seed. Default: 0."),
    ("_materials", "list", False, "Material definitions: model|value or tag|model|value. Models: fresnel_single, fresnel_plate, constant."),
    ("_face_materials", "list", False, "Material indices: one global value, one per mesh, or one per flattened source face."),
    ("_year", "item", True, "Single calendar year used for the solar catalog."),
    ("_latitude", "item", True, "Latitude in decimal degrees, north positive."),
    ("_longitude", "item", True, "Longitude in decimal degrees, east positive."),
    ("_timezone", "item", True, "Local standard-time UTC offset; no daylight-saving correction."),
    ("months_", "list", False, "Months 1..12. Default: every month."),
    ("days_", "list", False, "Days applied to every selected month. Default: every valid day."),
    ("hours_", "list", False, "Local standard hours 0..23. Default: every hour."),
    ("minutes_", "list", False, "Minutes 0..59. Default: 0 (hourly samples)."),
    ("max_bounces_", "item", False, "Maximum specular reflections per ray. Default: 3."),
    ("min_throughput_", "item", False, "Stop below this cumulative reflectance. Default: 0.001."),
    ("angle_tolerance_", "item", False, "Sun matching angular tolerance in degrees. Default: 1."),
    ("min_altitude_", "item", False, "Minimum solar altitude in degrees. Default: 0."),
    ("batch_rays_", "item", False, "Maximum sampled rays per batch. Default: 500000."),
    ("tail_length_", "item", False, "Display-only escaped-ray tail length. Default: 1; never used for matching."),
    ("preview_limit_", "item", False, "Maximum valid unique-path Polylines. Default: 200; 0 disables preview."),
    ("_run", "item", False, "Set True to run. False keeps the last successful result."),
]


OUTPUTS = [
    ("paths", "Valid unique-path Polylines, bounded by preview_limit_; branches are detector/path."),
    ("detector_ids", "Stable detector ID for each unique physical path."),
    ("sun_times", "One ISO local-standard-time string per unique physical path."),
    ("sun_altitudes", "Matched solar altitude in degrees; aligned with sun_times."),
    ("angle_errors", "Representative-sample angular separation in degrees."),
    ("path_gains", "Representative path product of specular reflectances."),
    ("illuminances", "Per-unique-path direct-normal-equivalent lux; not DGP or annual energy."),
    ("hit_faces", "Ordered source faces as mesh_index:face_index for each unique path."),
    ("support_counts", "Number of angular samples merged into each physical path; never a lux multiplier."),
    ("representative_rays", "Stable ray ID of the minimum-angle representative sample."),
    ("status_counts", "Termination counts over all sampled rays as status:count strings."),
    ("report", "Run summary, cache state and separated stage timings."),
]


def combined_source(component="component", extra_modules=()):
    parts = []
    modules = ["core", "contracts", "fingerprints", "sampling", "cpu",
               "reduction", "preview", "runtime"]
    if component == "gpu_component":
        modules.extend(["native", "gpu_runtime"])
    modules.extend(extra_modules)
    modules.append(component)
    for name in modules:
        with io.open(os.path.join(HERE, name + ".py"), "r", encoding="utf-8") as handle:
            source = handle.read()
        if name != "core":
            source = source.replace("from __future__ import print_function\n", "")
        source = re.sub(r"# GH_IMPORTS_BEGIN.*?# GH_IMPORTS_END", "", source,
                        flags=re.DOTALL)
        parts.append("# ---------- Flare: %s ----------\n%s" % (name, source))
    return "\n\n".join(parts)


def configure_parameter(parameter, name, access, optional, tooltip):
    parameter.Name = name
    parameter.NickName = name
    parameter.ToolTip = tooltip
    parameter.Access = (GH.Kernel.GH_ParamAccess.list if access == "list"
                        else GH.Kernel.GH_ParamAccess.item)
    parameter.Optional = not optional
    try:
        parameter.TypeHints.Select("No Type Hint")
    except Exception:
        pass


def build(component="component", name=NAME,
          nick=NICK, subcategory="CPU", inputs=None, outputs=None,
          extra_modules=()):
    inputs = INPUTS if inputs is None else inputs
    outputs = OUTPUTS if outputs is None else outputs
    if not os.path.isdir(DIST):
        os.makedirs(DIST)
    source = combined_source(component, extra_modules)
    source_path = os.path.join(DIST, name + ".py")
    with io.open(source_path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(source)

    proxy = GH.Instances.ComponentServer.EmitObjectProxy(PY3)
    component = proxy.CreateInstance()
    component.CreateAttributes()
    component.NickName = nick
    component.Name = name
    component.Message = "0.2.0"
    component.Category = "Flare"
    component.SubCategory = subcategory

    component_type = component.GetType()
    context = None
    while component_type is not None:
        field = component_type.GetField(
            "Context", BindingFlags.Public | BindingFlags.NonPublic |
            BindingFlags.Instance)
        if field is not None:
            context = field.GetValue(component)
            break
        component_type = component_type.BaseType
    if context is None:
        raise RuntimeError("Cannot access the Python 3 component script context")
    if context.Script is None:
        language = RhinoCode.Languages.QueryLatest(LanguageSpec.Python3)
        if language is None:
            raise RuntimeError("The Rhino Python 3 language is not loaded")
        context.SetScript(language)
    context.Script.Text = source
    context.Script.Title = nick

    while component.Params.Input.Count < len(inputs):
        component.Params.RegisterInputParam(
            ScriptVariableParam("input"))
    for index, specification in enumerate(inputs):
        configure_parameter(component.Params.Input[index], *specification)

    while component.Params.Output.Count < len(outputs) + 1:
        component.Params.RegisterOutputParam(
            ScriptVariableParam("output"))
    component.Params.Output[0].Name = "out"
    component.Params.Output[0].NickName = "out"
    component.Params.Output[0].ToolTip = "Python standard output and errors."
    for index, (output_name, tooltip) in enumerate(outputs, 1):
        parameter = component.Params.Output[index]
        parameter.Name = output_name
        parameter.NickName = output_name
        parameter.ToolTip = tooltip
        try:
            parameter.TypeHints.Select("No Type Hint")
        except Exception:
            pass

    user_object = GH.Kernel.GH_UserObject()
    user_object.BaseGuid = PY3
    user_object.SetDataFromObject(component)
    user_object.Description.Name = name
    user_object.Description.Description = (
        subcategory + " backward specular ray tracing with annual solar-direction matching.")
    user_object.Description.Category = "Flare"
    user_object.Description.SubCategory = subcategory
    user_object.Exposure = GH.Kernel.GH_Exposure.primary

    output_path = os.path.join(DIST, name + ".ghuser")
    user_type = System.Type.GetType("Grasshopper.Kernel.GH_UserObject, Grasshopper")
    path_field = user_type.GetField("m_path", BindingFlags.NonPublic |
                                    BindingFlags.Instance)
    path_field.SetValue(user_object, output_path)
    user_object.SaveToFile()
    print(source_path)
    print(output_path)


if __name__ == "__main__":
    build()
