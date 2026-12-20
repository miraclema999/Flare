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
    /// Battery C: dense per-face worst glare severity from the solve-time
    /// acceptance, painted on the run's meshes (viewport + bakeable mesh
    /// output). The colour map is selectable (Inferno / Viridis / Cividis /
    /// Turbo) like the Heatmap battery. The meshes come from the stored run
    /// itself, so the canvas needs one wire only.
    /// </summary>
    public class FlareFaceGlareComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InDetector = 1;
        private const int InMode = 2;
        private const int InColormap = 3;

        private const int OutSeverities = 0;
        private const int OutContributing = 1;
        private const int OutReport = 2;
        private const int OutMesh = 3;

        /// <summary>Faces without a path stay neutral grey.</summary>
        private static readonly Color Neutral = Color.FromArgb(205, 205, 205);

        private static readonly string[] ModeNames =
        {
            "all reflections (acceptable + slight + strong)",
            "slight + strong",
            "strong only",
        };

        private FaceGlareOutput _cached;
        private Mesh _displayMesh;
        private BoundingBox _previewBounds = BoundingBox.Empty;

        public FlareFaceGlareComponent()
            : base("Flare Annual Face Glare Map", "FlareAnnualFaceGlareMap",
                   "Annual per-face worst glare severity painted on the run's " +
                   "meshes with a selectable colour map. Right-click this " +
                   "component -> Preview to toggle its false-colour viewport " +
                   "display (independent of upstream geometry previews).",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid => new Guid("8e3c1a24-6f9d-4b5a-9d70-2c3e4f5a6b72");

        public override GH_Exposure Exposure => GH_Exposure.tertiary;

        protected override Bitmap Icon => FlareIcons.FaceGlare;

        public override bool IsPreviewCapable => true;

        /// <summary>
        /// This battery has scalar inputs only and hides its mesh output, so
        /// the base clipping box is empty and the false-colour scene depended
        /// on some upstream preview geometry to enter the viewport depth range.
        /// Union the painted scene bbox so this component's own Preview toggle
        /// controls the display independently.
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
            pManager.AddTextParameter("_run_id", "R", "Solver run_id (FLR-...).",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("detector_", "Di",
                "Detector index (0-based); -1 takes the worst over every detector.",
                GH_ParamAccess.item, -1);
            pManager.AddIntegerParameter("mode_", "Md",
                "0 all reflections, 1 slight+strong, 2 strong only.",
                GH_ParamAccess.item, 1);
            pManager.AddIntegerParameter("colormap_", "Cm",
                "0 Inferno (default), 1 Viridis, 2 Cividis, 3 Turbo. Severity " +
                "codes 1..3 map to t = code / 3; grey = no path.",
                GH_ParamAccess.item, 0);
            for (var index = 0; index < 4; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddIntegerParameter("face_severities", "Fs",
                "Dense codes per source face: 0 none, 1 acceptable, 2 slight, 3 strong.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("contributing_faces", "N",
                "Faces kept by mode_ (code > 0).", GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            pManager.AddMeshParameter("mesh", "M",
                "False-colour copy of the run's meshes with the severity map " +
                "baked into vertex colours; ready to bake or render.",
                GH_ParamAccess.item);
            pManager.HideParameter(OutMesh);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var detector = -1;
            var mode = 1;
            var colormapInput = 0;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InDetector, ref detector);
            DA.GetData(InMode, ref mode);
            DA.GetData(InColormap, ref colormapInput);
            if (colormapInput < 0 || colormapInput > 3)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "colormap_ was clamped to 0..3 (Inferno, Viridis, Cividis, Turbo).");
                colormapInput = Math.Max(0, Math.Min(3, colormapInput));
            }
            var kind = (FlareColormapKind)colormapInput;
            if (mode < 0 || mode > 2)
            {
                PublishEmpty(DA, "ERROR: mode_ must be 0 (all), 1 (slight+strong) " +
                                 "or 2 (strong only).");
                return;
            }
            if (detector < -1)
            {
                PublishEmpty(DA, "ERROR: detector_ must be -1 (all detectors) or a " +
                                 "0-based detector index.");
                return;
            }
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            var key = string.Join("|", runId,
                detector.ToString(CultureInfo.InvariantCulture),
                mode.ToString(CultureInfo.InvariantCulture),
                colormapInput.ToString(CultureInfo.InvariantCulture));
            if (_cached != null && _cached.Key == key)
            {
                _displayMesh = _cached.Display;
                _previewBounds = _displayMesh != null
                    && _displayMesh.Faces.Count > 0
                    ? _displayMesh.GetBoundingBox(true)
                    : BoundingBox.Empty;
                Publish(DA, _cached);
                return;
            }
            try
            {
                var result = FlareResultStore.Get(runId);
                if (result == null)
                {
                    throw new InvalidOperationException(string.Format(
                        "Unknown run_id '{0}'. The session store keeps the last 8 " +
                        "results; rerun the Solver if it was evicted.", runId));
                }
                if (detector >= result.DetectorCount)
                {
                    throw new InvalidOperationException(string.Format(
                        "detector_ {0} is outside 0..{1}", detector,
                        result.DetectorCount - 1));
                }
                var clock = System.Diagnostics.Stopwatch.StartNew();
                var effectiveDetector = detector;
                if (result.FaceMapMode == 2 && detector >= 0)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "This scene stores one face value per detector-face cell " +
                        "budget-wise, so per-detector colours are unavailable at this " +
                        "scale; showing the worst-over-all-detectors map instead. " +
                        "Raise face_map_budget_mb_ in Flare Solver Settings for " +
                        "per-detector detail.");
                    effectiveDetector = -1;
                }
                FaceSeverityRows rows;
                try
                {
                    rows = FlareReaders.ReadFaceSeverity(
                        result.Events.DangerousGetHandle(),
                        effectiveDetector < 0 ? uint.MaxValue : (uint)effectiveDetector,
                        mode);
                }
                catch (FlareException error) when (error.Message.Contains(
                    "unavailable", StringComparison.OrdinalIgnoreCase))
                {
                    throw new InvalidOperationException(
                        "Face colours are unavailable for this run: " + error.Message +
                        ". Re-solve with the Solver on this solar disk (a rebuilt " +
                        "event store has no face map), or reduce the face count when " +
                        "detectors x faces exceeds the 16M cell limit.");
                }
                var output = new FaceGlareOutput
                {
                    Key = key,
                    RunId = result.RunId,
                    Detector = effectiveDetector,
                    DetectorCount = result.DetectorCount,
                    FaceMapMode = result.FaceMapMode,
                    DiskIntegration = result.DiskIntegration,
                    Mode = mode,
                    FaceCount = rows.FaceCount,
                    Contributing = rows.Contributing,
                    Dense = rows.Dense,
                    Seconds = clock.Elapsed.TotalSeconds,
                    Colormap = kind,
                };
                _cached = output;
                _displayMesh = BuildDisplayMesh(result.Scene, rows.Dense,
                    rows.FaceCount, kind, out var facesMismatch);
                _previewBounds = _displayMesh != null
                    && _displayMesh.Faces.Count > 0
                    ? _displayMesh.GetBoundingBox(true)
                    : BoundingBox.Empty;
                output.Display = _displayMesh;
                output.FacesMismatch = facesMismatch;
                output.Build();
                Publish(DA, output);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        /// <summary>
        /// False-colour copy built from the packed scene: every triangle carries
        /// its original face id (PackedScene.SourceFaces), so the map matches the
        /// solve even when the GH mesh arrived triangulated. A face without a
        /// value stays neutral grey.
        /// </summary>
        private static Mesh BuildDisplayMesh(PackedScene scene, byte[] dense,
            int faceCount, FlareColormapKind kind, out bool mismatch)
        {
            mismatch = false;
            if (scene == null || scene.TriangleCount == 0)
            {
                mismatch = true;
                return null;
            }
            if (scene.SourceFaceCount != dense.Length)
            {
                mismatch = true;
                return null;
            }
            var display = new Mesh();
            var vertices = scene.Vertices;
            var faces = scene.SourceFaces;
            var faceOffsets = scene.FaceOffsets;
            for (var triangle = 0; triangle < scene.TriangleCount; triangle++)
            {
                // SourceFaces is a flat [meshIndex, faceIndex] pair per triangle
                // (1.6.3); the map is indexed by the global original face id.
                var mesh = (int)faces[triangle * 2];
                var face = (int)faces[triangle * 2 + 1];
                if (mesh < 0 || mesh >= faceOffsets.Length)
                {
                    continue;
                }
                var source = (int)faceOffsets[mesh] + face;
                if (source < 0 || source >= dense.Length)
                {
                    continue;
                }
                var code = dense[source];
                var color = code > 0 && code <= 3
                    ? FlareScalarColormap.Sample(kind, code / 3.0)
                    : Neutral;
                var baseIndex = triangle * 3;
                var a = display.Vertices.Add(new Point3f(
                    vertices[baseIndex * 3], vertices[baseIndex * 3 + 1],
                    vertices[baseIndex * 3 + 2]));
                var b = display.Vertices.Add(new Point3f(
                    vertices[(baseIndex + 1) * 3], vertices[(baseIndex + 1) * 3 + 1],
                    vertices[(baseIndex + 1) * 3 + 2]));
                var c = display.Vertices.Add(new Point3f(
                    vertices[(baseIndex + 2) * 3], vertices[(baseIndex + 2) * 3 + 1],
                    vertices[(baseIndex + 2) * 3 + 2]));
                display.VertexColors.Add(color);
                display.VertexColors.Add(color);
                display.VertexColors.Add(color);
                display.Faces.AddFace(a, b, c);
            }
            display.Normals.ComputeNormals();
            return display;
        }

        private static void Publish(IGH_DataAccess DA, FaceGlareOutput output)
        {
            var codes = new int[output.Dense.Length];
            for (var index = 0; index < codes.Length; index++)
            {
                codes[index] = output.Dense[index];
            }
            DA.SetDataList(OutSeverities, codes);
            DA.SetData(OutContributing, output.Contributing);
            DA.SetData(OutReport, output.Report);
            DA.SetData(OutMesh, output.Display);
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            _displayMesh = null;
            _previewBounds = BoundingBox.Empty;
            DA.SetDataList(OutSeverities, Array.Empty<int>());
            DA.SetData(OutContributing, 0);
            DA.SetData(OutReport, report);
            DA.SetData(OutMesh, null);
        }

        public override void DrawViewportMeshes(IGH_PreviewArgs args)
        {
            if (_displayMesh == null)
            {
                return;
            }
            args.Display.DrawMeshFalseColors(_displayMesh);
        }

        internal static string ModeLabel(int mode)
        {
            return mode >= 0 && mode < ModeNames.Length ? ModeNames[mode] : "unknown";
        }
    }

    internal sealed class FaceGlareOutput
    {
        internal string Key = string.Empty;
        internal string RunId = string.Empty;
        internal int Detector;
        internal int DetectorCount;
        internal int FaceMapMode;
        internal int Mode;
        internal int FaceCount;
        internal int Contributing;
        internal bool DiskIntegration;
        internal byte[] Dense = Array.Empty<byte>();
        internal bool FacesMismatch;
        internal double Seconds;
        internal FlareColormapKind Colormap;
        internal Mesh Display;
        internal string Report = string.Empty;

        internal void Build()
        {
            var counts = new int[4];
            for (var index = 0; index < Dense.Length; index++)
            {
                counts[Dense[index] < 4 ? Dense[index] : 0]++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare Annual Face Glare Map 1.12.6");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detector: {1}; mode {2} = {3}", RunId,
                Detector < 0 ? "all" : Detector.ToString(CultureInfo.InvariantCulture),
                Mode, FlareFaceGlareComponent.ModeLabel(Mode)).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Source faces: {0}; contributing: {1} (acceptable {2}, slight {3}, " +
                "strong {4})", FaceCount, Contributing, counts[1], counts[2],
                counts[3]).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Colour map: {0}; t = code / 3; grey = no path. Meshes come from " +
                "the stored run.", FlareScalarColormap.Name(Colormap)).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Face map: {0}.",
                FaceMapMode == 1
                    ? "per-detector"
                    : FaceMapMode == 2
                        ? "face aggregate over all detectors (D x faces exceeded the budget)"
                        : "off").AppendLine();
            report.AppendLine(DiskIntegration
                ? "Disk integration: on (every event painted its solar-disk " +
                  "footprint; grey = no sampled path reaches the face)"
                : "Disk integration: off (one face per sampled mirror path; grey " +
                  "= no sampled path lands in the face)");
            if (FacesMismatch)
            {
                report.AppendLine(
                    "WARNING: the stored meshes do not match the solve scene face " +
                    "count; colour map disabled.");
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Dense scan {0:F4} s; detector x face cells {1}. {2}", Seconds,
                (long)FaceCount * (Detector < 0 ? DetectorCount : 1),
                FlareResultStore.Describe());
            Report = report.ToString().TrimEnd();
        }
    }
}
