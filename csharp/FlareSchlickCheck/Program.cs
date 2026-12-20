using System;
using System.Runtime.InteropServices;
using FlareSolver;
using Rhino.Geometry;

/// <summary>
/// G172-03: parses the 1.7.2 material strings with the production
/// ScenePacker, then solves one horizontal pane twice (constant 0.16 vs
/// fresnel_schlick 0.16) with the detector aimed at the mirror image of a
/// low-altitude sun sample. The Schlick event must be ~R(theta)/0.16 brighter.
///
/// Usage: FlareSchlickCheck.exe [path\to\flare_ffi.dll]
/// </summary>
internal static unsafe class Program
{
    private static string _dll = string.Empty;

    private static int Main(string[] args)
    {
        _dll = args.Length > 0
            ? args[0]
            : @"D:\Flare\dist\flare_ffi.dll";
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly,
            (name, assembly, path) => NativeLibrary.Load(_dll));
        FlareNative.EnsureAbi();
        Console.WriteLine("native: " + FlareNative.Version());

        var constant = MaterialDefinition.Parse("constant|0.16", 0);
        Check(constant.Model == FlareMaterialModel.Constant, "constant model");
        var tagged = MaterialDefinition.Parse("lowe_16|fresnel_schlick|0.16", 1);
        Check(tagged.Model == FlareMaterialModel.FresnelSchlick, "tagged model");
        Check(tagged.Tag == "lowe_16", "tagged tag");
        Check(Math.Abs(tagged.Value - 0.16) < 1.0e-12, "tagged value");
        var plain = MaterialDefinition.Parse("fresnel_schlick|0.16", 2);
        Check(plain.Model == FlareMaterialModel.FresnelSchlick, "plain model");
        Check(plain.Tag == "material_2", "plain tag");
        Check(Math.Abs(plain.Value - 0.16) < 1.0e-12, "plain value");
        var legacy = MaterialDefinition.Parse("fresnel_plate|1.52", 3);
        Check(legacy.Model == FlareMaterialModel.FresnelPlate, "legacy model");
        var rejected = false;
        try
        {
            MaterialDefinition.Parse("fresnel_schlick|1.2", 4);
        }
        catch (ArgumentException)
        {
            rejected = true;
        }
        Check(rejected, "fresnel_schlick F0 = 1.2 must be rejected");
        Console.WriteLine("parse: lowe_16|fresnel_schlick|0.16 -> model 5, F0 0.16; "
            + "fresnel_schlick|0.16 -> material_2; F0 1.2 rejected");

        using var catalog = FlareCatalogHandle.Create(
            2026, 32.0, 113.0, 8.0,
            new uint[] { 12 }, new uint[] { 21 },
            new uint[] { 9, 10, 11, 12, 13, 14, 15 },
            0.0, 60.0);
        uint count;
        FlareNative.Check(FlareNative.flare_catalog_count(
            catalog.DangerousGetHandle(), out count));
        var table = CatalogTable.Read(catalog.DangerousGetHandle(), (int)count);
        Console.WriteLine("catalog samples: " + table.Count);

        // Rhino/Flare are Z-up: direction.Z = sin(altitude) and the returned
        // vector points from the surface toward the sun.
        var chosen = -1;
        var best = double.MaxValue;
        for (var index = 0; index < table.Count; index++)
        {
            var direction = table.Direction(index);
            var altitude = Math.Asin(Math.Clamp(direction.Z, -1.0, 1.0))
                * 180.0 / Math.PI;
            if (!(altitude > 5.0))
            {
                continue;
            }
            var distance = Math.Abs(altitude - 15.0);
            if (distance < best)
            {
                best = distance;
                chosen = index;
            }
        }
        Check(chosen >= 0, "no daytime catalog sample");
        var sun = table.Direction(chosen);
        var altitudeDegrees = Math.Asin(Math.Clamp(sun.Z, -1.0, 1.0))
            * 180.0 / Math.PI;
        var incidenceDegrees = 90.0 - altitudeDegrees;
        var cosine = Math.Sin(altitudeDegrees * Math.PI / 180.0);
        var expectedRatio = (0.16 + 0.84 * Math.Pow(1.0 - cosine, 5.0)) / 0.16;
        Console.WriteLine(string.Format(
            "sample {0}: {1}, altitude {2:F3} deg, incidence {3:F3} deg, "
            + "expected Schlick / constant = {4:F4}",
            chosen, table.IsoTime(chosen), altitudeDegrees, incidenceDegrees,
            expectedRatio));

        // Detector 1 m above a horizontal pane; its ray is the mirror image
        // of the sun direction, so the single reflection returns to the sun.
        var view = new Vector3d(sun.X, sun.Y, -sun.Z);
        var detector = new FlareDetector
        {
            PositionX = 0.0,
            PositionY = 0.0,
            PositionZ = 1.0,
            AxisX = view.X,
            AxisY = view.Y,
            AxisZ = view.Z,
            EyeX = view.X,
            EyeY = view.Y,
            EyeZ = view.Z,
            DetectorId = 0,
            TargetType = 0,
        };

        var constantResult = Solve(0, 0.16, catalog, detector);
        var schlickResult = Solve(5, 0.16, catalog, detector);
        Console.WriteLine(string.Format(
            "constant 0.16: events {0}", constantResult.Events));
        Console.WriteLine(string.Format(
            "schlick  0.16: events {0}", schlickResult.Events));
        for (var index = 0; index < (int)constantResult.Rows.Length; index++)
        {
            var constantRow = constantResult.Rows[index];
            var schlickRow = schlickResult.Rows[index];
            if (constantRow.MaxB > 0.0f || schlickRow.MaxB > 0.0f)
            {
                Console.WriteLine(string.Format(
                    "  sample {0} ({1}): constant {2:F6}, schlick {3:F6}, ratio {4:F4}",
                    index, table.IsoTime(index), constantRow.MaxB, schlickRow.MaxB,
                    schlickRow.MaxB / constantRow.MaxB));
            }
        }

        Check(constantResult.Events > 0, "constant solve produced no event");
        Check(schlickResult.Events > 0, "schlick solve produced no event");
        var constantGrazing = constantResult.Rows[chosen].MaxB;
        var schlickGrazing = schlickResult.Rows[chosen].MaxB;
        Check(constantGrazing > 0.0f && schlickGrazing > 0.0f,
            "the chosen grazing sample must emit an event");
        var ratio = schlickGrazing / constantGrazing;
        Check(ratio > 1.5, "schlick must be significantly brighter at grazing");
        Check(Math.Abs(ratio - expectedRatio) / expectedRatio < 0.02,
            "measured ratio must match R(theta)/0.16 within 2%");
        Console.WriteLine("schlick check: PASS");
        return 0;
    }

    private static (ulong Events, FlareMinuteRow[] Rows) Solve(
        uint model, double value, FlareCatalogHandle catalog, FlareDetector detector)
    {
        var vertices = new float[]
        {
            -2000, -2000, 0,
            2000, -2000, 0,
            2000, 2000, 0,
            -2000, 2000, 0,
        };
        var triangles = new uint[] { 0, 1, 2, 0, 2, 3 };
        var packed = new PackedScene
        {
            Vertices = vertices,
            Triangles = triangles,
            TriangleMaterials = new uint[] { 0, 0 },
            SourceFaces = new uint[] { 0, 0, 0, 0 },
            MeshRanges = new uint[] { 0, 2 },
            FaceOffsets = new uint[] { 0 },
            Materials = new[]
            {
                new FlareMaterialV3 { Model = model, Value = value },
            },
            Tolerance = 1.0e-6f,
            Epsilon = 2.0e-6f,
            SourceFaceCount = 1,
        };
        using var scene = FlareSceneHandle.Create(packed);
        var parameters = new FlareSolveParams
        {
            SolarDiskDegrees = 0.266,
            TimeStepMinutes = 60.0,
            MaxDistance = 0.0,
            RetainCandidates = 0,
            ChunkDetectors = 128,
            MaxBounces = 1,
            MinThroughput = 0.0f,
            BatchRays = 500_000,
            CoarseSamples = 64,
            CoarseSeed = 0,
        };
        FlareSolveStats stats;
        IntPtr candidatesPointer;
        IntPtr eventsPointer;
        FlareNative.Check(FlareNative.flare_prepare_and_solve(
            scene.DangerousGetHandle(), catalog.DangerousGetHandle(),
            &detector, 1, &parameters, out candidatesPointer, out eventsPointer,
            out stats));
        using var candidates = new FlareCandidatesHandle(candidatesPointer);
        using var events = new FlareEventsHandle(eventsPointer);
        ulong eventCount;
        FlareNative.Check(FlareNative.flare_event_count(eventsPointer, out eventCount));

        nuint rows;
        var catalogPointer = catalog.DangerousGetHandle();
        FlareNative.Check(FlareNative.flare_minute_series(
            eventsPointer, catalogPointer, 0, 1, null, 0, out rows));
        var buffer = new FlareMinuteRow[Math.Max((int)rows, 1)];
        fixed (FlareMinuteRow* rowPointer = buffer)
        {
            nuint written;
            FlareNative.Check(FlareNative.flare_minute_series(
                eventsPointer, catalogPointer, 0, 1, rowPointer,
                (nuint)buffer.Length, out written));
        }
        var result = new FlareMinuteRow[(int)rows];
        Array.Copy(buffer, result, result.Length);
        return (eventCount, result);
    }

    private static void Check(bool condition, string what)
    {
        if (!condition)
        {
            throw new InvalidOperationException("check failed: " + what);
        }
    }
}
