using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Types;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Reflected-sky analysis for a single sample point (SPEC 01).
    ///
    /// Fully independent of the Flare Solver: no run_id, no native engine, no
    /// annual minute loop. A mesh is subdivided adaptively in reflection-angle
    /// space and clipped against the horizon and the solar declination band.
    /// The facade mesh carries the unlit Oklch time/season colour, so a designer
    /// can read "when in the year / at what local standard time" directly from
    /// the colour; the visset output feeds the disc and dome viewers.
    /// </summary>
    public class FlareSkyDiscComponent : GH_Component
    {
        private const int InMeshes = 0;
        private const int InPoint = 1;
        private const int InLocation = 2;
        private const int InOccluders = 3;
        private const int InProjection = 4;
        private const int InCheckSky = 5;
        private const int InSubdivision = 6;
        private const int InColorScheme = 7;
        private const int InDeg45 = 8;

        private const int OutFacade = 0;
        private const int OutHasRisk = 1;
        private const int OutReport = 2;
        private const int OutVisset = 3;

        private SkyDiscOutput _cached;
        private Mesh _facadePreview;

        public FlareSkyDiscComponent()
            : base("Flare Reflected Sky Probe", "FlareSkyProbe",
                   "Single-point reflected-sky analysis: adaptive reflection " +
                   "subdivision, two-segment occlusion, solar-band clipping and an " +
                   "unlit Oklch time/season colour on the facade; the visset output " +
                   "feeds the Sky Disc Viewer and Sky Dome Viewer batteries.",
                   "Flare", "Analyze")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("c9e1a3b5-7d2f-4f60-9a48-1e3b5c7d9f02");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.SkyDisc;

        public override bool IsPreviewCapable => true;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddMeshParameter("_meshes", "Me",
                "Reflective facade meshes to evaluate (glass / metal curtain wall).",
                GH_ParamAccess.list);
            pManager.AddPointParameter("_point", "Pt",
                "Single sample point (eye / viewpoint); one point per analysis.",
                GH_ParamAccess.item);
            pManager.AddGenericParameter("_location", "Lo",
                "Flare Location output, or text \"lat,lon,tz\" (e.g. \"39.9,116.4,8\"). " +
                "An optional fourth leading value sets the year.",
                GH_ParamAccess.item);
            pManager.AddMeshParameter("_occluders", "Oc",
                "Optional occluders (neighbour buildings, overhangs, louvers). They " +
                "take part in both occlusion segments; faces listed here are never " +
                "evaluated as reflectors.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("projection_", "Pj",
                "0 = equidistant polar (matches Ladybug 2D, default); " +
                "1 = stereographic (conformal near the zenith).",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("check_sky_occ_", "Oc",
                "Test the second segment (facade -> sky) against _occluders/_meshes. " +
                "Off shows the unoccluded theoretical maximum risk.",
                GH_ParamAccess.item, true);
            pManager.AddNumberParameter("subdiv_deg_", "Sd",
                "Max angular size (degrees) of a reflected leaf triangle, clamped " +
                "to [0.5, 10]. Smaller = finer facade colours / occlusion, more " +
                "fragments and slower; 3.0 (default) is the interactive setting, " +
                "0.5-1.0 is high accuracy. This only affects the coloured mesh: " +
                "the deg45 45-degree boundary is clipped exactly, and the dome " +
                "viewer's tracking rays are sampled from the original faces.",
                GH_ParamAccess.item, 3.0);
            pManager.AddIntegerParameter("color_scheme_", "Cs",
                "Colour scheme (clamped to 0-2). 0 (default) = A: Oklab 9-anchor " +
                "bilinear - winter deep blue/violet, equinox teal/magenta, summer " +
                "yellow/orange-red. 1 = B: Oklch cool-to-warm ramp - winter blue, " +
                "equinox green, summer red-orange; bright morning, deep evening. " +
                "2 = C: Oklab opponent plane - b* blue/yellow for season, a* " +
                "green/red for time, lifted centre lightness.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("deg45", "D45",
                "CN window-glare filter. True = only reflections whose ray " +
                "entering the detector (hit point -> eye) is at 0-45 deg " +
                "elevation, and whose reflected direction is inside the solar " +
                "declination band, keep the coloured risk class. This is NOT the " +
                "elevation of the reflected sky direction, so it works for tilted " +
                "facades. All other visible reflections remain neutral grey; " +
                "continuous-exposure duration (e.g. 30 min) is not applied. " +
                "show_grey_ controls both grey facets and grey tracking rays in " +
                "the Sky Dome Viewer; the disc HUD shows only the filtered band.",
                GH_ParamAccess.item, false);
            for (var index = 0; index < 9; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddMeshParameter("facade_mesh", "Fm",
                "Synchronised facade subdivision: in-band facets carry the Oklch " +
                "time/season colour shared with the viewers; out-of-band / " +
                "below-horizon facets are neutral grey, occluded facets are removed.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("has_glare_risk", "Hg",
                "True when at least one facet falls inside the solar band.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp",
                "Projection, point, location, triangle counts, risk window, timing.",
                GH_ParamAccess.item);
            pManager.AddGenericParameter("visset", "Vs",
                "Sky visual set for the Flare Sky Disc Viewer / Sky Dome Viewer " +
                "batteries (result reference; display settings live on the viewers).",
                GH_ParamAccess.item);
            pManager.HideParameter(OutFacade);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var meshes = new List<Mesh>();
            var occluders = new List<Mesh>();
            var point = Point3d.Unset;
            var projection = 0;
            var checkSky = true;
            var subdivision = 3.0;
            var colorScheme = 0;
            var deg45 = false;
            DA.GetDataList(InMeshes, meshes);
            DA.GetData(InPoint, ref point);
            DA.GetDataList(InOccluders, occluders);
            DA.GetData(InProjection, ref projection);
            DA.GetData(InCheckSky, ref checkSky);
            DA.GetData(InSubdivision, ref subdivision);
            DA.GetData(InColorScheme, ref colorScheme);
            DA.GetData(InDeg45, ref deg45);
            if (meshes.Count == 0)
            {
                Warn(DA, "Connect _meshes (reflective facade meshes).");
                return;
            }
            if (!point.IsValid)
            {
                Warn(DA, "Connect _point (one sample location).");
                return;
            }
            if (!TryReadSite(DA, InLocation, out var site, out var locationError))
            {
                Fail(DA, locationError);
                return;
            }
            if (projection != 0 && projection != 1)
            {
                Fail(DA,
                    "ERROR: projection_ must be 0 (equidistant) or 1 (stereographic).");
                return;
            }
            var clamped = Math.Clamp(subdivision, 0.5, 10.0);
            if (Math.Abs(clamped - subdivision) > 1.0e-9)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    string.Format(CultureInfo.InvariantCulture,
                        "subdiv_deg_ {0:G6} clamped to {1:G4} (allowed 0.5-10).",
                        subdivision, clamped));
            }
            colorScheme = Math.Clamp(colorScheme, 0,
                SolarSkyColor.SchemeCount - 1);
            var key = BuildKey(point, projection, checkSky, clamped,
                colorScheme, deg45, site, meshes, occluders);
            if (_cached != null && _cached.Key == key)
            {
                Publish(DA, _cached);
                Message = _cached.Message;
                return;
            }
            try
            {
                var request = new SkyDiscRequest
                {
                    Meshes = meshes,
                    Occluders = occluders,
                    Eye = point,
                    Projection = projection,
                    ColorScheme = colorScheme,
                    CheckSkyOcclusion = checkSky,
                    SubdivisionDegrees = clamped,
                    Deg45Only = deg45,
                    Site = site,
                };
                var output = SolarSkyDiscBuilder.Build(request);
                output.Key = key;
                _cached = output;
                _facadePreview = output.FacadeDisplayMesh;
                Publish(DA, output);
                Message = output.Message;
            }
            catch (Exception error)
            {
                _cached = null;
                _facadePreview = null;
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private void Warn(IGH_DataAccess DA, string report)
        {
            AddRuntimeMessage(GH_RuntimeMessageLevel.Warning, report);
            PublishEmpty(DA, report);
        }

        private void Fail(IGH_DataAccess DA, string report)
        {
            var message = report.StartsWith("ERROR: ", StringComparison.Ordinal)
                ? report.Substring(7) : report;
            AddRuntimeMessage(GH_RuntimeMessageLevel.Error, message);
            PublishEmpty(DA, report.StartsWith("ERROR: ", StringComparison.Ordinal)
                ? report : "ERROR: " + report);
        }

        private static void Publish(IGH_DataAccess DA, SkyDiscOutput output)
        {
            DA.SetData(OutFacade, output.FacadeMesh);
            DA.SetData(OutHasRisk, output.HasRisk);
            DA.SetData(OutReport, output.Report);
            DA.SetData(OutVisset, new FlareSkyVisualSetGoo(output.Result));
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            _facadePreview = null;
            DA.SetData(OutFacade, new Mesh());
            DA.SetData(OutHasRisk, false);
            DA.SetData(OutReport, report);
            DA.SetData(OutVisset, new FlareSkyVisualSetGoo());
        }

        private static bool TryReadSite(IGH_DataAccess DA, int index,
            out SolarSkySite site, out string error)
        {
            site = default;
            error = null;
            IGH_Goo goo = null;
            if (!DA.GetData(index, ref goo) || goo == null)
            {
                error = "Connect _location (Flare Location or \"lat,lon,tz\").";
                return false;
            }
            if (goo is FlareLocationGoo locationGoo && locationGoo.Value != null)
            {
                return TryMakeSite(locationGoo.Value.Year,
                    locationGoo.Value.Latitude, locationGoo.Value.Longitude,
                    locationGoo.Value.Timezone, out site, out error);
            }
            var script = goo.ScriptVariable();
            if (script is FlareLocation location)
            {
                return TryMakeSite(location.Year, location.Latitude,
                    location.Longitude, location.Timezone, out site, out error);
            }
            if (script is string text)
            {
                return TryParseSiteText(text, out site, out error);
            }
            error = "ERROR: _location needs a Flare Location or \"lat,lon,tz\" text.";
            return false;
        }

        private static bool TryParseSiteText(string text, out SolarSkySite site,
            out string error)
        {
            site = default;
            error = null;
            var parts = (text ?? string.Empty).Split(
                new[] { ',', ';', ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length != 3 && parts.Length != 4)
            {
                error = "ERROR: _location text must be \"lat,lon,tz\" or " +
                    "\"year,lat,lon,tz\".";
                return false;
            }
            var offset = parts.Length == 4 ? 1 : 0;
            var year = 2026;
            var values = new double[3];
            if (offset == 1
                && !int.TryParse(parts[0], NumberStyles.Integer,
                    CultureInfo.InvariantCulture, out year))
            {
                error = "ERROR: _location year is not an integer: " + parts[0];
                return false;
            }
            for (var slot = 0; slot < 3; slot++)
            {
                if (!double.TryParse(parts[offset + slot], NumberStyles.Float,
                    CultureInfo.InvariantCulture, out values[slot]))
                {
                    error = "ERROR: _location value is not a number: "
                        + parts[offset + slot];
                    return false;
                }
            }
            return TryMakeSite(year, values[0], values[1], values[2], out site,
                out error);
        }

        private static bool TryMakeSite(int year, double latitude,
            double longitude, double timezone, out SolarSkySite site,
            out string error)
        {
            site = default;
            error = null;
            if (year < 1 || year > 9999)
            {
                error = "ERROR: _location year must be within 1-9999.";
                return false;
            }
            if (!(-90.0 <= latitude && latitude <= 90.0))
            {
                error = "ERROR: _location latitude must be within [-90, 90].";
                return false;
            }
            if (!(-180.0 <= longitude && longitude <= 180.0))
            {
                error = "ERROR: _location longitude must be within [-180, 180].";
                return false;
            }
            if (!(-12.0 <= timezone && timezone <= 14.0))
            {
                error = "ERROR: _location timezone must be within [-12, 14].";
                return false;
            }
            site = new SolarSkySite(year, latitude, longitude, timezone);
            return true;
        }

        private static string BuildKey(Point3d point, int projection,
            bool checkSky, double subdivision, int colorScheme, bool deg45,
            SolarSkySite site, List<Mesh> meshes, List<Mesh> occluders)
        {
            var hash = 14695981039346656037UL;
            hash = HashDouble(hash, point.X);
            hash = HashDouble(hash, point.Y);
            hash = HashDouble(hash, point.Z);
            hash = HashDouble(hash, projection);
            hash = HashDouble(hash, checkSky ? 1.0 : 0.0);
            hash = HashDouble(hash, subdivision);
            hash = HashDouble(hash, colorScheme);
            hash = HashDouble(hash, deg45 ? 1.0 : 0.0);
            hash = HashDouble(hash, site.Year);
            hash = HashDouble(hash, site.LatitudeDegrees);
            hash = HashDouble(hash, site.LongitudeDegrees);
            hash = HashDouble(hash, site.TimezoneHours);
            foreach (var mesh in meshes)
            {
                hash = HashMesh(hash, mesh);
            }
            hash = HashDouble(hash, -1.0);
            foreach (var mesh in occluders)
            {
                hash = HashMesh(hash, mesh);
            }
            return hash.ToString("X16", CultureInfo.InvariantCulture);
        }

        private static ulong HashMesh(ulong hash, Mesh mesh)
        {
            if (mesh == null)
            {
                return HashDouble(hash, -2.0);
            }
            hash = HashDouble(hash, mesh.Vertices.Count);
            hash = HashDouble(hash, mesh.Faces.Count);
            for (var index = 0; index < mesh.Vertices.Count; index++)
            {
                var vertex = mesh.Vertices[index];
                hash = HashDouble(hash, vertex.X);
                hash = HashDouble(hash, vertex.Y);
                hash = HashDouble(hash, vertex.Z);
            }
            for (var index = 0; index < mesh.Faces.Count; index++)
            {
                var face = mesh.Faces[index];
                hash = HashDouble(hash, face.A);
                hash = HashDouble(hash, face.B);
                hash = HashDouble(hash, face.C);
                hash = HashDouble(hash, face.IsQuad ? face.D : -1);
            }
            return hash;
        }

        private static ulong HashDouble(ulong hash, double value)
        {
            var bits = unchecked((ulong)BitConverter.DoubleToInt64Bits(value));
            hash ^= bits;
            hash *= 1099511628211UL;
            return hash;
        }

        public override void DrawViewportMeshes(IGH_PreviewArgs args)
        {
            // The facade colouring stays on the analysis battery; the
            // screen-locked disc and the 3D dome are drawn by the viewer
            // batteries, which consume the `visset` port.
            if (_facadePreview != null && _facadePreview.Faces.Count > 0)
            {
                args.Display.DrawMeshFalseColors(_facadePreview);
            }
        }
    }
}
