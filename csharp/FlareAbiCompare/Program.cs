using System;
using System.Collections.Generic;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;

/// <summary>
/// ABI-level zero-regression probe: loads one flare_ffi.dll (ABI 1 or 2) and
/// prints a deterministic fingerprint of a fixed scene + catalog. The 0.8.7 and
/// 0.9.0 DLLs must agree on the catalog count, the event count, the solver
/// status counters and every minute-series value.
///
/// Usage: FlareAbiCompare.exe "D:\Flare\.backup\release_0.8.7\dist\flare_ffi.dll"
/// </summary>
internal static unsafe class Program
{
    private static string _dll = string.Empty;

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_ffi_abi")]
    private static extern uint Abi();

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_last_error")]
    private static extern IntPtr LastErrorPtr();

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_version_string")]
    private static extern int VersionString(byte* buffer, nuint capacity, out nuint written);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_catalog_create")]
    private static extern int CatalogCreate(
        int year, double latitude, double longitude, double timezone,
        uint* months, nuint monthsLen, uint* days, nuint daysLen,
        uint* hours, nuint hoursLen, double minAltitude, double timeStep,
        out IntPtr handle);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_catalog_count")]
    private static extern int CatalogCount(IntPtr handle, out uint count);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_catalog_release")]
    private static extern void CatalogRelease(IntPtr handle);

    /// <summary>ABI 3+ material: model u32, pad u32, then five f64 fields.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct FlareMaterial
    {
        public uint Model;
        public uint Pad;
        public double Value;
        public double RoughnessX;
        public double RoughnessY;
        public double AnisoAngleDeg;
        public double DiffuseRho;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareSceneDesc
    {
        public float* Vertices;
        public nuint VertexCount;
        public uint* Triangles;
        public nuint TriangleCount;
        public uint* TriangleMaterials;
        public uint* SourceFaces;
        public uint* MeshRanges;
        public nuint MeshCount;
        public uint* FaceOffsets;
        public FlareMaterial* Materials;
        public nuint MaterialCount;
        public float Tolerance;
        public float Epsilon;
    }

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_scene_create")]
    private static extern int SceneCreate(FlareSceneDesc* desc, out IntPtr handle);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_scene_release")]
    private static extern void SceneRelease(IntPtr handle);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareDetector
    {
        public double Px, Py, Pz;
        public double Ax, Ay, Az;
        public double Ex, Ey, Ez;
        public uint DetectorId;
        public uint TargetType;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareSolveParams
    {
        public double SolarDiskDegrees;
        public double TimeStepMinutes;
        public double MaxDistance;
        public uint RetainCandidates;
        public uint ChunkDetectors;
        public uint MaxBounces;
        public float MinThroughput;
        public uint BatchRays;
        public uint CoarseSamples;
        public ulong CoarseSeed;
        public byte EnableGgx;
        private byte _padGgx0;
        private byte _padGgx1;
        private byte _padGgx2;
        private byte _padGgx3;
        private byte _padGgx4;
        private byte _padGgx5;
        private byte _padGgx6;
        public IntPtr Cancel;
        public IntPtr CancelUser;
        public uint VramBudgetMb;
        public byte SummaryOnly;
        private byte _padV4A;
        private byte _padV4B;
        private byte _padV4C;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareSolveStats
    {
        public ulong Candidates;
        public ulong Accepted;
        public ulong SequenceRejected;
        public ulong Status0;
        public ulong Status1;
        public ulong Status2;
        public ulong Status3;
        public ulong Chunks;
        public ulong Detectors;
        public ulong DetectorsSkipped;
        public double MaxAngleError;
        public double CullSeconds;
        public double BuildSeconds;
        public double UploadSeconds;
        public double AccelerationSeconds;
        public double TracingSeconds;
        public double ReadbackSeconds;
        public double AssembleSeconds;
        public double TotalSeconds;
        public ulong GroupCount;
        public ulong SequenceCount;
        public double PrepareSeconds;
        public uint RoughFaceCount;
        public uint RoughPad;
        public ulong RoughMomentCount;
        public double RoughVisSeconds;
        public double RoughShadowSeconds;
        public double RoughReduceSeconds;
    }

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_prepare_and_solve")]
    private static extern int PrepareAndSolve(
        IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
        FlareSolveParams* parameters, out IntPtr candidates, out IntPtr events,
        out FlareSolveStats stats);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_event_count")]
    private static extern int EventCount(IntPtr events, out ulong count);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_event_release")]
    private static extern void EventRelease(IntPtr events);

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_candidate_release")]
    private static extern void CandidateRelease(IntPtr candidates);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareMinuteRow
    {
        public uint Time;
        public uint Count;
        public float MaxB;
        public uint Severity;
        public float Theta;
    }

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_minute_series")]
    private static extern int MinuteSeries(
        IntPtr events, IntPtr catalog, uint detector, uint dense,
        FlareMinuteRow* output, nuint capacity, out nuint count);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareAnnualBuffers
    {
        public double* TotalMinutes;
        public double* SlightMinutes;
        public double* StrongMinutes;
        public double* RuleQualifiedMinutes;
        public float* MaxB;
        public uint* TargetTypes;
        public uint* Over30Counts;
        public double* MaxContinuousMinutes;
        public byte* Prohibited;
        public uint* SegmentTargets;
        public long* SegmentStarts;
        public long* SegmentEnds;
        public double* SegmentMinutes;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareAnnualStandardBuffers
    {
        public double* MaxDailyMinutes;
        public double* AnnualHours;
    }

    [DllImport(@"flare_ffi_path", CallingConvention = CallingConvention.Cdecl,
        EntryPoint = "flare_annual")]
    private static extern int Annual(
        IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
        uint groupCount, byte* groupTargetTypes, uint includeSegments,
        FlareAnnualBuffers* output, nuint segmentCapacity, out nuint segments);

    private delegate int AnnualStandardFn(
        IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
        uint groupCount, byte* groupTargetTypes, uint standard,
        uint includeSegments, FlareAnnualBuffers* output,
        nuint segmentCapacity, out nuint segments,
        FlareAnnualStandardBuffers* extras);

    private static string LastError()
    {
        var pointer = LastErrorPtr();
        return pointer == IntPtr.Zero ? string.Empty : Marshal.PtrToStringUTF8(pointer);
    }

    private static void Check(int status, string what)
    {
        if (status != 0)
        {
            Console.WriteLine("{\"error\": \"" + what + ": " + LastError() + "\"}");
            Environment.Exit(2);
        }
    }

    private static ulong Fingerprint(uint[] values)
    {
        ulong hash = 1469598103934665603UL;
        foreach (var value in values)
        {
            hash ^= value;
            hash *= 1099511628211UL;
        }
        return hash;
    }

    private static void AddDoubleBits(List<uint> words, double value)
    {
        var bits = BitConverter.DoubleToInt64Bits(value);
        words.Add(unchecked((uint)bits));
        words.Add((uint)(bits >> 32));
    }

    private static int Main(string[] args)
    {
        _dll = args.Length > 0 ? args[0] : string.Empty;
        // Optional legacy-material probe: model [value] (defaults: 0 / 0.5).
        var probeModel = args.Length > 1
            ? uint.Parse(args[1], CultureInfo.InvariantCulture)
            : 0u;
        var probeValue = args.Length > 2
            ? double.Parse(args[2], CultureInfo.InvariantCulture)
            : 0.5;
        var probeRoughness = args.Length > 3
            ? double.Parse(args[3], CultureInfo.InvariantCulture)
            : 0.2;
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly,
            (name, assembly, path) => NativeLibrary.Load(_dll));
        var report = new StringBuilder();
        report.Append("{\n");
        report.AppendFormat(CultureInfo.InvariantCulture, "  \"dll\": \"{0}\",\n",
            _dll.Replace("\\", "/"));
        report.AppendFormat(CultureInfo.InvariantCulture, "  \"abi\": {0},\n", Abi());
        var buffer = new byte[256];
        nuint written;
        fixed (byte* pointer = buffer)
        {
            Check(VersionString(pointer, (nuint)buffer.Length, out written), "version");
        }
        report.AppendFormat("  \"version\": \"{0}\",\n",
            Encoding.UTF8.GetString(buffer, 0, (int)written));

        var months = new uint[] { 9 };
        var days = new uint[] { 25, 26, 27, 28, 29 };
        IntPtr catalog;
        fixed (uint* monthPointer = months)
        fixed (uint* dayPointer = days)
        {
            Check(CatalogCreate(2026, 32.0, 113.0, 8.0,
                monthPointer, (nuint)months.Length, dayPointer, (nuint)days.Length,
                null, 0, 0.0, 1.0, out catalog), "catalog");
        }
        uint samples;
        Check(CatalogCount(catalog, out samples), "catalog count");
        report.AppendFormat(CultureInfo.InvariantCulture, "  \"catalog_samples\": {0},\n", samples);

        // A 20 m tall wall at x = 60 facing +X, constant 0.5: the afternoon sun
        // reflects into the four T0 points standing 1-2 m in front of it.
        var vertices = new float[]
        {
            60, -5, 0,  60, 55, 0,  60, 55, 20,  60, -5, 20,
        };
        var triangles = new uint[] { 0, 1, 2, 0, 2, 3 };
        var materials = new uint[] { 0, 0 };
        var sourceFaces = new uint[] { 0, 0, 0, 0 };
        var meshRanges = new uint[] { 0, 2 };
        var faceOffsets = new uint[] { 0 };
        var material = new FlareMaterial
        {
            Model = probeModel,
            Value = probeValue,
            RoughnessX = probeModel == 3 || probeModel == 4 ? probeRoughness : 0.0,
            RoughnessY = probeModel == 4 ? probeRoughness : 0.0,
        };
        IntPtr scene;
        fixed (float* vertexPointer = vertices)
        fixed (uint* trianglePointer = triangles)
        fixed (uint* materialPointer = materials)
        fixed (uint* sourcePointer = sourceFaces)
        fixed (uint* rangePointer = meshRanges)
        fixed (uint* offsetPointer = faceOffsets)
        {
            FlareMaterial* materialValue = &material;
            var desc = new FlareSceneDesc
            {
                Vertices = vertexPointer,
                VertexCount = (nuint)(vertices.Length / 3),
                Triangles = trianglePointer,
                TriangleCount = (nuint)(triangles.Length / 3),
                TriangleMaterials = materialPointer,
                SourceFaces = sourcePointer,
                MeshRanges = rangePointer,
                MeshCount = 1,
                FaceOffsets = offsetPointer,
                Materials = materialValue,
                MaterialCount = 1,
                Tolerance = 1.0e-6f,
                Epsilon = 2.0e-6f,
            };
            Check(SceneCreate(&desc, out scene), "scene");
        }

        var detectors = new FlareDetector[]
        {
            new FlareDetector { Px = 61.31, Py = 29.15, Pz = 0.0, Ax = 0, Ay = 0, Az = 1, Ex = -1, Ey = 0, Ez = 0 },
            new FlareDetector { Px = 61.96, Py = 20.63, Pz = 0.0, Ax = 0, Ay = 0, Az = 1, Ex = -1, Ey = 0, Ez = 0 },
            new FlareDetector { Px = 62.66, Py = 11.05, Pz = 0.0, Ax = 0, Ay = 0, Az = 1, Ex = -1, Ey = 0, Ez = 0 },
            new FlareDetector { Px = 62.62, Py = 1.42, Pz = 0.0, Ax = 0, Ay = 0, Az = 1, Ex = -1, Ey = 0, Ez = 0 },
        };
        IntPtr candidates;
        IntPtr events;
        FlareSolveStats stats;
        fixed (FlareDetector* detectorPointer = detectors)
        {
            var parameters = new FlareSolveParams
            {
                SolarDiskDegrees = 0.266,
                TimeStepMinutes = 1.0,
                MaxDistance = 0.0,
                RetainCandidates = 1,
                ChunkDetectors = 128,
                MaxBounces = 3,
                MinThroughput = 0.001f,
                BatchRays = 500_000,
                CoarseSamples = 64,
                CoarseSeed = 0,
                EnableGgx = (byte)(probeModel == 3 || probeModel == 4 ? 1 : 0),
            };
            Check(PrepareAndSolve(scene, catalog, detectorPointer,
                (nuint)detectors.Length, &parameters, out candidates, out events, out stats),
                "solve");
        }
        ulong eventCount;
        Check(EventCount(events, out eventCount), "event count");
        report.AppendFormat(CultureInfo.InvariantCulture, "  \"events\": {0},\n", eventCount);
        report.AppendFormat(CultureInfo.InvariantCulture,
            "  \"candidates\": {0},\n  \"accepted\": {1},\n  \"sequence_rejected\": {2},\n",
            stats.Candidates, stats.Accepted, stats.SequenceRejected);
        report.AppendFormat(CultureInfo.InvariantCulture,
            "  \"status\": [{0}, {1}, {2}, {3}],\n",
            stats.Status0, stats.Status1, stats.Status2, stats.Status3);
        report.AppendFormat(CultureInfo.InvariantCulture,
            "  \"groups\": {0},\n  \"sequences\": {1},\n", stats.GroupCount, stats.SequenceCount);

        report.Append("  \"minutes\": [\n");
        for (uint detector = 0; detector < detectors.Length; detector++)
        {
            nuint rows;
            Check(MinuteSeries(events, catalog, detector, 1, null, 0, out rows), "minute size");
            var bufferRows = new FlareMinuteRow[Math.Max((int)rows, 1)];
            fixed (FlareMinuteRow* rowPointer = bufferRows)
            {
                nuint writtenRows;
                Check(MinuteSeries(events, catalog, detector, 1, rowPointer,
                    (nuint)bufferRows.Length, out writtenRows), "minute read");
            }
            var values = new uint[bufferRows.Length * 4];
            for (var index = 0; index < bufferRows.Length; index++)
            {
                values[index * 4] = bufferRows[index].Time;
                values[index * 4 + 1] = BitConverter.SingleToUInt32Bits(bufferRows[index].MaxB);
                values[index * 4 + 2] = bufferRows[index].Severity;
                values[index * 4 + 3] = (uint)bufferRows[index].Count
                    ^ BitConverter.SingleToUInt32Bits(bufferRows[index].Theta);
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "    {{\"detector\": {0}, \"rows\": {1}, \"hash\": \"{2:x16}\"}}{3}\n",
                detector, rows, Fingerprint(values),
                detector + 1 < detectors.Length ? "," : string.Empty);
        }
        report.Append("  ],\n");

        // Annual reader A/B: 1.7.0 flare_annual vs the 1.7.1
        // flare_annual_with_standard(standard = 0), when the symbol exists.
        var detectorCount = detectors.Length;
        var groupTypes = new byte[detectorCount];
        var total = new double[detectorCount];
        var slight = new double[detectorCount];
        var strong = new double[detectorCount];
        var qualified = new double[detectorCount];
        var maxB = new float[detectorCount];
        var kinds = new uint[detectorCount];
        var over30 = new uint[detectorCount];
        var continuous = new double[detectorCount];
        var prohibited = new byte[detectorCount];
        var annualWords = new List<uint>();
        uint annualSegments = 0;
        fixed (byte* typePointer = groupTypes)
        {
            nuint segments;
            Check(Annual(events, catalog, null, 0, typePointer, 1,
                null, 0, out segments), "annual size");
            var capacity = Math.Max((int)segments, 1);
            var segTargets = new uint[capacity];
            var segStarts = new long[capacity];
            var segEnds = new long[capacity];
            var segMinutes = new double[capacity];
            fixed (double* totalPointer = total)
            fixed (double* slightPointer = slight)
            fixed (double* strongPointer = strong)
            fixed (double* qualifiedPointer = qualified)
            fixed (float* maxBPointer = maxB)
            fixed (uint* kindPointer = kinds)
            fixed (uint* over30Pointer = over30)
            fixed (double* continuousPointer = continuous)
            fixed (byte* prohibitedPointer = prohibited)
            fixed (uint* segTargetPointer = segTargets)
            fixed (long* segStartPointer = segStarts)
            fixed (long* segEndPointer = segEnds)
            fixed (double* segMinutePointer = segMinutes)
            {
                var buffers = new FlareAnnualBuffers
                {
                    TotalMinutes = totalPointer,
                    SlightMinutes = slightPointer,
                    StrongMinutes = strongPointer,
                    RuleQualifiedMinutes = qualifiedPointer,
                    MaxB = maxBPointer,
                    TargetTypes = kindPointer,
                    Over30Counts = over30Pointer,
                    MaxContinuousMinutes = continuousPointer,
                    Prohibited = prohibitedPointer,
                    SegmentTargets = segTargetPointer,
                    SegmentStarts = segStartPointer,
                    SegmentEnds = segEndPointer,
                    SegmentMinutes = segMinutePointer,
                };
                var module = NativeLibrary.Load(_dll);
                nuint annualWritten;
                if (NativeLibrary.TryGetExport(module, "flare_annual_with_standard",
                        out var export))
                {
                    var standard = Marshal.GetDelegateForFunctionPointer<AnnualStandardFn>(
                        export);
                    var extrasBuffers = new FlareAnnualStandardBuffers();
                    Check(standard(events, catalog, null, 0, typePointer, 0, 1,
                        &buffers, (nuint)capacity, out annualWritten, &extrasBuffers),
                        "annual standard read");
                }
                else
                {
                    Check(Annual(events, catalog, null, 0, typePointer, 1,
                        &buffers, (nuint)capacity, out annualWritten), "annual read");
                }
                annualSegments = (uint)annualWritten;
            }
            for (var index = 0; index < detectorCount; index++)
            {
                AddDoubleBits(annualWords, total[index]);
                AddDoubleBits(annualWords, slight[index]);
                AddDoubleBits(annualWords, strong[index]);
                AddDoubleBits(annualWords, qualified[index]);
                annualWords.Add(BitConverter.SingleToUInt32Bits(maxB[index]));
                annualWords.Add(kinds[index]);
                annualWords.Add(over30[index]);
                AddDoubleBits(annualWords, continuous[index]);
                annualWords.Add(prohibited[index]);
            }
            for (var index = 0; index < (int)annualSegments; index++)
            {
                annualWords.Add(segTargets[index]);
                annualWords.Add(unchecked((uint)segStarts[index]));
                annualWords.Add((uint)(segStarts[index] >> 32));
                annualWords.Add(unchecked((uint)segEnds[index]));
                annualWords.Add((uint)(segEnds[index] >> 32));
                AddDoubleBits(annualWords, segMinutes[index]);
            }
        }
        report.AppendFormat(CultureInfo.InvariantCulture,
            "  \"annual\": {{\"segments\": {0}, \"hash\": \"{1:x16}\"}}\n",
            annualSegments, Fingerprint(annualWords.ToArray()));
        report.Append("}\n");
        Console.Write(report.ToString());

        EventRelease(events);
        CandidateRelease(candidates);
        SceneRelease(scene);
        CatalogRelease(catalog);
        return 0;
    }
}
