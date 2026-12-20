using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
using Rhino.Geometry;

namespace FlareSolver
{
    internal sealed class FlareException : Exception
    {
        internal FlareException(int status, string message)
            : base(string.Format("flare_ffi status {0}: {1}", status, message))
        {
            Status = status;
        }

        internal int Status { get; }
    }

    /// <summary>
    /// Raised when the loaded flare_ffi.dll speaks another ABI than this
    /// assembly. A readable message beats the memory corruption a silent
    /// struct mismatch would cause.
    /// </summary>
    internal sealed class FlareAbiException : Exception
    {
        internal FlareAbiException(string message) : base(message)
        {
        }
    }

    /// <summary>ABI 3 material: 0..2 specular, 3 = ggx, 4 = ggx_aniso, 5 = Schlick.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareMaterialV3
    {
        public uint Model;
        public uint Pad;
        public double Value;
        public double RoughnessX;
        public double RoughnessY;
        public double AnisoAngleDeg;
        public double DiffuseRho;
    }

    internal static class FlareMaterialModel
    {
        internal const uint Constant = 0;
        internal const uint FresnelSingle = 1;
        internal const uint FresnelPlate = 2;
        internal const uint Ggx = 3;
        internal const uint GgxAniso = 4;
        internal const uint FresnelSchlick = 5;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct FlareSceneDesc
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

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDetector
    {
        // Same layout as the native [f64; 3] arrays, without fixed buffers.
        public double PositionX;
        public double PositionY;
        public double PositionZ;
        public double AxisX;
        public double AxisY;
        public double AxisZ;
        public double EyeX;
        public double EyeY;
        public double EyeZ;
        public uint DetectorId;
        public uint TargetType;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareSolveParams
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
    internal struct FlareAdaptiveOptionsV1
    {
        public uint StructSize;
        public uint MaxRounds;
        public ulong MaxSupplementalRays;
        public ulong MaxSequences;
        public double SmallFaceOmegaRatio;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareAdaptiveSamplingInfoV1
    {
        public uint StructSize;
        public uint Enabled;
        public uint Stable;
        public uint Incomplete;
        public uint RoundCount;
        public ulong BaselineRays;
        public ulong SupplementalRays;
    }

    /// <summary>ABI 4: the VRAM budget and stream pools the cull allocated.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlarePoolCaps
    {
        public uint BudgetMb;
        public uint WorklistCap;
        public uint OutCap;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareSolveStats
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

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareSolveTimingDetail
    {
        public double TargetBuildSeconds;
        public double IngestSeconds;
        public double AcceptSeconds;
    }

    /// <summary>1.5.0 cull-track diagnostics (`flare_events_cull_info`).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct FlareCullInfo
    {
        public uint Active;
        public uint OverflowRetries;
        public ulong WorklistItems;
        public ulong WorklistTimes;
        public ulong TracedEvents;
        public ulong Duplicates;
        public double ChainSeconds;
        public double ReadbackSeconds;
        public double VerifySeconds;
        public fixed byte Reason[128];

        public string ReasonText()
        {
            fixed (byte* text = Reason)
            {
                int length = 0;
                while (length < 127 && text[length] != 0)
                {
                    length++;
                }
                return System.Text.Encoding.UTF8.GetString(text, length);
            }
        }
    }

    /// <summary>1.12.5 additive cull diagnostics (`flare_events_cull_info_v2`).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct FlareCullInfoV2
    {
        public uint Active;
        public uint C2Active;
        public uint OverflowRetries;
        public uint Pad;
        public ulong WorklistItems;
        public ulong WorklistTimes;
        public ulong WorklistItemAttempts;
        public ulong WorklistTimeAttempts;
        public ulong TraceCandidates;
        public ulong RayQueries;
        public ulong TracedEvents;
        public ulong Duplicates;
        public ulong C2BlocksTested;
        public double ChainSeconds;
        public double Stage1GpuSeconds;
        public double PrepGpuSeconds;
        public double Stage2GpuSeconds;
        public double ReadbackSeconds;
        public double VerifySeconds;
        public fixed byte Reason[128];

        public string ReasonText()
        {
            fixed (byte* text = Reason)
            {
                int length = 0;
                while (length < 127 && text[length] != 0)
                {
                    length++;
                }
                return System.Text.Encoding.UTF8.GetString(text, length);
            }
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareAnnualBuffers
    {
        public unsafe double* TotalMinutes;
        public unsafe double* SlightMinutes;
        public unsafe double* StrongMinutes;
        public unsafe double* RuleQualifiedMinutes;
        public unsafe float* MaxB;
        public unsafe uint* TargetTypes;
        public unsafe uint* Over30Counts;
        public unsafe double* MaxContinuousMinutes;
        public unsafe byte* Prohibited;
        public unsafe uint* SegmentTargets;
        public unsafe long* SegmentStarts;
        public unsafe long* SegmentEnds;
        public unsafe double* SegmentMinutes;
    }

    /// <summary>1.7.1 per-target extras (window groups).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareAnnualStandardBuffers
    {
        public unsafe double* MaxDailyMinutes;
        public unsafe double* AnnualHours;
    }

    /// <summary>1.10.0: corrected S2 subcondition channels (new buffer).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareAnnualS2BuffersV1
    {
        public uint StructSize;
        public uint GroupCount;
        public unsafe byte* TimeFail;
        public unsafe byte* LuminanceFail;
        public unsafe byte* Pass;
        public unsafe double* TimeMaxContMin;
        public unsafe float* PeakBApplicable;
        public unsafe float* PeakBViolation;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareAnnualAssessmentBuffersV1
    {
        public uint StructSize;
        public uint GroupCount;
        public uint Standard;
        public uint RequestedTimeStride;
        public uint EffectiveTimeStride;
        public uint Padding;
        public FlareAnnualS2BuffersV1 S2;
        public unsafe uint* RuleVersion;
        public unsafe byte* Applicability;
        public unsafe byte* CoverageStatus;
        public unsafe byte* EvaluationVerdict;
        public unsafe byte* EvidenceStatus;
        public unsafe ulong* AcceptedTotal;
        public unsafe ulong* RetainedRows;
        public unsafe ulong* SummarizedTotal;
        public unsafe double* PeakB0To15;
        public unsafe double* PeakB15To30;
        public unsafe double* WorstB;
        public unsafe double* WorstLimit;
        public unsafe double* WorstExcessRatio;
        public unsafe double* WorstElevationDeg;
        public unsafe uint* WorstDetector;
        public unsafe uint* WorstSequence;
        public unsafe uint* WorstTimeIndex;
        public unsafe uint* WorstFirstFace;
        public unsafe byte* WorstTier;
        public unsafe long* WorstSegmentStartMicroseconds;
        public unsafe long* WorstSegmentEndMicroseconds;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareSolveDiagnosticsV1
    {
        public uint StructSize;
        public uint AvailableMask;
        public uint SampleCount;
        public uint Padding;
        public ulong Generated;
        public ulong Traced;
        public ulong SequenceMatched;
        public ulong ValidFields;
        public ulong Unique;
        public ulong DiskAccepted;
        public ulong Stored;
        public ulong Summarized;
        public ulong DroppedSamples;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareHoyBuffers
    {
        public unsafe float* Values;
        public unsafe uint* Severities;
        public unsafe float* Thetas;
        public unsafe uint* EventCounts;
        public unsafe byte* Computed;
        public unsafe byte* SunUp;
    }

    /// <summary>CIE 146:2002 read-time parameters (ABI 2).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDisabilityParams
    {
        public double Age;
        public double PigmentationP;
        public double LvThreshold;
        public double AdaptationLb;
        public byte ExemptDirectSun;
        private byte _pad0;
        private byte _pad1;
        private byte _pad2;
        private byte _pad3;
        private byte _pad4;
        private byte _pad5;
        private byte _pad6;
    }

    /// <summary>One array per detector metric (ABI 2).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDisabilityBuffers
    {
        public unsafe double* MaxLv;
        public unsafe double* MaxTi;
        public unsafe double* PeakIrradiance;
        public unsafe double* ExceededMinutes;
        public unsafe double* ExceededPct;
        public unsafe double* ExemptedMinutes;
    }

    /// <summary>1.10.0 additive S4 evidence (core ABI 4, sub-interface 1).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDisabilityExtendedBuffersV1
    {
        public uint StructSize;
        public unsafe double* RawExceededMinutes;
        public unsafe double* MaxDailyRawExceededMinutes;
        public unsafe double* MaxDailyExemptedMinutes;
        public unsafe double* PeakProjectedIrradiance;
        public unsafe byte* ProjectionStatus;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDetailEvent
    {
        public uint Detector;
        public uint Sequence;
        public uint Time;
        public uint Severity;
        public float Luminance;
        public float Theta;
    }

    /// <summary>One active minute of one detector (A battery).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareMinuteRow
    {
        public uint Time;
        public uint Count;
        public float MaxB;
        public uint Severity;
        public float Theta;
    }

    /// <summary>One per-minute S1-S4 Window compliance row (1.12.4 supplement).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareMinuteStandardRow
    {
        public uint Time;
        public uint Code;
        public uint Flags;
        public uint Reserved;
        public double Value;
    }

    /// <summary>One original face (or triangle) with its peak luminance (B battery).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareFaceValue
    {
        public uint Face;
        public float MaxB;
    }

    /// <summary>1.7.0: one reflected path (B battery rays + per-vertex disk).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct FlareFacePath
    {
        public uint Triangle;
        public uint PointCount;
        public float Throughput;
        public float Distance;
        public fixed float Points[12];
    }

    /// <summary>One HOY detail row plus its face and preview-point slices.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareDetailPathRow
    {
        public uint Time;
        public uint Sequence;
        public uint Severity;
        public float Luminance;
        public float Theta;
        public float Distance;
        public uint FaceOffset;
        public uint FaceCount;
        public uint PointOffset;
        public uint PointCount;
    }

    /// <summary>1.7.3: one detector's native geometry aggregate (120 bytes).</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct FlareDetectorGeomMetricsV1
    {
        public ulong EventCount;
        public ulong TwoBounceEventCount;
        public ulong NegElevEventCount;
        public double MinDistM;
        public double MeanFFill;
        public double MeanLog10OmegaRatio;
        public double MinThetaViewDeg;
        public double MeanThetaElevDeg;
        public double MinThetaElevDeg;
        public double MinThetaSunDeg;
        public uint MaxNPanels;
        public uint Pad0;
        public double S3MaxLspecCdm2;
        public double S3NoexemptMaxDailyMin;
        public double S3NoexemptAnnualHr;
        public byte S3RoadFail;
        public byte S3NoexemptPass;
        public fixed byte Pad1[6];
    }

    /// <summary>P/Invoke surface of flare_ffi.dll.</summary>
    internal static unsafe partial class FlareNative
    {
        /// <summary>
        /// Logical name only: <see cref="FlareNativeLoader"/> resolves it to the
        /// copy that sits next to the installed plugin (Yak package folder or
        /// any manual install folder). No absolute path is compiled in.
        /// </summary>
        internal const string Dll = "flare_ffi";

        /// <summary>ABI this assembly was compiled against (1.12.2).</summary>
        internal const uint NativeAbiVersion = 4;

        private static bool _abiChecked;

        /// <summary>
        /// Assert <c>flare_ffi_abi() == 4</c> and the 1.12.2 version string before
        /// the first call that shares a struct with the DLL. An older DLL left
        /// next to the plugin would otherwise be read with the wrong layout.
        /// </summary>
        internal static void EnsureAbi()
        {
            if (_abiChecked)
            {
                return;
            }
            uint abi;
            try
            {
                abi = flare_ffi_abi();
            }
            catch (Exception error)
            {
                throw new FlareAbiException(string.Format(
                    "Cannot load flare_ffi.dll ({0}). Close Rhino and reinstall " +
                    "Flare 1.12.7.", error.Message));
            }
            if (abi != NativeAbiVersion)
            {
                throw new FlareAbiException(string.Format(
                    "flare_ffi.dll ABI mismatch: expected {0} (1.12.7), got {1}. " +
                    "Close Rhino and reinstall Flare 1.12.7.",
                    NativeAbiVersion, abi));
            }
            var version = Version();
            if (version.IndexOf("1.12.7", StringComparison.Ordinal) < 0)
            {
                throw new FlareAbiException(string.Format(
                    "flare_ffi.dll is '{0}', but this Flare 1.12.7 build needs the " +
                    "1.12.7 native library (annual assessment and adaptive sampling). "
                    + "Close Rhino and reinstall Flare 1.12.7.", version));
            }
            _abiChecked = true;
        }

        /// <summary>
        /// 1.9.4: the group-minute exporter is additive on ABI 4; probe its
        /// own ABI so an older 1.9.x DLL fails with a readable message instead
        /// of an EntryPointNotFoundException.
        /// </summary>
        internal static void EnsureGroupMinutesAbi()
        {
            EnsureAbi();
            if (Marshal.SizeOf<FlareGroupInfoV1>() != 32
                || Marshal.SizeOf<FlareGroupMinuteOptionsV1Ext>() != 56
                || Marshal.SizeOf<FlareGroupMinuteRowV1>() != 216
                || Marshal.SizeOf<FlareCalendarMaskRowV1>() != 40)
            {
                throw new FlareAbiException(
                    "Flare group-minute struct layout drifted from the C header.");
            }
            try
            {
                var abi = flare_group_minutes_abi();
                if (abi != 1)
                {
                    throw new FlareAbiException(string.Format(
                        "flare_group_minutes_abi returned {0}, expected 1. " +
                        "Close Rhino and reinstall Flare 1.12.7.", abi));
                }
            }
            catch (EntryPointNotFoundException)
            {
                throw new FlareAbiException(
                    "flare_ffi.dll predates the group-minute export required by Flare 1.12.7. " +
                    "Close Rhino and reinstall Flare 1.12.7.");
            }
            catch (DllNotFoundException error)
            {
                throw new FlareAbiException(string.Format(
                    "Cannot load flare_ffi.dll ({0}). Close Rhino and reinstall " +
                    "Flare 1.12.7.", error.Message));
            }
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        internal delegate int CancelCallback(IntPtr user);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_ffi_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr flare_last_error();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_version_string(
            byte* buffer, nuint capacity, out nuint written);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_create(
            int year, double latitude, double longitude, double timezone,
            uint* months, nuint monthsLen, uint* days, nuint daysLen,
            uint* hours, nuint hoursLen, double minAltitude,
            double timeStepMinutes, out IntPtr handle);

        /// <summary>1.7.1: catalog from an explicit (month, day) list.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_create_with_dates(
            int year, double latitude, double longitude, double timezone,
            uint* months, uint* days, nuint datesLen,
            uint* hours, nuint hoursLen, double minAltitude,
            double timeStepMinutes, out IntPtr handle);

        /// <summary>1.10.0: independent apparent-solar-time sampling.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_create_apparent_v1(
            int year, double latitude, double longitude, double timezone,
            uint* months, uint* days, nuint datesLen,
            uint* hours, nuint hoursLen, double minAltitude,
            double timeStepMinutes, out IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_apparent_catalog_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_true_solar_hour(
            IntPtr handle, uint index, out double trueSolarHour);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_true_solar_hour(
            int year, uint month, uint day, double secondsOfDay,
            double longitude, double timezone, out double trueSolarHour);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_count(IntPtr handle, out uint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_samples(
            IntPtr handle, byte* buffer, nuint capacity, out nuint written);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_memory_bytes(IntPtr handle, out ulong bytes);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void flare_catalog_release(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_scene_create(FlareSceneDesc* desc, out IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_scene_counts(
            IntPtr handle, out ulong vertices, out ulong triangles,
            out ulong meshes, out ulong materials);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void flare_scene_release(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_prepare_and_solve(
            IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
            FlareSolveParams* parameters, out IntPtr candidates, out IntPtr events,
            out FlareSolveStats stats);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_prepare_and_solve_v2(
            IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
            double* receiverNormals, nuint receiverNormalCount,
            FlareSolveParams* parameters, out IntPtr candidates, out IntPtr events,
            out FlareSolveStats stats);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_adaptive_sampling_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_prepare_and_solve_v3(
            IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
            double* receiverNormals, nuint receiverNormalCount,
            FlareSolveParams* parameters, FlareAdaptiveOptionsV1* adaptive,
            out IntPtr candidates, out IntPtr events, out FlareSolveStats stats);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_prepare_and_solve_v4(
            IntPtr scene, IntPtr catalog, FlareDetector* detectors, nuint detectorCount,
            double* receiverNormals, nuint receiverNormalCount,
            FlareSolveParams* parameters, FlareAdaptiveOptionsV1* adaptive,
            uint mixedCull, out IntPtr candidates, out IntPtr events, out FlareSolveStats stats);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void flare_candidate_release(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_candidate_count(IntPtr handle, out ulong count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_candidate_retained(IntPtr handle, out uint retained);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_candidate_memory_bytes(IntPtr handle, out ulong bytes);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_count(IntPtr handle, out ulong count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_timing(
            IntPtr handle, out FlareSolveTimingDetail timing);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_cull_info(
            IntPtr handle, out FlareCullInfo info);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_cull_info_v2(
            IntPtr handle, out FlareCullInfoV2 info);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_stats_availability_v1(
            IntPtr handle, out uint mask);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_info(
            IntPtr handle, out uint detectors, out uint times, out double timeStep);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_memory_bytes(IntPtr handle, out ulong bytes);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern byte flare_events_is_summary_only(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern byte flare_events_face_mode(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_set_face_map_budget_mb(uint budgetMb);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_pool_caps(IntPtr handle, out FlarePoolCaps caps);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void flare_event_release(IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_build_event_store(
            IntPtr candidates, IntPtr catalog, double solarDiskDegrees, out IntPtr events);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint includeSegments,
            FlareAnnualBuffers* output, nuint segmentCapacity, out nuint segments);

        /// <summary>1.7.1: Annual with a compliance standard plus daily extras.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual_with_standard(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint standard,
            uint includeSegments, FlareAnnualBuffers* output,
            nuint segmentCapacity, out nuint segments,
            FlareAnnualStandardBuffers* extras);

        /// <summary>1.7.3: the same Annual reader with a catalog time stride.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual_with_standard_strided(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint standard,
            uint includeSegments, FlareAnnualBuffers* output,
            nuint segmentCapacity, out nuint segments,
            FlareAnnualStandardBuffers* extras, uint timeStride);

        /// <summary>1.10.0: corrected S2 duration/luminance channels.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_annual_s2_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual_s2_v1(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint timeStride,
            FlareAnnualS2BuffersV1* buffers);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_annual_assessment_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern nuint flare_annual_assessment_v1_size();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_rule_version_string(
            byte* output, nuint capacity, out nuint written);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual_assessment_v1(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint standard,
            uint includeSegments, uint requestedTimeStride,
            FlareAnnualBuffers* output, nuint segmentCapacity, out nuint segments,
            FlareAnnualStandardBuffers* extras,
            FlareAnnualAssessmentBuffersV1* assessment);

        /// <summary>1.12.2: one Annual analysis fills rows, extras and assessment.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_annual_bundle_v1(
            IntPtr events, IntPtr catalog, uint* detectorGroupIndices,
            uint groupCount, byte* groupTargetTypes, uint standard,
            uint includeSegments, uint requestedTimeStride,
            uint includeS2Evidence,
            FlareAnnualBuffers* output, nuint segmentCapacity,
            nuint* outSegments,
            FlareAnnualStandardBuffers* extras,
            FlareAnnualAssessmentBuffersV1* assessment);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_solve_diagnostics_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_diagnostics_v1(
            IntPtr events, FlareSolveDiagnosticsV1* output);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_diagnostic_sample_json(
            IntPtr events, uint index, byte* output, nuint capacity,
            out nuint written);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_events_adaptive_sampling_v1(
            IntPtr events, FlareAdaptiveSamplingInfoV1* output);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_disability_glare(
            IntPtr events, IntPtr catalog, IntPtr scene,
            double* detectorPositions, double* eyeDirections,
            FlareDisabilityParams* parameters, FlareDisabilityBuffers* output);

        /// <summary>1.7.1: CIE 146 / Holladay model plus the daily peak.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_disability_glare_v2(
            IntPtr events, IntPtr catalog, IntPtr scene,
            double* detectorPositions, double* eyeDirections,
            FlareDisabilityParams* parameters, FlareDisabilityBuffers* output,
            uint model, double* maxDailyExceededMinutes);

        /// <summary>1.7.3: the same reader over catalog indices % stride == 0.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_disability_glare_v2_strided(
            IntPtr events, IntPtr catalog, IntPtr scene,
            double* detectorPositions, double* eyeDirections,
            FlareDisabilityParams* parameters, FlareDisabilityBuffers* output,
            uint model, double* maxDailyExceededMinutes, uint timeStride);

        /// <summary>1.10.0: versioned S4 evidence with projection status.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_disability_glare_extended_v1(
            IntPtr events, IntPtr catalog, IntPtr scene,
            double* detectorPositions, double* eyeDirections,
            FlareDisabilityParams* parameters, FlareDisabilityBuffers* output,
            uint model, double* maxDailyExceededMinutes, uint timeStride,
            FlareDisabilityExtendedBuffersV1* extended);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_disability_extended_abi();

        /// <summary>1.7.3: native 100% geometry metrics; out == null sizes.</summary>
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_read_detector_geometry_metrics(
            IntPtr events, IntPtr catalog, byte* targetTypes, uint timeStride,
            FlareDetectorGeomMetricsV1* output, nuint capacity,
            out nuint outCount);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_hoy(
            IntPtr events, IntPtr catalog, double* hoys, nuint hoyCount,
            FlareHoyBuffers* output, nuint rowCapacity, out nuint rows);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_details(
            IntPtr events, IntPtr catalog, uint detector, double* hoys, nuint hoyCount,
            nuint topN, FlareDetailEvent* output, nuint capacity, out nuint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_minute_series(
            IntPtr events, IntPtr catalog, uint detector, uint dense,
            FlareMinuteRow* output, nuint capacity, out nuint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_minute_standard_series(
            IntPtr events, IntPtr catalog, IntPtr scene, uint detector,
            uint standard, FlareDisabilityParams* parameters, uint model,
            FlareMinuteStandardRow* output, nuint capacity, out nuint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_face_luminance(
            IntPtr events, IntPtr catalog, IntPtr scene, uint detector,
            uint timeIndex, uint perTriangle, FlareFaceValue* output,
            nuint capacity, out nuint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_face_paths(
            IntPtr events, IntPtr catalog, IntPtr scene, uint detector,
            uint timeIndex, FlareFacePath* output, nuint capacity,
            out nuint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_set_disk_integration(uint enabled);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_set_fine_facet_mode(uint mode, double omegaRatio);

        // Fine-facet group diagnostics are not part of the 1.9.0 ABI.

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_face_severity(
            IntPtr events, uint detector, uint mode, byte* output, nuint capacity,
            out nuint outFaces, out uint outFaceCount);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_event_detail_paths(
            IntPtr events, IntPtr catalog, IntPtr scene, uint detector,
            double* hoys, nuint hoyCount, nuint topN, nuint previewLimit,
            FlareDetailPathRow* rows, nuint rowCapacity,
            uint* faces, nuint faceCapacity,
            double* points, nuint pointCapacity,
            out nuint outRows, out nuint outFaceTotal, out nuint outPointTotal);

        internal static string ErrorText()
        {
            var pointer = flare_last_error();
            if (pointer == IntPtr.Zero)
            {
                return string.Empty;
            }
            return Marshal.PtrToStringUTF8(pointer) ?? string.Empty;
        }

        internal static void Check(int status)
        {
            if (status != 0)
            {
                throw new FlareException(status, ErrorText());
            }
        }

        internal static string Version()
        {
            var buffer = new byte[256];
            nuint written;
            fixed (byte* pointer = buffer)
            {
                Check(flare_version_string(pointer, (nuint)buffer.Length, out written));
            }
            return System.Text.Encoding.UTF8.GetString(buffer, 0, (int)written);
        }

        internal static string RuleVersion()
        {
            var buffer = new byte[64];
            nuint written;
            fixed (byte* pointer = buffer)
            {
                Check(flare_rule_version_string(pointer, (nuint)buffer.Length, out written));
            }
            return System.Text.Encoding.UTF8.GetString(buffer, 0, (int)written);
        }

        /// <summary>1.7.1: true solar time of one catalog sample (hours).</summary>
        internal static double CatalogTrueSolarHour(IntPtr catalog, int index)
        {
            Check(flare_catalog_true_solar_hour(
                catalog, (uint)index, out var hour));
            return hour;
        }

        /// <summary>1.7.1: true solar time of a local standard instant (hours).</summary>
        internal static double TrueSolarHour(int year, int month, int day,
            double secondsOfDay, double longitude, double timezone)
        {
            Check(flare_true_solar_hour(
                year, (uint)month, (uint)day, secondsOfDay,
                longitude, timezone, out var hour));
            return hour;
        }

        internal static ulong EventCount(IntPtr events)
        {
            Check(flare_event_count(events, out var count));
            return count;
        }

        internal static FlareSolveTimingDetail EventTiming(IntPtr events)
        {
            Check(flare_events_timing(events, out var timing));
            return timing;
        }

        internal static FlareCullInfo EventCullInfo(IntPtr events)
        {
            Check(flare_events_cull_info(events, out var info));
            return info;
        }

        internal static FlareCullInfoV2 EventCullInfoV2(IntPtr events)
        {
            Check(flare_events_cull_info_v2(events, out var info));
            return info;
        }

        internal static uint EventStatsAvailability(IntPtr events)
        {
            Check(flare_events_stats_availability_v1(events, out var mask));
            return mask;
        }

        internal static bool EventIsSummaryOnly(IntPtr events)
        {
            return flare_events_is_summary_only(events) != 0;
        }

        /// <summary>1.6.2: 0 off, 1 per-detector map, 2 face-only aggregate.</summary>
        internal static int EventFaceMode(IntPtr events)
        {
            return flare_events_face_mode(events);
        }

        /// <summary>1.6.2: face-map budget in MB (1 MB == 1 M one-byte cells).</summary>
        internal static void SetFaceMapBudgetMb(uint budgetMb)
        {
            Check(flare_set_face_map_budget_mb(budgetMb));
        }

        /// <summary>1.7.0: paint the solar-disk footprint of every event.</summary>
        internal static void SetDiskIntegration(uint enabled)
        {
            Check(flare_set_disk_integration(enabled));
        }

        /// <summary>1.9.0: fine-facet solid-angle conservation (0 legacy, 1 auto).</summary>
        internal static void SetFineFacetMode(uint mode, double omegaRatio)
        {
            Check(flare_set_fine_facet_mode(mode, omegaRatio));
        }

        // Experimental group diagnostics are not part of this release.

        internal static FlarePoolCaps EventPoolCaps(IntPtr events)
        {
            Check(flare_events_pool_caps(events, out var caps));
            return caps;
        }

        internal static ulong CandidateCount(IntPtr candidates)
        {
            Check(flare_candidate_count(candidates, out var count));
            return count;
        }

        internal static bool CandidatesRetained(IntPtr candidates)
        {
            Check(flare_candidate_retained(candidates, out var retained));
            return retained != 0;
        }

        internal static ulong EventBytes(IntPtr events)
        {
            Check(flare_event_memory_bytes(events, out var bytes));
            return bytes;
        }

        internal static ulong CandidateBytes(IntPtr candidates)
        {
            Check(flare_candidate_memory_bytes(candidates, out var bytes));
            return bytes;
        }

        internal static ulong CatalogBytes(IntPtr catalog)
        {
            Check(flare_catalog_memory_bytes(catalog, out var bytes));
            return bytes;
        }

        internal static void EventInfo(IntPtr events, out int detectors, out int times,
            out double timeStep)
        {
            Check(flare_event_info(events, out var detectorCount, out var timeCount,
                out var step));
            detectors = (int)detectorCount;
            times = (int)timeCount;
            timeStep = step;
        }
    }

    internal sealed class FlareCatalogHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        private FlareCatalogHandle() : base(true)
        {
        }

        internal static unsafe FlareCatalogHandle Create(
            int year, double latitude, double longitude, double timezone,
            uint[] months, uint[] days, uint[] hours,
            double minAltitude, double timeStepMinutes)
        {
            fixed (uint* monthsPointer = months)
            fixed (uint* daysPointer = days)
            fixed (uint* hoursPointer = hours)
            {
                var status = FlareNative.flare_catalog_create(
                    year, latitude, longitude, timezone,
                    monthsPointer, (nuint)(months?.Length ?? 0),
                    daysPointer, (nuint)(days?.Length ?? 0),
                    hoursPointer, (nuint)(hours?.Length ?? 0),
                    minAltitude, timeStepMinutes, out var pointer);
                FlareNative.Check(status);
                var handle = new FlareCatalogHandle();
                handle.SetHandle(pointer);
                return handle;
            }
        }

        /// <summary>1.7.1: exact (month, day) list, not a Cartesian product.</summary>
        internal static unsafe FlareCatalogHandle CreateWithDates(
            int year, double latitude, double longitude, double timezone,
            int[] months, int[] days, uint[] hours,
            double minAltitude, double timeStepMinutes)
        {
            if (months == null || days == null || months.Length != days.Length
                || months.Length == 0)
            {
                throw new InvalidOperationException(
                    "The preset date list needs matching non-empty month/day arrays.");
            }
            var monthValues = months.Select(value => (uint)value).ToArray();
            var dayValues = days.Select(value => (uint)value).ToArray();
            fixed (uint* monthsPointer = monthValues)
            fixed (uint* daysPointer = dayValues)
            fixed (uint* hoursPointer = hours)
            {
                var status = FlareNative.flare_catalog_create_with_dates(
                    year, latitude, longitude, timezone,
                    monthsPointer, daysPointer, (nuint)monthValues.Length,
                    hoursPointer, (nuint)(hours?.Length ?? 0),
                    minAltitude, timeStepMinutes, out var pointer);
                FlareNative.Check(status);
                var handle = new FlareCatalogHandle();
                handle.SetHandle(pointer);
                return handle;
            }
        }

        /// <summary>1.10.0: exact dates sampled directly on the AT grid.</summary>
        internal static unsafe FlareCatalogHandle CreateApparentWithDates(
            int year, double latitude, double longitude, double timezone,
            int[] months, int[] days, uint[] hours,
            double minAltitude, double timeStepMinutes)
        {
            if (months == null || days == null || months.Length != days.Length
                || months.Length == 0)
            {
                throw new InvalidOperationException(
                    "The preset date list needs matching non-empty month/day arrays.");
            }
            var monthValues = months.Select(value => (uint)value).ToArray();
            var dayValues = days.Select(value => (uint)value).ToArray();
            fixed (uint* monthsPointer = monthValues)
            fixed (uint* daysPointer = dayValues)
            fixed (uint* hoursPointer = hours)
            {
                var status = FlareNative.flare_catalog_create_apparent_v1(
                    year, latitude, longitude, timezone,
                    monthsPointer, daysPointer, (nuint)monthValues.Length,
                    hoursPointer, (nuint)(hours?.Length ?? 0),
                    minAltitude, timeStepMinutes, out var pointer);
                FlareNative.Check(status);
                var handle = new FlareCatalogHandle();
                handle.SetHandle(pointer);
                return handle;
            }
        }

        protected override bool ReleaseHandle()
        {
            FlareNative.flare_catalog_release(handle);
            return true;
        }
    }

    internal sealed class FlareSceneHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        private FlareSceneHandle() : base(true)
        {
        }

        internal static unsafe FlareSceneHandle Create(PackedScene packed)
        {
            fixed (float* vertices = packed.Vertices)
            fixed (uint* triangles = packed.Triangles)
            fixed (uint* triangleMaterials = packed.TriangleMaterials)
            fixed (uint* sourceFaces = packed.SourceFaces)
            fixed (uint* meshRanges = packed.MeshRanges)
            fixed (uint* faceOffsets = packed.FaceOffsets)
            fixed (FlareMaterialV3* materials = packed.Materials)
            {
                var desc = new FlareSceneDesc
                {
                    Vertices = vertices,
                    VertexCount = (nuint)(packed.Vertices.Length / 3),
                    Triangles = triangles,
                    TriangleCount = (nuint)(packed.Triangles.Length / 3),
                    TriangleMaterials = triangleMaterials,
                    SourceFaces = sourceFaces,
                    MeshRanges = meshRanges,
                    MeshCount = (nuint)packed.MeshRanges.Length / 2,
                    FaceOffsets = faceOffsets,
                    Materials = materials,
                    MaterialCount = (nuint)packed.Materials.Length,
                    Tolerance = packed.Tolerance,
                    Epsilon = packed.Epsilon,
                };
                var status = FlareNative.flare_scene_create(&desc, out var pointer);
                FlareNative.Check(status);
                var handle = new FlareSceneHandle();
                handle.SetHandle(pointer);
                return handle;
            }
        }

        protected override bool ReleaseHandle()
        {
            FlareNative.flare_scene_release(handle);
            return true;
        }
    }

    internal sealed class FlareCandidatesHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        internal FlareCandidatesHandle(IntPtr pointer) : base(true)
        {
            SetHandle(pointer);
        }

        protected override bool ReleaseHandle()
        {
            FlareNative.flare_candidate_release(handle);
            return true;
        }
    }

    internal sealed class FlareEventsHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        internal FlareEventsHandle(IntPtr pointer) : base(true)
        {
            SetHandle(pointer);
        }

        protected override bool ReleaseHandle()
        {
            FlareNative.flare_event_release(handle);
            return true;
        }
    }

    internal sealed class AnnualRows
    {
        internal int DetectorCount;
        internal int GroupCount;
        // Detector-level rows (one per detector, detector order).
        internal double[] TotalMinutes = Array.Empty<double>();
        internal double[] SlightMinutes = Array.Empty<double>();
        internal double[] StrongMinutes = Array.Empty<double>();
        internal double[] RuleQualifiedMinutes = Array.Empty<double>();
        internal float[] MaxB = Array.Empty<float>();
        // Target-level rows (one per sorted unique target id).
        internal uint[] TargetTypes = Array.Empty<uint>();
        internal uint[] Over30Counts = Array.Empty<uint>();
        internal double[] MaxContinuousMinutes = Array.Empty<double>();
        internal byte[] Prohibited = Array.Empty<byte>();
        internal uint[] SegmentTargets = Array.Empty<uint>();
        internal long[] SegmentStarts = Array.Empty<long>();
        internal long[] SegmentEnds = Array.Empty<long>();
        internal double[] SegmentMinutes = Array.Empty<double>();
        // 1.7.1 target-level extras (window groups; zero for driver groups).
        internal double[] MaxDailyMinutes = Array.Empty<double>();
        internal double[] AnnualHours = Array.Empty<double>();
    }

    internal sealed class HoyRows
    {
        internal int Rows;
        internal int Detectors;
        internal float[] Values = Array.Empty<float>();
        internal uint[] Severities = Array.Empty<uint>();
        internal float[] Thetas = Array.Empty<float>();
        internal uint[] Counts = Array.Empty<uint>();
        internal byte[] Computed = Array.Empty<byte>();
        internal byte[] SunUp = Array.Empty<byte>();
    }

    public static unsafe partial class FlareReaders
    {
        /// <summary>
        /// Annual projection. Detector arrays are detector order; target arrays
        /// follow <paramref name="groupTargetTypes"/> (sorted unique target ids).
        /// </summary>
        internal static AnnualRows ReadAnnual(IntPtr events, IntPtr catalog,
            int detectorCount, uint[] detectorGroups, byte[] groupTargetTypes,
            bool includeSegments)
        {
            FlareNative.EnsureAbi();
            var rows = new AnnualRows
            {
                DetectorCount = detectorCount,
                GroupCount = groupTargetTypes.Length,
            };
            var flag = includeSegments ? 1u : 0u;
            fixed (uint* groupPointer = detectorGroups)
            fixed (byte* typePointer = groupTargetTypes)
            {
                nuint segmentCount;
                FlareNative.Check(FlareNative.flare_annual(
                    events, catalog, groupPointer, (uint)rows.GroupCount, typePointer,
                    flag, null, 0, out segmentCount));

                rows.TotalMinutes = new double[detectorCount];
                rows.SlightMinutes = new double[detectorCount];
                rows.StrongMinutes = new double[detectorCount];
                rows.RuleQualifiedMinutes = new double[detectorCount];
                rows.MaxB = new float[detectorCount];
                rows.TargetTypes = new uint[rows.GroupCount];
                rows.Over30Counts = new uint[rows.GroupCount];
                rows.MaxContinuousMinutes = new double[rows.GroupCount];
                rows.Prohibited = new byte[rows.GroupCount];
                var segmentCapacity = Math.Max((int)segmentCount, 1);
                rows.SegmentTargets = new uint[segmentCapacity];
                rows.SegmentStarts = new long[segmentCapacity];
                rows.SegmentEnds = new long[segmentCapacity];
                rows.SegmentMinutes = new double[segmentCapacity];

                fixed (double* total = rows.TotalMinutes)
                fixed (double* slight = rows.SlightMinutes)
                fixed (double* strong = rows.StrongMinutes)
                fixed (double* qualified = rows.RuleQualifiedMinutes)
                fixed (float* maxB = rows.MaxB)
                fixed (uint* kinds = rows.TargetTypes)
                fixed (uint* over30 = rows.Over30Counts)
                fixed (double* continuous = rows.MaxContinuousMinutes)
                fixed (byte* prohibited = rows.Prohibited)
                fixed (uint* segmentTargets = rows.SegmentTargets)
                fixed (long* segmentStarts = rows.SegmentStarts)
                fixed (long* segmentEnds = rows.SegmentEnds)
                fixed (double* segmentMinutes = rows.SegmentMinutes)
                {
                    var buffers = new FlareAnnualBuffers
                    {
                        TotalMinutes = total,
                        SlightMinutes = slight,
                        StrongMinutes = strong,
                        RuleQualifiedMinutes = qualified,
                        MaxB = maxB,
                        TargetTypes = kinds,
                        Over30Counts = over30,
                        MaxContinuousMinutes = continuous,
                        Prohibited = prohibited,
                        SegmentTargets = segmentTargets,
                        SegmentStarts = segmentStarts,
                        SegmentEnds = segmentEnds,
                        SegmentMinutes = segmentMinutes,
                    };
                    nuint written;
                    FlareNative.Check(FlareNative.flare_annual(
                        events, catalog, groupPointer, (uint)rows.GroupCount, typePointer,
                        flag, &buffers, (nuint)segmentCapacity, out written));
                    if (written < (nuint)segmentCapacity)
                    {
                        Array.Resize(ref rows.SegmentTargets, (int)written);
                        Array.Resize(ref rows.SegmentStarts, (int)written);
                        Array.Resize(ref rows.SegmentEnds, (int)written);
                        Array.Resize(ref rows.SegmentMinutes, (int)written);
                    }
                }
            }
            return rows;
        }

        /// <summary>
        /// 1.12.2: low-level one-call Annual bundle. The count query is skipped
        /// when segments are not requested, so the common battery read runs a
        /// single native sweep instead of query + actual + assessment sweeps.
        /// </summary>
        internal sealed class AnnualBundleRows
        {
            internal AnnualRows Annual;
            internal AnnualAssessmentRows Assessment;
        }

        private sealed class AnnualPins : IDisposable
        {
            private readonly List<GCHandle> _handles = new List<GCHandle>();

            internal unsafe T* Pin<T>(T[] array) where T : unmanaged
            {
                if (array == null || array.Length == 0)
                {
                    return null;
                }
                var handle = GCHandle.Alloc(array, GCHandleType.Pinned);
                _handles.Add(handle);
                return (T*)handle.AddrOfPinnedObject();
            }

            public void Dispose()
            {
                for (var index = 0; index < _handles.Count; index++)
                {
                    if (_handles[index].IsAllocated)
                    {
                        _handles[index].Free();
                    }
                }
                _handles.Clear();
            }
        }

        private static AnnualAssessmentRows AllocateAssessmentRows(int count)
        {
            return new AnnualAssessmentRows
            {
                S2 = new AnnualS2Rows
                {
                    TimeFail = new byte[count],
                    LuminanceFail = new byte[count],
                    Pass = new byte[count],
                    TimeMaxContMin = new double[count],
                    PeakBApplicable = new float[count],
                    PeakBViolation = new float[count],
                },
                RuleVersion = new uint[count],
                Applicability = new byte[count],
                CoverageStatus = new byte[count],
                EvaluationVerdict = new byte[count],
                EvidenceStatus = new byte[count],
                AcceptedTotal = new ulong[count],
                RetainedRows = new ulong[count],
                SummarizedTotal = new ulong[count],
                PeakB0To15 = new double[count],
                PeakB15To30 = new double[count],
                WorstB = new double[count],
                WorstLimit = new double[count],
                WorstExcessRatio = new double[count],
                WorstElevationDeg = new double[count],
                WorstDetector = new uint[count],
                WorstSequence = new uint[count],
                WorstTimeIndex = new uint[count],
                WorstFirstFace = new uint[count],
                WorstTier = new byte[count],
                WorstSegmentStartMicroseconds = new long[count],
                WorstSegmentEndMicroseconds = new long[count],
            };
        }

        internal static AnnualBundleRows ReadAnnualBundle(
            IntPtr events, IntPtr catalog, int detectorCount,
            uint[] detectorGroups, byte[] groupTargetTypes,
            int standard, bool includeSegments, int timeStride,
            bool includeAnnual, bool includeAssessment, bool includeS2Evidence)
        {
            FlareNative.EnsureAbi();
            if (detectorGroups.Length != detectorCount)
            {
                throw new ArgumentException(
                    "Annual bundle needs one detector group index per detector.");
            }
            if (groupTargetTypes.Length == 0)
            {
                throw new ArgumentException("Annual bundle needs at least one group.");
            }
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            var count = groupTargetTypes.Length;
            AnnualRows rows = null;
            AnnualAssessmentRows assessmentRows = null;
            var segmentCapacity = 1;
            nuint requiredSegments = 0;
            if (includeAnnual)
            {
                if (includeSegments)
                {
                    unsafe
                    {
                        fixed (uint* groupPointer = detectorGroups)
                        fixed (byte* typePointer = groupTargetTypes)
                        {
                            FlareNative.Check(FlareNative.flare_annual_bundle_v1(
                                events, catalog, groupPointer, (uint)count,
                                typePointer, (uint)standard, 1u,
                                (uint)timeStride, 0u,
                                (FlareAnnualBuffers*)null, (nuint)0,
                                &requiredSegments,
                                (FlareAnnualStandardBuffers*)null,
                                (FlareAnnualAssessmentBuffersV1*)null));
                        }
                    }
                    segmentCapacity = Math.Max((int)requiredSegments, 1);
                }
                rows = new AnnualRows
                {
                    DetectorCount = detectorCount,
                    GroupCount = count,
                    TotalMinutes = new double[detectorCount],
                    SlightMinutes = new double[detectorCount],
                    StrongMinutes = new double[detectorCount],
                    RuleQualifiedMinutes = new double[detectorCount],
                    MaxB = new float[detectorCount],
                    TargetTypes = new uint[count],
                    Over30Counts = new uint[count],
                    MaxContinuousMinutes = new double[count],
                    Prohibited = new byte[count],
                    MaxDailyMinutes = new double[count],
                    AnnualHours = new double[count],
                    SegmentTargets = new uint[segmentCapacity],
                    SegmentStarts = new long[segmentCapacity],
                    SegmentEnds = new long[segmentCapacity],
                    SegmentMinutes = new double[segmentCapacity],
                };
            }
            if (includeAssessment)
            {
                assessmentRows = AllocateAssessmentRows(count);
            }
            var result = new AnnualBundleRows
            {
                Annual = rows,
                Assessment = assessmentRows,
            };
            using (var pins = new AnnualPins())
            {
                unsafe
                {
                    var groupPointer = pins.Pin(detectorGroups);
                    var typePointer = pins.Pin(groupTargetTypes);
                    FlareAnnualBuffers annualBuffers = default;
                    FlareAnnualStandardBuffers standardBuffers = default;
                    FlareAnnualBuffers* annualPointer = null;
                    FlareAnnualStandardBuffers* standardPointer = null;
                    if (rows != null)
                    {
                        annualBuffers = new FlareAnnualBuffers
                        {
                            TotalMinutes = pins.Pin(rows.TotalMinutes),
                            SlightMinutes = pins.Pin(rows.SlightMinutes),
                            StrongMinutes = pins.Pin(rows.StrongMinutes),
                            RuleQualifiedMinutes = pins.Pin(rows.RuleQualifiedMinutes),
                            MaxB = pins.Pin(rows.MaxB),
                            TargetTypes = pins.Pin(rows.TargetTypes),
                            Over30Counts = pins.Pin(rows.Over30Counts),
                            MaxContinuousMinutes = pins.Pin(rows.MaxContinuousMinutes),
                            Prohibited = pins.Pin(rows.Prohibited),
                            SegmentTargets = pins.Pin(rows.SegmentTargets),
                            SegmentStarts = pins.Pin(rows.SegmentStarts),
                            SegmentEnds = pins.Pin(rows.SegmentEnds),
                            SegmentMinutes = pins.Pin(rows.SegmentMinutes),
                        };
                        standardBuffers = new FlareAnnualStandardBuffers
                        {
                            MaxDailyMinutes = pins.Pin(rows.MaxDailyMinutes),
                            AnnualHours = pins.Pin(rows.AnnualHours),
                        };
                        annualPointer = &annualBuffers;
                        standardPointer = &standardBuffers;
                    }
                    FlareAnnualAssessmentBuffersV1 assessmentBuffers = default;
                    FlareAnnualAssessmentBuffersV1* assessmentPointer = null;
                    if (assessmentRows != null)
                    {
                        var s2 = new FlareAnnualS2BuffersV1
                        {
                            StructSize = (uint)Marshal.SizeOf<FlareAnnualS2BuffersV1>(),
                            GroupCount = (uint)count,
                            TimeFail = pins.Pin(assessmentRows.S2.TimeFail),
                            LuminanceFail = pins.Pin(assessmentRows.S2.LuminanceFail),
                            Pass = pins.Pin(assessmentRows.S2.Pass),
                            TimeMaxContMin = pins.Pin(assessmentRows.S2.TimeMaxContMin),
                            PeakBApplicable = pins.Pin(assessmentRows.S2.PeakBApplicable),
                            PeakBViolation = pins.Pin(assessmentRows.S2.PeakBViolation),
                        };
                        assessmentBuffers = new FlareAnnualAssessmentBuffersV1
                        {
                            StructSize = (uint)Marshal.SizeOf<FlareAnnualAssessmentBuffersV1>(),
                            GroupCount = (uint)count,
                            Standard = (uint)standard,
                            RequestedTimeStride = (uint)timeStride,
                            EffectiveTimeStride = 1,
                            S2 = s2,
                            RuleVersion = pins.Pin(assessmentRows.RuleVersion),
                            Applicability = pins.Pin(assessmentRows.Applicability),
                            CoverageStatus = pins.Pin(assessmentRows.CoverageStatus),
                            EvaluationVerdict = pins.Pin(assessmentRows.EvaluationVerdict),
                            EvidenceStatus = pins.Pin(assessmentRows.EvidenceStatus),
                            AcceptedTotal = pins.Pin(assessmentRows.AcceptedTotal),
                            RetainedRows = pins.Pin(assessmentRows.RetainedRows),
                            SummarizedTotal = pins.Pin(assessmentRows.SummarizedTotal),
                            PeakB0To15 = pins.Pin(assessmentRows.PeakB0To15),
                            PeakB15To30 = pins.Pin(assessmentRows.PeakB15To30),
                            WorstB = pins.Pin(assessmentRows.WorstB),
                            WorstLimit = pins.Pin(assessmentRows.WorstLimit),
                            WorstExcessRatio = pins.Pin(assessmentRows.WorstExcessRatio),
                            WorstElevationDeg = pins.Pin(assessmentRows.WorstElevationDeg),
                            WorstDetector = pins.Pin(assessmentRows.WorstDetector),
                            WorstSequence = pins.Pin(assessmentRows.WorstSequence),
                            WorstTimeIndex = pins.Pin(assessmentRows.WorstTimeIndex),
                            WorstFirstFace = pins.Pin(assessmentRows.WorstFirstFace),
                            WorstTier = pins.Pin(assessmentRows.WorstTier),
                            WorstSegmentStartMicroseconds =
                                pins.Pin(assessmentRows.WorstSegmentStartMicroseconds),
                            WorstSegmentEndMicroseconds =
                                pins.Pin(assessmentRows.WorstSegmentEndMicroseconds),
                        };
                        assessmentPointer = &assessmentBuffers;
                    }
                    nuint written = 0;
                    nuint* writtenPointer = includeAnnual ? &written : null;
                    FlareNative.Check(FlareNative.flare_annual_bundle_v1(
                        events, catalog, groupPointer, (uint)count, typePointer,
                        (uint)standard, includeSegments ? 1u : 0u,
                        (uint)timeStride, includeS2Evidence ? 1u : 0u,
                        annualPointer,
                        includeAnnual ? (nuint)segmentCapacity : (nuint)0,
                        writtenPointer, standardPointer, assessmentPointer));
                    if (includeAnnual)
                    {
                        var segmentRows = (int)Math.Min(
                            written, (nuint)segmentCapacity);
                        if (rows.SegmentTargets.Length != segmentRows)
                        {
                            Array.Resize(ref rows.SegmentTargets, segmentRows);
                            Array.Resize(ref rows.SegmentStarts, segmentRows);
                            Array.Resize(ref rows.SegmentEnds, segmentRows);
                            Array.Resize(ref rows.SegmentMinutes, segmentRows);
                        }
                    }
                    if (assessmentRows != null)
                    {
                        assessmentRows.RequestedTimeStride =
                            assessmentBuffers.RequestedTimeStride;
                        assessmentRows.EffectiveTimeStride =
                            assessmentBuffers.EffectiveTimeStride;
                    }
                }
            }
            return result;
        }

        /// <summary>
        /// 1.7.1 Annual projection with a compliance standard plus the
        /// per-target daily maximum and yearly hours. 1.12.2 routes through
        /// the one-call bundle (no segment count query when segments are off).
        /// </summary>
        internal static AnnualRows ReadAnnualWithStandard(IntPtr events, IntPtr catalog,
            int detectorCount, uint[] detectorGroups, byte[] groupTargetTypes,
            bool includeSegments, int standard, int timeStride = 1)
        {
            return ReadAnnualBundle(
                events, catalog, detectorCount, detectorGroups, groupTargetTypes,
                standard, includeSegments, timeStride,
                includeAnnual: true, includeAssessment: false,
                includeS2Evidence: false).Annual;
        }

        /// <summary>1.10.0: the corrected S2 subcondition channels.</summary>
        internal sealed class AnnualS2Rows
        {
            internal byte[] TimeFail = Array.Empty<byte>();
            internal byte[] LuminanceFail = Array.Empty<byte>();
            internal byte[] Pass = Array.Empty<byte>();
            internal double[] TimeMaxContMin = Array.Empty<double>();
            internal float[] PeakBApplicable = Array.Empty<float>();
            internal float[] PeakBViolation = Array.Empty<float>();
        }

        internal static AnnualS2Rows ReadAnnualS2(IntPtr events, IntPtr catalog,
            int detectorCount, uint[] detectorGroups, byte[] groupTargetTypes,
            int timeStride)
        {
            FlareNative.EnsureAbi();
            try
            {
                if (FlareNative.flare_annual_s2_abi() != 1)
                {
                    throw new FlareAbiException("flare_annual_s2_abi must be 1");
                }
            }
            catch (EntryPointNotFoundException)
            {
                throw new FlareAbiException(
                    "This flare_ffi.dll predates the corrected S2 reader (1.10.0).");
            }
            if (detectorGroups.Length != detectorCount)
            {
                throw new ArgumentException(
                    "S2 needs one detector group index per detector.");
            }
            var rows = new AnnualS2Rows
            {
                TimeFail = new byte[groupTargetTypes.Length],
                LuminanceFail = new byte[groupTargetTypes.Length],
                Pass = new byte[groupTargetTypes.Length],
                TimeMaxContMin = new double[groupTargetTypes.Length],
                PeakBApplicable = new float[groupTargetTypes.Length],
                PeakBViolation = new float[groupTargetTypes.Length],
            };
            fixed (uint* groupPointer = detectorGroups)
            fixed (byte* typePointer = groupTargetTypes)
            fixed (byte* timeFail = rows.TimeFail)
            fixed (byte* luminanceFail = rows.LuminanceFail)
            fixed (byte* pass = rows.Pass)
            fixed (double* timeMax = rows.TimeMaxContMin)
            fixed (float* applicable = rows.PeakBApplicable)
            fixed (float* violation = rows.PeakBViolation)
            {
                var buffers = new FlareAnnualS2BuffersV1
                {
                    StructSize = (uint)Marshal.SizeOf<FlareAnnualS2BuffersV1>(),
                    GroupCount = (uint)groupTargetTypes.Length,
                    TimeFail = timeFail,
                    LuminanceFail = luminanceFail,
                    Pass = pass,
                    TimeMaxContMin = timeMax,
                    PeakBApplicable = applicable,
                    PeakBViolation = violation,
                };
                FlareNative.Check(FlareNative.flare_annual_s2_v1(
                    events, catalog, groupPointer, (uint)groupTargetTypes.Length,
                    typePointer, (uint)timeStride, &buffers));
            }
            return rows;
        }

        internal sealed class AnnualAssessmentRows
        {
            internal AnnualS2Rows S2;
            internal uint[] RuleVersion;
            internal byte[] Applicability;
            internal byte[] CoverageStatus;
            internal byte[] EvaluationVerdict;
            internal byte[] EvidenceStatus;
            internal ulong[] AcceptedTotal;
            internal ulong[] RetainedRows;
            internal ulong[] SummarizedTotal;
            internal double[] PeakB0To15;
            internal double[] PeakB15To30;
            internal double[] WorstB;
            internal double[] WorstLimit;
            internal double[] WorstExcessRatio;
            internal double[] WorstElevationDeg;
            internal uint[] WorstDetector;
            internal uint[] WorstSequence;
            internal uint[] WorstTimeIndex;
            internal uint[] WorstFirstFace;
            internal byte[] WorstTier;
            internal long[] WorstSegmentStartMicroseconds;
            internal long[] WorstSegmentEndMicroseconds;
            internal uint RequestedTimeStride;
            internal uint EffectiveTimeStride;
        }

        internal static AnnualAssessmentRows ReadAnnualAssessment(IntPtr events, IntPtr catalog,
            int detectorCount, uint[] detectorGroups, byte[] groupTargetTypes,
            int standard, int timeStride)
        {
            FlareNative.EnsureAbi();
            if (FlareNative.flare_annual_assessment_abi() != 1)
            {
                throw new FlareAbiException("flare_annual_assessment_abi must be 1");
            }
            if (detectorGroups.Length != detectorCount)
            {
                throw new ArgumentException("Annual assessment needs one group per detector.");
            }
            return ReadAnnualBundle(
                events, catalog, detectorCount, detectorGroups, groupTargetTypes,
                standard, false, timeStride,
                includeAnnual: false, includeAssessment: true,
                includeS2Evidence: true).Assessment;
        }

        /// <summary>CIE 146:2002 / Holladay figures per detector (ABI 4, 1.7.1).</summary>
        internal static DisabilityRows ReadDisability(IntPtr events, IntPtr catalog,
            IntPtr scene, double[] detectorPositions, double[] eyeDirections,
            int detectorCount, double age, double pigmentation, double lvThreshold,
            double adaptationLb, bool exemptDirectSun, int model, int timeStride = 1)
        {
            FlareNative.EnsureAbi();
            var result = new DisabilityRows { Count = detectorCount };
            fixed (double* positions = detectorPositions)
            fixed (double* eyes = eyeDirections)
            {
                var parameters = new FlareDisabilityParams
                {
                    Age = age,
                    PigmentationP = pigmentation,
                    LvThreshold = lvThreshold,
                    AdaptationLb = adaptationLb,
                    ExemptDirectSun = (byte)(exemptDirectSun ? 1 : 0),
                };
                result.MaxLv = new double[detectorCount];
                result.MaxTi = new double[detectorCount];
                result.PeakIrradiance = new double[detectorCount];
                result.ExceededMinutes = new double[detectorCount];
                result.ExceededPct = new double[detectorCount];
                result.ExemptedMinutes = new double[detectorCount];
                result.MaxDailyExceededMinutes = new double[detectorCount];
                result.RawExceededMinutes = new double[detectorCount];
                result.MaxDailyRawExceededMinutes = new double[detectorCount];
                result.MaxDailyExemptedMinutes = new double[detectorCount];
                result.PeakProjectedIrradiance = new double[detectorCount];
                result.ProjectionStatus = new byte[detectorCount];
                fixed (double* maxLv = result.MaxLv)
                fixed (double* maxTi = result.MaxTi)
                fixed (double* peak = result.PeakIrradiance)
                fixed (double* exceeded = result.ExceededMinutes)
                fixed (double* percent = result.ExceededPct)
                fixed (double* exempted = result.ExemptedMinutes)
                fixed (double* maxDaily = result.MaxDailyExceededMinutes)
                fixed (double* rawExceeded = result.RawExceededMinutes)
                fixed (double* maxDailyRaw = result.MaxDailyRawExceededMinutes)
                fixed (double* maxDailyExempt = result.MaxDailyExemptedMinutes)
                fixed (double* projected = result.PeakProjectedIrradiance)
                fixed (byte* projectionStatus = result.ProjectionStatus)
                {
                    var buffers = new FlareDisabilityBuffers
                    {
                        MaxLv = maxLv,
                        MaxTi = maxTi,
                        PeakIrradiance = peak,
                        ExceededMinutes = exceeded,
                        ExceededPct = percent,
                        ExemptedMinutes = exempted,
                    };
                    var extended = new FlareDisabilityExtendedBuffersV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareDisabilityExtendedBuffersV1>(),
                        RawExceededMinutes = rawExceeded,
                        MaxDailyRawExceededMinutes = maxDailyRaw,
                        MaxDailyExemptedMinutes = maxDailyExempt,
                        PeakProjectedIrradiance = projected,
                        ProjectionStatus = projectionStatus,
                    };
                    FlareNative.Check(FlareNative.flare_disability_glare_extended_v1(
                        events, catalog, scene,
                        positions == null || detectorPositions.Length == 0 ? null : positions,
                        eyes == null || eyeDirections.Length == 0 ? null : eyes,
                        &parameters, &buffers, (uint)model,
                        maxDaily == null ? null : maxDaily, (uint)timeStride,
                        &extended));
                }
            }
            return result;
        }

        /// <summary>1.7.3: native per-detector geometry metrics.</summary>
        internal static FlareDetectorGeomMetricsV1[] ReadDetectorGeometryMetrics(
            IntPtr events, IntPtr catalog, byte[] targetTypes, int timeStride)
        {
            FlareNative.EnsureAbi();
            fixed (byte* types = targetTypes)
            {
                nuint count;
                FlareNative.Check(FlareNative.flare_read_detector_geometry_metrics(
                    events, catalog, types, (uint)timeStride, null, 0, out count));
                var rows = new FlareDetectorGeomMetricsV1[count];
                if (count > 0)
                {
                    fixed (FlareDetectorGeomMetricsV1* pointer = rows)
                    {
                        nuint written;
                        FlareNative.Check(
                            FlareNative.flare_read_detector_geometry_metrics(
                                events, catalog, types, (uint)timeStride,
                                pointer, count, out written));
                    }
                }
                return rows;
            }
        }

        internal static HoyRows ReadHoy(IntPtr events, IntPtr catalog, double[] hoys,
            int detectorCount)
        {
            var result = new HoyRows { Detectors = detectorCount };
            fixed (double* hoyPointer = hoys)
            {
                nuint rows;
                FlareNative.Check(FlareNative.flare_hoy(
                    events, catalog, hoyPointer, (nuint)hoys.Length, null, 0, out rows));
                result.Rows = (int)rows;
                var slots = result.Rows * detectorCount;
                result.Values = new float[slots];
                result.Severities = new uint[slots];
                result.Thetas = new float[slots];
                result.Counts = new uint[slots];
                result.Computed = new byte[result.Rows];
                result.SunUp = new byte[result.Rows];
                fixed (float* values = result.Values)
                fixed (uint* severities = result.Severities)
                fixed (float* thetas = result.Thetas)
                fixed (uint* counts = result.Counts)
                fixed (byte* computed = result.Computed)
                fixed (byte* sunUp = result.SunUp)
                {
                    var buffer = new FlareHoyBuffers
                    {
                        Values = values,
                        Severities = severities,
                        Thetas = thetas,
                        EventCounts = counts,
                        Computed = computed,
                        SunUp = sunUp,
                    };
                    nuint written;
                    FlareNative.Check(FlareNative.flare_hoy(
                        events, catalog, hoyPointer, (nuint)hoys.Length, &buffer,
                        (nuint)result.Rows, out written));
                }
            }
            return result;
        }

        internal static FlareDetailEvent[] ReadDetails(IntPtr events, IntPtr catalog,
            uint detector, double[] hoys, int topN)
        {
            fixed (double* hoyPointer = hoys)
            {
                nuint count;
                FlareNative.Check(FlareNative.flare_event_details(
                    events, catalog, detector, hoyPointer, (nuint)hoys.Length,
                    (nuint)Math.Max(topN, 0), null, 0, out count));
                var rows = new FlareDetailEvent[Math.Max((int)count, 1)];
                nuint written;
                fixed (FlareDetailEvent* pointer = rows)
                {
                    FlareNative.Check(FlareNative.flare_event_details(
                        events, catalog, detector, hoyPointer, (nuint)hoys.Length,
                        (nuint)Math.Max(topN, 0), pointer, (nuint)rows.Length, out written));
                }
                if ((int)written < rows.Length)
                {
                    Array.Resize(ref rows, (int)written);
                }
                return rows;
            }
        }

        /// <summary>A battery: per-minute rows of one detector.</summary>
        internal static FlareMinuteRow[] ReadMinuteSeries(IntPtr events, IntPtr catalog,
            uint detector, bool dense)
        {
            nuint count;
            FlareNative.Check(FlareNative.flare_minute_series(
                events, catalog, detector, dense ? 1u : 0u, null, 0, out count));
            var rows = new FlareMinuteRow[Math.Max((int)count, 1)];
            fixed (FlareMinuteRow* pointer = rows)
            {
                nuint written;
                FlareNative.Check(FlareNative.flare_minute_series(
                    events, catalog, detector, dense ? 1u : 0u, pointer,
                    (nuint)rows.Length, out written));
            }
            if ((int)count < rows.Length)
            {
                Array.Resize(ref rows, (int)count);
            }
            return rows;
        }

        /// <summary>1.12.4 supplement: per-minute S1-S4 Window compliance rows.</summary>
        internal static FlareMinuteStandardRow[] ReadMinuteStandardSeries(
            IntPtr events, IntPtr catalog, IntPtr scene, uint detector,
            uint standard, FlareDisabilityParams parameters, uint model)
        {
            nuint count;
            FlareNative.Check(FlareNative.flare_minute_standard_series(
                events, catalog, scene, detector, standard, &parameters, model,
                null, 0, out count));
            var rows = new FlareMinuteStandardRow[Math.Max((int)count, 1)];
            fixed (FlareMinuteStandardRow* pointer = rows)
            {
                nuint written;
                FlareNative.Check(FlareNative.flare_minute_standard_series(
                    events, catalog, scene, detector, standard, &parameters, model,
                    pointer, (nuint)rows.Length, out written));
            }
            if ((int)count < rows.Length)
            {
                Array.Resize(ref rows, (int)count);
            }
            return rows;
        }

        /// <summary>B battery: peak luminance per original face (or triangle).</summary>
        internal static FlareFaceValue[] ReadFaceLuminance(IntPtr events, IntPtr catalog,
            IntPtr scene, uint detector, uint timeIndex, bool perTriangle,
            int capacityHint = 0)
        {
            // A rough-face query costs a GPU visibility/shadow trace plus the
            // 19-point kernel, so the old probe-then-fill pair paid it twice.
            // Face count is an upper bound on the row count: fill once.
            if (capacityHint > 0)
            {
                var filled = new FlareFaceValue[capacityHint];
                nuint written;
                fixed (FlareFaceValue* pointer = filled)
                {
                    FlareNative.Check(FlareNative.flare_face_luminance(
                        events, catalog, scene, detector, timeIndex,
                        perTriangle ? 1u : 0u, pointer, (nuint)filled.Length, out written));
                }
                if ((int)written < filled.Length)
                {
                    Array.Resize(ref filled, (int)written);
                }
                return filled;
            }
            nuint count;
            FlareNative.Check(FlareNative.flare_face_luminance(
                events, catalog, scene, detector, timeIndex, perTriangle ? 1u : 0u,
                null, 0, out count));
            var rows = new FlareFaceValue[Math.Max((int)count, 1)];
            fixed (FlareFaceValue* pointer = rows)
            {
                nuint written;
                FlareNative.Check(FlareNative.flare_face_luminance(
                    events, catalog, scene, detector, timeIndex,
                    perTriangle ? 1u : 0u, pointer, (nuint)rows.Length, out written));
            }
            if ((int)count < rows.Length)
            {
                Array.Resize(ref rows, (int)count);
            }
            return rows;
        }

        /// <summary>
        /// 1.7.0: full reflected paths of one detector/time. One path per
        /// qualifying topology sequence, so a fixed 512-row buffer avoids the
        /// probe-then-fill double trace; the count is at most the sequence
        /// count (hundreds), never thousands.
        /// </summary>
        internal static FlareFacePath[] ReadFacePaths(IntPtr events, IntPtr catalog,
            IntPtr scene, uint detector, uint timeIndex)
        {
            const int capacity = 512;
            var rows = new FlareFacePath[capacity];
            nuint written;
            fixed (FlareFacePath* pointer = rows)
            {
                FlareNative.Check(FlareNative.flare_face_paths(
                    events, catalog, scene, detector, timeIndex, pointer,
                    (nuint)rows.Length, out written));
            }
            if ((int)written < rows.Length)
            {
                Array.Resize(ref rows, (int)written);
            }
            return rows;
        }
        internal static FaceSeverityRows ReadFaceSeverity(IntPtr events, uint detector,
            int mode)
        {
            nuint contributing;
            uint faceCount;
            FlareNative.Check(FlareNative.flare_face_severity(
                events, detector, (uint)mode, null, 0, out contributing, out faceCount));
            var result = new FaceSeverityRows
            {
                FaceCount = (int)faceCount,
                Contributing = (int)contributing,
            };
            var buffer = new byte[Math.Max(result.FaceCount, 1)];
            fixed (byte* pointer = buffer)
            {
                nuint written;
                uint again;
                FlareNative.Check(FlareNative.flare_face_severity(
                    events, detector, (uint)mode, pointer, (nuint)buffer.Length,
                    out written, out again));
            }
            if (result.FaceCount < buffer.Length)
            {
                Array.Resize(ref buffer, result.FaceCount);
            }
            result.Dense = buffer;
            return result;
        }

        /// <summary>HOY detail rows with hit faces and preview points.</summary>
        internal static DetailPathRows ReadDetailPaths(IntPtr events, IntPtr catalog,
            IntPtr scene, uint detector, double[] hoys, int topN, int previewLimit)
        {
            fixed (double* hoyPointer = hoys)
            {
                nuint rowCount;
                nuint faceTotal;
                nuint pointTotal;
                FlareNative.Check(FlareNative.flare_event_detail_paths(
                    events, catalog, scene, detector, hoyPointer, (nuint)hoys.Length,
                    (nuint)Math.Max(topN, 0), (nuint)Math.Max(previewLimit, 0),
                    null, 0, null, 0, null, 0,
                    out rowCount, out faceTotal, out pointTotal));
                var rows = new FlareDetailPathRow[Math.Max((int)rowCount, 1)];
                var faces = new uint[Math.Max((int)faceTotal, 1)];
                var points = new double[Math.Max((int)pointTotal, 1)];
                fixed (FlareDetailPathRow* rowPointer = rows)
                fixed (uint* facePointer = faces)
                fixed (double* pointPointer = points)
                {
                    nuint writtenRows;
                    nuint writtenFaces;
                    nuint writtenPoints;
                    FlareNative.Check(FlareNative.flare_event_detail_paths(
                        events, catalog, scene, detector, hoyPointer,
                        (nuint)hoys.Length, (nuint)Math.Max(topN, 0),
                        (nuint)Math.Max(previewLimit, 0),
                        rowPointer, (nuint)rows.Length, facePointer, (nuint)faces.Length,
                        pointPointer, (nuint)points.Length,
                        out writtenRows, out writtenFaces, out writtenPoints));
                }
                var result = new DetailPathRows
                {
                    Rows = rows,
                    Faces = faces,
                    Points = points,
                };
                if ((int)rowCount < rows.Length)
                {
                    Array.Resize(ref result.Rows, (int)rowCount);
                }
                if ((int)faceTotal < faces.Length)
                {
                    Array.Resize(ref result.Faces, (int)faceTotal);
                }
                if ((int)pointTotal < points.Length)
                {
                    Array.Resize(ref result.Points, (int)pointTotal);
                }
                return result;
            }
        }
    }

    internal sealed class FaceSeverityRows
    {
        internal int FaceCount;
        internal int Contributing;
        internal byte[] Dense = Array.Empty<byte>();
    }

    /// <summary>CIE 146:2002 per-detector arrays (ABI 2).</summary>
    internal sealed class DisabilityRows
    {
        internal int Count;
        internal double[] MaxLv = Array.Empty<double>();
        internal double[] MaxTi = Array.Empty<double>();
        internal double[] PeakIrradiance = Array.Empty<double>();
        internal double[] ExceededMinutes = Array.Empty<double>();
        internal double[] ExceededPct = Array.Empty<double>();
        internal double[] ExemptedMinutes = Array.Empty<double>();
        internal double[] MaxDailyExceededMinutes = Array.Empty<double>();
        internal double[] RawExceededMinutes = Array.Empty<double>();
        internal double[] MaxDailyRawExceededMinutes = Array.Empty<double>();
        internal double[] MaxDailyExemptedMinutes = Array.Empty<double>();
        internal double[] PeakProjectedIrradiance = Array.Empty<double>();
        internal byte[] ProjectionStatus = Array.Empty<byte>();
    }

    internal sealed class DetailPathRows
    {
        internal FlareDetailPathRow[] Rows = Array.Empty<FlareDetailPathRow>();
        internal uint[] Faces = Array.Empty<uint>();
        internal double[] Points = Array.Empty<double>();
    }

    /// <summary>
    /// Decoded catalog samples (80 bytes each: year, month, day, hour u32 then
    /// minute, altitude, azimuth, direction xyz, illuminance, hoy f64).
    /// </summary>
    internal sealed class CatalogTable
    {
        private const int Stride = 80;

        private byte[] _bytes = Array.Empty<byte>();

        internal int Count { get; private set; }

        internal string ContentSha256()
        {
            using (var sha = System.Security.Cryptography.SHA256.Create())
            {
                return string.Concat(sha.ComputeHash(_bytes)
                    .Select(value => value.ToString("x2", CultureInfo.InvariantCulture)));
            }
        }

        internal static unsafe CatalogTable Read(IntPtr catalog, int count)
        {
            var table = new CatalogTable { Count = count };
            table._bytes = new byte[Math.Max(count, 1) * Stride];
            fixed (byte* pointer = table._bytes)
            {
                nuint written;
                FlareNative.Check(FlareNative.flare_catalog_samples(
                    catalog, pointer, (nuint)table._bytes.Length, out written));
            }
            return table;
        }

        internal struct Fields
        {
            internal int Year;
            internal int Month;
            internal int Day;
            internal int Hour;
            internal double Minute;
            internal double Hoy;
        }

        internal Fields Sample(int index)
        {
            var offset = index * Stride;
            return new Fields
            {
                Year = BitConverter.ToInt32(_bytes, offset),
                Month = BitConverter.ToInt32(_bytes, offset + 4),
                Day = BitConverter.ToInt32(_bytes, offset + 8),
                Hour = BitConverter.ToInt32(_bytes, offset + 12),
                Minute = BitConverter.ToDouble(_bytes, offset + 16),
                Hoy = BitConverter.ToDouble(_bytes, offset + 72),
            };
        }

        internal DateTime Moment(int index)
        {
            var sample = Sample(index);
            var seconds = (long)Math.Round(sample.Minute * 60.0 * 1.0e6);
            return new DateTime(sample.Year, sample.Month, sample.Day, sample.Hour,
                0, 0, DateTimeKind.Unspecified).AddTicks(seconds * 10L);
        }

        /// <summary>Unit vector toward the sun at this sample (1.7.0).</summary>
        internal Vector3d Direction(int index)
        {
            var offset = index * Stride;
            return new Vector3d(
                BitConverter.ToDouble(_bytes, offset + 40),
                BitConverter.ToDouble(_bytes, offset + 48),
                BitConverter.ToDouble(_bytes, offset + 56));
        }

        /// <summary>Global horizontal illuminance (lux) at this sample.</summary>
        internal double Illuminance(int index)
        {
            return BitConverter.ToDouble(_bytes, index * Stride + 64);
        }

        /// <summary>Same text as Python's datetime.isoformat().</summary>
        internal string IsoTime(int index)
        {
            var moment = Moment(index);
            return moment.Microsecond == 0
                ? moment.ToString("yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture)
                : moment.ToString("yyyy-MM-ddTHH:mm:ss.ffffff",
                    CultureInfo.InvariantCulture);
        }
    }
}
