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
    /// Generic scalar heat-map: values are mapped through one of four
    /// perceptually ordered colour tables and written to a false-colour mesh.
    /// Values can be per vertex, per mesh face, or a single uniform value.
    /// </summary>
    public class FlareHeatmapComponent : GH_Component
    {
        private const int InValues = 0;
        private const int InMesh = 1;
        private const int InColormap = 2;
        private const int InUseLog = 3;
        private const int InMinValue = 4;
        private const int InMaxValue = 5;

        private const int OutMesh = 0;
        private const int OutReport = 1;

        private static readonly Color Neutral = Color.FromArgb(226, 229, 232);

        private Mesh _displayMesh;
        private BoundingBox _previewBounds = BoundingBox.Empty;

        public FlareHeatmapComponent()
            : base("Flare Heatmap", "FlareHeatmap",
                   "False-colour scalar heat-map on a mesh: per-vertex, " +
                   "per-face or uniform values, with Inferno / Viridis / " +
                   "Cividis / Turbo colour maps.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("ec3a64c7-ece4-4856-ad88-775c697bd2a8");

        public override GH_Exposure Exposure => GH_Exposure.tertiary;

        protected override Bitmap Icon => FlareIcons.Heatmap;

        public override bool IsPreviewCapable => true;

        /// <summary>
        /// Keep the false-colour mesh in the viewport clipping range even when
        /// the base mesh parameter preview is hidden; the component's own
        /// Preview toggle then controls the display on its own.
        /// </summary>
        public override BoundingBox ClippingBox
        {
            get
            {
                var bounds = base.ClippingBox;
                if (_previewBounds.IsValid)
                {
                    if (bounds.IsValid)
                    {
                        bounds.Union(_previewBounds);
                    }
                    else
                    {
                        bounds = _previewBounds;
                    }
                }
                return bounds;
            }
        }

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddNumberParameter("_values", "V",
                "Scalar values. Length must equal the mesh vertex count " +
                "(per-vertex), the mesh face count (per-face), or be 1 " +
                "(uniform). NaN / infinity is drawn neutral grey.",
                GH_ParamAccess.list);
            pManager.AddMeshParameter("_mesh", "M",
                "Base mesh to colour. Topology and geometry are preserved.",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("colormap_", "Cm",
                "0 Inferno (default), 1 Viridis, 2 Cividis, 3 Turbo.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("use_log_", "Lg",
                "Use log10 normalization (useful for luminance and Lv); " +
                "off = linear.",
                GH_ParamAccess.item, false);
            pManager.AddNumberParameter("min_value_", "Min",
                "Fixed lower bound, used only when max_value_ > 0.",
                GH_ParamAccess.item, 0.0);
            pManager.AddNumberParameter("max_value_", "Max",
                "Fixed upper bound; 0 = automatic range from finite values.",
                GH_ParamAccess.item, 0.0);
            for (var index = 0; index < 6; index++)
            {
                pManager[index].Optional = true;
            }
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddMeshParameter("mesh", "M",
                "False-colour copy of the input mesh, ready to bake or render. " +
                "The viewport uses unlit vertex colours.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "",
                GH_ParamAccess.item);
            pManager.HideParameter(OutMesh);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var values = new List<double>();
            Mesh mesh = null;
            var colormapInput = 0;
            var useLog = false;
            var minInput = 0.0;
            var maxInput = 0.0;
            DA.GetDataList(InValues, values);
            DA.GetData(InMesh, ref mesh);
            DA.GetData(InColormap, ref colormapInput);
            DA.GetData(InUseLog, ref useLog);
            DA.GetData(InMinValue, ref minInput);
            DA.GetData(InMaxValue, ref maxInput);

            if (mesh == null || mesh.Vertices.Count == 0
                || mesh.Faces.Count == 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Connect _mesh and _values.");
                PublishEmpty(DA, "Connect _mesh and _values.");
                return;
            }
            if (values.Count == 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Connect _values.");
                PublishEmpty(DA, "Connect _values.");
                return;
            }

            var vertexCount = mesh.Vertices.Count;
            var faceCount = mesh.Faces.Count;
            var mapping = 0;
            if (values.Count == 1)
            {
                mapping = 2;
            }
            else if (values.Count == vertexCount)
            {
                mapping = 0;
            }
            else if (values.Count == faceCount)
            {
                mapping = 1;
            }
            else
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    string.Format(CultureInfo.InvariantCulture,
                        "values count {0} matches neither mesh vertices ({1}) " +
                        "nor faces ({2}); one uniform value is also allowed.",
                        values.Count, vertexCount, faceCount));
                PublishEmpty(DA, "ERROR: values count does not match mesh.");
                return;
            }

            var colormap = (FlareColormapKind)Math.Clamp(colormapInput, 0, 3);
            if (colormapInput != (int)colormap)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "colormap_ was clamped to 0..3.");
            }

            var minimum = 0.0;
            var maximum = 0.0;
            var finiteCount = 0;
            var invalidCount = 0;
            var negativeCount = 0;
            foreach (var value in values)
            {
                if (double.IsNaN(value) || double.IsInfinity(value))
                {
                    invalidCount++;
                    continue;
                }
                if (finiteCount == 0)
                {
                    minimum = value;
                    maximum = value;
                }
                else
                {
                    minimum = Math.Min(minimum, value);
                    maximum = Math.Max(maximum, value);
                }
                finiteCount++;
                if (value < 0.0)
                {
                    negativeCount++;
                }
            }

            if (maxInput > 0.0)
            {
                if (!(minInput < maxInput))
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                        "max_value_ must be greater than min_value_.");
                    PublishEmpty(DA, "ERROR: max_value_ <= min_value_.");
                    return;
                }
                minimum = minInput;
                maximum = maxInput;
            }
            else if (minInput != 0.0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "min_value_ is ignored while max_value_ is 0 (auto range).");
            }

            var watch = System.Diagnostics.Stopwatch.StartNew();
            var result = BuildMesh(mesh, values, mapping, colormap, useLog,
                minimum, maximum);
            watch.Stop();
            _displayMesh = result;
            _previewBounds = result != null && result.Faces.Count > 0
                ? result.GetBoundingBox(true)
                : BoundingBox.Empty;

            DA.SetData(OutMesh, result);
            DA.SetData(OutReport, Report(values.Count, mesh, mapping, colormap,
                useLog, minimum, maximum, finiteCount, invalidCount,
                negativeCount, result, watch.Elapsed.TotalMilliseconds));
        }

        private static Mesh BuildMesh(Mesh source, List<double> values,
            int mapping, FlareColormapKind colormap, bool useLog,
            double minimum, double maximum)
        {
            var result = new Mesh();
            if (mapping == 0)
            {
                for (var index = 0; index < source.Vertices.Count; index++)
                {
                    result.Vertices.Add(source.Vertices[index]);
                }
                for (var index = 0; index < source.Faces.Count; index++)
                {
                    AddFace(result, source.Faces[index]);
                }
                for (var index = 0; index < values.Count; index++)
                {
                    result.VertexColors.Add(ColorFor(values[index], colormap,
                        useLog, minimum, maximum));
                }
            }
            else if (mapping == 1)
            {
                for (var index = 0; index < source.Faces.Count; index++)
                {
                    var face = source.Faces[index];
                    var color = ColorFor(values[index], colormap, useLog,
                        minimum, maximum);
                    AddFaceWithColor(result, source, face, color);
                }
            }
            else
            {
                for (var index = 0; index < source.Vertices.Count; index++)
                {
                    result.Vertices.Add(source.Vertices[index]);
                }
                for (var index = 0; index < source.Faces.Count; index++)
                {
                    AddFace(result, source.Faces[index]);
                }
                var color = ColorFor(values[0], colormap, useLog, minimum,
                    maximum);
                for (var index = 0; index < result.Vertices.Count; index++)
                {
                    result.VertexColors.Add(color);
                }
            }
            result.Normals.ComputeNormals();
            return result;
        }

        private static void AddFace(Mesh mesh, MeshFace face)
        {
            if (face.IsQuad)
            {
                mesh.Faces.AddFace(face.A, face.B, face.C, face.D);
            }
            else
            {
                mesh.Faces.AddFace(face.A, face.B, face.C);
            }
        }

        private static void AddFaceWithColor(Mesh target, Mesh source,
            MeshFace face, Color color)
        {
            var first = target.Vertices.Count;
            target.Vertices.Add(source.Vertices[face.A]);
            target.Vertices.Add(source.Vertices[face.B]);
            target.Vertices.Add(source.Vertices[face.C]);
            target.VertexColors.Add(color);
            target.VertexColors.Add(color);
            target.VertexColors.Add(color);
            if (face.IsQuad)
            {
                target.Vertices.Add(source.Vertices[face.D]);
                target.VertexColors.Add(color);
                target.Faces.AddFace(first, first + 1, first + 2, first + 3);
            }
            else
            {
                target.Faces.AddFace(first, first + 1, first + 2);
            }
        }

        private static Color ColorFor(double value, FlareColormapKind colormap,
            bool useLog, double minimum, double maximum)
        {
            if (double.IsNaN(value) || double.IsInfinity(value))
            {
                return Neutral;
            }
            var t = useLog
                ? FlareScalarColormap.NormalizeLog10(value, minimum, maximum)
                : FlareScalarColormap.NormalizeLinear(value, minimum, maximum);
            return FlareScalarColormap.Sample(colormap, t);
        }

        private string Report(int valueCount, Mesh source, int mapping,
            FlareColormapKind colormap, bool useLog, double minimum,
            double maximum, int finiteCount, int invalidCount,
            int negativeCount, Mesh result, double milliseconds)
        {
            var text = new StringBuilder();
            text.AppendLine("Flare Heatmap 1.12.6");
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Values: {0}; mapping: {1}; colormap: {2}; normalization: {3}.",
                valueCount, MappingName(mapping), FlareScalarColormap.Name(colormap),
                useLog ? "log10" : "linear").AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Range: {0:G6} .. {1:G6}; finite {2}, invalid {3}, negative {4}.",
                minimum, maximum, finiteCount, invalidCount, negativeCount)
                .AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Mesh in: {0} faces / {1} vertices; out: {2} faces / {3} vertices.",
                source.Faces.Count, source.Vertices.Count, result.Faces.Count,
                result.Vertices.Count).AppendLine();
            if (invalidCount > 0)
            {
                text.AppendLine(
                    "Invalid values are drawn neutral #E2E5E8 and excluded " +
                    "from the range.");
            }
            if (negativeCount > 0 && useLog)
            {
                text.AppendLine(
                    "Negative values clamp to the log floor (t = 0).");
            }
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Elapsed: {0:F1} ms.", milliseconds);
            return text.ToString().TrimEnd();
        }

        private static string MappingName(int mapping)
        {
            switch (mapping)
            {
                case 1:
                    return "per face";
                case 2:
                    return "uniform";
                default:
                    return "per vertex";
            }
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _displayMesh = null;
            _previewBounds = BoundingBox.Empty;
            DA.SetData(OutMesh, new Mesh());
            DA.SetData(OutReport, report);
        }

        public override void DrawViewportMeshes(IGH_PreviewArgs args)
        {
            if (_displayMesh == null)
            {
                return;
            }
            args.Display.DrawMeshFalseColors(_displayMesh);
        }
    }
}
