using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using Rhino.Geometry;

namespace FlareSolver
{
    internal struct SkyHudFragment
    {
        internal Point2d A;
        internal Point2d B;
        internal Point2d C;
        internal Color ColorA;
        internal Color ColorB;
        internal Color ColorC;
        internal bool InBand;
    }

    /// <summary>
    /// Unit-disc display layout for one viewport-independent result: coloured
    /// facets, sun-path wires, labels, the 64 x 16 colour matrix and the title.
    /// The bitmap renderer maps this to pixels; the layout itself is cached
    /// until the result, projection or legend size changes.
    /// </summary>
    internal sealed class SkyHudLayout
    {
        internal long Revision;
        internal int Projection;
        internal SkyHudFragment[] Fragments = Array.Empty<SkyHudFragment>();
        internal SkyHudCurve[] Curves = Array.Empty<SkyHudCurve>();
        internal SkyHudLabel[] Labels = Array.Empty<SkyHudLabel>();
        internal Color[][] Legend = Array.Empty<Color[]>();
        internal int LegendColumns;
        internal int LegendRows;
        internal double LegendWidth;
        internal double LegendHeight;
        internal string Title = string.Empty;
        internal string Subtitle = string.Empty;
    }

    internal static class SolarSkyHud
    {
        internal const int LegendColumns = 64;
        internal const int LegendRows = 16;

        internal static SkyHudLayout Build(SkyDiscResult result, int projection,
            double legendWidthFraction, double legendHeightFraction)
        {
            var layout = new SkyHudLayout
            {
                Revision = result.Revision,
                Projection = projection,
                LegendColumns = LegendColumns,
                LegendRows = LegendRows,
                LegendWidth = Math.Max(0.2, 2.0 * legendWidthFraction),
                LegendHeight = Math.Max(0.08, 2.0 * legendHeightFraction),
            };
            var fragments = new List<SkyHudFragment>(result.Fragments.Length);
            foreach (var fragment in result.Fragments)
            {
                if (!fragment.AboveHorizon)
                {
                    continue;
                }
                // deg45 is a strict CN filter: the HUD shows only the
                // qualified 0-45 deg in-band facets, not the grey context.
                if (result.Deg45Only && !fragment.InBand)
                {
                    continue;
                }
                fragments.Add(new SkyHudFragment
                {
                    A = Local(fragment.A.Direction, projection),
                    B = Local(fragment.B.Direction, projection),
                    C = Local(fragment.C.Direction, projection),
                    ColorA = fragment.ColorA,
                    ColorB = fragment.ColorB,
                    ColorC = fragment.ColorC,
                    InBand = fragment.InBand,
                });
            }
            layout.Fragments = fragments.ToArray();
            layout.Curves = SolarSkyCharts.Local(result.Site, projection,
                out var labels).ToArray();
            layout.Labels = labels.ToArray();
            layout.Legend = LegendColors(result.ColorScheme);
            layout.Title = Title(result);
            layout.Subtitle = Subtitle(result, projection);
            return layout;
        }

        private static Point2d Local(Vector3d direction, int projection)
        {
            SolarSkyMath.ProjectToDisc(direction.X, direction.Y, direction.Z,
                projection, out var ux, out var uy, out var rho);
            return new Point2d(rho * ux, rho * uy);
        }

        private static Color[][] LegendColors(int scheme)
        {
            var rows = new Color[LegendRows][];
            for (var row = 0; row < LegendRows; row++)
            {
                rows[row] = new Color[LegendColumns];
                var declination = SolarSkyColor.AxialTiltDegrees
                    - 2.0 * SolarSkyColor.AxialTiltDegrees * row
                    / (LegendRows - 1.0);
                for (var column = 0; column < LegendColumns; column++)
                {
                    var hour = 5.0 + 14.0 * column / (LegendColumns - 1.0);
                    rows[row][column] = SolarSkyColor.EvalColor(scheme, hour,
                        declination);
                }
            }
            return rows;
        }

        private static string Title(SkyDiscResult result)
        {
            var latitude = Math.Abs(result.Site.LatitudeDegrees)
                .ToString("F2", CultureInfo.InvariantCulture)
                + (result.Site.LatitudeDegrees >= 0.0 ? "N" : "S");
            var longitude = Math.Abs(result.Site.LongitudeDegrees)
                .ToString("F2", CultureInfo.InvariantCulture)
                + (result.Site.LongitudeDegrees >= 0.0 ? "E" : "W");
            return latitude + " " + longitude;
        }

        private static string Subtitle(SkyDiscResult result, int projection)
        {
            return string.Format(CultureInfo.InvariantCulture,
                "{0} \u00B7 {1} risk face{2}{3}",
                projection == 0 ? "equidistant" : "stereographic",
                result.RiskFaces.Length,
                result.RiskFaces.Length == 1 ? "" : "s",
                result.Deg45Only ? " \u00B7 CN 0-45\u00B0" : "");
        }

        /// <summary>Legend labels in unit-disc coordinates.</summary>
        internal static List<SkyHudLabel> LegendLabels(SkyHudLayout layout,
            int textScalePercent)
        {
            var labels = new List<SkyHudLabel>();
            var x0 = -0.5 * layout.LegendWidth;
            var yTop = -1.16;
            var yBottom = yTop - layout.LegendHeight;
            var font = (int)Math.Round(9.0 * textScalePercent / 100.0);
            for (var hour = 6; hour <= 18; hour += 3)
            {
                var x = x0 + (hour - 5) / 14.0 * layout.LegendWidth;
                labels.Add(new SkyHudLabel
                {
                    Text = hour.ToString("00", CultureInfo.InvariantCulture),
                    Local = new Point2d(x, yBottom - 0.13),
                    Kind = SkyHudLabelKind.LegendTick,
                    Height = font,
                });
            }
            var rows = new[]
            {
                "Jun +23.4\u00B0",
                "Mar/Sep 0\u00B0",
                "Dec \u221223.4\u00B0",
            };
            for (var row = 0; row < rows.Length; row++)
            {
                var y = yTop - (row + 0.5) * layout.LegendHeight / rows.Length;
                labels.Add(new SkyHudLabel
                {
                    Text = rows[row],
                    Local = new Point2d(x0 - 0.52, y),
                    Kind = SkyHudLabelKind.LegendRow,
                    Height = font,
                });
            }
            labels.Add(new SkyHudLabel
            {
                Text = "mean local standard time",
                Local = new Point2d(0.0, yBottom - 0.30),
                Kind = SkyHudLabelKind.LegendAxis,
                Height = font,
            });
            return labels;
        }

        /// <summary>Local bounds of the whole HUD block.</summary>
        internal static void Bounds(SkyHudLayout layout, bool showTitle,
            bool showLegend, out double minX, out double maxX, out double minY,
            out double maxY)
        {
            minX = -1.26;
            maxX = 1.26;
            minY = -1.16;
            maxY = showTitle ? 1.62 : 1.12;
            if (!showLegend)
            {
                return;
            }
            var x0 = -0.5 * layout.LegendWidth;
            minX = Math.Min(minX, x0 - 0.95);
            maxX = Math.Max(maxX, x0 + layout.LegendWidth + 0.05);
            minY = Math.Min(minY, -1.16 - layout.LegendHeight - 0.44);
        }
    }
}
