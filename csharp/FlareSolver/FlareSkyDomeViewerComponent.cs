using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using Grasshopper.Kernel;
using Rhino.Display;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// 3D celestial-dome visualization of the reflected sky, in the spirit of
    /// Ladybug's SunPath: the clipped, coloured fragments are placed on a sphere
    /// of adjustable radius around the sample point, with sun-path wires,
    /// compass/hour/season labels and a translucent unlit shell so the model
    /// stays readable.
    /// </summary>
    public class FlareSkyDomeViewerComponent : GH_Component
    {
        private const int InVisset = 0;
        private const int InRadius = 1;
        private const int InCenter = 2;
        private const int InOpacity = 3;
        private const int InTextScale = 4;
        private const int InShowShell = 5;
        private const int InShowSeasons = 6;
        private const int InShowAnalemmas = 7;
        private const int InShowBand = 8;
        private const int InShowLabels = 9;
        private const int InShowGrey = 10;
        private const int InShowRays = 11;
        private const int InRayDensity = 12;

        private const int OutMesh = 0;
        private const int OutCurves = 1;
        private const int OutReport = 2;

        private SkyDiscResult _result;
        private double _builtRadius = double.NaN;
        private Point3d _builtCenter = Point3d.Unset;
        private double _builtOpacity = double.NaN;
        private bool _builtGrey;
        private SkyDomeGeometry _geometry;
        private BoundingBox _previewBounds = BoundingBox.Empty;

        private double _textScale = 1.0;
        private bool _showShell = true;
        private bool _showSeasons = true;
        private bool _showAnalemmas = true;
        private bool _showBand = true;
        private bool _showLabels = true;
        private bool _showRays;
        private int _rayDensity;
        private int _rayFaceCount;
        private int _rayGreyCount;
        private int _raySourceFaceCount;
        private readonly List<Line> _rayLines = new List<Line>();
        private readonly List<Color> _rayColors = new List<Color>();

        public FlareSkyDomeViewerComponent()
            : base("Flare Sky Dome Viewer", "FlareSkyDomeView",
                   "3D celestial dome of the reflected sky (Ladybug SunPath-like): " +
                   "coloured fragments on an adjustable sphere with sun-path wires " +
                   "and translucent unlit shading (connect the analysis visset).",
                   "Flare", "Analyze")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("b8e4d3f2-6c0e-4a71-9d25-3e7f9b4c8d06");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.SkyDomeViewer;

        public override bool IsPreviewCapable => true;

        /// <summary>
        /// Grasshopper derives the preview depth range from this box. The base
        /// implementation reads the previewable parameters, and this component
        /// hides both geometry outputs, so it returned an empty box. Meshes
        /// drawn beyond the analysed model's depth range (the dome patch sits
        /// at 1.2x the scene diagonal) were then clipped by the viewport's far
        /// plane at grazing view angles, which looked like the dome being cut
        /// by a hidden plane.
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
            pManager.AddGenericParameter("_visset", "Vs",
                "The analysis battery's visset output. Reloaded documents must " +
                "solve the analysis again before the dome can draw.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("dome_radius_", "R",
                "Dome radius in model units. 0 (default) = 1.2 x the scene " +
                "bounding-box diagonal, so the patches sit outside the model.",
                GH_ParamAccess.item, 0.0);
            pManager.AddPointParameter("dome_center_", "C",
                "Optional dome centre. Unconnected: the analysis sample point.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("opacity_", "O",
                "1.0 (default) = exact per-vertex false colours, the same palette " +
                "as the facade mesh: smooth, unlit, no seams, identical in every " +
                "display mode and from both sides. Values 0.05-0.999 keep the " +
                "legacy translucent quantised shell (colours blend with the " +
                "background and show quantisation seams); use only if you need " +
                "to see through the dome.",
                GH_ParamAccess.item, 1.0);
            pManager.AddNumberParameter("text_scale_", "Ts",
                "Multiplier for every dome label (0.5-3.0, default 1.0).",
                GH_ParamAccess.item, 1.0);
            pManager.AddBooleanParameter("show_shell_", "Sh",
                "Draw the horizon circle, elevation rings and meridians.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_seasons_", "Se",
                "Draw the solstice / equinox arcs.", GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_analemmas_", "An",
                "Draw the whole-hour analemma loops.", GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_band_", "Ba",
                "Draw the +/-23.705 deg solar-band boundary curves.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_labels_", "La",
                "Draw the compass, hour, season and altitude labels.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_grey_", "Gr",
                "Also draw the neutral-grey fragments and their rays. When False, " +
                "grey fragments are hidden from the dome mesh and grey tracking " +
                "rays are skipped. When True, the full grey set (both solar-band " +
                "and out-of-band regions) is included. Off by default.",
                GH_ParamAccess.item, false);
            pManager.AddBooleanParameter("show_rays_", "Sr",
                "Show tracking rays: detector → reflection point → sky. Rays are " +
                "sampled per connected coloured/grey filled region (not per source " +
                "face), so a small patch inside a large face still gets rays. " +
                "Every region's outer contour corners are included at density 0. " +
                "The path is clipped at the horizon.",
                GH_ParamAccess.item, false);
            pManager.AddIntegerParameter("ray_density_", "Rd",
                "Rays per connected coloured/grey filled region (0-16). 0 = the " +
                "region's outer contour corners; 1 = one ray at the area centroid; " +
                "n >= 2 = n approximately uniform points in that region. Grey " +
                "regions are included only when show_grey_ is True.",
                GH_ParamAccess.item, 0);
            for (var index = 0; index < 13; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddMeshParameter("dome_mesh", "Dm",
                "Coloured dome fragments at the requested radius (vertex colours; " +
                "ready for baking or rendering).", GH_ParamAccess.item);
            pManager.AddCurveParameter("dome_curves", "Dc",
                "Horizon / rings / meridians / season arcs / analemmas / band " +
                "boundaries on the dome.", GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp",
                "Result revision, radius, centre, fragment and colour-group " +
                "counts.", GH_ParamAccess.item);
            pManager.HideParameter(OutMesh);
            pManager.HideParameter(OutCurves);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            FlareSkyVisualSetGoo visset = null;
            var radiusInput = 0.0;
            var centerInput = Point3d.Unset;
            var opacity = 1.0;
            var textScale = 1.0;
            var showShell = true;
            var showSeasons = true;
            var showAnalemmas = true;
            var showBand = true;
            var showLabels = true;
            var showGrey = false;
            var showRays = false;
            var rayDensity = 0;
            DA.GetData(InVisset, ref visset);
            DA.GetData(InRadius, ref radiusInput);
            DA.GetData(InCenter, ref centerInput);
            DA.GetData(InOpacity, ref opacity);
            DA.GetData(InTextScale, ref textScale);
            DA.GetData(InShowShell, ref showShell);
            DA.GetData(InShowSeasons, ref showSeasons);
            DA.GetData(InShowAnalemmas, ref showAnalemmas);
            DA.GetData(InShowBand, ref showBand);
            DA.GetData(InShowLabels, ref showLabels);
            DA.GetData(InShowGrey, ref showGrey);
            DA.GetData(InShowRays, ref showRays);
            DA.GetData(InRayDensity, ref rayDensity);
            _textScale = Math.Clamp(textScale, 0.5, 3.0);
            _showShell = showShell;
            _showSeasons = showSeasons;
            _showAnalemmas = showAnalemmas;
            _showBand = showBand;
            _showLabels = showLabels;
            _showRays = showRays;
            _rayDensity = Math.Clamp(rayDensity, 0, 16);
            var result = visset?.Value;
            if (result == null)
            {
                Message = "visset?";
                DA.SetData(OutMesh, new Mesh());
                DA.SetDataList(OutCurves, Array.Empty<Curve>());
                DA.SetData(OutReport,
                    "Connect _visset (Flare Reflected Sky Probe's visset output). " +
                    "If this document was just reloaded, solve the analysis again.");
                _geometry = null;
                _result = null;
                _previewBounds = BoundingBox.Empty;
                _rayLines.Clear();
                _rayColors.Clear();
                _rayFaceCount = 0;
                _rayGreyCount = 0;
                _raySourceFaceCount = 0;
                return;
            }
            var radius = radiusInput > 0.0
                ? radiusInput
                : 1.2 * Math.Max(result.SceneDiagonal, 1.0e-6);
            radius = Math.Clamp(radius, 1.0e-3, 1.0e6);
            var center = centerInput.IsValid ? centerInput : result.Eye;
            opacity = Math.Clamp(opacity, 0.05, 1.0);
            _previewBounds = new BoundingBox(
                center - new Vector3d(radius, radius, radius),
                center + new Vector3d(radius, radius, radius));
            if (_geometry == null || !ReferenceEquals(_result, result)
                || Math.Abs(_builtRadius - radius) > 1.0e-9
                || _builtCenter.DistanceTo(center) > 1.0e-9
                || Math.Abs(_builtOpacity - opacity) > 1.0e-9
                || _builtGrey != showGrey)
            {
                var watch = System.Diagnostics.Stopwatch.StartNew();
                _geometry = SolarSkyDome.Build(result, center, radius,
                    opacity, showGrey);
                _result = result;
                _builtRadius = radius;
                _builtCenter = center;
                _builtOpacity = opacity;
                _builtGrey = showGrey;
                watch.Stop();
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} patches | {1} groups | {2:F1} ms",
                    _geometry.InBandFaces + _geometry.GreyFaces,
                    _geometry.ColorGroups, watch.Elapsed.TotalMilliseconds);
            }
            var curves = new List<Curve>();
            curves.AddRange(_geometry.ShellCurves);
            curves.AddRange(_geometry.SeasonCurves);
            curves.AddRange(_geometry.AnalemmaCurves);
            curves.AddRange(_geometry.BandCurves);
            if (_showRays)
            {
                BuildRays(result, center, radius, showGrey);
            }
            else
            {
                _rayLines.Clear();
                _rayColors.Clear();
                _rayFaceCount = 0;
                _rayGreyCount = 0;
                _raySourceFaceCount = 0;
            }
            DA.SetData(OutMesh, _geometry.Mesh);
            DA.SetDataList(OutCurves, curves);
            DA.SetData(OutReport, Report(result, radius, center, opacity));
        }

        private void BuildRays(SkyDiscResult result, Point3d center,
            double radius, bool showGrey)
        {
            _rayLines.Clear();
            _rayColors.Clear();
            _rayFaceCount = 0;
            _rayGreyCount = 0;
            _raySourceFaceCount = 0;
            // Regions are connected components of the final coloured/grey
            // fragments. A small patch inside a large source face is therefore
            // sampled independently of that face, and of the subdivision that
            // produced it.
            var regions = SolarSkyRayRegions.Build(result);
            foreach (var region in regions)
            {
                if (!region.Colored && !showGrey)
                {
                    continue;
                }
                _raySourceFaceCount++;
                var color = region.Colored
                    ? SolarSkyColor.Accent
                    : SolarSkyColor.OutOfBand;
                foreach (var point in SolarSkyRayRegions.Samples(
                    region, _rayDensity))
                {
                    var direction = SolarSkyRayRegions.DirectionAt(region, point);
                    if (!direction.IsValid || direction.Length <= 1.0e-12)
                    {
                        continue;
                    }
                    var offset = point - center;
                    var b = Vector3d.Multiply(offset, direction);
                    var c = offset.X * offset.X + offset.Y * offset.Y
                        + offset.Z * offset.Z - radius * radius;
                    var discriminant = b * b - c;
                    if (discriminant < 0.0)
                    {
                        continue;
                    }
                    var distance = -b + Math.Sqrt(discriminant);
                    if (!(distance > 0.0))
                    {
                        continue;
                    }
                    // Detector -> facade intersection, then facade -> sky. Both
                    // segments stop at the horizon plane: a reflected ray that
                    // would pass below the sky dome is not drawn through it.
                    var added = AppendHorizonClippedSegment(result.Eye, point,
                        center.Z, color);
                    added |= AppendHorizonClippedSegment(point,
                        point + direction * distance, center.Z, color);
                    if (added)
                    {
                        _rayFaceCount++;
                        if (!region.Colored)
                        {
                            _rayGreyCount++;
                        }
                    }
                }
            }
        }

        /// <summary>
        /// Add the portion of a segment at or above the horizon plane. A ray
        /// that reaches the lower half of the dome is cut where it crosses the
        /// horizon instead of being extended below it.
        /// </summary>
        private bool AppendHorizonClippedSegment(Point3d start, Point3d end,
            double horizonZ, Color color)
        {
            var startAbove = start.Z >= horizonZ;
            var endAbove = end.Z >= horizonZ;
            if (!startAbove && !endAbove)
            {
                return false;
            }
            var clippedStart = start;
            var clippedEnd = end;
            if (startAbove != endAbove)
            {
                var delta = end.Z - start.Z;
                if (Math.Abs(delta) <= 1.0e-12)
                {
                    return false;
                }
                var t = (horizonZ - start.Z) / delta;
                var crossing = start + (end - start) * t;
                crossing.Z = horizonZ;
                if (startAbove)
                {
                    clippedEnd = crossing;
                }
                else
                {
                    clippedStart = crossing;
                }
            }
            if (clippedStart.DistanceTo(clippedEnd) <= 1.0e-9)
            {
                return false;
            }
            _rayLines.Add(new Line(clippedStart, clippedEnd));
            _rayColors.Add(color);
            return true;
        }

        private string Report(SkyDiscResult result, double radius,
            Point3d center, double opacity)
        {
            var text = new System.Text.StringBuilder();
            text.AppendLine("Flare Sky Dome Viewer 1.12.7");
            text.AppendFormat(CultureInfo.InvariantCulture,
                "visset: result #{0}, {1} fragments, {2} in-band, {3} risk faces",
                result.Revision, result.FragmentCount, result.InBandFragments,
                result.RiskFaces.Length).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Dome: radius {0:G6}; centre {1:F3}, {2:F3}, {3:F3}; " +
                "opacity {4:F2}",
                radius, center.X, center.Y, center.Z, opacity).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Patches: {0} in-band + {1} grey; {2} emissive colour groups; " +
                "shell {3}, seasons {4}, analemmas {5}, band {6}, labels {7}",
                _geometry.InBandFaces, _geometry.GreyFaces,
                _geometry.ColorGroups, _geometry.ShellCurves.Length,
                _geometry.SeasonCurves.Length, _geometry.AnalemmaCurves.Length,
                _geometry.BandCurves.Length, _geometry.Labels.Length).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Rays: {0} sample ray(s) ({1} grey) on {2} connected filled " +
                "region(s), density {3} (0 = region contour corners; 1 = area " +
                "centroid; n >= 2 = n uniform samples), {4} visible segment(s) " +
                "clipped at horizon z={5:F3}; show_grey_={6}",
                _showRays ? _rayFaceCount : 0,
                _showRays ? _rayGreyCount : 0,
                _showRays ? _raySourceFaceCount : 0,
                _rayDensity,
                _showRays ? _rayLines.Count : 0,
                center.Z, _builtGrey).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Mode: {0}",
                _builtOpacity >= 0.999
                    ? "exact per-vertex false colours (same palette as the facade, unlit, seamless)"
                    : "translucent quantised shell (legacy: colours blend with the background)");
            return text.ToString().TrimEnd();
        }

        public override void DrawViewportMeshes(IGH_PreviewArgs args)
        {
            if (_geometry == null || _geometry.Mesh == null
                || _geometry.Mesh.Faces.Count == 0)
            {
                return;
            }
            // The dome is a thin shell seen from both sides (the sample point
            // is its centre), so no face may be culled.
            args.Display.PushCullFaceMode(CullFaceMode.DrawFrontAndBack);
            try
            {
                if (_builtOpacity >= 0.999)
                {
                    args.Display.DrawMeshFalseColors(_geometry.Mesh);
                    return;
                }
                foreach (var group in _geometry.Groups)
                {
                    if (group.Faces.Length == 0)
                    {
                        continue;
                    }
                    args.Display.DrawMeshShaded(_geometry.Mesh, group.Material,
                        group.Faces);
                }
            }
            finally
            {
                args.Display.PopCullFaceMode();
            }
        }

        public override void DrawViewportWires(IGH_PreviewArgs args)
        {
            if (_geometry == null)
            {
                return;
            }
            if (_showShell)
            {
                foreach (var curve in _geometry.ShellCurves)
                {
                    args.Display.DrawCurve(curve, SolarSkyColor.WireSoft, 1);
                }
            }
            if (_showSeasons)
            {
                foreach (var curve in _geometry.SeasonCurves)
                {
                    args.Display.DrawCurve(curve, SolarSkyColor.Wire, 2);
                }
            }
            if (_showAnalemmas)
            {
                foreach (var curve in _geometry.AnalemmaCurves)
                {
                    args.Display.DrawCurve(curve, SolarSkyColor.Wire, 1);
                }
            }
            if (_showBand)
            {
                foreach (var curve in _geometry.BandCurves)
                {
                    args.Display.DrawCurve(curve, SolarSkyColor.Accent, 2);
                }
            }
            if (_showRays && _rayLines.Count > 0)
            {
                for (var index = 0; index < _rayLines.Count; index++)
                {
                    args.Display.DrawLine(_rayLines[index],
                        _rayColors[index], 1);
                }
            }
            if (!_showLabels)
            {
                return;
            }
            foreach (var label in _geometry.Labels)
            {
                var height = Math.Clamp((int)Math.Round(label.Height * _textScale),
                    6, 64);
                args.Display.Draw2dText(label.Text, label.Color, label.Position,
                    true, height, "Arial");
            }
        }
    }
}
