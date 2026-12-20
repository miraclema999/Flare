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
    /// Battery B: per-source-face reflected luminance of one detector at one
    /// catalog instant, painted on a false-colour copy of the run's meshes
    /// (viewport + bakeable mesh output). The colour map is selectable
    /// (Inferno / Viridis / Cividis / Turbo) like the Heatmap battery.
    /// </summary>
    public class FlareFaceLuminanceComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InDetector = 1;
        private const int InTimeIndex = 2;
        private const int InColormap = 3;
        private const int InUseLog = 4;
        private const int InMinValue = 5;
        private const int InMaxValue = 6;
        private const int InShowRays = 7;

        private const int OutFaceLuminances = 0;
        private const int OutContributing = 1;
        private const int OutReport = 2;
        private const int OutMesh = 3;

        /// <summary>Ramp stops for sqrt(B / Bmax); 0 stays neutral grey.</summary>
        private static readonly Color Neutral = Color.FromArgb(205, 205, 205);

        private FaceLuminanceOutput _cached;
        private Mesh _displayMesh;
        private BoundingBox _previewBounds = BoundingBox.Empty;
        // Battery B keeps one committed scene per run: a rough-face query needs
        // the GPU scene, and re-committing it per instant would dominate the
        // query time. The handle owns its packed copy, so an evicted run_id
        // does not invalidate it.
        private FlareSceneHandle _sceneHandle;
        private string _sceneRunId;
        // 1.7.0: per-vertex disk integration and the sun-tracking ray preview.
        private readonly List<Line> _rayLines = new List<Line>();
        private readonly List<Color> _rayColors = new List<Color>();

        public FlareFaceLuminanceComponent()
            : base("Flare Face Luminance Map", "FlareFaceLumMap",
                   "Per-face reflected luminance of one detector at one instant, " +
                   "painted on the run's meshes with a selectable colour map. " +
                   "Right-click this component -> Preview to toggle its " +
                   "false-colour viewport display (independent of upstream " +
                   "geometry previews).",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid => new Guid("7d2b0f13-5e8c-4a49-8c6f-1b2d3e4f5a61");

        public override GH_Exposure Exposure => GH_Exposure.tertiary;

        protected override Bitmap Icon => FlareIcons.FaceLuminance;

        public override bool IsPreviewCapable => true;

        /// <summary>
        /// Grasshopper derives the viewport depth range from the union of the
        /// preview clipping boxes. This battery has no geometry input and hides
        /// its mesh output, so the base box is empty: when the upstream P1
        /// meshes are not previewed, the false-colour scene was clipped away
        /// by the viewport far plane. Include the painted scene (and rays)
        /// explicitly so the component's own Preview toggle is the only
        /// visibility control.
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
                "Detector index (0-based).", GH_ParamAccess.item, 0);
            pManager.AddIntegerParameter("time_index_", "Ti",
                "Catalog sample index (0-based; from Flare Solar Time Index or " +
                "Flare Minute Series.indices).",
                GH_ParamAccess.item, 0);
            pManager.AddIntegerParameter("colormap_", "Cm",
                "0 Inferno (default), 1 Viridis, 2 Cividis, 3 Turbo.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("use_log_", "Lg",
                "Log10 normalization of the luminance (default on: reflected " +
                "luminance spans decades); off = linear.",
                GH_ParamAccess.item, true);
            pManager.AddNumberParameter("min_value_", "Min",
                "Fixed lower bound, used only when max_value_ > 0.",
                GH_ParamAccess.item, 0.0);
            pManager.AddNumberParameter("max_value_", "Max",
                "Fixed upper bound; 0 = automatic range from the face luminances.",
                GH_ParamAccess.item, 0.0);
            pManager.AddBooleanParameter("show_rays_", "Sr",
                "Draw the reflected paths of this detector/instant: detector -> " +
                "reflection point(s) -> the sun centre, clipped at the horizon. " +
                "Off by default.",
                GH_ParamAccess.item, false);
            for (var index = 0; index < 8; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddNumberParameter("face_luminances", "L",
                "Dense peak reflected luminance B (cd/m2) per source face at this " +
                "instant, in mesh-face order; 0 means no specular path from this " +
                "detector to the sun. The viewport colours the run's meshes with " +
                "colour = sqrt(B / max B).",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("contributing_faces", "N",
                "Faces with at least one reflected path at this instant.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            pManager.AddMeshParameter("mesh", "M",
                "False-colour copy of the run's meshes with the luminance map " +
                "baked into vertex colours; ready to bake or render.",
                GH_ParamAccess.item);
            pManager.HideParameter(OutMesh);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var detector = 0;
            var timeIndex = 0;
            var colormapInput = 0;
            var useLog = true;
            var minInput = 0.0;
            var maxInput = 0.0;
            var showRays = false;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InDetector, ref detector);
            DA.GetData(InTimeIndex, ref timeIndex);
            DA.GetData(InColormap, ref colormapInput);
            DA.GetData(InUseLog, ref useLog);
            DA.GetData(InMinValue, ref minInput);
            DA.GetData(InMaxValue, ref maxInput);
            DA.GetData(InShowRays, ref showRays);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            if (colormapInput < 0 || colormapInput > 3)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "colormap_ was clamped to 0..3 (Inferno, Viridis, Cividis, Turbo).");
                colormapInput = Math.Max(0, Math.Min(3, colormapInput));
            }
            var kind = (FlareColormapKind)colormapInput;
            var key = string.Join("|", runId,
                detector.ToString(CultureInfo.InvariantCulture),
                timeIndex.ToString(CultureInfo.InvariantCulture),
                colormapInput.ToString(CultureInfo.InvariantCulture),
                useLog ? "1" : "0",
                minInput.ToString("R", CultureInfo.InvariantCulture),
                maxInput.ToString("R", CultureInfo.InvariantCulture),
                showRays ? "rays" : "norays");
            if (_cached != null && _cached.Key == key)
            {
                _displayMesh = _cached.Display;
                _rayLines.Clear();
                _rayLines.AddRange(_cached.RayLines);
                _rayColors.Clear();
                _rayColors.AddRange(_cached.RayColors);
                UpdatePreviewBounds();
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
                if (result.IsSummaryOnly)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "This result was solved with summary_only_ (city-scale streaming): the raw " +
                        "minute rows are not kept, so Face Luminance cannot answer. Turn " +
                        "summary_only_ off for the highlighted buildings and " +
                        "re-run the Solver.");
                    PublishEmpty(DA, "summary_only_ result: no face-luminance rows.");
                    return;
                }
                if (result.Scene == null)
                {
                    throw new InvalidOperationException(
                        "This run was stored without a packed scene; rerun the " +
                        "Solver to query face luminance.");
                }
                if (detector < 0 || detector >= result.DetectorCount)
                {
                    throw new InvalidOperationException(string.Format(
                        "detector_ {0} is outside 0..{1}", detector,
                        result.DetectorCount - 1));
                }
                if (timeIndex < 0 || timeIndex >= result.CatalogSamples)
                {
                    throw new InvalidOperationException(string.Format(
                        "time_index_ {0} is outside 0..{1}", timeIndex,
                        result.CatalogSamples - 1));
                }
                var clock = System.Diagnostics.Stopwatch.StartNew();
                if (_sceneHandle == null || _sceneRunId != result.RunId)
                {
                    _sceneHandle?.Dispose();
                    _sceneHandle = FlareSceneHandle.Create(result.Scene);
                    _sceneRunId = result.RunId;
                }
                var scene = _sceneHandle;
                var commitSeconds = clock.Elapsed.TotalSeconds;
                var queryStarted = clock.Elapsed.TotalSeconds;
                var rows = FlareReaders.ReadFaceLuminance(
                    result.Events.DangerousGetHandle(),
                    result.Bundle.Catalog.DangerousGetHandle(),
                    scene.DangerousGetHandle(), (uint)detector, (uint)timeIndex,
                    false, result.SourceFaceCount);
                var seconds = clock.Elapsed.TotalSeconds - queryStarted;
                var dense = new double[result.SourceFaceCount];
                var maxB = 0.0;
                for (var index = 0; index < rows.Length; index++)
                {
                    var face = (int)rows[index].Face;
                    if (face < 0 || face >= dense.Length)
                    {
                        continue;
                    }
                    dense[face] = rows[index].MaxB;
                    maxB = Math.Max(maxB, rows[index].MaxB);
                }
                var table = CatalogTable.Read(result.Bundle.Catalog.DangerousGetHandle(),
                    result.CatalogSamples);
                var sample = table.Sample(timeIndex);
                var needPaths = result.DiskIntegration || showRays;
                var pathsStarted = clock.Elapsed.TotalSeconds;
                var paths = needPaths
                    ? FlareReaders.ReadFacePaths(
                        result.Events.DangerousGetHandle(),
                        result.Bundle.Catalog.DangerousGetHandle(),
                        scene.DangerousGetHandle(), (uint)detector, (uint)timeIndex)
                    : Array.Empty<FlareFacePath>();
                var pathSeconds = clock.Elapsed.TotalSeconds - pathsStarted;
                var output = new FaceLuminanceOutput
                {
                    Key = key,
                    RunId = result.RunId,
                    Detector = detector,
                    TimeIndex = timeIndex,
                    FaceCount = result.SourceFaceCount,
                    Contributing = rows.Length,
                    Dense = dense,
                    MaxB = maxB,
                    Time = table.IsoTime(timeIndex),
                    Hoy = sample.Hoy,
                    CommitSeconds = commitSeconds,
                    QuerySeconds = seconds,
                    PathSeconds = pathSeconds,
                    PathCount = paths.Length,
                    DiskIntegration = result.DiskIntegration,
                    ShowRays = showRays,
                };
                output.Colormap = kind;
                output.UseLog = useLog;
                output.MinValue = minInput;
                output.MaxValue = maxInput;
                var mismatch = false;
                if (result.DiskIntegration)
                {
                    _displayMesh = BuildDiskDisplayMesh(result.Scene, paths, maxB,
                        kind, useLog, minInput, maxInput, result.Points[detector],
                        result.SolarDiskDegrees, table.Illuminance(timeIndex),
                        out var vertexCount, out mismatch);
                    output.VertexCount = vertexCount;
                }
                else
                {
                    _displayMesh = BuildDisplayMesh(result.Scene, dense,
                        maxB, kind, useLog, minInput, maxInput, out mismatch);
                }
                BuildRays(result, paths, table, timeIndex, detector, showRays);
                UpdatePreviewBounds();
                output.RaySegments = _rayLines.Count;
                output.RayLines = _rayLines.ToArray();
                output.RayColors = _rayColors.ToArray();
                output.Display = _displayMesh;
                output.FacesMismatch = mismatch;
                output.Build();
                _cached = output;
                Publish(DA, output);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private void UpdatePreviewBounds()
        {
            var bounds = BoundingBox.Empty;
            if (_displayMesh != null && _displayMesh.Faces.Count > 0)
            {
                bounds.Union(_displayMesh.GetBoundingBox(true));
            }
            for (var index = 0; index < _rayLines.Count; index++)
            {
                bounds.Union(_rayLines[index].From);
                bounds.Union(_rayLines[index].To);
            }
            _previewBounds = bounds;
        }

        /// <summary>
        /// False-colour copy built from the packed scene: every triangle carries
        /// its original face id (PackedScene.SourceFaces), so the map matches the
        /// solve even when the GH mesh arrived triangulated. A face without a
        /// value stays neutral grey.
        /// </summary>
        private static Mesh BuildDisplayMesh(PackedScene scene, double[] dense,
            double maxB, FlareColormapKind kind, bool useLog, double minInput,
            double maxInput, out bool mismatch)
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
            var vMin = 0.0;
            var vMax = maxB;
            if (maxInput > 0.0)
            {
                vMin = minInput;
                vMax = maxInput;
            }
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
                var color = vMax > 0.0 && dense[source] > 0.0
                    ? FlareScalarColormap.Sample(kind, useLog
                        ? FlareScalarColormap.NormalizeLog10(dense[source], vMin, vMax)
                        : FlareScalarColormap.NormalizeLinear(dense[source], vMin, vMax))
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

        /// <summary>
        /// 1.7.0 disk-integrated display: every reflected path paints the
        /// solar-disk image (an ellipse with minor radius d*tan(diskDegrees)
        /// and major radius d*tan(diskDegrees)/cos(incidence)). A small
        /// tessellated elliptical patch (24 sectors x 4 rings) is added in the
        /// reflection plane on top of the neutral scene, so the sun appears as
        /// a round/elliptical disc regardless of how coarse the solver mesh is.
        /// 1.12.4 replaced the earlier 3x3-per-source-triangle vertex field,
        /// which at 0.5 m panels could only produce a blocky blob for the
        /// ~0.3 m sun image. The discard offset avoids z-fighting.
        /// </summary>
        private unsafe Mesh BuildDiskDisplayMesh(PackedScene scene, FlareFacePath[] paths,
            double maxB, FlareColormapKind kind, bool useLog, double minInput,
            double maxInput, Point3d detector, double diskDegrees,
            double illuminance, out int vertexCount, out bool mismatch)
        {
            vertexCount = 0;
            mismatch = false;
            if (scene == null || scene.TriangleCount == 0)
            {
                mismatch = true;
                return null;
            }
            var minorScale = Math.Tan(diskDegrees * Math.PI / 180.0);
            var pathCount = paths.Length;
            var centers = new Vector3d[pathCount];
            var normals = new Vector3d[pathCount];
            var majorAxes = new Vector3d[pathCount];
            var sideAxes = new Vector3d[pathCount];
            var majorRadii = new double[pathCount];
            var minorRadii = new double[pathCount];
            var luminances = new double[pathCount];
            var active = 0;
            foreach (var path in paths)
            {
                var triangle = (int)path.Triangle;
                if (triangle < 0 || triangle >= scene.TriangleCount
                    || path.PointCount == 0)
                {
                    continue;
                }
                var hit = new Point3d(path.Points[0], path.Points[1], path.Points[2]);
                var delta = hit - detector;
                var distance = delta.Length;
                if (!(distance > 1.0e-6))
                {
                    continue;
                }
                var axis = delta / distance;
                var vertexA = new Point3d(scene.Vertices[triangle * 9],
                    scene.Vertices[triangle * 9 + 1], scene.Vertices[triangle * 9 + 2]);
                var vertexB = new Point3d(scene.Vertices[triangle * 9 + 3],
                    scene.Vertices[triangle * 9 + 4], scene.Vertices[triangle * 9 + 5]);
                var vertexC = new Point3d(scene.Vertices[triangle * 9 + 6],
                    scene.Vertices[triangle * 9 + 7], scene.Vertices[triangle * 9 + 8]);
                var normal = Vector3d.CrossProduct(vertexB - vertexA, vertexC - vertexA);
                if (!normal.Unitize())
                {
                    continue;
                }
                var cosine = Math.Abs(Vector3d.Multiply(normal, axis));
                if (cosine < 1.0e-4)
                {
                    continue;
                }
                var minor = distance * minorScale;
                if (!(minor > 0.0))
                {
                    continue;
                }
                var luminance = path.Throughput * illuminance / Math.PI;
                if (!(luminance > 0.0))
                {
                    continue;
                }
                var projected = axis - normal * Vector3d.Multiply(normal, axis);
                Vector3d major;
                if (!projected.Unitize())
                {
                    // Normal incidence: the image is a circle.
                    var fallback = Math.Abs(normal.X) < 0.9
                        ? new Vector3d(1, 0, 0)
                        : new Vector3d(0, 1, 0);
                    major = Vector3d.CrossProduct(normal, fallback);
                    if (!major.Unitize())
                    {
                        continue;
                    }
                }
                else
                {
                    major = projected;
                }
                centers[active] = new Vector3d(hit.X, hit.Y, hit.Z);
                normals[active] = normal;
                majorAxes[active] = major;
                sideAxes[active] = Vector3d.CrossProduct(normal, major);
                majorRadii[active] = minor / cosine;
                minorRadii[active] = minor;
                luminances[active] = luminance;
                active++;
            }
            var vMin = 0.0;
            var vMax = maxB;
            if (maxInput > 0.0)
            {
                vMin = minInput;
                vMax = maxInput;
            }
            Color ColourOf(double value)
            {
                if (!(vMax > 0.0) || !(value > 0.0))
                {
                    return Neutral;
                }
                return FlareScalarColormap.Sample(kind, useLog
                    ? FlareScalarColormap.NormalizeLog10(value, vMin, vMax)
                    : FlareScalarColormap.NormalizeLinear(value, vMin, vMax));
            }
            // The scene itself stays neutral grey. Each reflected path gets a
            // small, explicitly tessellated circular/elliptical solar-disc patch
            // in the reflection plane. The old 3x3-per-source-triangle vertex
            // field could only ever show a blocky blob at P1's 0.5 m panel
            // spacing (a ~0.3 m sun image vs ~0.17 m vertex spacing), and would
            // need impractically dense solver geometry to round into a disc.
            // The patch resolves the disc shape directly in the display mesh,
            // with a tiny offset toward the detector to avoid z-fighting.
            var vertices = new List<Point3f>(scene.TriangleCount * 3 + active * 128);
            var colors = new List<Color>(scene.TriangleCount * 3 + active * 128);
            var faces = new List<MeshFace>(scene.TriangleCount + active * 160);
            for (var triangle = 0; triangle < scene.TriangleCount; triangle++)
            {
                var baseIndex = vertices.Count;
                for (var corner = 0; corner < 3; corner++)
                {
                    var offset = triangle * 9 + corner * 3;
                    vertices.Add(new Point3f(scene.Vertices[offset],
                        scene.Vertices[offset + 1], scene.Vertices[offset + 2]));
                    colors.Add(Neutral);
                }
                faces.Add(new MeshFace(baseIndex, baseIndex + 1, baseIndex + 2));
            }
            const int sectors = 24;
            const int rings = 4;
            var painted = 0;
            for (var index = 0; index < active; index++)
            {
                var center = new Point3d(centers[index].X, centers[index].Y,
                    centers[index].Z);
                var toDetector = new Vector3d(detector.X - centers[index].X,
                    detector.Y - centers[index].Y, detector.Z - centers[index].Z);
                var distance = toDetector.Length;
                if (!(distance > 1.0e-6) || !toDetector.Unitize())
                {
                    continue;
                }
                var lift = Math.Max(distance * 5.0e-4, 1.0e-3)
                    * (1.0 + index * 1.0e-3);
                var patchCenter = center + toDetector * lift;
                var centerIndex = vertices.Count;
                vertices.Add(new Point3f((float)patchCenter.X,
                    (float)patchCenter.Y, (float)patchCenter.Z));
                colors.Add(ColourOf(luminances[index]));
                painted++;
                var ringStart = new int[rings + 1];
                ringStart[0] = centerIndex;
                for (var ring = 1; ring <= rings; ring++)
                {
                    ringStart[ring] = vertices.Count;
                    var radiusFraction = (double)ring / rings;
                    // Uniform disc interior with a short antialiased rim.
                    var profile = radiusFraction <= 0.82
                        ? 1.0
                        : Math.Max(0.0, (1.0 - radiusFraction) / 0.18);
                    var color = ColourOf(luminances[index] * profile);
                    for (var sector = 0; sector < sectors; sector++)
                    {
                        var angle = 2.0 * Math.PI * sector / sectors;
                        var offset = majorAxes[index]
                            * (majorRadii[index] * radiusFraction * Math.Cos(angle))
                            + sideAxes[index]
                            * (minorRadii[index] * radiusFraction * Math.Sin(angle))
                            + toDetector * lift;
                        var point = center + offset;
                        vertices.Add(new Point3f((float)point.X,
                            (float)point.Y, (float)point.Z));
                        colors.Add(color);
                        painted++;
                    }
                }
                for (var sector = 0; sector < sectors; sector++)
                {
                    var next = (sector + 1) % sectors;
                    faces.Add(new MeshFace(centerIndex,
                        ringStart[1] + sector, ringStart[1] + next));
                    for (var ring = 1; ring < rings; ring++)
                    {
                        var inner = ringStart[ring] + sector;
                        var innerNext = ringStart[ring] + next;
                        var outer = ringStart[ring + 1] + sector;
                        var outerNext = ringStart[ring + 1] + next;
                        faces.Add(new MeshFace(inner, outer, outerNext, innerNext));
                    }
                }
            }
            var display = new Mesh();
            display.Vertices.AddVertices(vertices.ToArray());
            display.VertexColors.SetColors(colors.ToArray());
            display.Faces.AddFaces(faces);
            display.Normals.ComputeNormals();
            vertexCount = painted;
            return display;
        }

        /// <summary>
        /// 1.7.0 ray preview: detector -> every reflection point -> the sun
        /// centre of the selected instant, clipped at z = 0 (never below the
        /// horizon).
        /// </summary>
        private unsafe void BuildRays(FlareResult result, FlareFacePath[] paths,
            CatalogTable table, int timeIndex, int detector, bool enabled)
        {
            _rayLines.Clear();
            _rayColors.Clear();
            if (!enabled || paths.Length == 0)
            {
                return;
            }
            var origin = result.Points[detector];
            var sun = table.Direction(timeIndex);
            if (!sun.Unitize())
            {
                return;
            }
            var length = Math.Max(SceneDiagonal(result) * 1.5, 10.0);
            var detectorColor = Color.FromArgb(255, 140, 0);
            var bounceColor = Color.FromArgb(255, 196, 0);
            var sunColor = Color.FromArgb(255, 236, 120);
            foreach (var path in paths)
            {
                var count = Math.Min((int)path.PointCount, 4);
                if (count == 0)
                {
                    continue;
                }
                var points = new Point3d[count];
                for (var index = 0; index < count; index++)
                {
                    points[index] = new Point3d(
                        path.Points[index * 3], path.Points[index * 3 + 1],
                        path.Points[index * 3 + 2]);
                }
                var previous = origin;
                for (var index = 0; index < count; index++)
                {
                    AddRay(previous, points[index],
                        index == 0 ? detectorColor : bounceColor);
                    previous = points[index];
                }
                AddRay(previous, previous + sun * length, sunColor);
            }
        }

        private void AddRay(Point3d start, Point3d end, Color color)
        {
            if (start.Z < 0.0 && end.Z < 0.0)
            {
                return;
            }
            if (start.Z < 0.0)
            {
                var t = start.Z / (start.Z - end.Z);
                start = start + (end - start) * t;
            }
            else if (end.Z < 0.0)
            {
                var t = start.Z / (start.Z - end.Z);
                end = start + (end - start) * t;
            }
            _rayLines.Add(new Line(start, end));
            _rayColors.Add(color);
        }

        private static double SceneDiagonal(FlareResult result)
        {
            var box = new BoundingBox();
            if (result.SourceMeshes != null)
            {
                foreach (var mesh in result.SourceMeshes)
                {
                    box.Union(mesh.GetBoundingBox(true));
                }
            }
            if (!box.IsValid)
            {
                return 100.0;
            }
            var diagonal = box.Diagonal.Length;
            return diagonal > 1.0 ? diagonal : 100.0;
        }

        private static void Publish(IGH_DataAccess DA, FaceLuminanceOutput output)
        {
            DA.SetDataList(OutFaceLuminances, output.Dense);
            DA.SetData(OutContributing, output.Contributing);
            DA.SetData(OutReport, output.Report);
            DA.SetData(OutMesh, output.Display);
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            _displayMesh = null;
            _previewBounds = BoundingBox.Empty;
            _rayLines.Clear();
            _rayColors.Clear();
            DA.SetDataList(OutFaceLuminances, Array.Empty<double>());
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

        public override void DrawViewportWires(IGH_PreviewArgs args)
        {
            if (_rayLines.Count == 0)
            {
                return;
            }
            for (var index = 0; index < _rayLines.Count; index++)
            {
                args.Display.DrawLine(_rayLines[index], _rayColors[index], 2);
            }
        }
    }

    internal sealed class FaceLuminanceOutput
    {
        internal string Key = string.Empty;
        internal string RunId = string.Empty;
        internal int Detector;
        internal int TimeIndex;
        internal int FaceCount;
        internal int Contributing;
        internal double[] Dense = Array.Empty<double>();
        internal double MaxB;
        internal string Time = string.Empty;
        internal double Hoy;
        internal double CommitSeconds;
        internal double QuerySeconds;
        internal double PathSeconds;
        internal int PathCount;
        internal int VertexCount;
        internal int RaySegments;
        internal Line[] RayLines = Array.Empty<Line>();
        internal Color[] RayColors = Array.Empty<Color>();
        internal bool DiskIntegration;
        internal bool ShowRays;
        internal bool FacesMismatch;
        internal FlareColormapKind Colormap;
        internal bool UseLog;
        internal double MinValue;
        internal double MaxValue;
        internal Mesh Display;
        internal string Report = string.Empty;

        internal void Build()
        {
            var report = new StringBuilder();
            report.AppendLine("Flare Face Luminance Map 1.12.6");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detector {1}; instant {2} (index {3}, HOY {4:F6}).",
                RunId, Detector, Time, TimeIndex, Hoy).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "{0} of {1} source faces carry a reflected path; max B {2:G6} cd/m2. " +
                "Specular model: at one instant only faces whose mirror direction " +
                "falls inside the solar disk carry light.",
                Contributing, FaceCount, MaxB).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Colour map: {0} ({1} normalization{2}); grey = no specular path.",
                FlareScalarColormap.Name(Colormap),
                UseLog ? "log10" : "linear",
                MaxValue > 0.0
                    ? string.Format(CultureInfo.InvariantCulture,
                        ", fixed {0:G4}..{1:G4} cd/m2", MinValue, MaxValue)
                    : string.Format(CultureInfo.InvariantCulture,
                        ", auto 0..{0:G4} cd/m2", MaxB));
            report.AppendLine();
            if (DiskIntegration)
            {
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Disk integration: on; {0} reflected path(s), {1} vertices " +
                    "in tessellated solar-disc patches (24 sectors x 4 rings, " +
                    "round/elliptical sun image).",
                    PathCount, VertexCount).AppendLine();
            }
            else
            {
                report.AppendLine(
                    "Disk integration: off; one whole source face per reflected " +
                    "path (turn disk_integration_ on in Flare Solver Settings for " +
                    "the solar-disk image).");
            }
            if (ShowRays)
            {
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Rays: {0} segment(s), detector -> reflection point(s) -> sun " +
                    "centre, clipped at the horizon.", RaySegments).AppendLine();
            }
            if (FacesMismatch)
            {
                report.Append(
                    " The stored scene is missing or its face count differs; the map is " +
                    "disabled, the dense list is still valid.");
                report.AppendLine();
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Scene commit {0:F4} s; face query {1:F4} s (GPU records, f32); " +
                "path query {2:F4} s. {3}",
                CommitSeconds, QuerySeconds, PathSeconds,
                FlareResultStore.Describe());
            Report = report.ToString().TrimEnd();
        }
    }
}
