using System;
using System.Collections.Generic;
using System.Linq;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>One connected coloured or grey filled region of a sky result.</summary>
    internal sealed class SkyRayRegion
    {
        internal SkyFragment[] Fragments = Array.Empty<SkyFragment>();
        internal bool Colored;
        internal Point3d[] Corners = Array.Empty<Point3d>();
        internal Point3d Centroid;
        internal Vector3d CentroidDirection;
    }

    /// <summary>
    /// Builds connected coloured/grey regions and samples them independently.
    /// A small patch inside a large source face must still get its own rays;
    /// sampling therefore starts from connected fragment regions, not from the
    /// source face as a whole.
    /// </summary>
    internal static class SolarSkyRayRegions
    {
        private const double VertexTolerance = 1.0e-6;

        internal static SkyRayRegion[] Build(SkyDiscResult result)
        {
            var fragments = result.Fragments;
            if (fragments.Length == 0)
            {
                return Array.Empty<SkyRayRegion>();
            }
            var vertexIndices = new int[fragments.Length * 3];
            var positions = new List<Point3d>();
            var keys = new Dictionary<VertexKey, int>();
            for (var index = 0; index < fragments.Length; index++)
            {
                for (var corner = 0; corner < 3; corner++)
                {
                    var vertex = Corner(fragments[index], corner);
                    var key = VertexKey.From(vertex.Position);
                    if (!keys.TryGetValue(key, out var vertexIndex))
                    {
                        vertexIndex = positions.Count;
                        keys.Add(key, vertexIndex);
                        positions.Add(vertex.Position);
                    }
                    vertexIndices[index * 3 + corner] = vertexIndex;
                }
            }

            var parents = Enumerable.Range(0, fragments.Length).ToArray();
            var edges = new Dictionary<EdgeKey, List<int>>();
            for (var index = 0; index < fragments.Length; index++)
            {
                for (var edge = 0; edge < 3; edge++)
                {
                    var key = new EdgeKey(vertexIndices[index * 3 + edge],
                        vertexIndices[index * 3 + (edge + 1) % 3]);
                    if (!edges.TryGetValue(key, out var list))
                    {
                        list = new List<int>();
                        edges.Add(key, list);
                    }
                    list.Add(index);
                }
            }
            foreach (var list in edges.Values)
            {
                for (var i = 0; i < list.Count; i++)
                {
                    for (var j = i + 1; j < list.Count; j++)
                    {
                        if (fragments[list[i]].InBand == fragments[list[j]].InBand)
                        {
                            Union(parents, list[i], list[j]);
                        }
                    }
                }
            }

            var groups = new Dictionary<int, List<int>>();
            for (var index = 0; index < fragments.Length; index++)
            {
                var root = Find(parents, index);
                if (!groups.TryGetValue(root, out var list))
                {
                    list = new List<int>();
                    groups.Add(root, list);
                }
                list.Add(index);
            }

            var regions = new List<SkyRayRegion>();
            foreach (var group in groups.Values)
            {
                var regionFragments = group.Select(index => fragments[index])
                    .ToArray();
                var region = new SkyRayRegion
                {
                    Fragments = regionFragments,
                    Colored = regionFragments[0].InBand,
                };
                region.Centroid = AreaCentroid(regionFragments,
                    out var centroidDirection);
                region.CentroidDirection = centroidDirection;
                region.Corners = BoundaryCorners(group, vertexIndices, positions);
                regions.Add(region);
            }
            return regions.ToArray();
        }

        internal static IEnumerable<Point3d> Samples(SkyRayRegion region,
            int density)
        {
            if (density <= 0)
            {
                if (region.Corners.Length > 0)
                {
                    foreach (var corner in region.Corners)
                    {
                        yield return corner;
                    }
                }
                else
                {
                    yield return region.Centroid;
                }
                yield break;
            }
            if (density == 1)
            {
                yield return region.Centroid;
                yield break;
            }
            var totalArea = 0.0;
            foreach (var fragment in region.Fragments)
            {
                totalArea += Area(fragment);
            }
            if (totalArea <= 1.0e-15)
            {
                yield return region.Centroid;
                yield break;
            }
            for (var sample = 0; sample < density; sample++)
            {
                var target = (sample + 0.5) / density * totalArea;
                var cumulative = 0.0;
                var selected = region.Fragments[region.Fragments.Length - 1];
                foreach (var fragment in region.Fragments)
                {
                    cumulative += Area(fragment);
                    if (target <= cumulative)
                    {
                        selected = fragment;
                        break;
                    }
                }
                var u = RadicalInverse(sample + 1, 2);
                var v = RadicalInverse(sample + 1, 3);
                if (u + v > 1.0)
                {
                    u = 1.0 - u;
                    v = 1.0 - v;
                }
                yield return Barycentric(selected, u, v);
            }
        }

        internal static Vector3d DirectionAt(SkyRayRegion region,
            Point3d point)
        {
            foreach (var fragment in region.Fragments)
            {
                if (TryBarycentric(fragment, point, out var u, out var v,
                        out var w))
                {
                    var direction = fragment.A.Direction * u
                        + fragment.B.Direction * v + fragment.C.Direction * w;
                    direction = Normalize(direction);
                    if (direction != Vector3d.Zero)
                    {
                        return direction;
                    }
                }
            }
            var centroidDirection = Normalize(region.CentroidDirection);
            if (centroidDirection != Vector3d.Zero)
            {
                return centroidDirection;
            }
            return Vector3d.Zero;
        }

        private static SkySyncVertex Corner(SkyFragment fragment, int corner)
        {
            return corner == 0 ? fragment.A : corner == 1 ? fragment.B : fragment.C;
        }

        private static Point3d Barycentric(SkyFragment fragment,
            double u, double v)
        {
            var w = 1.0 - u - v;
            return new Point3d(
                fragment.A.Position.X * w + fragment.B.Position.X * u
                    + fragment.C.Position.X * v,
                fragment.A.Position.Y * w + fragment.B.Position.Y * u
                    + fragment.C.Position.Y * v,
                fragment.A.Position.Z * w + fragment.B.Position.Z * u
                    + fragment.C.Position.Z * v);
        }

        private static bool TryBarycentric(SkyFragment fragment, Point3d point,
            out double u, out double v, out double w)
        {
            u = 0.0;
            v = 0.0;
            w = 0.0;
            var a = fragment.A.Position;
            var ab = fragment.B.Position - a;
            var ac = fragment.C.Position - a;
            var ap = point - a;
            var d00 = Dot(ab, ab);
            var d01 = Dot(ab, ac);
            var d11 = Dot(ac, ac);
            var d20 = Dot(ap, ab);
            var d21 = Dot(ap, ac);
            var denominator = d00 * d11 - d01 * d01;
            if (Math.Abs(denominator) < 1.0e-20)
            {
                return false;
            }
            v = (d11 * d20 - d01 * d21) / denominator;
            w = (d00 * d21 - d01 * d20) / denominator;
            u = 1.0 - v - w;
            const double tolerance = 1.0e-6;
            return u >= -tolerance && v >= -tolerance && w >= -tolerance
                && u <= 1.0 + tolerance && v <= 1.0 + tolerance
                && w <= 1.0 + tolerance;
        }

        private static Point3d AreaCentroid(SkyFragment[] fragments,
            out Vector3d direction)
        {
            var sum = 0.0;
            var x = 0.0;
            var y = 0.0;
            var z = 0.0;
            direction = Vector3d.Zero;
            foreach (var fragment in fragments)
            {
                var area = Area(fragment);
                if (area <= 0.0)
                {
                    continue;
                }
                sum += area;
                x += (fragment.A.Position.X + fragment.B.Position.X
                    + fragment.C.Position.X) * area / 3.0;
                y += (fragment.A.Position.Y + fragment.B.Position.Y
                    + fragment.C.Position.Y) * area / 3.0;
                z += (fragment.A.Position.Z + fragment.B.Position.Z
                    + fragment.C.Position.Z) * area / 3.0;
                direction += (fragment.A.Direction + fragment.B.Direction
                    + fragment.C.Direction) * area;
            }
            if (sum > 0.0)
            {
                direction = Normalize(direction);
                return new Point3d(x / sum, y / sum, z / sum);
            }
            var first = fragments[0];
            direction = first.A.Direction;
            return first.A.Position;
        }

        private static Point3d[] BoundaryCorners(List<int> group,
            int[] vertexIndices, List<Point3d> positions)
        {
            var edgeUse = new Dictionary<EdgeKey, int>();
            foreach (var index in group)
            {
                for (var edge = 0; edge < 3; edge++)
                {
                    var key = new EdgeKey(vertexIndices[index * 3 + edge],
                        vertexIndices[index * 3 + (edge + 1) % 3]);
                    edgeUse[key] = edgeUse.TryGetValue(key, out var count)
                        ? count + 1 : 1;
                }
            }
            var adjacency = new Dictionary<int, List<int>>();
            var boundaryEdges = new List<EdgeKey>();
            foreach (var pair in edgeUse)
            {
                if (pair.Value != 1)
                {
                    continue;
                }
                boundaryEdges.Add(pair.Key);
                AddAdjacent(adjacency, pair.Key.A, pair.Key.B);
                AddAdjacent(adjacency, pair.Key.B, pair.Key.A);
            }
            var unused = new HashSet<EdgeKey>(boundaryEdges);
            var corners = new List<Point3d>();
            foreach (var firstEdge in boundaryEdges)
            {
                if (!unused.Contains(firstEdge))
                {
                    continue;
                }
                var loop = new List<int>();
                var current = firstEdge.A;
                var previous = -1;
                var start = current;
                for (var guard = 0; guard <= boundaryEdges.Count + 1; guard++)
                {
                    loop.Add(current);
                    if (!adjacency.TryGetValue(current, out var nextVertices))
                    {
                        break;
                    }
                    var next = -1;
                    foreach (var candidate in nextVertices)
                    {
                        var key = new EdgeKey(current, candidate);
                        if (candidate != previous && unused.Contains(key))
                        {
                            next = candidate;
                            break;
                        }
                    }
                    if (next < 0)
                    {
                        break;
                    }
                    unused.Remove(new EdgeKey(current, next));
                    previous = current;
                    current = next;
                    if (current == start)
                    {
                        break;
                    }
                }
                if (loop.Count < 3)
                {
                    continue;
                }
                foreach (var vertex in SimplifyLoop(loop, positions))
                {
                    corners.Add(positions[vertex]);
                }
            }
            return corners.ToArray();
        }

        private static void AddAdjacent(Dictionary<int, List<int>> adjacency,
            int first, int second)
        {
            if (!adjacency.TryGetValue(first, out var list))
            {
                list = new List<int>();
                adjacency.Add(first, list);
            }
            if (!list.Contains(second))
            {
                list.Add(second);
            }
        }

        private static List<int> SimplifyLoop(List<int> loop,
            List<Point3d> positions)
        {
            if (loop.Count <= 3)
            {
                return loop;
            }
            // A tessellated boundary contains many collinear or staircase
            // points. Split the closed loop at its farthest pair and use a
            // scale-relative Ramer-Douglas-Peucker pass on each half, so
            // density 0 keeps the region's actual corners, not every sample
            // generated by the adaptive subdivision.
            var first = 0;
            var second = 0;
            var farthest = 0.0;
            for (var i = 0; i < loop.Count; i++)
            {
                var distance = positions[loop[0]].DistanceToSquared(positions[loop[i]]);
                if (distance > farthest)
                {
                    farthest = distance;
                    second = i;
                }
            }
            if (second <= 0)
            {
                return loop;
            }
            var tolerance = Math.Max(1.0e-5, Math.Sqrt(farthest) * 0.01);
            var keep = new HashSet<int>();
            var left = loop.GetRange(0, second + 1);
            var right = new List<int>();
            for (var i = second; i < loop.Count; i++)
            {
                right.Add(loop[i]);
            }
            right.Add(loop[0]);
            foreach (var index in Rdp(left, positions, tolerance)
                .Concat(Rdp(right, positions, tolerance)))
            {
                keep.Add(index);
            }
            var result = loop.Where(index => keep.Contains(index)).ToList();
            return result.Count >= 3 ? result : loop;
        }

        private static List<int> Rdp(List<int> chain, List<Point3d> positions,
            double tolerance)
        {
            if (chain.Count <= 2)
            {
                return chain;
            }
            var keep = new HashSet<int> { chain[0], chain[chain.Count - 1] };
            var pending = new Stack<(int Start, int End)>();
            pending.Push((0, chain.Count - 1));
            while (pending.Count > 0)
            {
                var (start, end) = pending.Pop();
                var a = positions[chain[start]];
                var b = positions[chain[end]];
                var line = b - a;
                var length = Length(line);
                var bestDistance = 0.0;
                var bestIndex = -1;
                for (var index = start + 1; index < end; index++)
                {
                    var point = positions[chain[index]];
                    double distance;
                    if (length > 1.0e-12)
                    {
                        distance = Length(Cross(point - a, line)) / length;
                    }
                    else
                    {
                        distance = point.DistanceTo(a);
                    }
                    if (distance > bestDistance)
                    {
                        bestDistance = distance;
                        bestIndex = index;
                    }
                }
                if (bestDistance > tolerance && bestIndex > start)
                {
                    keep.Add(chain[bestIndex]);
                    pending.Push((start, bestIndex));
                    pending.Push((bestIndex, end));
                }
            }
            return chain.Where(index => keep.Contains(index)).ToList();
        }

        private static int Find(int[] parents, int value)
        {
            while (parents[value] != value)
            {
                parents[value] = parents[parents[value]];
                value = parents[value];
            }
            return value;
        }

        private static void Union(int[] parents, int first, int second)
        {
            var a = Find(parents, first);
            var b = Find(parents, second);
            if (a != b)
            {
                parents[b] = a;
            }
        }

        private static double Area(SkyFragment fragment)
        {
            var first = fragment.B.Position - fragment.A.Position;
            var second = fragment.C.Position - fragment.A.Position;
            return Length(Cross(first, second)) * 0.5;
        }

        private static Vector3d Cross(Vector3d a, Vector3d b)
        {
            return new Vector3d(a.Y * b.Z - a.Z * b.Y,
                a.Z * b.X - a.X * b.Z, a.X * b.Y - a.Y * b.X);
        }

        private static Vector3d Normalize(Vector3d value)
        {
            var length = Math.Sqrt(Dot(value, value));
            if (length <= 1.0e-15 || double.IsNaN(length))
            {
                return Vector3d.Zero;
            }
            return new Vector3d(value.X / length, value.Y / length,
                value.Z / length);
        }

        private static double Length(Vector3d value)
        {
            return Math.Sqrt(Dot(value, value));
        }

        private static double RadicalInverse(int value, int radix)
        {
            var result = 0.0;
            var fraction = 1.0 / radix;
            var n = value;
            while (n > 0)
            {
                result += (n % radix) * fraction;
                n /= radix;
                fraction /= radix;
            }
            return result;
        }

        private static double Dot(Vector3d a, Vector3d b)
        {
            return a.X * b.X + a.Y * b.Y + a.Z * b.Z;
        }

        private readonly struct VertexKey : IEquatable<VertexKey>
        {
            private readonly long _x;
            private readonly long _y;
            private readonly long _z;

            private VertexKey(long x, long y, long z)
            {
                _x = x;
                _y = y;
                _z = z;
            }

            internal static VertexKey From(Point3d point)
            {
                return new VertexKey(
                    (long)Math.Round(point.X / VertexTolerance),
                    (long)Math.Round(point.Y / VertexTolerance),
                    (long)Math.Round(point.Z / VertexTolerance));
            }

            public bool Equals(VertexKey other) => _x == other._x
                && _y == other._y && _z == other._z;

            public override bool Equals(object obj) => obj is VertexKey other
                && Equals(other);

            public override int GetHashCode() => HashCode.Combine(_x, _y, _z);
        }

        private readonly struct EdgeKey : IEquatable<EdgeKey>
        {
            internal readonly int A;
            internal readonly int B;

            internal EdgeKey(int first, int second)
            {
                if (first < second)
                {
                    A = first;
                    B = second;
                }
                else
                {
                    A = second;
                    B = first;
                }
            }

            public bool Equals(EdgeKey other) => A == other.A && B == other.B;

            public override bool Equals(object obj) => obj is EdgeKey other
                && Equals(other);

            public override int GetHashCode() => HashCode.Combine(A, B);
        }
    }
}
