using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using Rhino.Geometry;

namespace FlareSolver
{
    internal enum SkyHudLabelKind
    {
        Compass,
        Hour,
        Season,
        Ring,
        LegendTick,
        LegendRow,
        LegendAxis,
        Title,
    }

    internal enum SkyHudCurveKind
    {
        Horizon,
        Ring,
        Tick,
        Season,
        Analemma,
    }

    /// <summary>Text anchored in the unit disc (x east, y north, rim = 1).</summary>
    internal sealed class SkyHudLabel
    {
        internal string Text = string.Empty;
        internal Point2d Local;
        internal SkyHudLabelKind Kind;
        internal int Height = 11;
        internal Color Color = SolarSkyColor.Wire;
    }

    /// <summary>Polyline in unit-disc coordinates.</summary>
    internal sealed class SkyHudCurve
    {
        internal Point2d[] Points = Array.Empty<Point2d>();
        internal int Width = 1;
        internal SkyHudCurveKind Kind;
    }

    /// <summary>
    /// Sun-path reference geometry for the screen HUD, generated in the unit
    /// disc (horizon circle, elevation rings, compass ticks, seasonal arcs,
    /// whole-hour analemmas, hour/elevation labels). The bitmap HUD maps these
    /// coordinates to pixels; the 3D dome samples its own directions.
    /// </summary>
    internal static class SolarSkyCharts
    {
        private const int CircleSegments = 128;

        internal static List<SkyHudCurve> Local(SolarSkySite site, int projection,
            out List<SkyHudLabel> labels)
        {
            var curves = new List<SkyHudCurve>();
            labels = new List<SkyHudLabel>();

            curves.Add(Circle(1.0, 2, SkyHudCurveKind.Horizon));

            foreach (var altitude in new[] { 15.0, 30.0, 45.0, 60.0, 75.0 })
            {
                var rho = RhoOfAltitude(altitude, projection);
                curves.Add(Circle(rho, 1, SkyHudCurveKind.Ring));
                if (Math.Abs(altitude - 30.0) < 1.0e-9
                    || Math.Abs(altitude - 60.0) < 1.0e-9)
                {
                    labels.Add(new SkyHudLabel
                    {
                        Text = altitude.ToString("0", CultureInfo.InvariantCulture)
                            + "\u00B0",
                        Local = new Point2d(rho + 0.035, 0.0),
                        Kind = SkyHudLabelKind.Ring,
                        Height = 9,
                    });
                }
            }

            var compass = new[]
            {
                new { Name = "N", Angle = 0.0 },
                new { Name = "E", Angle = 90.0 },
                new { Name = "S", Angle = 180.0 },
                new { Name = "W", Angle = 270.0 },
            };
            foreach (var entry in compass)
            {
                var angle = entry.Angle * Math.PI / 180.0;
                var ux = Math.Sin(angle);
                var uy = Math.Cos(angle);
                curves.Add(new SkyHudCurve
                {
                    Points = new[]
                    {
                        new Point2d(0.96 * ux, 0.96 * uy),
                        new Point2d(1.0 * ux, 1.0 * uy),
                    },
                    Width = 2,
                    Kind = SkyHudCurveKind.Tick,
                });
                labels.Add(new SkyHudLabel
                {
                    Text = entry.Name,
                    Local = new Point2d(1.15 * ux, 1.15 * uy),
                    Kind = SkyHudLabelKind.Compass,
                    Height = 11,
                });
            }

            curves.AddRange(SeasonArc(site, projection,
                SolarSkyMath.DayOfYear(site.Year, 12, 21), 2));
            curves.AddRange(SeasonArc(site, projection,
                SolarSkyMath.DayOfYear(site.Year, 3, 21), 1));
            curves.AddRange(SeasonArc(site, projection,
                SolarSkyMath.DayOfYear(site.Year, 6, 21), 2));

            for (var hour = 5; hour <= 19; hour++)
            {
                curves.AddRange(Analemma(site, projection, hour));
            }

            // Whole-hour labels sit on the equinox sun path (not on the rim),
            // every two hours so the glyphs stay legible at the default size.
            var equinox = SolarSkyMath.DayOfYear(site.Year, 3, 21);
            for (var hour = 6; hour <= 18; hour += 2)
            {
                site.SunDirection(equinox, hour, out _, out var x, out var y,
                    out var z);
                if (z <= 0.0)
                {
                    continue;
                }
                SolarSkyMath.ProjectToDisc(x, y, z, projection, out var ux,
                    out var uy, out var rho);
                labels.Add(new SkyHudLabel
                {
                    Text = hour.ToString("00", CultureInfo.InvariantCulture),
                    Local = new Point2d(rho * ux, rho * uy),
                    Kind = SkyHudLabelKind.Hour,
                    Height = 10,
                });
            }
            return curves;
        }

        private static double RhoOfAltitude(double altitudeDegrees, int projection)
        {
            var altitude = altitudeDegrees * Math.PI / 180.0;
            return projection == 0
                ? 1.0 - altitude / (Math.PI / 2.0)
                : Math.Tan((Math.PI / 2.0 - altitude) / 2.0);
        }

        private static SkyHudCurve Circle(double radius, int width,
            SkyHudCurveKind kind)
        {
            var points = new Point2d[CircleSegments + 1];
            for (var index = 0; index <= CircleSegments; index++)
            {
                var angle = 2.0 * Math.PI * index / CircleSegments;
                points[index] = new Point2d(radius * Math.Cos(angle),
                    radius * Math.Sin(angle));
            }
            return new SkyHudCurve
            {
                Points = points,
                Width = width,
                Kind = kind,
            };
        }

        private static IEnumerable<SkyHudCurve> SeasonArc(SolarSkySite site,
            int projection, int day, int width)
        {
            var items = new List<SkyHudCurve>();
            var run = new List<Point2d>();
            for (var step = 0; step <= 144; step++)
            {
                var hour = step / 6.0;
                site.SunDirection(day, hour, out _, out var x, out var y,
                    out var z);
                if (z >= 0.0)
                {
                    run.Add(LocalPoint(x, y, z, projection));
                }
                else
                {
                    Flush(run, items, width, SkyHudCurveKind.Season);
                }
            }
            Flush(run, items, width, SkyHudCurveKind.Season);
            return items;
        }

        private static IEnumerable<SkyHudCurve> Analemma(SolarSkySite site,
            int projection, int hour)
        {
            var items = new List<SkyHudCurve>();
            var run = new List<Point2d>();
            var days = SolarSkyMath.IsLeapYear(site.Year) ? 366 : 365;
            for (var day = 1; day <= days; day += 5)
            {
                site.SunDirection(day, hour, out _, out var x, out var y,
                    out var z);
                if (z >= 0.0)
                {
                    run.Add(LocalPoint(x, y, z, projection));
                }
                else
                {
                    Flush(run, items, 1, SkyHudCurveKind.Analemma);
                }
            }
            Flush(run, items, 1, SkyHudCurveKind.Analemma);
            return items;
        }

        private static Point2d LocalPoint(double x, double y, double z,
            int projection)
        {
            SolarSkyMath.ProjectToDisc(x, y, z, projection, out var ux,
                out var uy, out var rho);
            return new Point2d(rho * ux, rho * uy);
        }

        private static void Flush(List<Point2d> run, List<SkyHudCurve> items,
            int width, SkyHudCurveKind kind)
        {
            if (run.Count >= 2)
            {
                items.Add(new SkyHudCurve
                {
                    Points = run.ToArray(),
                    Width = width,
                    Kind = kind,
                });
            }
            run.Clear();
        }
    }
}
