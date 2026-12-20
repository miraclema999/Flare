using System;
using System.Collections.Generic;
using System.Linq;
using Rhino.Geometry;

namespace FlareSolver
{
    internal sealed class MaterialDefinition
    {
        internal string Tag = string.Empty;
        internal uint Model;
        internal double Value;
        internal double RoughnessX;
        internal double RoughnessY;
        internal double AnisoAngleDeg;
        internal double DiffuseRho;

        internal bool IsRough =>
            Model == FlareMaterialModel.Ggx || Model == FlareMaterialModel.GgxAniso;

        /// <summary>Mirrors flare.solver_component._parse_material.</summary>
        internal static MaterialDefinition Parse(string definition, int index)
        {
            var parts = (definition ?? string.Empty).Split('|');
            for (var position = 0; position < parts.Length; position++)
            {
                parts[position] = parts[position].Trim();
            }
            // tag|model|... or model|...; the model token decides the arity.
            var known = new[]
            {
                "constant", "fresnel_single", "fresnel_plate", "fresnel_schlick",
                "ggx", "ggx_aniso",
            };
            var offset = Array.IndexOf(known, parts.Length > 0 ? parts[0] : string.Empty) >= 0 ? 0 : 1;
            if (parts.Length <= offset)
            {
                throw new ArgumentException("Empty material definition");
            }
            var tag = offset == 1
                ? parts[0]
                : string.Format("material_{0}", index);
            var model = parts[offset];
            var parameters = new List<string>();
            for (var slot = offset + 1; slot < parts.Length; slot++)
            {
                parameters.Add(parts[slot]);
            }
            double Number(string text, string what)
            {
                if (!double.TryParse(text, System.Globalization.NumberStyles.Float,
                        System.Globalization.CultureInfo.InvariantCulture, out var parsed))
                {
                    throw new ArgumentException(what + " is not a number: " + text);
                }
                return parsed;
            }
            var parsed = new MaterialDefinition { Tag = tag };
            switch (model)
            {
                case "constant":
                    parsed.Model = FlareMaterialModel.Constant;
                    parsed.Value = Number(parameters[0], "reflectance");
                    break;
                case "fresnel_single":
                    parsed.Model = FlareMaterialModel.FresnelSingle;
                    parsed.Value = Number(parameters[0], "index of refraction");
                    break;
                case "fresnel_plate":
                    parsed.Model = FlareMaterialModel.FresnelPlate;
                    parsed.Value = Number(parameters[0], "index of refraction");
                    break;
                case "fresnel_schlick":
                    // 1.7.2: normal-incidence reflectance of a coated glass.
                    parsed.Model = FlareMaterialModel.FresnelSchlick;
                    parsed.Value = Number(parameters[0], "F0");
                    if (!(parsed.Value >= 0.0 && parsed.Value <= 1.0))
                    {
                        throw new ArgumentException(
                            "fresnel_schlick F0 must be within 0-1");
                    }
                    break;
                case "ggx":
                    // ggx|F0|alpha[|rho_d]
                    if (parameters.Count < 2 || parameters.Count > 3)
                    {
                        throw new ArgumentException(
                            "ggx materials use ggx|F0|alpha[|rho_d]");
                    }
                    parsed.Model = FlareMaterialModel.Ggx;
                    parsed.Value = Number(parameters[0], "F0");
                    parsed.RoughnessX = Number(parameters[1], "alpha");
                    parsed.RoughnessY = parsed.RoughnessX;
                    parsed.DiffuseRho = parameters.Count == 3
                        ? Number(parameters[2], "rho_d")
                        : 0.0;
                    break;
                case "ggx_aniso":
                    // ggx_aniso|F0|ax|ay|angle_deg[|rho_d]
                    if (parameters.Count < 4 || parameters.Count > 5)
                    {
                        throw new ArgumentException(
                            "ggx_aniso materials use ggx_aniso|F0|ax|ay|angle_deg[|rho_d]");
                    }
                    parsed.Model = FlareMaterialModel.GgxAniso;
                    parsed.Value = Number(parameters[0], "F0");
                    parsed.RoughnessX = Number(parameters[1], "ax");
                    parsed.RoughnessY = Number(parameters[2], "ay");
                    parsed.AnisoAngleDeg = Number(parameters[3], "angle_deg");
                    parsed.DiffuseRho = parameters.Count == 5
                        ? Number(parameters[4], "rho_d")
                        : 0.0;
                    break;
                default:
                    throw new ArgumentException("Unknown material model: " + model);
            }
            if (parsed.IsRough)
            {
                if (!(parsed.Value >= 0.0 && parsed.Value <= 1.0))
                {
                    throw new ArgumentException("ggx F0 must be within 0-1");
                }
                foreach (var roughness in new[] { parsed.RoughnessX, parsed.RoughnessY })
                {
                    if (!(roughness >= 0.005 && roughness <= 1.0))
                    {
                        throw new ArgumentException(
                            "ggx roughness must be within 0.005-1.0");
                    }
                }
                if (!(parsed.DiffuseRho >= 0.0 && parsed.DiffuseRho <= 1.0))
                {
                    throw new ArgumentException("ggx rho_d must be within 0-1");
                }
                if (parsed.Value + parsed.DiffuseRho > 1.0 + 1.0e-12)
                {
                    throw new ArgumentException(
                        "ggx requires F0 + rho_d <= 1 (energy conservation)");
                }
            }
            return parsed;
        }
    }

    internal sealed class SkippedFace
    {
        internal int MeshIndex;
        internal int FaceIndex;
        internal bool Occluder;
    }

    internal sealed class PackedScene
    {
        internal float[] Vertices = Array.Empty<float>();
        internal uint[] Triangles = Array.Empty<uint>();
        internal uint[] TriangleMaterials = Array.Empty<uint>();
        internal uint[] SourceFaces = Array.Empty<uint>();
        internal uint[] MeshRanges = Array.Empty<uint>();
        internal uint[] FaceOffsets = Array.Empty<uint>();
        internal FlareMaterialV3[] Materials = Array.Empty<FlareMaterialV3>();
        internal float Tolerance;
        internal float Epsilon;
        internal int SourceFaceCount;
        /// <summary>1.8.0: degenerate triangles skipped instead of failing.</summary>
        internal List<SkippedFace> SkippedFaces = new List<SkippedFace>();
        internal int TriangleCount => Triangles.Length / 3;

        /// <summary>Resident bytes of the packed arrays (scene keep-alive cost).</summary>
        internal long Bytes =>
            (long)Vertices.Length * 4
            + (long)Triangles.Length * 4
            + (long)TriangleMaterials.Length * 4
            + (long)SourceFaces.Length * 4
            + (long)MeshRanges.Length * 4
            + (long)FaceOffsets.Length * 4
            + (long)Materials.Length * 48;
    }

    /// <summary>
    /// Rhino meshes to the flat SceneData the C ABI commits. This is a
    /// line-by-line port of flare/core.py Scene: quads split on the shorter
    /// diagonal compared in double precision (ties keep A-C), every triangle
    /// gets its own three vertices in face order, and the per-triangle
    /// (mesh, face) mapping is kept for reporting.
    ///
    /// Occluder meshes are appended after the reflectors and get one dedicated
    /// material with reflectance 0: any path that touches them dies at the
    /// throughput cutoff, so they block the detector->mirror and the
    /// mirror->sun segments without being reflectors themselves. The kernel is
    /// unchanged (ABI 1); the cost is that occluder triangles still take part
    /// in coarse sampling / plane groups.
    /// </summary>
    internal static class ScenePacker
    {
        internal static PackedScene Pack(
            IList<Mesh> meshes,
            IList<MaterialDefinition> materials,
            IList<int[]> faceMaterials,
            double tolerance,
            IList<Mesh> occluders = null,
            int occluderMaterial = -1)
        {
            if (meshes == null || meshes.Count == 0)
            {
                throw new ArgumentException("At least one mesh is required");
            }
            if (materials == null || materials.Count == 0)
            {
                throw new ArgumentException(
                    "At least one material is required when meshes exist");
            }
            if (!(tolerance > 0.0) || !double.IsFinite(tolerance))
            {
                throw new ArgumentException("tolerance must be positive");
            }
            var epsilon = Math.Max(2.0 * tolerance, 1.0e-9);
            var reflectorCount = meshes.Count;
            var occluderCount = occluders?.Count ?? 0;
            if (occluderCount > 0 && (occluderMaterial < 0
                    || occluderMaterial >= materials.Count))
            {
                throw new ArgumentException(
                    "occluderMaterial must index the appended 0-reflectance material");
            }
            var all = new List<Mesh>(reflectorCount + occluderCount);
            all.AddRange(meshes);
            if (occluderCount > 0)
            {
                foreach (var occluder in occluders)
                {
                    all.Add(occluder
                        ?? throw new ArgumentException("occluders contains null"));
                }
            }
            var faceCounts = new int[all.Count];
            var faceOffsets = new uint[all.Count];
            uint faceOffset = 0;
            for (var meshIndex = 0; meshIndex < all.Count; meshIndex++)
            {
                var mesh = all[meshIndex];
                faceCounts[meshIndex] = mesh.Faces.Count;
                if (mesh.Faces.Count == 0)
                {
                    throw new ArgumentException(
                        string.Format("mesh {0} has no faces", meshIndex));
                }
                faceOffsets[meshIndex] = faceOffset;
                faceOffset += (uint)mesh.Faces.Count;
            }
            var totalFaces = (int)faceOffset;
            // The user's face-material map only covers the reflector meshes.
            var materialMap = ExpandFaceMaterials(faceMaterials,
                faceCounts.Take(reflectorCount).ToArray(),
                faceCounts.Take(reflectorCount).Sum(), materials.Count);

            var vertices = new List<float>(totalFaces * 6);
            var triangles = new List<uint>(totalFaces * 6);
            var triangleMaterials = new List<uint>(totalFaces * 2);
            var sourceFaces = new List<uint>(totalFaces * 4);
            var meshRanges = new uint[all.Count * 2];
            var skippedFaces = new List<SkippedFace>();
            var skippedKeys = new HashSet<(int Mesh, int Face)>();

            void AddTriangle(Point3f first, Point3f second, Point3f third,
                uint materialIndex, int meshIndex, int faceIndex)
            {
                var e1x = second.X - first.X;
                var e1y = second.Y - first.Y;
                var e1z = second.Z - first.Z;
                var e2x = third.X - first.X;
                var e2y = third.Y - first.Y;
                var e2z = third.Z - first.Z;
                var crossX = (double)e1y * e2z - (double)e1z * e2y;
                var crossY = (double)e1z * e2x - (double)e1x * e2z;
                var crossZ = (double)e1x * e2y - (double)e1y * e2x;
                var squareLength = crossX * crossX + crossY * crossY + crossZ * crossZ;
                var limit = Math.Max(tolerance * tolerance, 1.0e-24);
                if (squareLength <= limit * limit)
                {
                    // 1.8.0: a sliver must not fail the whole city-scale solve.
                    if (skippedKeys.Add((meshIndex, faceIndex)))
                    {
                        skippedFaces.Add(new SkippedFace
                        {
                            MeshIndex = meshIndex,
                            FaceIndex = faceIndex,
                            Occluder = meshIndex >= reflectorCount,
                        });
                    }
                    return;
                }
                var baseIndex = (uint)(vertices.Count / 3);
                vertices.Add(first.X);
                vertices.Add(first.Y);
                vertices.Add(first.Z);
                vertices.Add(second.X);
                vertices.Add(second.Y);
                vertices.Add(second.Z);
                vertices.Add(third.X);
                vertices.Add(third.Y);
                vertices.Add(third.Z);
                triangles.Add(baseIndex);
                triangles.Add(baseIndex + 1);
                triangles.Add(baseIndex + 2);
                triangleMaterials.Add(materialIndex);
                sourceFaces.Add((uint)meshIndex);
                sourceFaces.Add((uint)faceIndex);
            }

            for (var meshIndex = 0; meshIndex < all.Count; meshIndex++)
            {
                var mesh = all[meshIndex];
                var firstTriangle = (uint)(triangles.Count / 3);
                for (var faceIndex = 0; faceIndex < mesh.Faces.Count; faceIndex++)
                {
                    var face = mesh.Faces[faceIndex];
                    var materialIndex = meshIndex < reflectorCount
                        ? (uint)materialMap[meshIndex][faceIndex]
                        : (uint)occluderMaterial;
                    var a = mesh.Vertices[face.A];
                    var b = mesh.Vertices[face.B];
                    var c = mesh.Vertices[face.C];
                    if (!face.IsQuad)
                    {
                        AddTriangle(a, b, c, materialIndex, meshIndex, faceIndex);
                        continue;
                    }
                    var d = mesh.Vertices[face.D];
                    // Double precision on the Point3f components: Rhino's own
                    // Point3f distance rounds the diagonals together near
                    // 1e-7 relative and would pick B-D where Python keeps A-C.
                    if (DistanceSquared(d, b) < DistanceSquared(c, a))
                    {
                        AddTriangle(a, b, d, materialIndex, meshIndex, faceIndex);
                        AddTriangle(b, c, d, materialIndex, meshIndex, faceIndex);
                    }
                    else
                    {
                        AddTriangle(a, b, c, materialIndex, meshIndex, faceIndex);
                        AddTriangle(a, c, d, materialIndex, meshIndex, faceIndex);
                    }
                }
                meshRanges[meshIndex * 2] = firstTriangle;
                meshRanges[meshIndex * 2 + 1] = (uint)(triangles.Count / 3) - firstTriangle;
            }

            var packedMaterials = new FlareMaterialV3[materials.Count];
            for (var index = 0; index < materials.Count; index++)
            {
                var definition = materials[index];
                packedMaterials[index] = new FlareMaterialV3
                {
                    Model = definition.Model,
                    Value = definition.Value,
                    RoughnessX = definition.RoughnessX,
                    RoughnessY = definition.RoughnessY,
                    AnisoAngleDeg = definition.AnisoAngleDeg,
                    DiffuseRho = definition.DiffuseRho,
                };
            }
            return new PackedScene
            {
                Vertices = vertices.ToArray(),
                Triangles = triangles.ToArray(),
                TriangleMaterials = triangleMaterials.ToArray(),
                SourceFaces = sourceFaces.ToArray(),
                MeshRanges = meshRanges,
                FaceOffsets = faceOffsets,
                Materials = packedMaterials,
                Tolerance = (float)tolerance,
                Epsilon = (float)epsilon,
                SourceFaceCount = totalFaces,
                SkippedFaces = skippedFaces,
            };
        }

        private static double DistanceSquared(Point3f first, Point3f second)
        {
            var dx = (double)first.X - second.X;
            var dy = (double)first.Y - second.Y;
            var dz = (double)first.Z - second.Z;
            return dx * dx + dy * dy + dz * dz;
        }

        /// <summary>
        /// Mirrors Scene._expand_face_materials: one shared value, one value per
        /// mesh, one value per face, or one branch per mesh.
        /// </summary>
        internal static int[][] ExpandFaceMaterials(IList<int[]> branches, int[] faceCounts,
            int totalFaces, int materialCount)
        {
            var meshCount = faceCounts.Length;
            var result = new int[meshCount][];
            for (var index = 0; index < meshCount; index++)
            {
                result[index] = new int[faceCounts[index]];
            }
            if (branches == null || branches.Count == 0)
            {
                return result;
            }
            if (branches.Count > 1)
            {
                if (branches.Count != meshCount)
                {
                    throw new ArgumentException(
                        "Nested face materials need one branch per mesh");
                }
                for (var meshIndex = 0; meshIndex < meshCount; meshIndex++)
                {
                    var values = branches[meshIndex];
                    if (values.Length != 1 && values.Length != faceCounts[meshIndex])
                    {
                        throw new ArgumentException(string.Format(
                            "Material branch {0} has {1} values; expected 1 or {2}",
                            meshIndex, values.Length, faceCounts[meshIndex]));
                    }
                    for (var face = 0; face < faceCounts[meshIndex]; face++)
                    {
                        result[meshIndex][face] =
                            values.Length == 1 ? values[0] : values[face];
                    }
                }
            }
            else
            {
                var values = branches[0];
                int[] flat;
                if (values.Length == 1)
                {
                    flat = new int[totalFaces];
                    for (var index = 0; index < totalFaces; index++)
                    {
                        flat[index] = values[0];
                    }
                }
                else if (values.Length == totalFaces)
                {
                    flat = values;
                }
                else if (values.Length == meshCount)
                {
                    flat = new int[totalFaces];
                    var offset = 0;
                    for (var meshIndex = 0; meshIndex < meshCount; meshIndex++)
                    {
                        for (var face = 0; face < faceCounts[meshIndex]; face++)
                        {
                            flat[offset++] = values[meshIndex];
                        }
                    }
                }
                else
                {
                    throw new ArgumentException(string.Format(
                        "Face materials need 1, {0} (per mesh), or {1} (per face) values",
                        meshCount, totalFaces));
                }
                var cursor = 0;
                for (var meshIndex = 0; meshIndex < meshCount; meshIndex++)
                {
                    for (var face = 0; face < faceCounts[meshIndex]; face++)
                    {
                        result[meshIndex][face] = flat[cursor++];
                    }
                }
            }
            for (var meshIndex = 0; meshIndex < meshCount; meshIndex++)
            {
                for (var face = 0; face < faceCounts[meshIndex]; face++)
                {
                    var value = result[meshIndex][face];
                    if (value < 0 || value >= materialCount)
                    {
                        throw new ArgumentException(
                            "Material index out of range: " + value);
                    }
                }
            }
            return result;
        }
    }
}
