using System;
using System.Collections.Generic;
using System.Drawing;
using Rhino.Display;
using Rhino.Geometry;

namespace FlareSolver
{
    internal sealed class SkyDomeGroup
    {
        internal DisplayMaterial Material;
        internal int[] Faces = Array.Empty<int>();
    }

    internal sealed class SkyDomeLabel
    {
        internal string Text = string.Empty;
        internal Point3d Position;
        internal Color Color = SolarSkyColor.Wire;
        internal int Height = 10;
    }

    internal sealed class SkyDomeGeometry
    {
        internal Mesh Mesh;
        internal SkyDomeGroup[] Groups = Array.Empty<SkyDomeGroup>();
        internal Curve[] ShellCurves = Array.Empty<Curve>();
        internal Curve[] SeasonCurves = Array.Empty<Curve>();
        internal Curve[] AnalemmaCurves = Array.Empty<Curve>();
        internal Curve[] BandCurves = Array.Empty<Curve>();
        internal SkyDomeLabel[] Labels = Array.Empty<SkyDomeLabel>();
        internal double Radius;
        internal Point3d Center;
        internal int InBandFaces;
        internal int GreyFaces;
        internal int ColorGroups;
    }

    /// <summary>
    /// 3D celestial-dome geometry: the same clipped fragments placed on a sphere
    /// of the requested radius, plus Ladybug-SunPath-style reference wires
    /// (horizon, elevation rings, meridians, solstice/equinox arcs, whole-hour
    /// analemmas and the +/-23.705 deg solar-band boundaries).
    /// </summary>
    internal static class SolarSkyDome
    {
        private const int CircleSegments = 180;

        internal static SkyDomeGeometry Build(SkyDiscResult result,
            Point3d center, double radius, double opacity, bool showGrey)
        {
            var frame = Frame();
            var geometry = new SkyDomeGeometry
            {
                Center = center,
                Radius = radius,
            };
            var mesh = new Mesh();
            var buckets = new Dictionary<int, List<int>>();
            var colorSums = new Dictionary<int, double[]>();
            for (var index = 0; index < result.Fragments.Length; index++)
            {
                var fragment = result.Fragments[index];
                if (!fragment.AboveHorizon || (!fragment.InBand && !showGrey))
                {
                    continue;
                }
                var baseIndex = mesh.Vertices.Count;
                mesh.Vertices.Add(DomePoint(fragment.A.Direction, frame, center, radius));
                mesh.Vertices.Add(DomePoint(fragment.B.Direction, frame, center, radius));
                mesh.Vertices.Add(DomePoint(fragment.C.Direction, frame, center, radius));
                mesh.VertexColors.Add(fragment.ColorA);
                mesh.VertexColors.Add(fragment.ColorB);
                mesh.VertexColors.Add(fragment.ColorC);
                var face = mesh.Faces.Count;
                mesh.Faces.AddFace(baseIndex, baseIndex + 1, baseIndex + 2);
                var color = Average(fragment.ColorA, fragment.ColorB,
                    fragment.ColorC);
                var bucket = fragment.InBand
                    ? (color.R >> 6) << 4 | (color.G >> 6) << 2 | (color.B >> 6)
                    : 64;
                if (!buckets.TryGetValue(bucket, out var list))
                {
                    list = new List<int>();
                    buckets[bucket] = list;
                    colorSums[bucket] = new double[3];
                }
                list.Add(face);
                colorSums[bucket][0] += color.R;
                colorSums[bucket][1] += color.G;
                colorSums[bucket][2] += color.B;
                if (fragment.InBand)
                {
                    geometry.InBandFaces++;
                }
                else
                {
                    geometry.GreyFaces++;
                }
            }
            mesh.Normals.ComputeNormals();
            geometry.Mesh = mesh;
            var groups = new List<SkyDomeGroup>(buckets.Count);
            foreach (var pair in buckets)
            {
                var count = Math.Max(1, pair.Value.Count);
                var sums = colorSums[pair.Key];
                var color = Color.FromArgb(
                    ClampChannel(sums[0] / count),
                    ClampChannel(sums[1] / count),
                    ClampChannel(sums[2] / count));
                var alpha = pair.Key == 64 ? opacity * 0.45 : opacity;
                groups.Add(new SkyDomeGroup
                {
                    Faces = pair.Value.ToArray(),
                    Material = new DisplayMaterial
                    {
                        Diffuse = Color.Black,
                        BackDiffuse = Color.Black,
                        Ambient = Color.Black,
                        BackAmbient = Color.Black,
                        Specular = Color.Black,
                        BackSpecular = Color.Black,
                        Emission = color,
                        BackEmission = color,
                        Shine = 0.0,
                        Transparency = Math.Clamp(1.0 - alpha, 0.0, 1.0),
                        BackTransparency = Math.Clamp(1.0 - alpha, 0.0, 1.0),
                        IsTwoSided = true,
                    },
                });
            }
            geometry.Groups = groups.ToArray();
            geometry.ColorGroups = groups.Count;
            geometry.ShellCurves = Shell(frame, center, radius);
            geometry.SeasonCurves = Seasons(result, frame, center, radius);
            geometry.AnalemmaCurves = Analemmas(result, frame, center, radius);
            geometry.BandCurves = Band(result, frame, center, radius);
            geometry.Labels = Labels(result, frame, center, radius);
            return geometry;
        }

        private static int ClampChannel(double value)
        {
            return Math.Clamp((int)Math.Round(value), 0, 255);
        }

        private static Color Average(Color a, Color b, Color c)
        {
            return Color.FromArgb((a.R + b.R + c.R) / 3, (a.G + b.G + c.G) / 3,
                (a.B + b.B + c.B) / 3);
        }

        private struct SkyFrame
        {
            internal Vector3d X;
            internal Vector3d Y;
            internal Vector3d Z;
        }

        private static SkyFrame Frame()
        {
            return new SkyFrame
            {
                X = new Vector3d(1, 0, 0),
                Y = new Vector3d(0, 1, 0),
                Z = new Vector3d(0, 0, 1),
            };
        }

        private static Point3d DomePoint(Vector3d direction, SkyFrame frame,
            Point3d center, double radius)
        {
            var world = frame.X * direction.X + frame.Y * direction.Y
                + frame.Z * direction.Z;
            return center + world * radius;
        }

        private static Point3d GridPoint(double altitudeDegrees,
            double azimuthDegrees, SkyFrame frame, Point3d center, double radius)
        {
            var altitude = altitudeDegrees * Math.PI / 180.0;
            var azimuth = azimuthDegrees * Math.PI / 180.0;
            var direction = new Vector3d(
                Math.Cos(altitude) * Math.Sin(azimuth),
                Math.Cos(altitude) * Math.Cos(azimuth),
                Math.Sin(altitude));
            return DomePoint(direction, frame, center, radius);
        }

        private static Curve[] Shell(SkyFrame frame, Point3d center,
            double radius)
        {
            var curves = new List<Curve>();
            curves.Add(AltitudeCircle(0.0, frame, center, radius));
            foreach (var altitude in new[] { 15.0, 30.0, 45.0, 60.0, 75.0 })
            {
                curves.Add(AltitudeCircle(altitude, frame, center, radius));
            }
            for (var azimuth = 0; azimuth < 360; azimuth += 45)
            {
                var points = new List<Point3d>();
                for (var step = 0; step <= 30; step++)
                {
                    points.Add(GridPoint(step * 3.0, azimuth, frame, center,
                        radius));
                }
                curves.Add(new PolylineCurve(points));
            }
            return curves.ToArray();
        }

        private static Curve AltitudeCircle(double altitude, SkyFrame frame,
            Point3d center, double radius)
        {
            var points = new List<Point3d>(CircleSegments + 1);
            for (var index = 0; index <= CircleSegments; index++)
            {
                points.Add(GridPoint(altitude, 360.0 * index / CircleSegments,
                    frame, center, radius));
            }
            return new PolylineCurve(points);
        }

        private static Curve[] Seasons(SkyDiscResult result, SkyFrame frame,
            Point3d center, double radius)
        {
            var curves = new List<Curve>();
            var site = result.Site;
            foreach (var day in new[]
            {
                SolarSkyMath.DayOfYear(site.Year, 12, 21),
                SolarSkyMath.DayOfYear(site.Year, 3, 21),
                SolarSkyMath.DayOfYear(site.Year, 6, 21),
            })
            {
                var run = new List<Point3d>();
                for (var step = 0; step <= 144; step++)
                {
                    site.SunDirection(day, step / 6.0, out _, out var x,
                        out var y, out var z);
                    if (z >= 0.0)
                    {
                        run.Add(DomePoint(new Vector3d(x, y, z), frame, center,
                            radius));
                    }
                    else
                    {
                        AddRun(run, curves);
                    }
                }
                AddRun(run, curves);
            }
            return curves.ToArray();
        }

        private static Curve[] Analemmas(SkyDiscResult result, SkyFrame frame,
            Point3d center, double radius)
        {
            var curves = new List<Curve>();
            var site = result.Site;
            var days = SolarSkyMath.IsLeapYear(site.Year) ? 366 : 365;
            for (var hour = 5; hour <= 19; hour++)
            {
                var run = new List<Point3d>();
                for (var day = 1; day <= days; day += 5)
                {
                    site.SunDirection(day, hour, out _, out var x, out var y,
                        out var z);
                    if (z >= 0.0)
                    {
                        run.Add(DomePoint(new Vector3d(x, y, z), frame, center,
                            radius));
                    }
                    else
                    {
                        AddRun(run, curves);
                    }
                }
                AddRun(run, curves);
            }
            return curves.ToArray();
        }

        private static void AddRun(List<Point3d> run, List<Curve> curves)
        {
            if (run.Count >= 2)
            {
                curves.Add(new PolylineCurve(run));
            }
            run.Clear();
        }

        private static Curve[] Band(SkyDiscResult result, SkyFrame frame,
            Point3d center, double radius)
        {
            var curves = new List<Curve>();
            foreach (var declination in new[]
            {
                SolarSkyColor.MaxDeclinationDegrees,
                -SolarSkyColor.MaxDeclinationDegrees,
            })
            {
                var run = new List<Point3d>();
                for (var step = -180; step <= 180; step += 2)
                {
                    var direction = BandDirection(result.Site,
                        declination, step);
                    if (direction.Z >= 0.0)
                    {
                        run.Add(DomePoint(direction, frame, center, radius));
                    }
                    else
                    {
                        AddRun(run, curves);
                    }
                }
                AddRun(run, curves);
            }
            return curves.ToArray();
        }

        private static Vector3d BandDirection(SolarSkySite site,
            double declinationDegrees, double hourAngleDegrees)
        {
            var declination = declinationDegrees * Math.PI / 180.0;
            var hourAngle = hourAngleDegrees * Math.PI / 180.0;
            var sinAltitude = site.SinLatitude * Math.Sin(declination)
                + site.CosLatitude * Math.Cos(declination) * Math.Cos(hourAngle);
            var altitude = Math.Asin(Math.Clamp(sinAltitude, -1.0, 1.0));
            var cosAltitude = Math.Max(Math.Cos(altitude), 1.0e-15);
            var sinAzimuth = Math.Cos(declination) * Math.Sin(hourAngle)
                / cosAltitude;
            var cosAzimuth = (Math.Cos(hourAngle) * Math.Cos(declination)
                * site.SinLatitude - Math.Sin(declination) * site.CosLatitude)
                / cosAltitude;
            var azimuth = Math.Atan2(sinAzimuth, cosAzimuth);
            return new Vector3d(-Math.Sin(azimuth) * cosAltitude,
                -Math.Cos(azimuth) * cosAltitude, Math.Sin(altitude));
        }

        private static SkyDomeLabel[] Labels(SkyDiscResult result,
            SkyFrame frame, Point3d center, double radius)
        {
            var labels = new List<SkyDomeLabel>();
            var compass = new[]
            {
                new { Name = "N", Angle = 0.0 },
                new { Name = "E", Angle = 90.0 },
                new { Name = "S", Angle = 180.0 },
                new { Name = "W", Angle = 270.0 },
            };
            foreach (var entry in compass)
            {
                labels.Add(new SkyDomeLabel
                {
                    Text = entry.Name,
                    Position = GridPoint(0.0, entry.Angle, frame, center,
                        radius * 1.04),
                    Height = 11,
                });
            }
            var site = result.Site;
            var equinox = SolarSkyMath.DayOfYear(site.Year, 3, 21);
            for (var hour = 6; hour <= 18; hour++)
            {
                site.SunDirection(equinox, hour, out _, out var x, out var y,
                    out var z);
                if (z <= 0.0)
                {
                    continue;
                }
                labels.Add(new SkyDomeLabel
                {
                    Text = hour.ToString("00",
                        System.Globalization.CultureInfo.InvariantCulture),
                    Position = DomePoint(new Vector3d(x, y, z), frame, center,
                        radius * 1.03),
                    Height = 10,
                });
            }
            AddSeasonLabel(site, frame, center, radius, labels, 23.439, "Jun");
            AddSeasonLabel(site, frame, center, radius, labels, 0.0, "Mar/Sep");
            AddSeasonLabel(site, frame, center, radius, labels, -23.439, "Dec");
            labels.Add(new SkyDomeLabel
            {
                Text = "30\u00B0",
                Position = GridPoint(30.0, 0.0, frame, center, radius * 1.01),
                Height = 9,
            });
            labels.Add(new SkyDomeLabel
            {
                Text = "60\u00B0",
                Position = GridPoint(60.0, 0.0, frame, center, radius * 1.01),
                Height = 9,
            });
            return labels.ToArray();
        }

        private static void AddSeasonLabel(SolarSkySite site, SkyFrame frame,
            Point3d center, double radius, List<SkyDomeLabel> labels,
            double declinationDegrees, string text)
        {
            var declination = declinationDegrees * Math.PI / 180.0;
            var sinAltitude = site.SinLatitude * Math.Sin(declination)
                + site.CosLatitude * Math.Cos(declination);
            var altitude = Math.Asin(Math.Clamp(sinAltitude, -1.0, 1.0));
            var south = site.LatitudeDegrees > declinationDegrees;
            var direction = new Vector3d(0.0,
                Math.Cos(altitude) * (south ? -1.0 : 1.0), Math.Sin(altitude));
            labels.Add(new SkyDomeLabel
            {
                Text = text,
                Position = DomePoint(direction, frame, center, radius * 1.03),
                Height = 10,
            });
        }
    }
}
