using System;
using System.Collections.Generic;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>One vertex carrying the paired facade position and sky direction.</summary>
    internal struct SkySyncVertex
    {
        internal Point3d Position;
        internal Vector3d Direction;

        internal SkySyncVertex(Point3d position, Vector3d direction)
        {
            Position = position;
            Direction = direction;
        }
    }

    /// <summary>A leaf sub-triangle after adaptive midpoint subdivision.</summary>
    internal struct SkyLeaf
    {
        internal SkySyncVertex A;
        internal SkySyncVertex B;
        internal SkySyncVertex C;
        internal Vector3d Normal;
        internal int FaceId;
        internal bool BelowHorizon;
    }

    /// <summary>
    /// One original mesh face, kept so the dome viewer can draw tracking rays
    /// from stable geometry instead of from the adaptive subdivision.
    /// `A..D` are the outer contour corners (D == C for a triangle).
    /// </summary>
    internal struct SkySourceFace
    {
        internal int FaceId;
        internal bool IsQuad;
        internal Point3d A;
        internal Point3d B;
        internal Point3d C;
        internal Point3d D;
        internal Vector3d Normal;
    }

    /// <summary>
    /// A clipped triangle ready for meshing. `InBand` fragments carry the
    /// Oklch colours; the rest are neutral grey. A fragment always keeps its
    /// position/direction pair, so the disc and facade copy the same colours.
    /// </summary>
    internal struct SkyFragment
    {
        internal SkySyncVertex A;
        internal SkySyncVertex B;
        internal SkySyncVertex C;
        internal Vector3d Normal;
        internal int FaceId;
        internal bool InBand;
        internal bool AboveHorizon;
        internal System.Drawing.Color ColorA;
        internal System.Drawing.Color ColorB;
        internal System.Drawing.Color ColorC;
    }

    /// <summary>
    /// SPEC 01 steps 1-2: reflection directions, adaptive midpoint subdivision,
    /// horizon / declination half-space clipping and disc projection.
    /// </summary>
    internal static class SolarSkyGeometry
    {
        internal const double Epsilon = 1.0e-3;
        /// <summary>
        /// Depth cap for high-accuracy subdivisions below 3 deg (1.9.5).
        /// The default 3 deg path keeps the historical cap of 5, so existing
        /// probes do not change cost; 0.5-2.9 deg may use up to 7 levels.
        /// </summary>
        internal const int MaxDepth = 7;
        internal const int LegacyDepth = 5;

        /// <summary>
        /// CN window-glare geometry: the elevation of the ray **entering the
        /// detector** (hit point -> eye) is in [0, 45] degrees. This is the
        /// signed observer->hit elevation used by the native S1 rule; it is
        /// not the elevation of the reflected sky direction.
        /// </summary>
        internal static bool IsCn45(Point3d point, Point3d eye)
        {
            var dx = point.X - eye.X;
            var dy = point.Y - eye.Y;
            var dz = point.Z - eye.Z;
            if (dz < 0.0)
            {
                return false;
            }
            var horizontal = Math.Sqrt(dx * dx + dy * dy);
            return dz <= horizontal;
        }

        internal static bool TryReflect(Point3d vertex, Point3d eye,
            Vector3d normal, out Vector3d direction)
        {
            direction = Vector3d.Zero;
            var incident = vertex - eye;
            if (!incident.Unitize())
            {
                return false;
            }
            var dot = Vector3d.Multiply(incident, normal);
            var reflected = incident - 2.0 * dot * normal;
            if (!reflected.Unitize())
            {
                return false;
            }
            direction = reflected;
            return true;
        }

        internal static double MaxAngle(Vector3d a, Vector3d b, Vector3d c)
        {
            var ab = Math.Acos(Math.Clamp(Vector3d.Multiply(a, b), -1.0, 1.0));
            var bc = Math.Acos(Math.Clamp(Vector3d.Multiply(b, c), -1.0, 1.0));
            var ca = Math.Acos(Math.Clamp(Vector3d.Multiply(c, a), -1.0, 1.0));
            return Math.Max(ab, Math.Max(bc, ca));
        }

        /// <summary>
        /// Split one reflected triangle until every edge angle is at most
        /// `maxAngle` (or the depth cap is hit). `belowHorizon` triangles skip
        /// the subdivision entirely: they can never reach the solar band.
        /// </summary>
        internal static void BuildLeaves(Point3d eye, Point3d a, Point3d b,
            Point3d c, Vector3d ra, Vector3d rb, Vector3d rc, Vector3d normal,
            int faceId, double maxAngle, bool belowHorizon,
            List<SkyLeaf> leaves)
        {
            if (belowHorizon)
            {
                leaves.Add(new SkyLeaf
                {
                    A = new SkySyncVertex(a, ra),
                    B = new SkySyncVertex(b, rb),
                    C = new SkySyncVertex(c, rc),
                    Normal = normal,
                    FaceId = faceId,
                    BelowHorizon = true,
                });
                return;
            }
            var depthCap = maxAngle < 3.0 * Math.PI / 180.0
                ? MaxDepth
                : LegacyDepth;
            var stack = new Stack<Node>();
            stack.Push(new Node
            {
                A = a,
                B = b,
                C = c,
                RA = ra,
                RB = rb,
                RC = rc,
                Depth = 0,
            });
            while (stack.Count > 0)
            {
                var node = stack.Pop();
                if (node.Depth >= depthCap
                    || MaxAngle(node.RA, node.RB, node.RC) <= maxAngle)
                {
                    leaves.Add(new SkyLeaf
                    {
                        A = new SkySyncVertex(node.A, node.RA),
                        B = new SkySyncVertex(node.B, node.RB),
                        C = new SkySyncVertex(node.C, node.RC),
                        Normal = normal,
                        FaceId = faceId,
                        BelowHorizon = false,
                    });
                    continue;
                }
                var m01 = Midpoint(node.A, node.B);
                var m12 = Midpoint(node.B, node.C);
                var m20 = Midpoint(node.C, node.A);
                if (!TryReflect(m01, eye, normal, out var r01)
                    || !TryReflect(m12, eye, normal, out var r12)
                    || !TryReflect(m20, eye, normal, out var r20))
                {
                    leaves.Add(new SkyLeaf
                    {
                        A = new SkySyncVertex(node.A, node.RA),
                        B = new SkySyncVertex(node.B, node.RB),
                        C = new SkySyncVertex(node.C, node.RC),
                        Normal = normal,
                        FaceId = faceId,
                        BelowHorizon = false,
                    });
                    continue;
                }
                var depth = node.Depth + 1;
                stack.Push(new Node { A = node.A, B = m01, C = m20, RA = node.RA, RB = r01, RC = r20, Depth = depth });
                stack.Push(new Node { A = m01, B = node.B, C = m12, RA = r01, RB = node.RB, RC = r12, Depth = depth });
                stack.Push(new Node { A = m20, B = m12, C = node.C, RA = r20, RB = r12, RC = node.RC, Depth = depth });
                stack.Push(new Node { A = m01, B = m12, C = m20, RA = r01, RB = r12, RC = r20, Depth = depth });
            }
        }

        private static Point3d Midpoint(Point3d a, Point3d b)
        {
            return new Point3d(0.5 * (a.X + b.X), 0.5 * (a.Y + b.Y),
                0.5 * (a.Z + b.Z));
        }

        /// <summary>
        /// Sutherland-Hodgman clip of a convex polygon against a scalar field.
        /// Keeps f >= 0 (or f <= 0) and interpolates both the 3D position and
        /// the sky direction with the same t, then renormalises the direction.
        /// </summary>
        internal static List<SkySyncVertex> Clip(List<SkySyncVertex> polygon,
            List<double> values, bool keepPositive)
        {
            var result = new List<SkySyncVertex>(4);
            var count = polygon.Count;
            for (var index = 0; index < count; index++)
            {
                var next = (index + 1) % count;
                var first = polygon[index];
                var second = polygon[next];
                var fFirst = values[index];
                var fSecond = values[next];
                var insideFirst = keepPositive ? fFirst >= 0.0 : fFirst <= 0.0;
                var insideSecond = keepPositive ? fSecond >= 0.0 : fSecond <= 0.0;
                if (insideFirst)
                {
                    result.Add(first);
                }
                if (insideFirst == insideSecond)
                {
                    continue;
                }
                var denominator = fFirst - fSecond;
                var t = Math.Abs(denominator) > 1.0e-15
                    ? Math.Clamp(fFirst / denominator, 0.0, 1.0)
                    : 0.0;
                var position = first.Position + t * (second.Position - first.Position);
                var direction = first.Direction + t * (second.Direction - first.Direction);
                if (!direction.Unitize())
                {
                    continue;
                }
                result.Add(new SkySyncVertex(position, direction));
            }
            return result;
        }

        /// <summary>Projected disc point for a unit direction.</summary>
        internal static Point3d Project(Vector3d direction, Plane plane,
            double radius, int projection, double lift)
        {
            SolarSkyMath.ProjectToDisc(direction.X, direction.Y, direction.Z,
                projection, out var ux, out var uy, out var rho);
            return plane.PointAt(radius * rho * ux, radius * rho * uy, lift);
        }

        /// <summary>
        /// Sample points on an original face contour. `density=1` is the outer
        /// contour corners only (always included); each step adds one
        /// subdivision per edge. This reads the stable source face, never the
        /// adaptive leaf mesh, so subdiv_deg_ cannot move the tracking rays.
        /// </summary>
        internal static IEnumerable<Point3d> FaceSamples(SkySourceFace face,
            int density)
        {
            var n = Math.Clamp(density, 1, 8);
            if (face.IsQuad)
            {
                for (var i = 0; i <= n; i++)
                {
                    var u = (double)i / n;
                    for (var j = 0; j <= n; j++)
                    {
                        var v = (double)j / n;
                        var w00 = (1.0 - u) * (1.0 - v);
                        var w10 = u * (1.0 - v);
                        var w11 = u * v;
                        var w01 = (1.0 - u) * v;
                        yield return new Point3d(
                            face.A.X * w00 + face.B.X * w10
                                + face.C.X * w11 + face.D.X * w01,
                            face.A.Y * w00 + face.B.Y * w10
                                + face.C.Y * w11 + face.D.Y * w01,
                            face.A.Z * w00 + face.B.Z * w10
                                + face.C.Z * w11 + face.D.Z * w01);
                    }
                }
                yield break;
            }
            for (var i = 0; i <= n; i++)
            {
                for (var j = 0; j <= n - i; j++)
                {
                    var k = n - i - j;
                    yield return new Point3d(
                        (face.A.X * i + face.B.X * j + face.C.X * k) / n,
                        (face.A.Y * i + face.B.Y * j + face.C.Y * k) / n,
                        (face.A.Z * i + face.B.Z * j + face.C.Z * k) / n);
                }
            }
        }

        /// <summary>Append one flat-coloured triangle to a mesh.</summary>
        internal static void AddTriangle(Mesh mesh, Point3d a, Point3d b, Point3d c,
            System.Drawing.Color colorA, System.Drawing.Color colorB,
            System.Drawing.Color colorC)
        {
            var index = mesh.Vertices.Count;
            mesh.Vertices.Add(a);
            mesh.Vertices.Add(b);
            mesh.Vertices.Add(c);
            mesh.VertexColors.Add(colorA);
            mesh.VertexColors.Add(colorB);
            mesh.VertexColors.Add(colorC);
            mesh.Faces.AddFace(index, index + 1, index + 2);
        }

        private struct Node
        {
            internal Point3d A;
            internal Point3d B;
            internal Point3d C;
            internal Vector3d RA;
            internal Vector3d RB;
            internal Vector3d RC;
            internal int Depth;
        }
    }
}
