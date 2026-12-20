using System;
using System.Collections.Generic;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>1.7.3: one detector's native 100% geometry aggregate.</summary>
    public class GeometryDetailRow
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
        public double S3MaxLspecCdm2;
        public double S3NoexemptMaxDailyMin;
        public double S3NoexemptAnnualHr;
        public bool S3RoadFail;
        public bool S3NoexemptPass;
    }

    [Obsolete("Use GeometryDetailRow and FlareReaders.ReadGeometryDetails.")]
    public sealed class DetectorGeomMetricsRow : GeometryDetailRow
    {
        public DetectorGeomMetricsRow()
        {
        }

        internal DetectorGeomMetricsRow(GeometryDetailRow source)
        {
            EventCount = source.EventCount;
            TwoBounceEventCount = source.TwoBounceEventCount;
            NegElevEventCount = source.NegElevEventCount;
            MinDistM = source.MinDistM;
            MeanFFill = source.MeanFFill;
            MeanLog10OmegaRatio = source.MeanLog10OmegaRatio;
            MinThetaViewDeg = source.MinThetaViewDeg;
            MeanThetaElevDeg = source.MeanThetaElevDeg;
            MinThetaElevDeg = source.MinThetaElevDeg;
            MinThetaSunDeg = source.MinThetaSunDeg;
            MaxNPanels = source.MaxNPanels;
            S3MaxLspecCdm2 = source.S3MaxLspecCdm2;
            S3NoexemptMaxDailyMin = source.S3NoexemptMaxDailyMin;
            S3NoexemptAnnualHr = source.S3NoexemptAnnualHr;
            S3RoadFail = source.S3RoadFail;
            S3NoexemptPass = source.S3NoexemptPass;
        }
    }

    /// <summary>1.7.3: public Annual projection (same columns as the battery).</summary>
    public class AnnualDetailResult
    {
        public int DetectorCount;
        public int GroupCount;
        /// <summary>Caller-requested catalog-index stride.</summary>
        public int RequestedTimeStride = 1;
        /// <summary>
        /// Actual stride used. Formal reads use 1; Full exploratory reads use
        /// the requested stride instead of silently downgrading.
        /// </summary>
        public int EffectiveTimeStride = 1;
        public double[] TotalMinutes = Array.Empty<double>();
        public double[] SlightMinutes = Array.Empty<double>();
        public double[] StrongMinutes = Array.Empty<double>();
        public double[] RuleQualifiedMinutes = Array.Empty<double>();
        public float[] MaxB = Array.Empty<float>();
        public uint[] TargetTypes = Array.Empty<uint>();
        /// <summary>1.12.4: target ids in the same order as the group arrays.</summary>
        public string[] TargetIds = Array.Empty<string>();
        /// <summary>1.12.4: target id per detector in detector order.</summary>
        public string[] DetectorTargetIds = Array.Empty<string>();
        /// <summary>1.12.4: detector positions in detector order.</summary>
        public Point3d[] Points = Array.Empty<Point3d>();
        public uint[] Over30Counts = Array.Empty<uint>();
        public double[] MaxContinuousMinutes = Array.Empty<double>();
        public byte[] Prohibited = Array.Empty<byte>();
        public double[] MaxDailyMinutes = Array.Empty<double>();
        public double[] AnnualHours = Array.Empty<double>();
        /// <summary>1.9.8 S2: duration failure (strictly > 30 min), per group.</summary>
        public byte[] S2TimeFail = Array.Empty<byte>();
        /// <summary>1.9.8 S2: any event reaches its luminance tier, per group.</summary>
        public byte[] S2LuminanceFail = Array.Empty<byte>();
        /// <summary>1.9.8 S2: !(time_fail OR luminance_fail), per group.</summary>
        public byte[] S2Pass = Array.Empty<byte>();
        public double[] S2TimeMaxContMin = Array.Empty<double>();
        public float[] S2PeakBApplicable = Array.Empty<float>();
        public float[] S2PeakBViolation = Array.Empty<float>();
        public string RuleVersion = string.Empty;
        public uint[] RuleVersionCode = Array.Empty<uint>();
        public byte[] Applicability = Array.Empty<byte>();
        public byte[] CoverageStatus = Array.Empty<byte>();
        public byte[] EvaluationVerdict = Array.Empty<byte>();
        public byte[] EvidenceStatus = Array.Empty<byte>();
        public ulong[] AcceptedTotal = Array.Empty<ulong>();
        public ulong[] RetainedRows = Array.Empty<ulong>();
        public ulong[] SummarizedTotal = Array.Empty<ulong>();
        public double[] S2PeakB0To15 = Array.Empty<double>();
        public double[] S2PeakB15To30 = Array.Empty<double>();
        public double[] S2WorstB = Array.Empty<double>();
        public double[] S2WorstLimit = Array.Empty<double>();
        public double[] S2WorstExcessRatio = Array.Empty<double>();
        public double[] S2WorstElevationDeg = Array.Empty<double>();
        public uint[] S2WorstDetector = Array.Empty<uint>();
        public uint[] S2WorstSequence = Array.Empty<uint>();
        public uint[] S2WorstTimeIndex = Array.Empty<uint>();
        public uint[] S2WorstFirstFace = Array.Empty<uint>();
        public byte[] S2WorstTier = Array.Empty<byte>();
        public uint[] S2WorstSourceMesh = Array.Empty<uint>();
        public uint[] S2WorstSourceMeshFace = Array.Empty<uint>();
        public long[] S2WorstSegmentStartMicroseconds = Array.Empty<long>();
        public long[] S2WorstSegmentEndMicroseconds = Array.Empty<long>();
        public uint[] SegmentTargets = Array.Empty<uint>();
        public long[] SegmentStarts = Array.Empty<long>();
        public long[] SegmentEnds = Array.Empty<long>();
        public double[] SegmentMinutes = Array.Empty<double>();
    }

    [Obsolete("Use AnnualDetailResult and FlareReaders.ReadAnnualDetails(...).")]
    public sealed class AnnualResult : AnnualDetailResult
    {
        public AnnualResult()
        {
        }

        internal AnnualResult(AnnualDetailResult source)
        {
            DetectorCount = source.DetectorCount;
            GroupCount = source.GroupCount;
            RequestedTimeStride = source.RequestedTimeStride;
            EffectiveTimeStride = source.EffectiveTimeStride;
            TargetIds = source.TargetIds;
            DetectorTargetIds = source.DetectorTargetIds;
            Points = source.Points;
            TotalMinutes = source.TotalMinutes;
            SlightMinutes = source.SlightMinutes;
            StrongMinutes = source.StrongMinutes;
            RuleQualifiedMinutes = source.RuleQualifiedMinutes;
            MaxB = source.MaxB;
            TargetTypes = source.TargetTypes;
            Over30Counts = source.Over30Counts;
            MaxContinuousMinutes = source.MaxContinuousMinutes;
            Prohibited = source.Prohibited;
            MaxDailyMinutes = source.MaxDailyMinutes;
            AnnualHours = source.AnnualHours;
            S2TimeFail = source.S2TimeFail;
            S2LuminanceFail = source.S2LuminanceFail;
            S2Pass = source.S2Pass;
            S2TimeMaxContMin = source.S2TimeMaxContMin;
            S2PeakBApplicable = source.S2PeakBApplicable;
            S2PeakBViolation = source.S2PeakBViolation;
            RuleVersion = source.RuleVersion;
            RuleVersionCode = source.RuleVersionCode;
            Applicability = source.Applicability;
            CoverageStatus = source.CoverageStatus;
            EvaluationVerdict = source.EvaluationVerdict;
            EvidenceStatus = source.EvidenceStatus;
            AcceptedTotal = source.AcceptedTotal;
            RetainedRows = source.RetainedRows;
            SummarizedTotal = source.SummarizedTotal;
            S2PeakB0To15 = source.S2PeakB0To15;
            S2PeakB15To30 = source.S2PeakB15To30;
            S2WorstB = source.S2WorstB;
            S2WorstLimit = source.S2WorstLimit;
            S2WorstExcessRatio = source.S2WorstExcessRatio;
            S2WorstElevationDeg = source.S2WorstElevationDeg;
            S2WorstDetector = source.S2WorstDetector;
            S2WorstSequence = source.S2WorstSequence;
            S2WorstTimeIndex = source.S2WorstTimeIndex;
            S2WorstFirstFace = source.S2WorstFirstFace;
            S2WorstTier = source.S2WorstTier;
            S2WorstSourceMesh = source.S2WorstSourceMesh;
            S2WorstSourceMeshFace = source.S2WorstSourceMeshFace;
            S2WorstSegmentStartMicroseconds = source.S2WorstSegmentStartMicroseconds;
            S2WorstSegmentEndMicroseconds = source.S2WorstSegmentEndMicroseconds;
            SegmentTargets = source.SegmentTargets;
            SegmentStarts = source.SegmentStarts;
            SegmentEnds = source.SegmentEnds;
            SegmentMinutes = source.SegmentMinutes;
        }
    }

    /// <summary>1.7.3: public Disability Glare projection.</summary>
    public class S4DetailResult
    {
        public int Count;
        public double[] MaxLv = Array.Empty<double>();
        public double[] MaxTi = Array.Empty<double>();
        public double[] PeakIrradiance = Array.Empty<double>();
        public double[] ExceededMinutes = Array.Empty<double>();
        public double[] ExceededPct = Array.Empty<double>();
        public double[] ExemptedMinutes = Array.Empty<double>();
        public double[] MaxDailyExceededMinutes = Array.Empty<double>();
        public double[] RawExceededMinutes = Array.Empty<double>();
        public double[] MaxDailyRawExceededMinutes = Array.Empty<double>();
        public double[] MaxDailyExemptedMinutes = Array.Empty<double>();
        public double[] PeakProjectedIrradiance = Array.Empty<double>();
        public byte[] ProjectionStatus = Array.Empty<byte>();
        /// <summary>1.12.4: per-detector target ids/types and positions.</summary>
        public string[] TargetIds = Array.Empty<string>();
        public byte[] TargetTypes = Array.Empty<byte>();
        public Point3d[] Points = Array.Empty<Point3d>();
    }

    [Obsolete("Use S4DetailResult and FlareReaders.ReadS4Details(...), or ReadS4Window/ReadS4Road.")]
    public sealed class DisabilityResult : S4DetailResult
    {
        public DisabilityResult()
        {
        }

        internal DisabilityResult(S4DetailResult source)
        {
            Count = source.Count;
            TargetIds = source.TargetIds;
            TargetTypes = source.TargetTypes;
            Points = source.Points;
            MaxLv = source.MaxLv;
            MaxTi = source.MaxTi;
            PeakIrradiance = source.PeakIrradiance;
            ExceededMinutes = source.ExceededMinutes;
            ExceededPct = source.ExceededPct;
            ExemptedMinutes = source.ExemptedMinutes;
            MaxDailyExceededMinutes = source.MaxDailyExceededMinutes;
            RawExceededMinutes = source.RawExceededMinutes;
            MaxDailyRawExceededMinutes = source.MaxDailyRawExceededMinutes;
            MaxDailyExemptedMinutes = source.MaxDailyExemptedMinutes;
            PeakProjectedIrradiance = source.PeakProjectedIrradiance;
            ProjectionStatus = source.ProjectionStatus;
        }
    }

    /// <summary>
    /// 1.7.3 public read-only API for downstream experiment scripts. The run
    /// must still be present in the in-process result store (the last 8 runs).
    /// </summary>
    public static unsafe partial class FlareReaders
    {
        private static FlareResult Require(string runId)
        {
            var result = FlareResultStore.Get(runId);
            if (result == null)
            {
                throw new InvalidOperationException(string.Format(
                    "Unknown run_id '{0}'. The session store keeps the last 8 " +
                    "results; rerun the C# Solver if it was evicted.", runId));
            }
            // 1.8.0: geometry, all four Annual standards and the six canonical
            // Disability presets are available on a summary handle. Readers that
            // still need raw events (HOY / Minute Series / Face Luminance) throw
            // their own precise native error.
            return result;
        }

        [Obsolete("Use GeometryDetailRow[] ReadGeometryDetails(runId, timeStride).")]
        public static DetectorGeomMetricsRow[] ReadDetectorGeometryMetrics(
            string runId, int timeStride = 1)
        {
            var details = ReadGeometryDetailsCore(runId, timeStride);
            var rows = new DetectorGeomMetricsRow[details.Length];
            for (var index = 0; index < details.Length; index++)
            {
                rows[index] = new DetectorGeomMetricsRow(details[index]);
            }
            return rows;
        }

        [Obsolete("Use ReadAnnualDetails(runId, standardCode, 1, includeSegments).")]
        public static AnnualResult ReadAnnualWithStandardStrided(
            string runId, int standardCode, int timeStride = 1,
            bool includeSegments = true)
        {
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            if (timeStride > 1)
            {
                throw new ArgumentException(
                    "Formal Annual/S2 reads always use stride 1; use " +
                    "ReadAnnualDetails with timeStride > 1 for exploratory " +
                    "time-step subsampling.", nameof(timeStride));
            }
            return new AnnualResult(ReadAnnualDetailsCore(
                runId, standardCode, 1, includeSegments));
        }

        [Obsolete("Use ReadAnnualDetails(runId, standardCode, timeStride, includeSegments).")]
        public static AnnualResult ReadAnnualWithStandardExploratoryStrided(
            string runId, int standardCode, int timeStride,
            bool includeSegments = true)
        {
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            return new AnnualResult(ReadAnnualDetailsCore(
                runId, standardCode, timeStride, includeSegments));
        }

        internal static (uint[] Mesh, uint[] Face) MapSourceFaces(
            FlareResult result, uint[] flatFaces)
        {
            var meshes = new uint[flatFaces.Length];
            var faces = new uint[flatFaces.Length];
            for (var index = 0; index < flatFaces.Length; index++)
            {
                meshes[index] = uint.MaxValue;
                faces[index] = uint.MaxValue;
                var flat = flatFaces[index];
                var offsets = result.Scene?.FaceOffsets;
                if (flat == uint.MaxValue || offsets == null || offsets.Length == 0
                    || flat >= (uint)result.SourceFaceCount)
                {
                    continue;
                }
                var mesh = Array.BinarySearch(offsets, flat);
                if (mesh < 0)
                {
                    mesh = ~mesh - 1;
                }
                if (mesh < 0 || mesh >= offsets.Length)
                {
                    continue;
                }
                meshes[index] = (uint)mesh;
                faces[index] = flat - offsets[mesh];
            }
            return (meshes, faces);
        }

        /// <summary>
        /// Sorted unique target-id grouping, identical to the Annual battery.
        /// Kept here so the public readers do not depend on a GH component.
        /// </summary>
        private static (uint[] Indices, byte[] Types) BuildGroups(FlareResult result)
        {
            var ids = result.TargetIds ?? Array.Empty<string>();
            var kinds = result.TargetTypes ?? Array.Empty<byte>();
            if (ids.Length != result.DetectorCount || kinds.Length != result.DetectorCount)
            {
                throw new InvalidOperationException(
                    "Stored target ids/types do not match the detector count.");
            }
            var seen = new Dictionary<string, int>(StringComparer.Ordinal);
            var ordered = new List<string>();
            for (var detector = 0; detector < ids.Length; detector++)
            {
                if (seen.ContainsKey(ids[detector]))
                {
                    continue;
                }
                seen[ids[detector]] = ordered.Count;
                ordered.Add(ids[detector]);
            }
            ordered.Sort(StringComparer.Ordinal);
            seen.Clear();
            for (var slot = 0; slot < ordered.Count; slot++)
            {
                seen[ordered[slot]] = slot;
            }
            var types = new byte[ordered.Count];
            for (var slot = 0; slot < types.Length; slot++)
            {
                types[slot] = 255;
            }
            var indices = new uint[result.DetectorCount];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var group = seen[ids[detector]];
                indices[detector] = (uint)group;
                var kind = kinds[detector] == 1 ? (byte)1 : (byte)0;
                if (types[group] == 255)
                {
                    types[group] = kind;
                }
                else if (types[group] != kind)
                {
                    throw new InvalidOperationException(string.Format(
                        "Target ID '{0}' has conflicting target_types (window vs driver).",
                        ids[detector]));
                }
            }
            return (indices, types);
        }

        [Obsolete("Use ReadS4Details(...) for raw rows, or ReadS4Window/ReadS4Road for GH-aligned outputs.")]
        public static DisabilityResult ReadDisabilityStrided(
            string runId, int model, double age, double pigmentation,
            double lvThreshold, double adaptationLb = 5.0,
            bool exemptDirectSun = false, int timeStride = 1)
        {
            return new DisabilityResult(ReadS4DetailsCore(
                runId, model, age, pigmentation, lvThreshold, adaptationLb,
                exemptDirectSun, timeStride));
        }
    }
}
