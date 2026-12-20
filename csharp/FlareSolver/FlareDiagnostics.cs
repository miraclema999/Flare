using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace FlareSolver
{
    public sealed class SolveDiagnosticsResult
    {
        public ulong? Generated;
        public ulong? Traced;
        public ulong? SequenceMatched;
        public ulong? ValidFields;
        public ulong? Unique;
        public ulong? DiskAccepted;
        public ulong? Stored;
        public ulong? Summarized;
        public uint SampleCount;
        public ulong DroppedSamples;
    }

    public sealed class DiagnosticExportResult
    {
        public string Path = string.Empty;
        public uint RowCount;
        public ulong DroppedSamples;
    }

    public sealed class AdaptiveSamplingResult
    {
        public bool Enabled;
        public bool Stable;
        public bool Incomplete;
        public uint RoundCount;
        public ulong BaselineRays;
        public ulong SupplementalRays;
        public ulong TotalRays;
    }

    public static unsafe partial class FlareReaders
    {
        private const uint DiagGenerated = 1u << 0;
        private const uint DiagTraced = 1u << 1;
        private const uint DiagSequenceMatched = 1u << 2;
        private const uint DiagValidFields = 1u << 3;
        private const uint DiagUnique = 1u << 4;
        private const uint DiagDiskAccepted = 1u << 5;
        private const uint DiagStored = 1u << 6;
        private const uint DiagSummarized = 1u << 7;

        internal static SolveDiagnosticsResult ReadNativeDiagnostics(FlareResult result)
        {
            FlareNative.EnsureAbi();
            if (FlareNative.flare_solve_diagnostics_abi() != 1)
            {
                throw new FlareAbiException("flare_solve_diagnostics_abi must be 1");
            }
            var native = new FlareSolveDiagnosticsV1
            {
                StructSize = (uint)Marshal.SizeOf<FlareSolveDiagnosticsV1>(),
            };
            FlareNative.Check(FlareNative.flare_events_diagnostics_v1(
                result.Events.DangerousGetHandle(), &native));
            return new SolveDiagnosticsResult
            {
                Generated = (native.AvailableMask & DiagGenerated) != 0 ? native.Generated : (ulong?)null,
                Traced = (native.AvailableMask & DiagTraced) != 0 ? native.Traced : (ulong?)null,
                SequenceMatched = (native.AvailableMask & DiagSequenceMatched) != 0 ? native.SequenceMatched : (ulong?)null,
                ValidFields = (native.AvailableMask & DiagValidFields) != 0 ? native.ValidFields : (ulong?)null,
                Unique = (native.AvailableMask & DiagUnique) != 0 ? native.Unique : (ulong?)null,
                DiskAccepted = (native.AvailableMask & DiagDiskAccepted) != 0 ? native.DiskAccepted : (ulong?)null,
                Stored = (native.AvailableMask & DiagStored) != 0 ? native.Stored : (ulong?)null,
                Summarized = (native.AvailableMask & DiagSummarized) != 0 ? native.Summarized : (ulong?)null,
                SampleCount = native.SampleCount,
                DroppedSamples = native.DroppedSamples,
            };
        }

        internal static AdaptiveSamplingResult ReadAdaptiveSampling(FlareResult result)
        {
            var native = new FlareAdaptiveSamplingInfoV1
            {
                StructSize = (uint)Marshal.SizeOf<FlareAdaptiveSamplingInfoV1>(),
            };
            FlareNative.Check(FlareNative.flare_events_adaptive_sampling_v1(
                result.Events.DangerousGetHandle(), &native));
            return new AdaptiveSamplingResult
            {
                Enabled = native.Enabled != 0,
                Stable = native.Stable != 0,
                Incomplete = native.Incomplete != 0,
                RoundCount = native.RoundCount,
                BaselineRays = native.BaselineRays,
                SupplementalRays = native.SupplementalRays,
                TotalRays = native.BaselineRays + native.SupplementalRays,
            };
        }

        public static AdaptiveSamplingResult ReadAdaptiveSampling(string runId)
        {
            return ReadAdaptiveSampling(Require(runId));
        }

        public static SolveDiagnosticsResult ReadSolveDiagnostics(string runId)
        {
            return ReadNativeDiagnostics(Require(runId));
        }

        public static DiagnosticExportResult ExportDiagnosticSamples(string runId, string outputPath)
        {
            var result = Require(runId);
            var diagnostics = ReadNativeDiagnostics(result);
            using (var writer = new StreamWriter(outputPath, false, new UTF8Encoding(false)))
            {
                for (uint index = 0; index < diagnostics.SampleCount; index++)
                {
                    nuint required;
                    FlareNative.Check(FlareNative.flare_event_diagnostic_sample_json(
                        result.Events.DangerousGetHandle(), index, (byte*)null, 0, out required));
                    var bytes = new byte[(int)required];
                    nuint written;
                    fixed (byte* pointer = bytes)
                    {
                        FlareNative.Check(FlareNative.flare_event_diagnostic_sample_json(
                            result.Events.DangerousGetHandle(), index, pointer,
                            (nuint)bytes.Length, out written));
                    }
                    writer.WriteLine(Encoding.UTF8.GetString(bytes, 0, (int)written));
                }
            }
            return new DiagnosticExportResult
            {
                Path = outputPath,
                RowCount = diagnostics.SampleCount,
                DroppedSamples = diagnostics.DroppedSamples,
            };
        }
    }
}
