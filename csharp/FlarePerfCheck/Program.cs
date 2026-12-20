using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using FlareSolver;

/// <summary>
/// Cross-version timing harness: loads one flare_ffi.dll, builds the same
/// synthetic plane, and times flare_prepare_and_solve repeatedly. The C ABI 4
/// layout is identical in 1.9.8, 1.10.0 and 1.11.0.
/// Usage: FlarePerfCheck.exe &lt;dll&gt; &lt;mirror|ggx&gt; &lt;detectors&gt; &lt;divisions&gt; &lt;repeats&gt;
/// </summary>
internal static unsafe class Program
{
    private static int Main(string[] args)
    {
        if (args.Length < 5)
        {
            Console.Error.WriteLine(
                "usage: FlarePerfCheck <flare_ffi.dll> <mirror|ggx> <detectors> <divisions> <repeats>");
            return 2;
        }
        var dll = args[0];
        var profile = args[1].ToLowerInvariant();
        var detectorCount = int.Parse(args[2]);
        var divisions = int.Parse(args[3]);
        var repeats = Math.Max(1, int.Parse(args[4]));
        var hours = args.Length > 5
            ? Array.ConvertAll(args[5].Split(','), uint.Parse)
            : new uint[] { 10, 11, 12, 13, 14 };
        var summaryOnly = args.Length > 6 && args[6] == "1";
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly,
            (name, assembly, path) => NativeLibrary.Load(dll));
        if (FlareNative.flare_ffi_abi() != 4)
        {
            throw new InvalidOperationException("benchmark requires core ABI 4");
        }
        var version = FlareNative.Version();
        var ggx = profile == "ggx";

        var packed = BuildPlane(divisions, 200.0, ggx);
        var detectors = BuildDetectors(detectorCount);
        using var scene = FlareSceneHandle.Create(packed);
        using var catalog = FlareCatalogHandle.Create(
            2026, 0.0, 0.0, 0.0,
            new uint[] { 3 }, new uint[] { 21 }, hours, 0.0, 60.0);

        var timings = new List<double>();
        var totalStats = new List<double>();
        ulong lastEvents = 0;
        ulong lastCandidates = 0;
        ulong lastAccepted = 0;
        var cold = true;
        for (var iteration = 0; iteration <= repeats; iteration++)
        {
            var parameters = new FlareSolveParams
            {
                SolarDiskDegrees = 0.266,
                TimeStepMinutes = 60.0,
                MaxDistance = 0.0,
                RetainCandidates = 1,
                ChunkDetectors = 256,
                MaxBounces = 1,
                MinThroughput = 0.0f,
                BatchRays = 500_000,
                CoarseSamples = 64,
                CoarseSeed = 0,
                EnableGgx = (byte)(ggx ? 1 : 0),
                VramBudgetMb = 0,
                SummaryOnly = (byte)(summaryOnly ? 1 : 0),
            };
            IntPtr candidates;
            IntPtr events;
            FlareSolveStats stats;
            var watch = Stopwatch.StartNew();
            fixed (FlareDetector* detectorPointer = detectors)
            {
                FlareNative.Check(FlareNative.flare_prepare_and_solve(
                    scene.DangerousGetHandle(), catalog.DangerousGetHandle(),
                    detectorPointer, (nuint)detectors.Length,
                    &parameters, out candidates, out events, out stats));
            }
            watch.Stop();
            FlareNative.Check(FlareNative.flare_event_count(events, out var eventCount));
            lastEvents = eventCount;
            lastCandidates = stats.Candidates;
            lastAccepted = stats.Accepted;
            FlareNative.flare_candidate_release(candidates);
            FlareNative.flare_event_release(events);
            if (cold)
            {
                cold = false;
                continue;
            }
            timings.Add(watch.Elapsed.TotalMilliseconds);
            totalStats.Add(stats.TotalSeconds * 1000.0);
            Console.WriteLine(string.Format(
                "raw\t{0}\t{1}\t{2:F3}\t{3:F3}\t{4:F3}\t{5:F3}\t{6:F3}\t{7:F3}\t{8:F3}\t{9:F3}\t{10}",
                version, profile, watch.Elapsed.TotalMilliseconds, stats.TotalSeconds * 1000.0,
                stats.PrepareSeconds * 1000.0, stats.CullSeconds * 1000.0,
                stats.TracingSeconds * 1000.0, stats.ReadbackSeconds * 1000.0,
                stats.AssembleSeconds * 1000.0, stats.UploadSeconds * 1000.0,
                stats.Candidates, stats.Accepted));
        }
        timings.Sort();
        totalStats.Sort();
        var median = timings[timings.Count / 2];
        var medianTotal = totalStats[totalStats.Count / 2];
        Console.WriteLine(string.Format(
            "median\t{0}\t{1}\t{2:F3}\t{3:F3}\t{4}\t{5}\t{6}\t{7}",
            version, profile, median, medianTotal, detectors.Length,
            packed.TriangleCount, lastEvents, lastCandidates));
        return 0;
    }

    private static FlareDetector[] BuildDetectors(int count)
    {
        var side = Math.Max(1, (int)Math.Ceiling(Math.Sqrt(count)));
        var spacing = 0.5;
        var detectors = new List<FlareDetector>(count);
        for (var index = 0; index < count; index++)
        {
            var column = index % side;
            var row = index / side;
            var x = (column - (side - 1) * 0.5) * spacing;
            var y = (row - (side - 1) * 0.5) * spacing;
            detectors.Add(new FlareDetector
            {
                PositionX = x,
                PositionY = y,
                PositionZ = 10.0,
                AxisX = 0.0,
                AxisY = 0.0,
                AxisZ = -1.0,
                EyeX = 0.0,
                EyeY = 0.0,
                EyeZ = -1.0,
                DetectorId = (uint)index,
                TargetType = 0,
            });
        }
        return detectors.ToArray();
    }

    private static PackedScene BuildPlane(int divisions, double size, bool ggx)
    {
        var vertices = new List<float>();
        var triangles = new List<uint>();
        var materials = new List<uint>();
        var sourceFaces = new List<uint>();
        var cell = size / divisions;
        var half = size * 0.5;
        for (var row = 0; row < divisions; row++)
        {
            for (var column = 0; column < divisions; column++)
            {
                var x0 = (float)(-half + column * cell);
                var y0 = (float)(-half + row * cell);
                var x1 = (float)(x0 + cell);
                var y1 = (float)(y0 + cell);
                var baseIndex = (uint)(vertices.Count / 3);
                vertices.AddRange(new[]
                {
                    x0, y0, 0.0f, x1, y0, 0.0f, x1, y1, 0.0f, x0, y1, 0.0f,
                });
                triangles.AddRange(new[]
                {
                    baseIndex, baseIndex + 1, baseIndex + 2,
                    baseIndex, baseIndex + 2, baseIndex + 3,
                });
                var face = (uint)(row * divisions + column);
                materials.Add(0);
                materials.Add(0);
                sourceFaces.Add(0);
                sourceFaces.Add(face);
                sourceFaces.Add(0);
                sourceFaces.Add(face);
            }
        }
        var material = new FlareMaterialV3
        {
            Model = ggx ? 3u : 0u,
            Value = 0.5,
            RoughnessX = 0.2,
            RoughnessY = 0.2,
            AnisoAngleDeg = 0.0,
            DiffuseRho = 0.02,
        };
        return new PackedScene
        {
            Vertices = vertices.ToArray(),
            Triangles = triangles.ToArray(),
            TriangleMaterials = materials.ToArray(),
            SourceFaces = sourceFaces.ToArray(),
            MeshRanges = new uint[] { 0, (uint)(triangles.Count / 3) },
            FaceOffsets = new uint[] { 0 },
            Materials = new[] { material },
            Tolerance = 1.0e-6f,
            Epsilon = 2.0e-6f,
            SourceFaceCount = divisions * divisions,
        };
    }
}
