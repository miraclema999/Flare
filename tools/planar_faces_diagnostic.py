"""Report how flat the quads of a mesh are.

Until 2026-11-25 the Flare Reverse Glare Solver only treated strictly planar
faces as mirrors (the two triangles of a quad coplanar within 1e-6 model units,
normal angle below about 0.08 degrees) and skipped warped quads without any
warning. The Solver now splits every quad along its shorter diagonal and solves
triangle by triangle, so this check is no longer needed before solving. It
stays as a quick measure of how warped a mesh is.

Use in a Grasshopper Python 3 script component with an item input `mesh`
(Mesh) and a Boolean toggle `run`, or paste the function into Rhino's Python
editor. Uses RhinoCommon only; it does not import the plugin.

    if run and mesh is not None:
        print(diagnose(mesh, scriptcontext.doc.ModelAbsoluteTolerance))

`planar_under_plugin_rule` counts the quads that satisfied the former rule (to
compare with earlier reports); `planar_within_model_tolerance` shows how many
quads are merely "flat enough" for modelling purposes. A quad counted by
neither is solved through its two triangles; whether a reflection exists then
depends on their planes.
"""
import math

import Rhino.Geometry as rg


def diagnose(mesh, model_tolerance):
    """Count the quads of a mesh that satisfy the Solver's former planar rule."""
    faces = mesh.Faces
    vertices = mesh.Vertices

    def dot(normal, point):
        return normal.X * point.X + normal.Y * point.Y + normal.Z * point.Z

    quads = 0
    strict = 0
    within_model_tolerance = 0
    worst_gap = 0.0
    worst_angle = 0.0
    for index in range(faces.Count):
        face = faces[index]
        if not face.IsQuad:
            continue
        quads += 1
        a, b, c, d = (vertices[face.A], vertices[face.B],
                      vertices[face.C], vertices[face.D])
        n1 = rg.Vector3d.CrossProduct(b - a, c - a)
        n1.Unitize()
        n2 = rg.Vector3d.CrossProduct(a - c, d - c)
        n2.Unitize()
        o1 = dot(n1, a)
        o2 = dot(n2, c)
        aligned = o2 if n1 * n2 >= 0.0 else -o2
        gap = abs(aligned - o1)
        angle = math.degrees(math.acos(min(1.0, abs(n1 * n2))))
        worst_gap = max(worst_gap, gap)
        worst_angle = max(worst_angle, angle)
        parallel = abs(n1 * n2) >= 1.0 - 1.0e-6
        if parallel and gap <= max(1.0e-6, 1.0e-6 * abs(o1)):
            strict += 1
        if abs(n1 * n2) >= 1.0 - 1.0e-3 and gap <= model_tolerance:
            within_model_tolerance += 1
    return {"faces": faces.Count, "quads": quads,
            "planar_under_plugin_rule": strict,
            "planar_within_model_tolerance": within_model_tolerance,
            "worst_plane_gap_model_units": worst_gap,
            "worst_normal_angle_deg": worst_angle}
