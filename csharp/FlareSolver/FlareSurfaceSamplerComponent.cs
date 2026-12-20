using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Samples a Surface / Brep on a physical-size grid and returns one test
    /// point and outward normal per cell, plus a matching quad mesh. The mesh
    /// has one face per point, so it can be fed directly to Flare Heatmap.
    /// </summary>
    public class FlareSurfaceSamplerComponent : GH_Component
    {
        private const int InGeometry = 0;
        private const int InGridSize = 1;
        private const int InMaxPoints = 2;
        private const int InExcludeRoofBottom = 3;

        private const int OutPoints = 0;
        private const int OutVectors = 1;
        private const int OutMesh = 2;
        private const int OutReport = 3;

        private const double DefaultGridSize = 1.0;
        private const int DefaultMaxPoints = 200000;
        private const int MaxDivisionsPerDirection = 2000;

        public FlareSurfaceSamplerComponent()
            : base("Flare Surface Sampler", "FlareSurfaceSample",
                   "Samples a Surface or Brep on a grid: test points, outward " +
                   "normals and a matching quad mesh (one face per point).",
                   "Flare", "Setup")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("a72c927d-8d3e-46dd-a480-42bfb8cdfbbc");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.SurfaceSampler;

        public override bool IsPreviewCapable => true;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddGeometryParameter("_geometry", "G",
                "Surface or Brep to sample. Multiple Breps and Brep faces are " +
                "supported; each face gets its own physical-size grid.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("grid_size_", "Gs",
                "Target grid spacing in model units (> 0). The actual spacing " +
                "is adjusted so each surface domain divides evenly.",
                GH_ParamAccess.item, DefaultGridSize);
            pManager.AddIntegerParameter("max_points_", "Mp",
                "Safety cap on the total number of test points; 0 = no cap. " +
                "A capped grid is coarsened and reported.",
                GH_ParamAccess.item, DefaultMaxPoints);
            pManager.AddBooleanParameter("exclude_roof_bottom_", "Xb",
                "When True, skip grid cells whose outward normal is within 45 " +
                "degrees of vertical (|n_z| > 0.707): roof tops and undersides " +
                "are omitted and only facade-like surfaces are sampled. Default " +
                "True; set False to keep the 1.4.0 behaviour.",
                GH_ParamAccess.item, true);
            pManager[1].Optional = true;
            pManager[2].Optional = true;
            pManager[3].Optional = true;
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddPointParameter("points", "P",
                "One test point at the centre of every accepted grid cell.",
                GH_ParamAccess.list);
            pManager.AddVectorParameter("vectors", "V",
                "Outward surface normal at each test point (Brep orientation " +
                "is respected).",
                GH_ParamAccess.list);
            pManager.AddMeshParameter("mesh", "M",
                "Quad mesh of the same cells, one face per test point. It is " +
                "ready for Flare Heatmap or any per-face false-colour viewer.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var geometry = new List<GeometryBase>();
            var gridSize = DefaultGridSize;
            var maxPoints = DefaultMaxPoints;
            DA.GetDataList(InGeometry, geometry);
            DA.GetData(InGridSize, ref gridSize);
            DA.GetData(InMaxPoints, ref maxPoints);
            var excludeRoofBottom = false;
            DA.GetData(InExcludeRoofBottom, ref excludeRoofBottom);

            if (geometry.Count == 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Connect _geometry (a Surface or Brep).");
                PublishEmpty(DA, "Connect _geometry.");
                return;
            }
            if (!(gridSize > 0.0) || double.IsNaN(gridSize)
                || double.IsInfinity(gridSize))
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "grid_size_ must be a finite value greater than zero.");
                PublishEmpty(DA, "ERROR: grid_size_ must be > 0.");
                return;
            }
            if (maxPoints < 0)
            {
                maxPoints = 0;
            }

            var breps = new List<Brep>();
            var unsupported = 0;
            foreach (var item in geometry)
            {
                if (item is Brep brep)
                {
                    if (brep.Faces.Count > 0)
                    {
                        breps.Add(brep);
                    }
                    continue;
                }
                if (item is Surface surface)
                {
                    var converted = Brep.CreateFromSurface(surface);
                    if (converted != null && converted.Faces.Count > 0)
                    {
                        breps.Add(converted);
                    }
                    else
                    {
                        unsupported++;
                    }
                    continue;
                }
                unsupported++;
            }
            if (breps.Count == 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "No usable Surface or Brep was found in _geometry.");
                PublishEmpty(DA, "ERROR: no Surface/Brep input.");
                return;
            }

            var watch = System.Diagnostics.Stopwatch.StartNew();
            var points = new List<Point3d>();
            var vectors = new List<Vector3d>();
            var mesh = new Mesh();
            var skipped = 0;
            var coarsened = false;
            var truncated = false;
            var faceCount = 0;
            foreach (var brep in breps)
            {
                for (var faceIndex = 0; faceIndex < brep.Faces.Count; faceIndex++)
                {
                    faceCount++;
                    var face = brep.Faces[faceIndex];
                    if (maxPoints > 0 && points.Count >= maxPoints)
                    {
                        truncated = true;
                        break;
                    }
                    SampleFace(face, gridSize, maxPoints, points, vectors, mesh,
                        excludeRoofBottom, ref skipped, ref coarsened, ref truncated);
                }
                if (maxPoints > 0 && points.Count >= maxPoints)
                {
                    truncated = true;
                    break;
                }
            }
            mesh.Normals.ComputeNormals();
            watch.Stop();

            if (unsupported > 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    string.Format(CultureInfo.InvariantCulture,
                        "{0} input object(s) were not Surface/Brep and were ignored.",
                        unsupported));
            }
            if (truncated)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "max_points_ was reached; the grid was coarsened/stopped. " +
                    "Increase max_points_ or grid_size_ for the full surface.");
            }
            if (coarsened && !truncated)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "A face exceeded the per-direction division limit; its grid " +
                    "is coarser than grid_size_.");
            }

            DA.SetDataList(OutPoints, points);
            DA.SetDataList(OutVectors, vectors);
            DA.SetData(OutMesh, mesh);
            DA.SetData(OutReport, Report(breps.Count, faceCount, gridSize,
                maxPoints, points.Count, mesh, skipped, coarsened, truncated,
                unsupported, watch.Elapsed.TotalMilliseconds));
        }

        private static void SampleFace(BrepFace face, double gridSize,
            int maxPoints, List<Point3d> points, List<Vector3d> vectors,
            Mesh mesh, bool excludeRoofBottom,
            ref int skipped, ref bool coarsened, ref bool truncated)
        {
            var surface = face.UnderlyingSurface();
            if (surface == null)
            {
                return;
            }
            var uDomain = face.Domain(0);
            var vDomain = face.Domain(1);
            if (!uDomain.IsIncreasing || !vDomain.IsIncreasing)
            {
                return;
            }
            var u0 = uDomain.Min;
            var u1 = uDomain.Max;
            var v0 = vDomain.Min;
            var v1 = vDomain.Max;
            var uMid = 0.5 * (u0 + u1);
            var vMid = 0.5 * (v0 + v1);

            var uLength = SurfaceLength(surface, 0, vMid);
            var vLength = SurfaceLength(surface, 1, uMid);
            if (!(uLength > 0.0) || !(vLength > 0.0))
            {
                return;
            }

            var nu = Math.Max(1, (int)Math.Ceiling(uLength / gridSize));
            var nv = Math.Max(1, (int)Math.Ceiling(vLength / gridSize));
            if (nu > MaxDivisionsPerDirection
                || nv > MaxDivisionsPerDirection)
            {
                nu = Math.Min(nu, MaxDivisionsPerDirection);
                nv = Math.Min(nv, MaxDivisionsPerDirection);
                coarsened = true;
            }

            var remaining = maxPoints > 0
                ? maxPoints - points.Count
                : int.MaxValue;
            if (remaining <= 0)
            {
                truncated = true;
                return;
            }
            var cellCount = (long)nu * nv;
            if (maxPoints > 0 && cellCount > remaining)
            {
                var scale = Math.Sqrt(remaining / (double)cellCount);
                nu = Math.Max(1, (int)Math.Floor(nu * scale));
                nv = Math.Max(1, (int)Math.Floor(nv * scale));
                while ((long)nu * nv > remaining)
                {
                    if (nu >= nv && nu > 1)
                    {
                        nu--;
                    }
                    else if (nv > 1)
                    {
                        nv--;
                    }
                    else
                    {
                        break;
                    }
                }
                coarsened = true;
                truncated = true;
            }

            var du = (u1 - u0) / nu;
            var dv = (v1 - v0) / nv;
            var reversed = face.OrientationIsReversed;
            var checkTrim = !face.IsSurface;
            var stride = nu + 1;
            var nodes = new Point3d[stride * (nv + 1)];
            for (var j = 0; j <= nv; j++)
            {
                var v = v0 + j * dv;
                for (var i = 0; i <= nu; i++)
                {
                    nodes[j * stride + i] =
                        surface.PointAt(u0 + i * du, v);
                }
            }
            for (var j = 0; j < nv; j++)
            {
                var va = v0 + j * dv;
                var vb = va + dv;
                var vc = 0.5 * (va + vb);
                for (var i = 0; i < nu; i++)
                {
                    if (maxPoints > 0 && points.Count >= maxPoints)
                    {
                        truncated = true;
                        return;
                    }
                    var ua = u0 + i * du;
                    var ub = ua + du;
                    var uc = 0.5 * (ua + ub);
                    if (checkTrim
                        && face.IsPointOnFace(uc, vc) == PointFaceRelation.Exterior)
                    {
                        skipped++;
                        continue;
                    }
                    var point = surface.PointAt(uc, vc);
                    var normal = surface.NormalAt(uc, vc);
                    if (!point.IsValid || !normal.Unitize())
                    {
                        skipped++;
                        continue;
                    }
                    if (reversed)
                    {
                        normal.Reverse();
                    }
                    // 1.4.1 S2.3: drop roof tops and undersides by outward
                    // normal, before any mesh face or test point is emitted.
                    if (excludeRoofBottom
                        && Math.Abs(normal.Z) > 0.7071067811865476)
                    {
                        skipped++;
                        continue;
                    }
                    var pa = nodes[j * stride + i];
                    var pb = nodes[j * stride + i + 1];
                    var pc = nodes[(j + 1) * stride + i + 1];
                    var pd = nodes[(j + 1) * stride + i];
                    if (!pa.IsValid || !pb.IsValid || !pc.IsValid
                        || !pd.IsValid)
                    {
                        skipped++;
                        continue;
                    }
                    var first = mesh.Vertices.Count;
                    mesh.Vertices.Add(pa);
                    mesh.Vertices.Add(pb);
                    mesh.Vertices.Add(pc);
                    mesh.Vertices.Add(pd);
                    if (reversed)
                    {
                        mesh.Faces.AddFace(first, first + 3, first + 2,
                            first + 1);
                    }
                    else
                    {
                        mesh.Faces.AddFace(first, first + 1, first + 2,
                            first + 3);
                    }
                    points.Add(point);
                    vectors.Add(normal);
                }
            }
        }

        private static double SurfaceLength(Surface surface, int direction,
            double constantParameter)
        {
            try
            {
                var curve = surface.IsoCurve(direction, constantParameter);
                if (curve != null)
                {
                    var length = curve.GetLength();
                    if (length > 0.0)
                    {
                        return length;
                    }
                }
            }
            catch (Exception)
            {
                // Fall through to a corner-distance estimate.
            }
            var domain0 = surface.Domain(0);
            var domain1 = surface.Domain(1);
            var a = surface.PointAt(domain0.Min, domain1.Min);
            var b = direction == 0
                ? surface.PointAt(domain0.Max, domain1.Min)
                : surface.PointAt(domain0.Min, domain1.Max);
            return a.DistanceTo(b);
        }

        private static string Report(int brepCount, int faceCount,
            double gridSize, int maxPoints, int pointCount, Mesh mesh,
            int skipped, bool coarsened, bool truncated, int unsupported,
            double milliseconds)
        {
            var text = new StringBuilder();
            text.AppendLine("Flare Surface Sampler 1.12.6");
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Geometry: {0} Brep(s), {1} face(s); grid {2:G6} model units.",
                brepCount, faceCount, gridSize).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Points: {0}; vectors: {0}; mesh: {1} faces, {2} vertices.",
                pointCount, mesh.Faces.Count, mesh.Vertices.Count).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Trimmed/empty cells skipped: {0}. Cap: {1}; reached: {2}; " +
                "coarsened: {3}.",
                skipped, maxPoints > 0
                    ? maxPoints.ToString(CultureInfo.InvariantCulture)
                    : "none",
                truncated ? "yes" : "no", coarsened ? "yes" : "no").AppendLine();
            if (unsupported > 0)
            {
                text.AppendFormat(CultureInfo.InvariantCulture,
                    "Ignored non-Surface/Brep inputs: {0}.", unsupported)
                    .AppendLine();
            }
            text.AppendFormat(CultureInfo.InvariantCulture,
                "One mesh face per point; vectors are outward face normals. " +
                "Elapsed: {0:F1} ms.", milliseconds);
            return text.ToString().TrimEnd();
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutPoints, Array.Empty<Point3d>());
            DA.SetDataList(OutVectors, Array.Empty<Vector3d>());
            DA.SetData(OutMesh, new Mesh());
            DA.SetData(OutReport, report);
        }
    }
}
