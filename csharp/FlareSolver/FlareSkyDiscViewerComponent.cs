using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using Grasshopper.Kernel;
using Rhino.Display;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Screen-locked sun-path disc plus colour matrix, rendered into a cached
    /// bitmap and blitted with <c>DrawSprite</c>. A bitmap HUD is independent of
    /// the display mode, never clipped by a preview bounding box and keeps its
    /// own draw order (card, plate, facets, legend, wires, text), which the
    /// earlier camera-plane mesh version could not guarantee inside Grasshopper.
    /// </summary>
    public class FlareSkyDiscViewerComponent : GH_Component
    {
        private const int InVisset = 0;
        private const int InSize = 1;
        private const int InAnchorX = 2;
        private const int InAnchorY = 3;
        private const int InProjection = 4;
        private const int InTextScale = 5;
        private const int InLegendWidth = 6;
        private const int InLegendHeight = 7;
        private const int InShowTitle = 8;
        private const int InShowHours = 9;
        private const int InShowSeasons = 10;
        private const int InShowRings = 11;
        private const int InShowLegend = 12;
        private const int InBackground = 13;

        private const int OutReport = 0;

        private SkyDiscResult _result;
        private int _projection = int.MinValue;
        private double _legendWidth = 0.9;
        private double _legendHeight = 0.28;
        private double _layoutLegendWidth = -1.0;
        private double _layoutLegendHeight = -1.0;
        private SkyHudLayout _layout;
        private SkyHudBitmap _hud;
        private SkyHudConduit _conduit;
        private double _previewRadius;
        private Point2d _previewBlockCenter;

        private double _sizeFraction = 0.26;
        private double _anchorX = 0.82;
        private double _anchorY = 0.18;
        private double _textScale = 1.0;
        private bool _showTitle = true;
        private bool _showHours = true;
        private bool _showSeasons = true;
        private bool _showRings = true;
        private bool _showLegend = true;
        private bool _background = true;

        public FlareSkyDiscViewerComponent()
            : base("Flare Sky Disc Viewer", "FlareSkyDiscView",
                   "Screen-locked reflected-sky sun-path disc with a 64 x 16 " +
                   "colour matrix, hour/season/compass text and a HUD that is " +
                   "independent of the display mode (connect the analysis visset).",
                   "Flare", "Analyze")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("a7f3c2e1-5b9d-4e60-8c14-2d6f8a3b7c95");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.SkyDiscViewer;

        public override bool IsPreviewCapable => true;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddGenericParameter("_visset", "Vs",
                "The analysis battery's visset output. If the document was " +
                "reloaded, solve the analysis again to refill the result.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("disc_size_", "Ds",
                "Disc diameter as a fraction of the shorter viewport side " +
                "(0.05-0.90, default 0.26).",
                GH_ParamAccess.item, 0.26);
            pManager.AddNumberParameter("anchor_x_", "Ax",
                "Normalised screen anchor of the disc centre, 0 = left, 1 = right " +
                "(default 0.82).",
                GH_ParamAccess.item, 0.82);
            pManager.AddNumberParameter("anchor_y_", "Ay",
                "Normalised screen anchor of the disc centre, 0 = top, 1 = bottom " +
                "(default 0.18).",
                GH_ParamAccess.item, 0.18);
            pManager.AddIntegerParameter("projection_", "Pj",
                "-1 = use the analysis projection (default); 0 = equidistant; " +
                "1 = stereographic.",
                GH_ParamAccess.item, -1);
            pManager.AddNumberParameter("text_scale_", "Ts",
                "Multiplier for every text height (0.5-3.0, default 1.0).",
                GH_ParamAccess.item, 1.0);
            pManager.AddNumberParameter("legend_width_", "Lw",
                "Colour matrix width as a fraction of the disc diameter " +
                "(0.3-1.5, default 0.9).",
                GH_ParamAccess.item, 0.9);
            pManager.AddNumberParameter("legend_height_", "Lh",
                "Colour matrix height as a fraction of the disc diameter " +
                "(0.08-0.50, default 0.28).",
                GH_ParamAccess.item, 0.28);
            pManager.AddBooleanParameter("show_title_", "T",
                "Show the location / projection / risk summary title.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_hours_", "H",
                "Show the whole-hour labels on the rim.", GH_ParamAccess.item,
                true);
            pManager.AddBooleanParameter("show_seasons_", "Se",
                "Show the solstice / equinox arcs.", GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_rings_", "R",
                "Show the elevation rings and their degree labels.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("show_legend_", "Le",
                "Show the continuous colour matrix and its tick labels.",
                GH_ParamAccess.item, true);
            pManager.AddBooleanParameter("background_", "Bg",
                "Draw the translucent white card behind the HUD.",
                GH_ParamAccess.item, true);
            for (var index = 0; index < 14; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("report", "Rp",
                "Result revision, fragment count, display settings and the " +
                "cached HUD bitmap size.", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            EnsureConduit();
            FlareSkyVisualSetGoo visset = null;
            var sizeFraction = 0.26;
            var anchorX = 0.82;
            var anchorY = 0.18;
            var projection = -1;
            var textScale = 1.0;
            var legendWidth = 0.9;
            var legendHeight = 0.28;
            var showTitle = true;
            var showHours = true;
            var showSeasons = true;
            var showRings = true;
            var showLegend = true;
            var background = true;
            DA.GetData(InVisset, ref visset);
            DA.GetData(InSize, ref sizeFraction);
            DA.GetData(InAnchorX, ref anchorX);
            DA.GetData(InAnchorY, ref anchorY);
            DA.GetData(InProjection, ref projection);
            DA.GetData(InTextScale, ref textScale);
            DA.GetData(InLegendWidth, ref legendWidth);
            DA.GetData(InLegendHeight, ref legendHeight);
            DA.GetData(InShowTitle, ref showTitle);
            DA.GetData(InShowHours, ref showHours);
            DA.GetData(InShowSeasons, ref showSeasons);
            DA.GetData(InShowRings, ref showRings);
            DA.GetData(InShowLegend, ref showLegend);
            DA.GetData(InBackground, ref background);
            _sizeFraction = Math.Clamp(sizeFraction, 0.05, 0.90);
            _anchorX = Math.Clamp(anchorX, 0.0, 1.0);
            _anchorY = Math.Clamp(anchorY, 0.0, 1.0);
            _textScale = Math.Clamp(textScale, 0.5, 3.0);
            _legendWidth = Math.Clamp(legendWidth, 0.3, 1.5);
            _legendHeight = Math.Clamp(legendHeight, 0.08, 0.50);
            _showTitle = showTitle;
            _showHours = showHours;
            _showSeasons = showSeasons;
            _showRings = showRings;
            _showLegend = showLegend;
            _background = background;
            var result = visset?.Value;
            if (result == null)
            {
                Message = "visset?";
                DA.SetData(OutReport,
                    "Connect _visset (Flare Reflected Sky Disc's visset output). " +
                    "If this document was just reloaded, solve the analysis again: " +
                    "the heavy result is deliberately not serialized.");
                Reset();
                return;
            }
            var useProjection = projection < 0 ? result.Projection : projection;
            if (useProjection != 0 && useProjection != 1)
            {
                Message = "projection?";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "projection_ must be -1 (use analysis), 0 (equidistant) or " +
                    "1 (stereographic); falling back to the analysis projection.");
                useProjection = result.Projection;
            }
            if (_layout == null || !ReferenceEquals(_result, result)
                || _projection != useProjection
                || Math.Abs(_layoutLegendWidth - _legendWidth) > 1.0e-9
                || Math.Abs(_layoutLegendHeight - _legendHeight) > 1.0e-9)
            {
                Rebuild(result, useProjection);
            }
            Message = string.Format(CultureInfo.InvariantCulture,
                "{0} facets | {1:G4} | {2}%", _layout.Fragments.Length,
                useProjection == 0 ? "equal" : "stereo",
                (int)Math.Round(_sizeFraction * 100.0));
            DA.SetData(OutReport, Report(result, useProjection));
        }

        private void Reset()
        {
            _result = null;
            _layout = null;
            if (_hud != null)
            {
                _hud.Dispose();
                _hud = null;
            }
        }

        private void Rebuild(SkyDiscResult result, int projection)
        {
            _result = result;
            _projection = projection;
            _layoutLegendWidth = _legendWidth;
            _layoutLegendHeight = _legendHeight;
            _layout = SolarSkyHud.Build(result, projection, _legendWidth,
                _legendHeight);
            var labels = new List<SkyHudLabel>(_layout.Labels);
            labels.AddRange(SolarSkyHud.LegendLabels(_layout, 100));
            labels.Add(new SkyHudLabel
            {
                Text = _layout.Title,
                Local = new Point2d(0.0, 1.48),
                Kind = SkyHudLabelKind.Title,
                Height = 13,
            });
            labels.Add(new SkyHudLabel
            {
                Text = _layout.Subtitle,
                Local = new Point2d(0.0, 1.32),
                Kind = SkyHudLabelKind.Title,
                Height = 10,
            });
            _layout.Labels = labels.ToArray();
            if (_hud != null)
            {
                _hud.Dispose();
                _hud = null;
            }
        }

        private string Report(SkyDiscResult result, int projection)
        {
            var text = new System.Text.StringBuilder();
            text.AppendLine("Flare Sky Disc Viewer 1.12.6");
            text.AppendFormat(CultureInfo.InvariantCulture,
                "visset: result #{0}, {1} fragments, {2} in-band, {3} risk faces",
                result.Revision, result.FragmentCount, result.InBandFragments,
                result.RiskFaces.Length).AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "CN 0-45 deg filter (deg45): {0}",
                result.Deg45Only ? "on; grey facets hidden" : "off").AppendLine();
            text.AppendFormat(CultureInfo.InvariantCulture,
                "Display: {0}; disc {1:G4}% of the short side; anchor ({2:F2}, " +
                "{3:F2}); text scale {4:G4}; legend {5:G4} x {6:G4} of the diameter",
                projection == 0 ? "equidistant" : "stereographic",
                _sizeFraction * 100.0, _anchorX, _anchorY, _textScale,
                _legendWidth, _legendHeight).AppendLine();
            if (_hud != null)
            {
                text.AppendFormat(CultureInfo.InvariantCulture,
                    "HUD bitmap {0} x {1} px, drawn at {2:F1} x {3:F1} px.",
                    _hud.Bitmap.Width, _hud.Bitmap.Height, _hud.Width,
                    _hud.Height);
            }
            else
            {
                text.Append("HUD bitmap is built on the first viewport redraw.");
            }
            return text.ToString().TrimEnd();
        }

        public override void AddedToDocument(GH_Document document)
        {
            base.AddedToDocument(document);
            EnsureConduit();
        }

        public override void RemovedFromDocument(GH_Document document)
        {
            base.RemovedFromDocument(document);
            if (_conduit != null)
            {
                _conduit.Enabled = false;
                _conduit = null;
            }
        }

        private void EnsureConduit()
        {
            if (_conduit != null)
            {
                return;
            }
            _conduit = new SkyHudConduit(this);
#if RHINO9
            var viewport = Rhino.RhinoDoc.ActiveDoc?.Views.ActiveView
                ?.ActiveViewport;
            if (viewport != null)
            {
                _conduit.Bind(viewport);
            }
#endif
            _conduit.Enabled = true;
        }

        /// <summary>
        /// Draws the cached HUD sprite at integer screen coordinates (1:1 pixel
        /// mapping) from the foreground conduit, i.e. on top of every preview.
        /// </summary>
        internal void DrawHudOnTop(DisplayPipeline display, RhinoViewport viewport)
        {
            if (display == null || viewport == null || _layout == null || Hidden)
            {
                return;
            }
            if (!ComputeLayout(viewport.Size, out var radius, out var center))
            {
                return;
            }
            if (!EnsureBitmap(radius))
            {
                return;
            }
            var blockCenter = new Point2d(
                center.X + _hud.CenterLocal.X * radius,
                center.Y - _hud.CenterLocal.Y * radius);
            var width = (int)Math.Round(_hud.Width);
            var height = (int)Math.Round(_hud.Height);
            if (width < 2 || height < 2)
            {
                return;
            }
            var left = Math.Round(blockCenter.X - 0.5 * width);
            var top = Math.Round(blockCenter.Y - 0.5 * height);
            // Display modes with a linear workflow can re-encode (or decode)
            // sprites, which washes the HUD out or darkens it; the facade and
            // dome are unaffected (their colours go through the vertex-colour
            // path). Pick the bitmap copy that cancels the pipeline transform.
            var sprite = _hud.Display;
            var mode = viewport.DisplayMode;
            var attributes = mode?.DisplayAttributes;
            if (attributes != null)
            {
                bool pre;
                bool post;
                if (attributes.LinearWorkflowUsage
                    == DisplayPipelineAttributes.LinearWorkflowUsages.ByDocument)
                {
                    var workflow = Rhino.RhinoDoc.ActiveDoc?.RenderSettings
                        ?.LinearWorkflow;
                    pre = workflow != null && workflow.PreProcessTextures;
                    post = workflow != null && workflow.PostProcessFrameBuffer
                        && workflow.PostProcessGammaOn;
                }
                else
                {
                    pre = attributes.PreProcessTextures;
#if RHINO9
                    // Rhino 9 exposes the output gamma as a value; 1.0 is identity.
                    post = attributes.PostProcessFrameBuffer
                        && Math.Abs(attributes.PostProcessGamma - 1.0f) > 1.0e-6f;
#else
                    post = attributes.PostProcessFrameBuffer
                        && attributes.PostProcessGamma;
#endif
                }
                attributes.Dispose();
                if (pre && post && _hud.DisplayLinear != null)
                {
                    sprite = _hud.DisplayLinear;
                }
                else if (pre && !post && _hud.DisplayEncoded != null)
                {
                    sprite = _hud.DisplayEncoded;
                }
            }
#if RHINO9
            // Rhino 9's Direct3D pipeline does not render
            // DrawSprite(DisplayBitmap, Point2d, w, h); DrawBitmap does.
            display.EnableDepthTesting(false);
            display.EnableDepthWriting(false);
            display.DrawBitmap(sprite, (int)Math.Round(left),
                (int)Math.Round(top), width, height);
#else
            display.DrawSprite(sprite,
                new Point2d(left + 0.5 * width, top + 0.5 * height), width,
                height);
#endif
        }

        public override void DrawViewportWires(IGH_PreviewArgs args)
        {
            // Primary path is the foreground conduit (after every preview); this
            // is only a fallback if the conduit could not be registered.
            if (_conduit == null || !_conduit.Enabled)
            {
                DrawHudOnTop(args.Display, args.Viewport);
            }
        }

        /// <summary>
        /// Renders the HUD for a given viewport size and returns the bitmap, so
        /// the raster output can be inspected without a live viewport redraw.
        /// The placement is stored for diagnostics (pythonnet cannot read out
        /// parameters through reflection).
        /// </summary>
        internal Bitmap BuildPreview(int viewportWidth, int viewportHeight)
        {
            _previewRadius = 0.0;
            _previewBlockCenter = Point2d.Origin;
            if (_layout == null
                || !ComputeLayout(new Size(viewportWidth, viewportHeight),
                    out var radius, out var center)
                || !EnsureBitmap(radius))
            {
                return null;
            }
            _previewRadius = radius;
            _previewBlockCenter = new Point2d(
                center.X + _hud.CenterLocal.X * radius,
                center.Y - _hud.CenterLocal.Y * radius);
            return _hud.Bitmap;
        }

        private bool ComputeLayout(Size size, out double radius,
            out Point2d center)
        {
            radius = 0.0;
            center = Point2d.Origin;
            if (_layout == null || size.Width <= 0 || size.Height <= 0)
            {
                return false;
            }
            radius = 0.5 * _sizeFraction * Math.Min(size.Width, size.Height);
            SolarSkyHud.Bounds(_layout, _showTitle, _showLegend, out var minX,
                out var maxX, out var minY, out var maxY);
            const double margin = 8.0;
            var widthLocal = Math.Max(1.0e-6, maxX - minX);
            var heightLocal = Math.Max(1.0e-6, maxY - minY);
            radius = Math.Min(radius, Math.Min(
                (size.Width - 2.0 * margin) / widthLocal,
                (size.Height - 2.0 * margin) / heightLocal));
            if (!(radius > 1.0))
            {
                return false;
            }
            center = new Point2d(_anchorX * size.Width, _anchorY * size.Height);
            var minCenterX = margin - minX * radius;
            var maxCenterX = size.Width - margin - maxX * radius;
            var minCenterY = margin + maxY * radius;
            var maxCenterY = size.Height - margin + minY * radius;
            center = new Point2d(
                minCenterX <= maxCenterX
                    ? Math.Clamp(center.X, minCenterX, maxCenterX)
                    : 0.5 * size.Width,
                minCenterY <= maxCenterY
                    ? Math.Clamp(center.Y, minCenterY, maxCenterY)
                    : 0.5 * size.Height);
            return true;
        }

        private bool EnsureBitmap(double radius)
        {
            if (_layout == null)
            {
                return false;
            }
            var key = string.Format(CultureInfo.InvariantCulture,
                "{0}|{1}|{2:F3}|{3:G4}|{4:G4}|{5:G4}|{6}|{7}|{8}|{9}|{10}|{11}",
                _layout.Revision, _layout.Projection, radius, _textScale,
                _legendWidth, _legendHeight, _showTitle, _showHours,
                _showSeasons, _showRings, _showLegend, _background);
            if (_hud != null && _hud.Key == key)
            {
                return true;
            }
            if (_hud != null)
            {
                _hud.Dispose();
            }
            _hud = SolarSkyHudBitmap.Render(_layout, radius, _textScale,
                _showTitle, _showHours, _showSeasons, _showRings, _showLegend,
                _background);
            _hud.Key = key;
            return true;
        }
    }
}
