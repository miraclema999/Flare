using System;
using System.Collections.Generic;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Double-sided triangle BVH for the two occlusion segments.
    ///
    /// Why not <c>Intersection.MeshRay</c>: a measured probe on a planar quad
    /// grid (the normal case for shading devices and single-surface facades)
    /// showed that MeshRay misses rays that cross a shared face edge
    /// (about 4% of a regular sample) and that
    /// <c>BoundingBox.Intersection(...).IsValid</c> rejects zero-thickness
    /// overlaps, which discards planar occluders entirely. This BVH returns a
    /// plain any-hit answer with the same distance window, is double-sided and
    /// handles flat meshes without special cases.
    /// </summary>
    internal sealed class OcclusionMesh
    {
        private const int LeafSize = 8;

        private readonly Point3d[] _corners;
        private readonly int[] _order;
        private readonly Node[] _nodes;
        private readonly BoundingBox _bounds;

        internal BoundingBox Bounds => _bounds;

        internal OcclusionMesh(IReadOnlyList<Mesh> meshes)
        {
            var corners = new List<Point3d>(4096);
            foreach (var mesh in meshes)
            {
                if (mesh == null)
                {
                    continue;
                }
                for (var faceIndex = 0; faceIndex < mesh.Faces.Count; faceIndex++)
                {
                    var face = mesh.Faces[faceIndex];
                    AddCorner(corners, mesh, face.A);
                    AddCorner(corners, mesh, face.B);
                    AddCorner(corners, mesh, face.C);
                    if (face.IsQuad)
                    {
                        AddCorner(corners, mesh, face.A);
                        AddCorner(corners, mesh, face.C);
                        AddCorner(corners, mesh, face.D);
                    }
                }
            }
            _corners = corners.ToArray();
            _order = new int[_corners.Length / 3];
            for (var index = 0; index < _order.Length; index++)
            {
                _order[index] = index;
            }
            _bounds = BoundingBox.Empty;
            foreach (var corner in _corners)
            {
                _bounds.Union(corner);
            }
            var nodes = new List<Node>(Math.Max(1, _order.Length * 2));
            if (_order.Length > 0)
            {
                Build(0, _order.Length, nodes);
            }
            _nodes = nodes.ToArray();
        }

        private static void AddCorner(List<Point3d> corners, Mesh mesh, int index)
        {
            var vertex = mesh.Vertices[index];
            corners.Add(new Point3d(vertex.X, vertex.Y, vertex.Z));
        }

        /// <summary>Any triangle hit with minDistance &lt; t &lt; maxDistance.</summary>
        internal bool AnyHit(Point3d origin, Vector3d direction, double minDistance,
            double maxDistance)
        {
            if (_nodes.Length == 0 || !(maxDistance > minDistance))
            {
                return false;
            }
            var stack = new int[128];
            var top = 0;
            stack[top++] = 0;
            while (top > 0)
            {
                var node = _nodes[stack[--top]];
                if (!RayHitsBox(origin, direction, node.Box, maxDistance))
                {
                    continue;
                }
                if (node.Count > 0)
                {
                    for (var offset = 0; offset < node.Count; offset++)
                    {
                        var triangle = _order[node.Start + offset];
                        var baseIndex = triangle * 3;
                        if (Intersects(origin, direction, _corners[baseIndex],
                                _corners[baseIndex + 1], _corners[baseIndex + 2],
                                out var distance)
                            && distance > minDistance && distance < maxDistance)
                        {
                            return true;
                        }
                    }
                }
                else
                {
                    stack[top++] = node.Left;
                    stack[top++] = node.Right;
                }
            }
            return false;
        }

        private int Build(int start, int count, List<Node> nodes)
        {
            var box = BoundingBox.Empty;
            for (var offset = 0; offset < count; offset++)
            {
                box.Union(TriangleBounds(_order[start + offset]));
            }
            var nodeIndex = nodes.Count;
            nodes.Add(default);
            if (count <= LeafSize)
            {
                nodes[nodeIndex] = new Node
                {
                    Box = box,
                    Start = start,
                    Count = count,
                };
                return nodeIndex;
            }
            var extent = box.Max - box.Min;
            var axis = extent.X >= extent.Y && extent.X >= extent.Z ? 0
                : extent.Y >= extent.Z ? 1 : 2;
            Array.Sort(_order, start, count, new AxisComparer(this, axis));
            var middle = count / 2;
            var left = Build(start, middle, nodes);
            var right = Build(start + middle, count - middle, nodes);
            nodes[nodeIndex] = new Node
            {
                Box = box,
                Count = 0,
                Left = left,
                Right = right,
            };
            return nodeIndex;
        }

        private BoundingBox TriangleBounds(int triangle)
        {
            var baseIndex = triangle * 3;
            var box = new BoundingBox(_corners[baseIndex], _corners[baseIndex]);
            box.Union(_corners[baseIndex + 1]);
            box.Union(_corners[baseIndex + 2]);
            return box;
        }

        private double Centroid(int triangle, int axis)
        {
            var baseIndex = triangle * 3;
            var a = _corners[baseIndex];
            var b = _corners[baseIndex + 1];
            var c = _corners[baseIndex + 2];
            var sum = axis == 0 ? a.X + b.X + c.X
                : axis == 1 ? a.Y + b.Y + c.Y : a.Z + b.Z + c.Z;
            return sum / 3.0;
        }

        private sealed class AxisComparer : IComparer<int>
        {
            private readonly OcclusionMesh _owner;
            private readonly int _axis;

            internal AxisComparer(OcclusionMesh owner, int axis)
            {
                _owner = owner;
                _axis = axis;
            }

            public int Compare(int first, int second)
            {
                var a = _owner.Centroid(first, _axis);
                var b = _owner.Centroid(second, _axis);
                return a < b ? -1 : a > b ? 1 : 0;
            }
        }

        /// <summary>Moller-Trumbore, both face orientations accepted.</summary>
        private static bool Intersects(Point3d origin, Vector3d direction,
            Point3d a, Point3d b, Point3d c, out double distance)
        {
            distance = 0.0;
            var edge1 = b - a;
            var edge2 = c - a;
            var p = Vector3d.CrossProduct(direction, edge2);
            var determinant = Vector3d.Multiply(edge1, p);
            if (Math.Abs(determinant) < 1.0e-12)
            {
                return false;
            }
            var inverse = 1.0 / determinant;
            var t = origin - a;
            var u = Vector3d.Multiply(t, p) * inverse;
            if (u < -1.0e-9 || u > 1.0 + 1.0e-9)
            {
                return false;
            }
            var q = Vector3d.CrossProduct(t, edge1);
            var v = Vector3d.Multiply(direction, q) * inverse;
            if (v < -1.0e-9 || u + v > 1.0 + 1.0e-9)
            {
                return false;
            }
            distance = Vector3d.Multiply(edge2, q) * inverse;
            return distance > 0.0;
        }

        private static bool RayHitsBox(Point3d origin, Vector3d direction,
            BoundingBox box, double maxDistance)
        {
            var minimum = 0.0;
            var maximum = maxDistance;
            if (!Slab(origin.X, direction.X, box.Min.X, box.Max.X, ref minimum,
                    ref maximum)
                || !Slab(origin.Y, direction.Y, box.Min.Y, box.Max.Y,
                    ref minimum, ref maximum)
                || !Slab(origin.Z, direction.Z, box.Min.Z, box.Max.Z,
                    ref minimum, ref maximum))
            {
                return false;
            }
            return minimum <= maximum;
        }

        private static bool Slab(double origin, double direction, double minimum,
            double maximum, ref double near, ref double far)
        {
            if (Math.Abs(direction) < 1.0e-15)
            {
                return origin >= minimum && origin <= maximum;
            }
            var inverse = 1.0 / direction;
            var first = (minimum - origin) * inverse;
            var second = (maximum - origin) * inverse;
            if (first > second)
            {
                var swap = first;
                first = second;
                second = swap;
            }
            if (first > near)
            {
                near = first;
            }
            if (second < far)
            {
                far = second;
            }
            return near <= far;
        }

        private struct Node
        {
            internal BoundingBox Box;
            internal int Start;
            internal int Count;
            internal int Left;
            internal int Right;
        }
    }
}
