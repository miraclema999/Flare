using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

internal static unsafe class Program
{
    private const string Dll = "flare_ffi";

    static Program()
    {
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly,
            (name, assembly, path) =>
            {
                if (!string.Equals(name, "flare_ffi", StringComparison.Ordinal))
                {
                    return IntPtr.Zero;
                }
                var candidate = Environment.GetEnvironmentVariable("FLARE_FFI_DLL");
                if (string.IsNullOrWhiteSpace(candidate))
                {
                    candidate = @"D:\Flare\dist\flare_ffi.dll";
                }
                return NativeLibrary.Load(candidate);
            });
    }

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern uint flare_ffi_abi();

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr flare_last_error();

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_catalog_create(
        int year, double latitude, double longitude, double timezone,
        uint* months, nuint monthsLen, uint* days, nuint daysLen,
        uint* hours, nuint hoursLen, double minAltitude,
        double timeStepMinutes, out IntPtr handle);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_catalog_count(IntPtr handle, out uint count);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_catalog_samples(
        IntPtr handle, byte* buffer, nuint capacity, out nuint written);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern void flare_catalog_release(IntPtr handle);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_version_string(
        byte* buffer, nuint capacity, out nuint written);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareMaterialV3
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
        public FlareMaterialV3* Materials;
        public nuint MaterialCount;
        public float Tolerance;
        public float Epsilon;
    }

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_scene_create(FlareSceneDesc* desc, out IntPtr handle);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_scene_counts(
        IntPtr handle, out ulong vertices, out ulong triangles,
        out ulong meshes, out ulong materials);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern void flare_scene_release(IntPtr handle);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareDetector
    {
        public fixed double Position[3];
        public fixed double Axis[3];
        public fixed double Eye[3];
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
        // ABI 4 (1.6.0).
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

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_prepare_and_solve(
        IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
        FlareSolveParams* parameters, out IntPtr candidates, out IntPtr events,
        out FlareSolveStats stats);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_candidate_count(IntPtr handle, out ulong count);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_candidate_retained(IntPtr handle, out uint retained);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern void flare_candidate_release(IntPtr handle);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_event_count(IntPtr handle, out ulong count);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareSolveTimingDetail
    {
        public double TargetBuildSeconds;
        public double IngestSeconds;
        public double AcceptSeconds;
    }

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_events_timing(
        IntPtr handle, out FlareSolveTimingDetail timing);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_event_info(
        IntPtr handle, out uint detectors, out uint times, out double timeStep);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern void flare_event_release(IntPtr handle);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_build_event_store(
        IntPtr candidates, IntPtr catalog, double solarDiskDegrees, out IntPtr events);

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

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_annual(
        IntPtr events, IntPtr catalog, uint* detectorGroupIndices, uint groupCount,
        byte* groupTargetTypes, uint includeSegments, FlareAnnualBuffers* output,
        nuint segmentCapacity, out nuint segments);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareDisabilityParams
    {
        public double Age;
        public double PigmentationP;
        public double LvThreshold;
        public double AdaptationLb;
        public byte ExemptDirectSun;
        public byte Pad0;
        public byte Pad1;
        public byte Pad2;
        public byte Pad3;
        public byte Pad4;
        public byte Pad5;
        public byte Pad6;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareDisabilityBuffers
    {
        public double* MaxLv;
        public double* MaxTi;
        public double* PeakIrradiance;
        public double* ExceededMinutes;
        public double* ExceededPct;
        public double* ExemptedMinutes;
    }

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_disability_glare(
        IntPtr events, IntPtr catalog, IntPtr scene,
        double* detectorPositions, double* eyeDirections,
        FlareDisabilityParams* parameters, FlareDisabilityBuffers* output);

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareHoyBuffers
    {
        public float* Values;
        public uint* Severities;
        public float* Thetas;
        public uint* EventCounts;
        public byte* Computed;
        public byte* SunUp;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FlareDetailEvent
    {
        public uint Detector;
        public uint Sequence;
        public uint Time;
        public uint Severity;
        public float Luminance;
        public float Theta;
    }

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_event_details(
        IntPtr events, IntPtr catalog, uint detector, double* hoys, nuint hoyCount,
        nuint topN, FlareDetailEvent* output, nuint capacity, out nuint count);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_event_memory_bytes(IntPtr handle, out ulong bytes);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_candidate_memory_bytes(IntPtr handle, out ulong bytes);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_catalog_memory_bytes(IntPtr handle, out ulong bytes);

    [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_hoy(
        IntPtr events, IntPtr catalog, double* hoys, nuint hoyCount,
        FlareHoyBuffers* output, nuint rowCapacity, out nuint rows);

    private static string LastError()
    {
        var pointer = flare_last_error();
        return pointer == IntPtr.Zero ? string.Empty : Marshal.PtrToStringUTF8(pointer) ?? string.Empty;
    }

    private static int Main()
    {
        var failures = 0;
        if (flare_ffi_abi() != 4)
        {
            Console.WriteLine($"ABI mismatch: expected 4, got {flare_ffi_abi()}");
            return 1;
        }

        // --- Catalog + error channel (existing probe) --------------------
        var months = new uint[] { 9 };
        var days = new uint[] { 25, 26, 27, 28, 29 };
        int status;
        IntPtr catalog;
        fixed (uint* monthsPointer = months)
        fixed (uint* daysPointer = days)
        {
            status = flare_catalog_create(
                2026, 32.0, 113.0, 8.0,
                monthsPointer, (nuint)months.Length,
                daysPointer, (nuint)days.Length,
                null, 0, 0.0, 1.0, out catalog);
        }
        if (status != 0)
        {
            Console.WriteLine($"catalog create failed ({status}): {LastError()}");
            return 2;
        }
        status = flare_catalog_count(catalog, out var sampleCount);
        Console.WriteLine($"ABI {flare_ffi_abi()}, catalog samples {sampleCount}, count status {status}");
        failures += sampleCount == 3561 ? 0 : 1;

        var badMonths = new uint[] { 13 };
        IntPtr badHandle;
        int badStatus;
        fixed (uint* badPointer = badMonths)
        {
            badStatus = flare_catalog_create(
                2026, 32.0, 113.0, 8.0,
                badPointer, (nuint)badMonths.Length,
                null, 0, null, 0, 0.0, 1.0, out badHandle);
        }
        Console.WriteLine($"invalid month status {badStatus}: {LastError()}");
        failures += badStatus == 1 && LastError().Contains("months") ? 0 : 1;

        // --- End-to-end solve smoke --------------------------------------
        // A 10x10 floor (normal +Z, constant reflectance 0.8) below a
        // downward-looking detector. The reflected direction of every sun
        // sample hits the floor, so the run must produce events; the point of
        // the smoke is the full create -> prepare+solve -> annual/hoy -> release
        // cycle through the C ABI.
        var vertices = new float[]
        {
            -5f, -5f, 0f,
             5f, -5f, 0f,
             5f,  5f, 0f,
            -5f,  5f, 0f,
        };
        var triangles = new uint[] { 0, 1, 2, 0, 2, 3 };
        var triangleMaterials = new uint[] { 0, 0 };
        var sourceFaces = new uint[] { 0, 0, 0, 0 };
        var meshRanges = new uint[] { 0, 2 };
        var faceOffsets = new uint[] { 0 };
        var materials = new FlareMaterialV3[] { new FlareMaterialV3 { Model = 0, Value = 0.8 } };
        IntPtr scene;
        fixed (float* vertexPointer = vertices)
        fixed (uint* trianglePointer = triangles)
        fixed (uint* materialPointer = triangleMaterials)
        fixed (uint* sourcePointer = sourceFaces)
        fixed (uint* rangePointer = meshRanges)
        fixed (uint* offsetPointer = faceOffsets)
        fixed (FlareMaterialV3* materialArray = materials)
        {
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
                Materials = materialArray,
                MaterialCount = 1,
                Tolerance = 0.001f,
                Epsilon = 0.002f,
            };
            status = flare_scene_create(&desc, out scene);
        }
        if (status != 0)
        {
            Console.WriteLine($"scene create failed ({status}): {LastError()}");
            return 3;
        }
        status = flare_scene_counts(scene, out var sceneVertices, out var sceneTriangles,
            out var sceneMeshes, out var sceneMaterials);
        Console.WriteLine($"scene: {sceneVertices} vertices, {sceneTriangles} triangles, " +
                          $"{sceneMeshes} mesh, {sceneMaterials} materials (status {status})");
        failures += sceneVertices == 4 && sceneTriangles == 2 ? 0 : 1;

        var detector = new FlareDetector { DetectorId = 0, TargetType = 0 };
        detector.Position[0] = 0.0; detector.Position[1] = 0.0; detector.Position[2] = 1.0;
        detector.Axis[0] = 0.0; detector.Axis[1] = 0.0; detector.Axis[2] = -1.0;
        detector.Eye[0] = 0.0; detector.Eye[1] = -0.7071067811865476; detector.Eye[2] = -0.7071067811865476;
        var parameters = new FlareSolveParams
        {
            SolarDiskDegrees = 0.266,
            TimeStepMinutes = 1.0,
            MaxDistance = 0.0,
            RetainCandidates = 1,
            ChunkDetectors = 128,
            MaxBounces = 3,
            MinThroughput = 0.001f,
            BatchRays = 500000,
            CoarseSamples = 64,
            CoarseSeed = 0,
        };
        var clock = Stopwatch.StartNew();
        status = flare_prepare_and_solve(
            scene, catalog, &detector, 1, &parameters,
            out var candidates, out var events, out var stats);
        clock.Stop();
        if (status != 0)
        {
            Console.WriteLine($"prepare_and_solve failed ({status}): {LastError()}");
            flare_scene_release(scene);
            flare_catalog_release(catalog);
            return 4;
        }
        Console.WriteLine(
            $"solve: {stats.Candidates} candidates, {stats.Accepted} accepted, " +
            $"{stats.Status1} max-bounce, {stats.GroupCount} groups, " +
            $"{stats.SequenceCount} sequences, {stats.Chunks} chunk(s)");
        Console.WriteLine(
            $"timings: prepare {stats.PrepareSeconds:F3}s, cull {stats.CullSeconds:F3}s, " +
            $"trace {stats.TracingSeconds:F3}s, readback {stats.ReadbackSeconds:F3}s, " +
            $"total {stats.TotalSeconds:F3}s (wall {clock.Elapsed.TotalSeconds:F3}s), " +
            $"max angle {stats.MaxAngleError:F9} deg");
        var detailStatus = flare_events_timing(events, out var detail);
        Console.WriteLine(
            $"detail: build {detail.TargetBuildSeconds:F3}s, ingest {detail.IngestSeconds:F3}s, " +
            $"accept {detail.AcceptSeconds:F3}s (status {detailStatus})");
        failures += detailStatus == 0 ? 0 : 1;
        failures += stats.GroupCount >= 1 && stats.Accepted > 0 ? 0 : 1;

        status = flare_candidate_count(candidates, out var candidateCount);
        status |= flare_candidate_retained(candidates, out var retained);
        status |= flare_event_count(events, out var eventCount);
        status |= flare_event_info(events, out var detectorCount, out var timeCount,
            out var timeStep);
        Console.WriteLine(
            $"handles: {candidateCount} candidates (retained {retained}), {eventCount} events, " +
            $"{detectorCount} detectors x {timeCount} times at {timeStep} min (status {status})");
        failures += eventCount > 0 && retained == 1 ? 0 : 1;

        // Annual, two stage: NULL first, then fill.
        var targetTypes = new byte[] { 0 };
        nuint segments;
        fixed (byte* typePointer = targetTypes)
        {
            status = flare_annual(events, catalog, null, 0, typePointer, 1, null, 0,
                out segments);
        }
        if (status != 0)
        {
            Console.WriteLine($"annual size query failed ({status}): {LastError()}");
            failures += 1;
        }
        var total = new double[1];
        var slight = new double[1];
        var strong = new double[1];
        var qualified = new double[1];
        var maxB = new float[1];
        var kinds = new uint[1];
        var over30 = new uint[1];
        var continuous = new double[1];
        var prohibited = new byte[1];
        var segmentTargets = new uint[Math.Max((int)segments, 1)];
        var segmentStarts = new long[segmentTargets.Length];
        var segmentEnds = new long[segmentTargets.Length];
        var segmentMinutes = new double[segmentTargets.Length];
        nuint written;
        fixed (double* totalPointer = total)
        fixed (double* slightPointer = slight)
        fixed (double* strongPointer = strong)
        fixed (double* qualifiedPointer = qualified)
        fixed (float* maxBPointer = maxB)
        fixed (uint* kindPointer = kinds)
        fixed (uint* over30Pointer = over30)
        fixed (double* continuousPointer = continuous)
        fixed (byte* prohibitedPointer = prohibited)
        fixed (uint* segmentTargetPointer = segmentTargets)
        fixed (long* segmentStartPointer = segmentStarts)
        fixed (long* segmentEndPointer = segmentEnds)
        fixed (double* segmentMinutePointer = segmentMinutes)
        fixed (byte* typePointer = targetTypes)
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
                SegmentTargets = segmentTargetPointer,
                SegmentStarts = segmentStartPointer,
                SegmentEnds = segmentEndPointer,
                SegmentMinutes = segmentMinutePointer,
            };
            status = flare_annual(events, catalog, null, 0, typePointer, 1, &buffers,
                (nuint)segmentTargets.Length, out written);
        }
        Console.WriteLine(
            $"annual: {total[0]:F0} total min, {slight[0]:F0} slight, {strong[0]:F0} strong, " +
            $"qualified {qualified[0]:F0}, max B {maxB[0]:F1}, {written} segment(s) (status {status})");
        failures += status == 0 && total[0] > 0.0 && maxB[0] > 0.0 && written == segments ? 0 : 1;

        // CIE 146 reader: no scene, no GPU work, one row per detector.
        var disLv = new double[detectorCount];
        var disTi = new double[detectorCount];
        var disIrr = new double[detectorCount];
        var disMinutes = new double[detectorCount];
        var disPct = new double[detectorCount];
        var disExempted = new double[detectorCount];
        fixed (double* lvPointer = disLv)
        fixed (double* tiPointer = disTi)
        fixed (double* irrPointer = disIrr)
        fixed (double* minutesPointer = disMinutes)
        fixed (double* pctPointer = disPct)
        fixed (double* exemptPointer = disExempted)
        {
            var cieParameters = new FlareDisabilityParams
            {
                Age = 60.0,
                PigmentationP = 0.5,
                LvThreshold = 500.0,
                AdaptationLb = 1000.0,
                ExemptDirectSun = 0,
            };
            var disability = new FlareDisabilityBuffers
            {
                MaxLv = lvPointer,
                MaxTi = tiPointer,
                PeakIrradiance = irrPointer,
                ExceededMinutes = minutesPointer,
                ExceededPct = pctPointer,
                ExemptedMinutes = exemptPointer,
            };
            status = flare_disability_glare(events, catalog, IntPtr.Zero,
                null, null, &cieParameters, &disability);
        }
        Console.WriteLine(
            $"disability: max Lv {disLv[0]:F1} cd/m2, TI {disTi[0]:F1} %, " +
            $"peak {disIrr[0]:F1} W/m2, exceeded {disMinutes[0]:F0} min (status {status})");
        failures += status == 0 && disLv[0] > 0.0 && disIrr[0] > 0.0 ? 0 : 1;

        // HOY over every catalog instant: the row-major reader must report the
        // same accepted events the solve counted.
        var sampleBytes = new byte[sampleCount * 80];
        nuint sampleWritten;
        fixed (byte* samplePointer = sampleBytes)
        {
            status = flare_catalog_samples(catalog, samplePointer,
                (nuint)sampleBytes.Length, out sampleWritten);
        }
        var hoys = new double[sampleCount];
        for (var index = 0; index < (int)sampleCount; index++)
        {
            hoys[index] = BitConverter.ToDouble(sampleBytes, index * 80 + 16 + 7 * 8);
        }
        nuint rows;
        fixed (double* sizeQueryPointer = hoys)
        {
            status = flare_hoy(events, catalog, sizeQueryPointer, (nuint)hoys.Length,
                null, 0, out rows);
        }
        var hoyValues = new float[hoys.Length];
        var hoySeverities = new uint[hoys.Length];
        var hoyThetas = new float[hoys.Length];
        var hoyCounts = new uint[hoys.Length];
        var hoyComputed = new byte[hoys.Length];
        var hoySunUp = new byte[hoys.Length];
        nuint hoyRows;
        fixed (double* hoyPointer = hoys)
        fixed (float* valuePointer = hoyValues)
        fixed (uint* severityPointer = hoySeverities)
        fixed (float* thetaPointer = hoyThetas)
        fixed (uint* countPointer = hoyCounts)
        fixed (byte* computedPointer = hoyComputed)
        fixed (byte* sunUpPointer = hoySunUp)
        {
            var buffers = new FlareHoyBuffers
            {
                Values = valuePointer,
                Severities = severityPointer,
                Thetas = thetaPointer,
                EventCounts = countPointer,
                Computed = computedPointer,
                SunUp = sunUpPointer,
            };
            status = flare_hoy(events, catalog, hoyPointer, (nuint)hoys.Length, &buffers,
                (nuint)hoys.Length, out hoyRows);
        }
        long hoyTotal = 0;
        var hoyComputedRows = 0;
        var hoySunUpRows = 0;
        for (var index = 0; index < (int)hoyRows; index++)
        {
            hoyTotal += hoyCounts[index];
            hoyComputedRows += hoyComputed[index];
            hoySunUpRows += hoySunUp[index];
        }
        Console.WriteLine(
            $"hoy: {hoyRows} row(s), {hoyComputedRows} computed, {hoySunUpRows} sun-up, " +
            $"{hoyTotal} event(s) across the catalog, first row B {hoyValues[0]:F1} " +
            $"severity {hoySeverities[0]} (status {status}, size query rows {rows})");
        failures += status == 0 && rows == (nuint)sampleCount && hoyTotal > 0
            && (nuint)hoySunUpRows == hoyRows ? 0 : 1;

        // A midnight HOY has no catalog sample and the sun is below the horizon.
        var nightHoys = new double[] { 0.0 };
        var nightComputed = new byte[1];
        var nightSunUp = new byte[1];
        fixed (double* nightPointer = nightHoys)
        fixed (byte* nightComputedPointer = nightComputed)
        fixed (byte* nightSunUpPointer = nightSunUp)
        {
            var buffers = new FlareHoyBuffers
            {
                Computed = nightComputedPointer,
                SunUp = nightSunUpPointer,
            };
            status = flare_hoy(events, catalog, nightPointer, 1, &buffers, 1, out hoyRows);
        }
        Console.WriteLine($"hoy night row: computed {nightComputed[0]}, sun_up {nightSunUp[0]}");
        failures += status == 0 && nightComputed[0] == 0 && nightSunUp[0] == 0 ? 0 : 1;

        // Detail rows for detector 0 at a daylight HOY.
        var detailHoys = new double[] { hoys[hoys.Length / 2] };
        nuint detailCount;
        fixed (double* detailPointer = detailHoys)
        {
            status = flare_event_details(events, catalog, 0, detailPointer, 1, 10,
                null, 0, out detailCount);
        }
        var details = new FlareDetailEvent[Math.Max((int)detailCount, 1)];
        nuint detailWritten;
        fixed (double* detailPointer = detailHoys)
        fixed (FlareDetailEvent* detailRows = details)
        {
            status = flare_event_details(events, catalog, 0, detailPointer, 1, 10,
                detailRows, (nuint)details.Length, out detailWritten);
        }
        Console.WriteLine(
            $"details: {detailWritten} row(s), first severity {details[0].Severity}, " +
            $"B {details[0].Luminance:F1} (status {status})");
        failures += status == 0 ? 0 : 1;

        ulong eventBytes = 0;
        ulong candidateBytes = 0;
        ulong catalogBytes = 0;
        flare_event_memory_bytes(events, out eventBytes);
        flare_candidate_memory_bytes(candidates, out candidateBytes);
        flare_catalog_memory_bytes(catalog, out catalogBytes);
        Console.WriteLine(
            $"memory: events {eventBytes / 1024} KiB, candidates {candidateBytes / 1024} KiB, " +
            $"catalog {catalogBytes / 1024} KiB");

        // 1.9.2: sparse group-minute + solar-calendar mask end-to-end.
        failures += GroupMinutesSmoke.Run(
            events, catalog, (int)detectorCount, (int)sampleCount);
        // 1.9.6: corrected Shanghai S2 duration/luminance channels.
        failures += AnnualS2Smoke.Run(events, catalog);

        // Re-accept the retained candidates for a wider disk, then release.
        status = flare_build_event_store(candidates, catalog, 0.5, out var rebuilt);
        flare_event_count(rebuilt, out var rebuiltCount);
        Console.WriteLine($"rebuilt store for disk 0.5: {rebuiltCount} events (status {status})");
        failures += status == 0 ? 0 : 1;
        flare_event_release(rebuilt);
        flare_candidate_release(candidates);
        flare_event_release(events);
        flare_scene_release(scene);
        flare_catalog_release(catalog);

        var buffer = new byte[256];
        nuint versionWritten;
        fixed (byte* bufferPointer = buffer)
        {
            flare_version_string(bufferPointer, (nuint)buffer.Length, out versionWritten);
        }
        var version = Encoding.UTF8.GetString(buffer, 0, (int)versionWritten);
        Console.WriteLine(version);
        failures += version.Contains("ABI 4") ? 0 : 1;
        Console.WriteLine($"smoke failures: {failures}");
        return failures == 0 ? 0 : 5;
    }
}
