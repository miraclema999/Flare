# -*- coding: utf-8 -*-
"""Build the three Flare material Value List user objects.

Run inside Rhino 8 / Grasshopper (RhinoCode Python 3). Writes the .ghuser
files to D:\\Flare\\dist\\user_objects. The Yak package already ships them,
so no copy is installed by default; set FLARE_INSTALL_MATERIAL_USEROBJECTS=1
to also copy them into %APPDATA%\\Grasshopper\\UserObjects\\Flare for a
pre-package test (that copy then makes Grasshopper report a File Conflict).

The structure follows the installed UMCF-GH/cmap_list.ghuser: a GH_ValueList
with one quoted expression per item (so '|' is never parsed as an operator),
ListMode=DropDown by default, Description Category=Flare / SubCategory=Materials.
Each user object also embeds the matching 24x24 PNG from
D:\\Flare\\Flare_Materials_Icons\\png_24 via GH_UserObject.Icon.
"""
import io
import os
import shutil

import Grasshopper as GH
import System
from System.Drawing import Bitmap

HERE = r"D:\Flare\dist\user_objects"
INSTALL = os.path.join(os.environ["APPDATA"], "Grasshopper", "UserObjects", "Flare")
INSTALL_MANUALLY = os.environ.get("FLARE_INSTALL_MATERIAL_USEROBJECTS") == "1"
ICON_DIR = r"D:\Flare\Flare_Materials_Icons\png_24"
ICON_FILES = {
    "flare_mat_ggx": "FlareGGXMaterialsComponentIcon.png",
    "flare_mat_glazing": "FlareGlazingMaterialsComponentIcon.png",
    "flare_mat_nonglazing": "FlareNonGlazingMaterialsComponentIcon.png",
}

GGX = [
    ("Fine Bead-Blasted Stainless Steel", "ss_fine_blast|ggx|0.60|0.18|0.08"),
    ("Coarse Bead-Blasted Stainless Steel", "ss_coarse_blast|ggx|0.60|0.30|0.10"),
    ("Horizontal Brushed Stainless Steel (0 deg)", "ss_brushed_h|ggx_aniso|0.60|0.06|0.25|0|0.05"),
    ("Vertical Brushed Stainless Steel (90 deg)", "ss_brushed_v|ggx_aniso|0.60|0.06|0.25|90|0.05"),
    ("Anodized Silver Aluminum", "alu_anodized|ggx|0.72|0.22|0.08"),
    ("Horizontal Brushed Anodized Aluminum (0 deg)", "alu_brushed_h|ggx_aniso|0.72|0.08|0.28|0|0.06"),
    ("Vertical Brushed Anodized Aluminum (90 deg)", "alu_brushed_v|ggx_aniso|0.72|0.08|0.28|90|0.06"),
    ("Semi-Gloss PVDF Coated Aluminum (Light)", "pvdf_semigloss|ggx|0.05|0.15|0.45"),
    ("Matte PVDF Coated Aluminum", "pvdf_matte|ggx|0.04|0.35|0.40"),
    ("Acid-Etched / Frosted Glass", "frosted_glass|ggx|0.04|0.20|0.15"),
    ("Polished Granite / Marble", "polished_stone|ggx|0.05|0.08|0.25"),
    ("Matte Light Stone / Terracotta", "matte_stone|ggx|0.04|0.55|0.45"),
]

GLAZING = [
    ("Clear Float Glass (Single Plate, IOR 1.52)", "clear_plate|fresnel_plate|1.52"),
    ("Spandrel / Fritted Opaque Glass (Single Surface)", "spandrel_glass|fresnel_single|1.52"),
    ("Low-E Double Glazing (Low Reflectance 12%)", "lowe_12|constant|0.12"),
    ("Low-E Double Glazing (Standard 16%)", "lowe_16|constant|0.16"),
    ("Solar-Control Coated Glass (25%, GB Limit)", "solar_ctrl_25|constant|0.25"),
    ("High-Reflective Coated Glass (30%)", "reflective_30|constant|0.30"),
    ("PV / BIPV Module (Anti-Reflective Coating)", "pv_ar|fresnel_single|1.35"),
    ("PV / BIPV Module (Smooth Glass, No AR)", "pv_smooth|fresnel_single|1.52"),
    ("Low-E Coated Glass 12% (Fresnel-Schlick)", "lowe_12_schlick|fresnel_schlick|0.12"),
    ("Low-E Coated Glass 16% (Fresnel-Schlick)", "lowe_16_schlick|fresnel_schlick|0.16"),
    ("Solar-Control Coated Glass 25% (Fresnel-Schlick)", "solar_ctrl_25_schlick|fresnel_schlick|0.25"),
    ("Acid-Etched / Frosted Glass (GGX, enable_ggx_=True)", "frosted_glass|ggx|0.04|0.20|0.15"),
]

NON_GLAZING = [
    ("8K Mirror Stainless Steel (Specular)", "mirror_ss|constant|0.65"),
    ("Polished Mirror Aluminum (Specular)", "mirror_alu|constant|0.85"),
    ("Polished Granite / Marble (GGX)", "polished_stone|ggx|0.05|0.08|0.25"),
    ("Glazed Terracotta / Ceramic Tile (GGX)", "glazed_ceramic|ggx|0.05|0.12|0.40"),
    ("Pre-Weathered Titanium-Zinc (GGX)", "titanium_zinc|ggx|0.45|0.28|0.10"),
    ("Matte / Slightly Oxidized Copper (GGX)", "matte_copper|ggx|0.55|0.25|0.08"),
    ("Patinated Copper / Verdigris (GGX)", "patina_copper|ggx|0.05|0.55|0.25"),
    ("Weathering Steel / Corten (GGX)", "corten_steel|ggx|0.04|0.65|0.18"),
    ("Exposed Concrete / Matte Plaster (GGX)", "concrete_matte|ggx|0.04|0.75|0.35"),
    ("Matte Light Stone / Terracotta (GGX)", "matte_stone|ggx|0.04|0.55|0.45"),
]

BATTERIES = [
    ("flare_mat_ggx", "Flare GGX Materials", "MatGGX", GGX,
     "Typical GGX rough / brushed facade materials. Requires enable_ggx_ = True "
     "on Flare Reverse Glare Solver."),
    ("flare_mat_glazing", "Flare Glazing Materials", "MatGlass", GLAZING,
     "Typical architectural glazing, curtain-wall and BIPV surface materials "
     "for _materials."),
    ("flare_mat_nonglazing", "Flare Non-Glazing Materials", "MatFacade",
     NON_GLAZING,
     "Typical non-glazing facade materials: specular mirrors plus matte / "
     "polished GGX stone, metal and concrete."),
]

path_field = System.Type.GetType(
    "Grasshopper.Kernel.GH_UserObject, Grasshopper").GetField(
        "m_path", System.Reflection.BindingFlags.NonPublic |
        System.Reflection.BindingFlags.Instance)


def build(key, name, nick, items, description):
    value_list = GH.Kernel.Special.GH_ValueList()
    value_list.CreateAttributes()
    value_list.ListItems.Clear()
    for display, expression in items:
        value_list.ListItems.Add(
            GH.Kernel.Special.GH_ValueListItem(display, '"%s"' % expression))
    value_list.ListItems[0].Selected = True
    value_list.Name = name
    value_list.NickName = nick
    value_list.Category = "Flare"
    value_list.SubCategory = "Materials"
    value_list.Description = description

    user_object = GH.Kernel.GH_UserObject()
    user_object.BaseGuid = value_list.ComponentGuid
    user_object.SetDataFromObject(value_list)
    user_object.Description.Name = name
    user_object.Description.NickName = nick
    user_object.Description.Category = "Flare"
    user_object.Description.SubCategory = "Materials"
    user_object.Description.Description = description
    user_object.Exposure = GH.Kernel.GH_Exposure.primary
    icon = Bitmap(os.path.join(ICON_DIR, ICON_FILES[key]))
    user_object.Icon = icon

    path = os.path.join(HERE, key + ".ghuser")
    path_field.SetValue(user_object, path)
    user_object.SaveToFile()
    icon.Dispose()
    if INSTALL_MANUALLY:
        os.makedirs(INSTALL, exist_ok=True)
        shutil.copyfile(path, os.path.join(INSTALL, key + ".ghuser"))
    return path


if __name__ == "__main__":
    os.makedirs(HERE, exist_ok=True)
    written = []
    for key, name, nick, items, description in BATTERIES:
        written.append(build(key, name, nick, items, description))
    print("\n".join(written))
