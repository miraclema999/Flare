using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// SD-01 gate: the four full-latitude spherical cases and the fifteen RGB
    /// swatches from SPEC 02, plus a round-trip check of the sun-position
    /// formulas. Run with `dotnet run -c Release` from csharp/FlareSkyDiscTests.
    /// </summary>
    internal static class Program
    {
        private static int _failures;

        private static void Main()
        {
            SphericalCases();
            ColourTable();
            RoundTrip();
            GeometryRules();
            RegionSampling();
            Console.WriteLine();
            Console.WriteLine(_failures == 0
                ? "SD-01 PASS: all checks green"
                : "SD-01 FAIL: " + _failures + " problem(s)");
            Environment.ExitCode = _failures == 0 ? 0 : 1;
        }

        private static void SphericalCases()
        {
            Console.WriteLine("== Spherical mapping (tolerance 1e-4) ==");
            CheckDirection("Beijing summer noon", 39.9, 116.4, 8.0,
                0.0, -0.283363, 0.959013, 23.4390, 0.0, 12.2400);
            CheckDirection("Beijing winter 15:00 true solar", 39.9, 116.4, 8.0,
                -0.648759, -0.721304, 0.242554, -23.4390, 45.0, 15.2400);
            CheckDirection("Singapore summer 09:00", 1.35, 103.82, 8.0,
                0.648759, 0.382377, 0.657951, 23.4390, -45.0, 10.0787);
            CheckDirection("Sydney equinox noon", -33.87, 151.21, 10.0,
                0.0, 0.557310, 0.830304, 0.0, 0.0, 11.9193);
        }

        private static void CheckDirection(string label, double latitude,
            double longitude, double timezone, double rx, double ry, double rz,
            double expectedDeclination, double expectedHourAngle,
            double expectedClock)
        {
            var site = new SolarSkySite(2026, latitude, longitude, timezone);
            site.ToSolarCoordinates(rx, ry, rz, out var declination,
                out var hourAngle, out var clock);
            var declinationError = Math.Abs(declination - expectedDeclination);
            var hourError = Math.Abs(hourAngle - expectedHourAngle);
            var clockError = Math.Abs(clock - expectedClock);
            var ok = declinationError < 1.0e-4 && hourError < 1.0e-4
                && clockError < 1.0e-4;
            Report(ok, string.Format(CultureInfo.InvariantCulture,
                "{0}: decl {1:F6} (exp {2:F4}, d={3:E1}) H {4:F6} (exp {5:F4}) " +
                "clock {6:F6} (exp {7:F4})", label, declination,
                expectedDeclination, declinationError, hourAngle,
                expectedHourAngle, clock, expectedClock));
        }

        private static void ColourTable()
        {
            Console.WriteLine();
            Console.WriteLine("== SPEC 02b swatches (schemes 0=A / 1=B / 2=C, "
                + "channel tolerance 1) ==");
            // (declination, clock): u = (clock-5)/14, v = (decl+23.439)/46.878.
            var points = new[]
            {
                (-23.439, 5.0, "winter 05"),
                (-23.439, 12.0, "winter 12"),
                (-23.439, 19.0, "winter 19"),
                (0.0, 5.0, "equinox 05"),
                (0.0, 12.0, "equinox 12"),
                (0.0, 19.0, "equinox 19"),
                (23.439, 5.0, "summer 05"),
                (23.439, 12.0, "summer 12"),
                (23.439, 19.0, "summer 19"),
                (11.72, 15.5, "late spring 15:30"),
            };
            var expected = new[,]
            {
                { 13, 71, 161, 192, 207, 255, 0, 123, 154 },
                { 40, 53, 147, 57, 134, 228, 79, 105, 207 },
                { 106, 27, 154, 0, 71, 107, 162, 41, 198 },
                { 0, 150, 136, 89, 241, 174, 0, 175, 148 },
                { 46, 125, 50, 57, 158, 67, 198, 196, 189 },
                { 173, 20, 87, 49, 76, 0, 232, 97, 139 },
                { 255, 238, 88, 255, 194, 158, 122, 212, 0 },
                { 255, 143, 0, 212, 91, 61, 228, 181, 0 },
                { 213, 0, 0, 128, 0, 31, 255, 154, 104 },
                { 182, 94, 54, 128, 92, 0, 244, 153, 104 },
            };
            for (var row = 0; row < points.Length; row++)
            {
                var (declination, clock, label) = points[row];
                for (var scheme = 0; scheme < 3; scheme++)
                {
                    CheckColour(scheme, label, declination, clock,
                        expected[row, scheme * 3],
                        expected[row, scheme * 3 + 1],
                        expected[row, scheme * 3 + 2]);
                }
            }
        }

        private static void CheckColour(int scheme, string label,
            double declination, double clock, int red, int green, int blue)
        {
            var colour = SolarSkyColor.EvalColor(scheme, clock, declination);
            var ok = Math.Abs(colour.R - red) <= 1
                && Math.Abs(colour.G - green) <= 1
                && Math.Abs(colour.B - blue) <= 1;
            Report(ok, string.Format(CultureInfo.InvariantCulture,
                "scheme {0} {1}: #{2:X2}{3:X2}{4:X2} (exp #{5:X2}{6:X2}{7:X2})",
                scheme, label, colour.R, colour.G, colour.B, red, green, blue));
        }

        private static void RoundTrip()
        {
            Console.WriteLine();
            Console.WriteLine("== Sun position round trip (tolerance 1e-7) ==");
            var site = new SolarSkySite(2026, 39.9, 116.4, 8.0);
            var days = new[] { 1, 80, 172, 266, 355 };
            var hours = new[] { 6.0, 9.0, 12.0, 15.0, 18.0 };
            var worst = 0.0;
            foreach (var day in days)
            {
                var expectedDeclination =
                    SolarSkyMath.SolarDeclinationRadians(day, 2026) * 180.0 / Math.PI;
                var equation = SolarSkyMath.EquationOfTimeMinutes(day);
                foreach (var hour in hours)
                {
                    site.SunDirection(day, hour, out _, out var x, out var y,
                        out var z);
                    site.ToSolarCoordinates(x, y, z, out var declination,
                        out _, out var clock);
                    var expectedClock = hour + equation / 60.0;
                    var error = Math.Max(Math.Abs(declination - expectedDeclination),
                        Math.Abs(clock - expectedClock));
                    worst = Math.Max(worst, error);
                }
            }
            Report(worst < 1.0e-7, string.Format(CultureInfo.InvariantCulture,
                "inverse mapping over 5 days x 5 hours: worst error {0:E2}", worst));
        }

        private static void RegionSampling()
        {
            Console.WriteLine();
            Console.WriteLine("== Connected-region ray sampling (1.9.7) ==");
            var fragments = new List<SkyFragment>();
            void AddQuad(Point3d origin, bool colored)
            {
                var a = origin;
                var b = new Point3d(origin.X + 1.0, origin.Y, origin.Z);
                var c = new Point3d(origin.X + 1.0, origin.Y + 1.0, origin.Z);
                var d = new Point3d(origin.X, origin.Y + 1.0, origin.Z);
                foreach (var triangle in new[] { (a, b, c), (a, c, d) })
                {
                    fragments.Add(new SkyFragment
                    {
                        A = new SkySyncVertex(triangle.Item1, Vector3d.ZAxis),
                        B = new SkySyncVertex(triangle.Item2, Vector3d.ZAxis),
                        C = new SkySyncVertex(triangle.Item3, Vector3d.ZAxis),
                        InBand = colored,
                        AboveHorizon = true,
                    });
                }
            }
            AddQuad(new Point3d(0, 0, 0), true);
            AddQuad(new Point3d(3, 0, 0), false);
            var result = new SkyDiscResult { Fragments = fragments.ToArray() };
            var regions = SolarSkyRayRegions.Build(result);
            Report(regions.Length == 2, "two disconnected regions are independent");
            var colored = regions.Single(region => region.Colored);
            var grey = regions.Single(region => !region.Colored);
            Report(colored.Corners.Length == 4 && grey.Corners.Length == 4,
                "each region has its own four contour corners");
            Report(colored.Centroid.DistanceTo(new Point3d(0.5, 0.5, 0)) < 1.0e-9,
                "density 1 uses the area centroid");
            var uniform = SolarSkyRayRegions.Samples(colored, 4).ToArray();
            Report(uniform.Length == 4
                && uniform.All(point => point.X >= -1.0e-9
                    && point.X <= 1.0 + 1.0e-9 && point.Y >= -1.0e-9
                    && point.Y <= 1.0 + 1.0e-9),
                "density 4 gives four in-region samples");
            Report(SolarSkyRayRegions.Samples(colored, 0).Count() == 4
                && SolarSkyRayRegions.Samples(colored, 1).Count() == 1,
                "density 0 = corners; density 1 = one centroid point");
        }

        private static void GeometryRules()
        {
            Console.WriteLine();
            Console.WriteLine("== Geometry / CN deg45 rules (1.9.7) ==");
            var eye = new Point3d(0, 0, 2);
            // The CN test is the incoming hit -> eye elevation, not the
            // reflected sky direction. 45 deg is exactly z == horizontal.
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(10, 0, 12), eye),
                true, "incoming elevation exactly 45 deg is included");
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(10, 0, 12.001), eye),
                false, "incoming elevation above 45 deg");
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(10, 0, 11.999), eye),
                true, "incoming elevation below 45 deg");
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(10, 0, 1.999), eye),
                false, "incoming ray below the eye horizon");
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(0, 0, 12), eye),
                false, "directly overhead is 90 deg, not 45");
            CheckRule(SolarSkyGeometry.IsCn45(new Point3d(10, 0, 2), eye),
                true, "horizontal incoming ray is 0 deg");

            var quad = new SkySourceFace
            {
                A = new Point3d(-2, -2, 0),
                B = new Point3d(2, -2, 0),
                C = new Point3d(2, 2, 0),
                D = new Point3d(-2, 2, 0),
                IsQuad = true,
            };
            var contour = SolarSkyGeometry.FaceSamples(quad, 1).ToArray();
            var grid = SolarSkyGeometry.FaceSamples(quad, 2).ToArray();
            Report(contour.Length == 4, "quad density 1 = four contour corners");
            Report(grid.Length == 9, "quad density 2 = 3x3 grid");
            Report(contour.Any(p => p.DistanceTo(quad.A) < 1.0e-12)
                && contour.Any(p => p.DistanceTo(quad.C) < 1.0e-12),
                "outer contour corners are exact");
            var triangle = quad;
            triangle.IsQuad = false;
            Report(SolarSkyGeometry.FaceSamples(triangle, 1).Count() == 3
                && SolarSkyGeometry.FaceSamples(triangle, 2).Count() == 6,
                "triangle density 1/2 = 3/6 samples");
        }

        private static void CheckRule(bool actual, bool expected, string label)
        {
            Report(actual == expected, label + $" (got {actual})");
        }

        private static void Report(bool ok, string message)
        {
            if (!ok)
            {
                _failures++;
            }
            Console.WriteLine((ok ? "  PASS  " : "  FAIL  ") + message);
        }
    }
}
