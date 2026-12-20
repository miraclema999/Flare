using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using Rhino.Geometry;

namespace FlareSolver
{
    internal sealed class SkyDiscRequest
    {
        internal List<Mesh> Meshes = new List<Mesh>();
        internal List<Mesh> Occluders = new List<Mesh>();
        internal Point3d Eye;
        internal int Projection;
        internal int ColorScheme;
        internal bool CheckSkyOcclusion = true;
        internal double SubdivisionDegrees = 3.0;
        /// <summary>
        /// 1.9.5: only reflections entering the sample point at 0-45 deg
        /// elevation keep the CN risk colour; the rest become neutral grey.
        /// Continuous-exposure duration is not part of this filter.
        /// </summary>
        internal bool Deg45Only;
        internal SolarSkySite Site;
    }

    internal sealed class SkyDiscOutput
    {
        internal string Key = string.Empty;
        internal SkyDiscResult Result;
        internal Mesh FacadeMesh;
        internal Mesh FacadeDisplayMesh;
        internal int[] RiskFaces = Array.Empty<int>();
        internal bool HasRisk;
        internal string Report = string.Empty;
        internal string Message = string.Empty;
    }

    /// <summary>
    /// SPEC 01 pipeline: quad triangulation, adaptive reflection subdivision,
    /// two-segment occlusion, horizon / declination clipping, synchronized
    /// facade colours and the visset handed to the viewer batteries. Pure
    /// RhinoCommon; no native engine involved.
    /// </summary>
    internal static class SolarSkyDiscBuilder
    {
        private const int PlateSegments = 128;
        private const int LegendColumns = 13;
        private const int LegendRows = 3;

        internal static SkyDiscOutput Build(SkyDiscRequest request)
        {
            var watch = Stopwatch.StartNew();
            var meshes = request.Meshes
                .Where(mesh => mesh != null && mesh.Faces.Count > 0)
                .ToList();
            var occluders = request.Occluders
                .Where(mesh => mesh != null && mesh.Faces.Count > 0)
                .ToList();
            var obstacles = new List<Mesh>(meshes.Count + occluders.Count);
            obstacles.AddRange(meshes);
            obstacles.AddRange(occluders);

            var occlusion = new OcclusionMesh(obstacles);
            var sceneDiagonal = occlusion.Bounds.IsValid
                ? occlusion.Bounds.Diagonal.Length
                : 1.0;
            var skyDistance = sceneDiagonal * 1.5 + 1.0;

            var maxAngle = request.SubdivisionDegrees * Math.PI / 180.0;
            var leaves = new List<SkyLeaf>(meshes.Sum(mesh => mesh.Faces.Count) * 4);
            var sourceGeometry = new List<SkySourceFace>(
                meshes.Sum(mesh => mesh.Faces.Count));
            var sourceTriangles = 0;
            var faceCount = 0;
            foreach (var mesh in meshes)
            {
                for (var faceIndex = 0; faceIndex < mesh.Faces.Count; faceIndex++)
                {
                    var face = mesh.Faces[faceIndex];
                    var a = new Point3d(mesh.Vertices[face.A].X,
                        mesh.Vertices[face.A].Y, mesh.Vertices[face.A].Z);
                    var b = new Point3d(mesh.Vertices[face.B].X,
                        mesh.Vertices[face.B].Y, mesh.Vertices[face.B].Z);
                    var c = new Point3d(mesh.Vertices[face.C].X,
                        mesh.Vertices[face.C].Y, mesh.Vertices[face.C].Z);
                    var d = face.IsQuad
                        ? new Point3d(mesh.Vertices[face.D].X,
                            mesh.Vertices[face.D].Y, mesh.Vertices[face.D].Z)
                        : c;
                    var faceId = faceCount;
                    faceCount++;
                    if (TrySourceFace(a, b, c, d, face.IsQuad, request.Eye,
                            out var sourceFace))
                    {
                        sourceFace.FaceId = faceId;
                        sourceGeometry.Add(sourceFace);
                    }
                    if (!face.IsQuad)
                    {
                        sourceTriangles++;
                        AddSourceTriangle(request, a, b, c, faceId, maxAngle, leaves);
                        continue;
                    }
                    // Same shorter-diagonal rule as ScenePacker (double
                    // precision on the Point3f components).
                    if (DistanceSquared(d, b) < DistanceSquared(c, a))
                    {
                        sourceTriangles += 2;
                        AddSourceTriangle(request, a, b, d, faceId, maxAngle, leaves);
                        AddSourceTriangle(request, b, c, d, faceId, maxAngle, leaves);
                    }
                    else
                    {
                        sourceTriangles += 2;
                        AddSourceTriangle(request, a, b, c, faceId, maxAngle, leaves);
                        AddSourceTriangle(request, a, c, d, faceId, maxAngle, leaves);
                    }
                }
            }

            var leafArray = leaves.ToArray();
            var perLeaf = new List<SkyFragment>[leafArray.Length];
            Parallel.For(0, leafArray.Length, index =>
            {
                perLeaf[index] = ProcessLeaf(leafArray[index], request, occlusion,
                    skyDistance);
            });

            var fragments = new List<SkyFragment>(leafArray.Length * 3);
            var hiddenLeaves = 0;
            foreach (var list in perLeaf)
            {
                if (list == null)
                {
                    hiddenLeaves++;
                    continue;
                }
                fragments.AddRange(list);
            }

            var output = BuildOutput(request, meshes, fragments, sourceTriangles,
                leafArray.Length, hiddenLeaves, faceCount, sceneDiagonal, watch);
            var visibleFaces = new HashSet<int>();
            foreach (var fragment in fragments)
            {
                visibleFaces.Add(fragment.FaceId);
            }
            output.Result.SourceGeometry = sourceGeometry
                .Where(face => visibleFaces.Contains(face.FaceId))
                .ToArray();
            return output;
        }

        private static double DistanceSquared(Point3d a, Point3d b)
        {
            var dx = a.X - b.X;
            var dy = a.Y - b.Y;
            var dz = a.Z - b.Z;
            return dx * dx + dy * dy + dz * dz;
        }

        /// <summary>
        /// Stable per-face contour and eye-facing normal for the viewer's
        /// tracking rays. A non-planar quad averages both triangle normals.
        /// </summary>
        private static bool TrySourceFace(Point3d a, Point3d b, Point3d c,
            Point3d d, bool isQuad, Point3d eye, out SkySourceFace face)
        {
            face = default;
            var normal = Vector3d.CrossProduct(b - a, c - a);
            if (isQuad)
            {
                normal += Vector3d.CrossProduct(c - a, d - a);
            }
            if (!normal.Unitize())
            {
                return false;
            }
            var centroid = isQuad
                ? new Point3d((a.X + b.X + c.X + d.X) / 4.0,
                    (a.Y + b.Y + c.Y + d.Y) / 4.0,
                    (a.Z + b.Z + c.Z + d.Z) / 4.0)
                : new Point3d((a.X + b.X + c.X) / 3.0,
                    (a.Y + b.Y + c.Y) / 3.0,
                    (a.Z + b.Z + c.Z) / 3.0);
            var incident = centroid - eye;
            if (!incident.Unitize())
            {
                return false;
            }
            if (Vector3d.Multiply(normal, incident) > 0.0)
            {
                normal = -normal;
            }
            face = new SkySourceFace
            {
                IsQuad = isQuad,
                A = a,
                B = b,
                C = c,
                D = d,
                Normal = normal,
            };
            return true;
        }

        private static void AddSourceTriangle(SkyDiscRequest request, Point3d a,
            Point3d b, Point3d c, int faceId, double maxAngle, List<SkyLeaf> leaves)
        {
            var normal = Vector3d.CrossProduct(b - a, c - a);
            if (!normal.Unitize())
            {
                return;
            }
            var centroid = new Point3d((a.X + b.X + c.X) / 3.0,
                (a.Y + b.Y + c.Y) / 3.0, (a.Z + b.Z + c.Z) / 3.0);
            var incident = centroid - request.Eye;
            if (!incident.Unitize())
            {
                return;
            }
            var dot = Vector3d.Multiply(normal, incident);
            if (Math.Abs(dot) < 1.0e-5)
            {
                return; // grazing: no stable reflection direction
            }
            if (dot > 0.0)
            {
                normal = -normal; // open double-sided curtain wall
            }
            if (!SolarSkyGeometry.TryReflect(a, request.Eye, normal, out var ra)
                || !SolarSkyGeometry.TryReflect(b, request.Eye, normal, out var rb)
                || !SolarSkyGeometry.TryReflect(c, request.Eye, normal, out var rc))
            {
                return;
            }
            var span = SolarSkyGeometry.MaxAngle(ra, rb, rc);
            var highest = Math.Max(ra.Z, Math.Max(rb.Z, rc.Z));
            var belowHorizon = highest < -SolarSkyMath.SinHorizon
                && span < Math.PI / 2.0;
            SolarSkyGeometry.BuildLeaves(request.Eye, a, b, c, ra, rb, rc, normal,
                faceId, maxAngle, belowHorizon, leaves);
        }

        private static List<SkyFragment> ProcessLeaf(SkyLeaf leaf,
            SkyDiscRequest request, OcclusionMesh occlusion, double skyDistance)
        {
            var centroid = new Point3d(
                (leaf.A.Position.X + leaf.B.Position.X + leaf.C.Position.X) / 3.0,
                (leaf.A.Position.Y + leaf.B.Position.Y + leaf.C.Position.Y) / 3.0,
                (leaf.A.Position.Z + leaf.B.Position.Z + leaf.C.Position.Z) / 3.0);
            var toCentroid = centroid - request.Eye;
            var distance = toCentroid.Length;
            if (distance <= 2.0 * SolarSkyGeometry.Epsilon)
            {
                return null;
            }
            var eyeDirection = toCentroid / distance;
            var eyeOrigin = request.Eye
                + eyeDirection * SolarSkyGeometry.Epsilon;
            if (occlusion.AnyHit(eyeOrigin, eyeDirection, 0.0,
                distance - 2.0 * SolarSkyGeometry.Epsilon))
            {
                return null;
            }
            if (request.CheckSkyOcclusion && !leaf.BelowHorizon)
            {
                var reflected = leaf.A.Direction + leaf.B.Direction
                    + leaf.C.Direction;
                if (!reflected.Unitize())
                {
                    reflected = leaf.A.Direction;
                }
                var skyOrigin = centroid
                    + leaf.Normal * SolarSkyGeometry.Epsilon;
                if (occlusion.AnyHit(skyOrigin, reflected,
                    SolarSkyGeometry.Epsilon, skyDistance))
                {
                    return null;
                }
            }

            var polygon = new List<SkySyncVertex>(3)
            {
                leaf.A,
                leaf.B,
                leaf.C,
            };
            var horizon = new List<double>(3)
            {
                leaf.A.Direction.Z + SolarSkyMath.SinHorizon,
                leaf.B.Direction.Z + SolarSkyMath.SinHorizon,
                leaf.C.Direction.Z + SolarSkyMath.SinHorizon,
            };
            var above = SolarSkyGeometry.Clip(polygon, horizon, true);
            var below = SolarSkyGeometry.Clip(polygon, horizon, false);
            var fragments = new List<SkyFragment>(8);
            if (above.Count >= 3)
            {
                var high = new List<double>(above.Count);
                foreach (var vertex in above)
                {
                    high.Add(SolarSkyColor.MaxDeclinationDegrees
                        - request.Site.DeclinationRadians(vertex.Direction.X,
                            vertex.Direction.Y, vertex.Direction.Z)
                            * (180.0 / Math.PI));
                }
                var rest = SolarSkyGeometry.Clip(above, high, true);
                var north = SolarSkyGeometry.Clip(above, high, false);
                Emit(north, false, true, leaf, request, fragments);
                if (rest.Count >= 3)
                {
                    var low = new List<double>(rest.Count);
                    foreach (var vertex in rest)
                    {
                        low.Add(request.Site.DeclinationRadians(
                            vertex.Direction.X, vertex.Direction.Y,
                            vertex.Direction.Z) * (180.0 / Math.PI)
                            + SolarSkyColor.MaxDeclinationDegrees);
                    }
                    var band = SolarSkyGeometry.Clip(rest, low, true);
                    var south = SolarSkyGeometry.Clip(rest, low, false);
                    if (request.Deg45Only)
                    {
                        // CN window-glare geometry uses the elevation of the
                        // ray that actually enters the detector (hit -> eye),
                        // not the reflected sky direction. For a hit point p:
                        // elevation = atan2(p.z - eye.z, horizontal distance).
                        // The two scalar fields are linear in mesh position,
                        // so Clip interpolates position and sky direction with
                        // the same t and the boundary is independent of tilt
                        // and subdiv_deg_.
                        var lower = new List<double>(band.Count);
                        var upper = new List<double>(band.Count);
                        foreach (var vertex in band)
                        {
                            var point = vertex.Position;
                            var dx = point.X - request.Eye.X;
                            var dy = point.Y - request.Eye.Y;
                            var horizontal = Math.Sqrt(dx * dx + dy * dy);
                            lower.Add(point.Z - request.Eye.Z);
                            upper.Add(request.Eye.Z + horizontal - point.Z);
                        }
                        var above0 = SolarSkyGeometry.Clip(band, lower, true);
                        var below0 = SolarSkyGeometry.Clip(band, lower, false);
                        // Both pieces remain visible on the dome as grey:
                        // their reflected sky direction is above the horizon.
                        Emit(below0, false, true, leaf, request, fragments);
                        var cn45 = SolarSkyGeometry.Clip(above0, upper, true);
                        var above45 = SolarSkyGeometry.Clip(above0, upper, false);
                        Emit(cn45, true, true, leaf, request, fragments);
                        Emit(above45, false, true, leaf, request, fragments);
                    }
                    else
                    {
                        Emit(band, true, true, leaf, request, fragments);
                    }
                    Emit(south, false, true, leaf, request, fragments);
                }
            }
            Emit(below, false, false, leaf, request, fragments);
            return fragments;
        }

        private static void Emit(List<SkySyncVertex> polygon, bool inBand,
            bool aboveHorizon, SkyLeaf leaf, SkyDiscRequest request,
            List<SkyFragment> fragments)
        {
            if (polygon.Count < 3)
            {
                return;
            }
            for (var index = 1; index < polygon.Count - 1; index++)
            {
                var fragment = new SkyFragment
                {
                    A = polygon[0],
                    B = polygon[index],
                    C = polygon[index + 1],
                    Normal = leaf.Normal,
                    FaceId = leaf.FaceId,
                    InBand = inBand,
                    AboveHorizon = aboveHorizon,
                };
                if (inBand)
                {
                    fragment.ColorA = SkyColor(request.Site, fragment.A.Direction,
                        request.ColorScheme);
                    fragment.ColorB = SkyColor(request.Site, fragment.B.Direction,
                        request.ColorScheme);
                    fragment.ColorC = SkyColor(request.Site, fragment.C.Direction,
                        request.ColorScheme);
                }
                else
                {
                    fragment.ColorA = SolarSkyColor.OutOfBand;
                    fragment.ColorB = SolarSkyColor.OutOfBand;
                    fragment.ColorC = SolarSkyColor.OutOfBand;
                }
                fragments.Add(fragment);
            }
        }

        private static Color SkyColor(SolarSkySite site, Vector3d direction,
            int scheme)
        {
            site.ToSolarCoordinates(direction.X, direction.Y, direction.Z,
                out var declination, out _, out var clockHour);
            return SolarSkyColor.EvalColor(scheme, clockHour, declination);
        }

        private static SkyDiscOutput BuildOutput(SkyDiscRequest request,
            List<Mesh> meshes, List<SkyFragment> fragments, int sourceTriangles,
            int leafTriangles, int hiddenLeaves, int faceCount,
            double sceneDiagonal, Stopwatch watch)
        {
            var facadeOffset = Math.Max(1.0e-6, sceneDiagonal * 2.0e-4);

            var facade = new Mesh();
            var facadeDisplay = new Mesh();
            var riskFaces = new SortedSet<int>();
            var inBandFragments = 0;
            var skyGreyFragments = 0;
            var belowFragments = 0;
            var minClock = double.MaxValue;
            var maxClock = double.MinValue;
            var minDeclination = double.MaxValue;
            var maxDeclination = double.MinValue;

            foreach (var fragment in fragments)
            {
                if (fragment.InBand)
                {
                    inBandFragments++;
                    riskFaces.Add(fragment.FaceId);
                    Track(fragment.A.Direction, request.Site, ref minClock,
                        ref maxClock, ref minDeclination, ref maxDeclination);
                    Track(fragment.B.Direction, request.Site, ref minClock,
                        ref maxClock, ref minDeclination, ref maxDeclination);
                    Track(fragment.C.Direction, request.Site, ref minClock,
                        ref maxClock, ref minDeclination, ref maxDeclination);
                }
                else if (fragment.AboveHorizon)
                {
                    skyGreyFragments++;
                }
                else
                {
                    belowFragments++;
                }
                SolarSkyGeometry.AddTriangle(facade, fragment.A.Position,
                    fragment.B.Position, fragment.C.Position, fragment.ColorA,
                    fragment.ColorB, fragment.ColorC);
                // deg45 never removes visible reflections from the facade
                // preview: non-CN pieces stay grey, including both the
                // solar-band and out-of-band regions. The coloured/grey split
                // is only a classification; geometry is never discarded.
                var offset = fragment.Normal * facadeOffset;
                SolarSkyGeometry.AddTriangle(facadeDisplay,
                    fragment.A.Position + offset, fragment.B.Position + offset,
                    fragment.C.Position + offset, fragment.ColorA,
                    fragment.ColorB, fragment.ColorC);
            }
            facade.Normals.ComputeNormals();
            facadeDisplay.Normals.ComputeNormals();

            watch.Stop();
            var result = new SkyDiscResult
            {
                Site = request.Site,
                Eye = request.Eye,
                Projection = request.Projection,
                ColorScheme = request.ColorScheme,
                SceneDiagonal = sceneDiagonal,
                Fragments = fragments.ToArray(),
                Deg45Only = request.Deg45Only,
                RiskFaces = riskFaces.ToArray(),
                HasRisk = riskFaces.Count > 0,
                SourceFaces = faceCount,
                SourceTriangles = sourceTriangles,
                LeafTriangles = leafTriangles,
                HiddenLeaves = hiddenLeaves,
                InBandFragments = inBandFragments,
                SkyGreyFragments = skyGreyFragments,
                BelowFragments = belowFragments,
            };
            var output = new SkyDiscOutput
            {
                Result = result,
                FacadeMesh = facade,
                FacadeDisplayMesh = facadeDisplay,
                RiskFaces = riskFaces.ToArray(),
                HasRisk = riskFaces.Count > 0,
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} risk face(s) | {1:F1} ms", riskFaces.Count,
                    watch.Elapsed.TotalMilliseconds),
            };
            output.Report = BuildReport(request, output, meshes.Count,
                sourceTriangles, leafTriangles, hiddenLeaves, faceCount,
                inBandFragments, skyGreyFragments, belowFragments, minClock,
                maxClock, minDeclination, maxDeclination,
                watch.Elapsed.TotalMilliseconds);
            return output;
        }

        private static void Track(Vector3d direction, SolarSkySite site,
            ref double minClock, ref double maxClock, ref double minDeclination,
            ref double maxDeclination)
        {
            site.ToSolarCoordinates(direction.X, direction.Y, direction.Z,
                out var declination, out _, out var clockHour);
            minClock = Math.Min(minClock, clockHour);
            maxClock = Math.Max(maxClock, clockHour);
            minDeclination = Math.Min(minDeclination, declination);
            maxDeclination = Math.Max(maxDeclination, declination);
        }

        private static string BuildReport(SkyDiscRequest request,
            SkyDiscOutput output, int meshCount, int sourceTriangles,
            int leafTriangles, int hiddenLeaves, int faceCount,
            int inBandFragments, int skyGreyFragments, int belowFragments,
            double minClock, double maxClock, double minDeclination,
            double maxDeclination, double milliseconds)
        {
            var site = request.Site;
            var report = new StringBuilder();
            report.AppendLine("Flare Reflected Sky Probe 1.12.7");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Projection: {0} (projection_={1}); subdivision {2:G4} deg; " +
                "second-segment occlusion {3}",
                request.Projection == 0 ? "equidistant polar" : "stereographic",
                request.Projection, request.SubdivisionDegrees,
                request.CheckSkyOcclusion ? "on" : "off").AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Colour scheme: {0} (color_scheme_={1})",
                request.ColorScheme == 0
                    ? "A - Oklab 9-anchor bilinear"
                    : request.ColorScheme == 1
                        ? "B - Oklch cool-warm ramp"
                        : "C - Oklab opponent plane",
                request.ColorScheme).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "CN 0-45 deg filter (deg45): {0}; continuous-exposure duration " +
                "is not applied{1}",
                request.Deg45Only ? "on" : "off",
                request.Deg45Only
                    ? "; other reflections are neutral grey"
                    : "").AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Sample point: {0:F3}, {1:F3}, {2:F3}; location {3} | Lat {4:F2}, " +
                "Lon {5:F2}, UTC{6:+0.##;-0.##;0}",
                request.Eye.X, request.Eye.Y, request.Eye.Z, site.Year,
                site.LatitudeDegrees, site.LongitudeDegrees,
                site.TimezoneHours).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Meshes: {0}; source faces {1}; source triangles {2} -> leaf " +
                "triangles {3} (x{4:F2}); hidden leaves {5}",
                meshCount, faceCount, sourceTriangles, leafTriangles,
                sourceTriangles > 0
                    ? (double)leafTriangles / sourceTriangles
                    : 0.0, hiddenLeaves).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Fragments: {0} in-band; {1} above-horizon grey; {2} below-horizon " +
                "grey; risk faces {3} of {4}",
                inBandFragments, skyGreyFragments, belowFragments,
                output.RiskFaces.Length, faceCount).AppendLine();
            if (inBandFragments > 0)
            {
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Risk window: {0:F2}-{1:F2} h mean local standard time; " +
                    "declination {2:+0.00;-0.00} to {3:+0.00;-0.00} deg",
                    minClock, maxClock, minDeclination, maxDeclination).AppendLine();
            }
            else
            {
                report.AppendLine(
                    "Risk window: none (no fragment falls inside the solar band).");
            }
            report.AppendLine(
                "Viewers: connect visset to Flare Sky Disc Viewer / Flare Sky " +
                "Dome Viewer (display settings live on the viewers).");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Elapsed: {0:F1} ms", milliseconds);
            return report.ToString().TrimEnd();
        }
    }
}
