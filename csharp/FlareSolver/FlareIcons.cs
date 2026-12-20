using System;
using System.Collections.Generic;
using System.Drawing;
using System.Reflection;

namespace FlareSolver
{
    /// <summary>
    /// Component and assembly icons, embedded in the .gha as resources.
    ///
    /// Rhino/Grasshopper expect a System.Drawing.Bitmap here (GH_DocumentObject.Icon
    /// and GH_AssemblyInfo.Icon), not a file path: the bitmaps are compiled into
    /// the assembly and read back through GetManifestResourceStream, so the .gha
    /// stays self-contained inside the Yak package. The Yak package icon
    /// (flare-package-icon.png, 64x64) is a separate file referenced by
    /// manifest.yml.
    /// </summary>
    internal static class FlareIcons
    {
        private const string Prefix = "FlareSolver.Icons.";

        private static readonly Dictionary<string, Bitmap> Cache =
            new Dictionary<string, Bitmap>(StringComparer.OrdinalIgnoreCase);

        private static readonly object Gate = new object();

        internal static Bitmap Assembly => Load("FlareAssemblyIcon");

        internal static Bitmap Solver => Load("FlareSolverComponentIcon");

        internal static Bitmap Annual => Load("FlareAnnualComponentIcon");

        /// <summary>1.12.1 S-battery icons: calendar base + standard label.</summary>
        internal static Bitmap S1Window => Load("FlareS1WindowComponentIcon");

        internal static Bitmap S1S2Road => Load("FlareS1S2RoadComponentIcon");

        internal static Bitmap S2Window => Load("FlareS2WindowComponentIcon");

        internal static Bitmap S2Evidence => Load("FlareS2EvidenceComponentIcon");

        internal static Bitmap S3Window => Load("FlareS3WindowComponentIcon");

        internal static Bitmap S3Road => Load("FlareS3RoadComponentIcon");

        internal static Bitmap S4Window => Load("FlareS4WindowComponentIcon");

        internal static Bitmap S4Road => Load("FlareS4RoadComponentIcon");

        internal static Bitmap Hoy => Load("FlareHoyComponentIcon");

        internal static Bitmap MinuteSeries => Load("FlareMinuteSeriesComponentIcon");

        internal static Bitmap FaceLuminance => Load("FlareFaceLuminanceComponentIcon");

        internal static Bitmap FaceGlare => Load("FlareFaceGlareComponentIcon");

        internal static Bitmap Location => Load("FlareLocationComponentIcon");

        internal static Bitmap Period => Load("FlarePeriodComponentIcon");

        internal static Bitmap Settings => Load("FlareSettingsComponentIcon");

        internal static Bitmap Nearest => Load("FlareNearestComponentIcon");

        /// <summary>Eleventh slot; a missing PNG falls back to the GH default.</summary>
        internal static Bitmap DisabilityGlare => Load("FlareDisabilityGlareComponentIcon");

        /// <summary>Twelfth slot: reflected-sky disc.</summary>
        internal static Bitmap SkyDisc => Load("FlareSkyDiscComponentIcon");

        /// <summary>Thirteenth slot: screen-locked disc viewer.</summary>
        internal static Bitmap SkyDiscViewer => Load("FlareSkyDiscViewerComponentIcon");

        /// <summary>Fourteenth slot: 3D dome viewer.</summary>
        internal static Bitmap SkyDomeViewer => Load("FlareSkyDomeViewerComponentIcon");

        /// <summary>Fifteenth slot: surface / Brep grid sampler.</summary>
        internal static Bitmap SurfaceSampler =>
            Load("FlareSurfaceSamplerComponentIcon");

        /// <summary>Sixteenth slot: generic scalar heat-map.</summary>
        internal static Bitmap Heatmap => Load("FlareHeatmapComponentIcon");

        /// <summary>Seventeenth slot: calendar time -> catalog index (1.7.0).</summary>
        internal static Bitmap TimeIndex => Load("FlareTimeIndexComponentIcon");

        private static Bitmap Load(string name)
        {
            lock (Gate)
            {
                if (Cache.TryGetValue(name, out var cached))
                {
                    return cached;
                }
                Bitmap bitmap = null;
                try
                {
                    var assembly = typeof(FlareIcons).Assembly;
                    using var stream = assembly.GetManifestResourceStream(
                        Prefix + name + ".png");
                    if (stream != null)
                    {
                        bitmap = new Bitmap(stream);
                    }
                }
                catch (Exception)
                {
                    bitmap = null;
                }
                Cache[name] = bitmap;
                return bitmap;
            }
        }

        /// <summary>Names of the icon resources actually present (diagnostics).</summary>
        internal static string[] ResourceNames()
        {
            var names = typeof(FlareIcons).Assembly.GetManifestResourceNames();
            var rows = new List<string>();
            foreach (var name in names)
            {
                if (name.StartsWith(Prefix, StringComparison.OrdinalIgnoreCase))
                {
                    rows.Add(name.Substring(Prefix.Length));
                }
            }
            rows.Sort(StringComparer.OrdinalIgnoreCase);
            return rows.ToArray();
        }
    }

    /// <summary>
    /// Runs before the component list is built: gives the "Flare" ribbon tab
    /// the assembly icon (official pattern: GH_AssemblyPriority.PriorityLoad +
    /// ComponentServer.AddCategoryIcon).
    /// </summary>
    public class FlareAssemblyPriority : Grasshopper.Kernel.GH_AssemblyPriority
    {
        public override Grasshopper.Kernel.GH_LoadingInstruction PriorityLoad()
        {
            try
            {
                var icon = FlareIcons.Assembly;
                if (icon != null)
                {
                    Grasshopper.Instances.ComponentServer.AddCategoryIcon("Flare", icon);
                }
            }
            catch (Exception)
            {
                // Never block loading because of an icon.
            }
            return Grasshopper.Kernel.GH_LoadingInstruction.Proceed;
        }
    }
}
