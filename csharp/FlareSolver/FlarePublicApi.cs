using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using Rhino.Geometry;

namespace FlareSolver
{
    // ---------------------------------------------------------------------
    // Public API aligned with the current Grasshopper S-battery outputs.
    // These methods intentionally reuse the same internal readers/grouping
    // as the GH components so values, status codes, segment tables, domain
    // filtering and formatted evidence strings stay identical.
    // ---------------------------------------------------------------------

    /// <summary>Flare Annual Basis outputs (Flare Annual Basis component).</summary>
    public sealed class AnnualBasisResult
    {
        public string[] TargetIds = Array.Empty<string>();
        public string[] TargetTypes = Array.Empty<string>();
        public Point3d[] Points = Array.Empty<Point3d>();
        public double[] TotalMinutes = Array.Empty<double>();
        public double[] SlightMinutes = Array.Empty<double>();
        public double[] StrongMinutes = Array.Empty<double>();
        public double[] MaxB = Array.Empty<double>();
        public string[] DetectorTargetIds = Array.Empty<string>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    /// <summary>Common segment output fields shared by S1/S2/S3 window and road batteries.</summary>
    public abstract class AnnualSegmentResultBase
    {
        public string[] SegmentTargets = Array.Empty<string>();
        public string[] SegmentTypes = Array.Empty<string>();
        public string[] SegmentStarts = Array.Empty<string>();
        public string[] SegmentEnds = Array.Empty<string>();
        public double[] SegmentMinutes = Array.Empty<double>();
        public string[] SegmentStartTrueSolar = Array.Empty<string>();
        public string[] SegmentEndTrueSolar = Array.Empty<string>();
    }

    public sealed class S1WindowResult : AnnualSegmentResultBase
    {
        public int[] Status = Array.Empty<int>();
        public bool[] Pass = Array.Empty<bool>();
        public string[] TargetIds = Array.Empty<string>();
        public int[] Over30Counts = Array.Empty<int>();
        public double[] MaxContinuousMinutes = Array.Empty<double>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S1S2RoadResult : AnnualSegmentResultBase
    {
        public int[] Status = Array.Empty<int>();
        public bool[] Pass = Array.Empty<bool>();
        public string[] TargetIds = Array.Empty<string>();
        public bool[] DriverProhibited = Array.Empty<bool>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S2WindowResult : AnnualSegmentResultBase
    {
        public int[] Status = Array.Empty<int>();
        public bool[] Pass = Array.Empty<bool>();
        public string[] TargetIds = Array.Empty<string>();
        public bool[] TimeFail = Array.Empty<bool>();
        public bool[] LuminanceFail = Array.Empty<bool>();
        public double[] TimeMaxContMin = Array.Empty<double>();
        public double[] PeakBApplicable = Array.Empty<double>();
        public double[] PeakBViolation = Array.Empty<double>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S2EvidenceResult
    {
        public string[] TargetIds = Array.Empty<string>();
        public int[] EvidenceStatus = Array.Empty<int>();
        public double[] PeakB0To15 = Array.Empty<double>();
        public double[] PeakB15To30 = Array.Empty<double>();
        public double[] WorstB = Array.Empty<double>();
        public double[] WorstLimit = Array.Empty<double>();
        public double[] WorstExcessRatio = Array.Empty<double>();
        public double[] WorstElevationDeg = Array.Empty<double>();
        public int[] WorstTier = Array.Empty<int>();
        public int[] WorstDetector = Array.Empty<int>();
        public int[] WorstSequence = Array.Empty<int>();
        public int[] WorstTimeIndex = Array.Empty<int>();
        public string[] WorstTimeLST = Array.Empty<string>();
        public string[] WorstTimeAT = Array.Empty<string>();
        public int[] WorstFirstFace = Array.Empty<int>();
        public int[] WorstSourceMesh = Array.Empty<int>();
        public int[] WorstSourceMeshFace = Array.Empty<int>();
        public string[] WorstSegmentStartLST = Array.Empty<string>();
        public string[] WorstSegmentEndLST = Array.Empty<string>();
        public string[] WorstSegmentStartAT = Array.Empty<string>();
        public string[] WorstSegmentEndAT = Array.Empty<string>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S3WindowResult : AnnualSegmentResultBase
    {
        public int[] Status = Array.Empty<int>();
        public bool[] Pass = Array.Empty<bool>();
        public string[] TargetIds = Array.Empty<string>();
        public double[] MaxDailyMinutes = Array.Empty<double>();
        public double[] AnnualHours = Array.Empty<double>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S3RoadResult
    {
        public int[] Status = Array.Empty<int>();
        public bool[] Pass = Array.Empty<bool>();
        public Point3d[] Points = Array.Empty<Point3d>();
        public double[] MaxLspecCdm2 = Array.Empty<double>();
        public bool[] S3RoadFail = Array.Empty<bool>();
        public double[] NoexemptMaxDailyMinutes = Array.Empty<double>();
        public double[] NoexemptAnnualHours = Array.Empty<double>();
        public bool[] NoexemptPass = Array.Empty<bool>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public sealed class S4Result
    {
        public double[] MaxLv = Array.Empty<double>();
        public double[] MaxTI = Array.Empty<double>();
        public double[] PeakIrradiance = Array.Empty<double>();
        public double[] ExceededMinutes = Array.Empty<double>();
        public double[] ExceededPct = Array.Empty<double>();
        public Point3d[] Points = Array.Empty<Point3d>();
        public double[] ExemptedMinutes = Array.Empty<double>();
        public double[] MaxDailyExceededMinutes = Array.Empty<double>();
        public double[] RawExceededMinutes = Array.Empty<double>();
        public double[] MaxDailyRawExceededMinutes = Array.Empty<double>();
        public double[] MaxDailyExemptedMinutes = Array.Empty<double>();
        public double[] PeakProjectedIrradiance = Array.Empty<double>();
        public int[] ProjectionStatus = Array.Empty<int>();
        public string Report = string.Empty;
        internal double ReadSeconds;
    }

    public static unsafe partial class FlareReaders
    {
        private static T[] CopyArray<T>(T[] source)
        {
            return source == null || source.Length == 0
                ? Array.Empty<T>()
                : (T[])source.Clone();
        }

        private static Point3d[] CopyDetectorPoints(FlareResult result)
        {
            var points = result.Points ?? Array.Empty<Point3d>();
            if (points.Length == result.DetectorCount)
            {
                return (Point3d[])points.Clone();
            }
            var copy = new Point3d[result.DetectorCount];
            Array.Copy(points, copy, Math.Min(points.Length, copy.Length));
            return copy;
        }

        private static string StatusLine(int[] status)
        {
            return string.Format(CultureInfo.InvariantCulture,
                "PASS {0} / FAIL {1} / N/A {2} / UNKNOWN {3}",
                BatteryStatus.Count(status, BatteryStatus.Pass),
                BatteryStatus.Count(status, BatteryStatus.Fail),
                BatteryStatus.Count(status, BatteryStatus.NotApplicable),
                BatteryStatus.Count(status, BatteryStatus.Unknown));
        }

        /// <summary>
        /// Flare Annual Basis outputs in the exact GH target order/typing:
        /// Full runs sort unique target ids ordinally; Summary runs keep
        /// detector order and require one unique target id per detector.
        /// </summary>
        public static AnnualBasisResult ReadAnnualBasis(string runId)
        {
            var data = AnnualBatteryData.Read(runId, 0, false,
                includeAssessment: false);
            var result = data.Result;
            var annual = data.RequireAnnual();
            var groups = data.Groups;
            var detectorIds = new string[result.DetectorCount];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var group = groups.Indices[detector];
                detectorIds[detector] = group < (uint)groups.Count
                    ? groups.Ids[group] : string.Empty;
            }
            var types = new string[groups.Count];
            for (var group = 0; group < types.Length; group++)
            {
                types[group] = groups.TypeName(group);
            }
            var maxB = new double[annual.MaxB.Length];
            for (var index = 0; index < maxB.Length; index++)
            {
                maxB[index] = annual.MaxB[index];
            }
            var windows = 0;
            var drivers = 0;
            foreach (var type in types)
            {
                if (type == "driver") drivers++;
                else windows++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare Annual Basis 1.12.6 (standard-independent)");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; storage: {1}; detectors: {2}; targets: {3} " +
                "({4} window, {5} driver).",
                result.RunId, result.IsSummaryOnly ? "Summary-only" : "Full",
                result.DetectorCount, groups.Count, windows, drivers).AppendLine();
            report.AppendLine(
                "Target ids define the canonical row order used by every Flare " +
                "S battery. Full runs use ordinal-sorted unique ids; summary runs " +
                "keep detector order (one unique target per detector).");
            report.AppendLine(
                "total_minutes / slight_minutes / strong_minutes / max_B are " +
                "all-event measurements and do not select an S1-S4 rule; use an " +
                "S battery for rule-qualified status and durations.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new AnnualBasisResult
            {
                TargetIds = CopyArray(groups.Ids),
                TargetTypes = types,
                Points = CopyDetectorPoints(result),
                TotalMinutes = CopyArray(annual.TotalMinutes),
                SlightMinutes = CopyArray(annual.SlightMinutes),
                StrongMinutes = CopyArray(annual.StrongMinutes),
                MaxB = maxB,
                DetectorTargetIds = detectorIds,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        /// <summary>Flare S1 Window outputs (window targets; driver rows N/A status 2).</summary>
        public static S1WindowResult ReadS1Window(string runId,
            bool includeSegments = false)
        {
            var data = AnnualBatteryData.Read(runId, 1, includeSegments);
            var annual = data.RequireAnnual();
            var assessment = data.RequireAssessment();
            var count = data.Groups.Count;
            var status = new int[count];
            var over30 = new int[count];
            var maxContinuous = new double[count];
            for (var group = 0; group < count; group++)
            {
                var inDomain = data.Groups.Types[group] == 0;
                status[group] = BatteryStatus.FromNative(
                    assessment.EvaluationVerdict[group],
                    assessment.CoverageStatus[group], inDomain);
                if (inDomain)
                {
                    over30[group] = (int)annual.Over30Counts[group];
                    maxContinuous[group] = annual.MaxContinuousMinutes[group];
                }
            }
            var segments = SegmentTable.Build(data,
                group => data.Groups.Types[group] == 0);
            var windows = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] != BatteryStatus.NotApplicable) windows++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S1 Window 1.12.6 (CN National)");
            report.AppendLine("Rule: GB 55016-2021 / GB/T 18091-2015 window: " +
                "reflected elevation 0-45 deg, no luminance gate; a continuous " +
                "qualified run strictly longer than 30 min fails (30.0 min equals " +
                "pass). Drivers follow the separate S1/S2 Road battery.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; targets: {1} ({2} window in domain); " +
                "include_segments_={3}; published segments: {4}.",
                data.Result.RunId, count, windows,
                includeSegments ? "True" : "False",
                segments.Targets.Length).AppendLine();
            BatteryStatus.AppendSummary(report, status);
            report.AppendLine(AnnualBatteryText.TargetOrderNote);
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new S1WindowResult
            {
                Status = status,
                Pass = BatteryStatus.PassFlags(status),
                TargetIds = CopyArray(data.Groups.Ids),
                Over30Counts = over30,
                MaxContinuousMinutes = maxContinuous,
                SegmentTargets = segments.Targets,
                SegmentTypes = segments.Types,
                SegmentStarts = segments.Starts,
                SegmentEnds = segments.Ends,
                SegmentMinutes = segments.Minutes,
                SegmentStartTrueSolar = segments.StartAt,
                SegmentEndTrueSolar = segments.EndAt,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        /// <summary>Flare S1/S2 Road outputs (driver targets; window rows N/A status 2).</summary>
        public static S1S2RoadResult ReadS1S2Road(string runId,
            bool includeSegments = false)
        {
            // S1 (standard 1) and S2 (standard 2) share the same driver bit.
            var data = AnnualBatteryData.Read(runId, 1, includeSegments);
            var annual = data.RequireAnnual();
            var assessment = data.RequireAssessment();
            var count = data.Groups.Count;
            var status = new int[count];
            var prohibited = new bool[count];
            for (var group = 0; group < count; group++)
            {
                var inDomain = data.Groups.Types[group] == 1;
                status[group] = BatteryStatus.FromNative(
                    assessment.EvaluationVerdict[group],
                    assessment.CoverageStatus[group], inDomain);
                if (inDomain)
                {
                    prohibited[group] = annual.Prohibited[group] != 0;
                }
            }
            var segments = SegmentTable.Build(data,
                group => data.Groups.Types[group] == 1);
            var drivers = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] != BatteryStatus.NotApplicable) drivers++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S1/S2 Road 1.12.6 (driver prohibition)");
            report.AppendLine("Rule: S1 and S2 share the same driver prohibition: " +
                "severity >= slight, |horizontal| <= 30 deg, vertical 0-20 deg " +
                "upward (negative depression rejected), finite first-hit distance " +
                ">= minimum (no 100 m cap since 1.10.0). Driver intervals merge " +
                "across day boundaries; any qualifying interval fails. Window " +
                "targets use S1/S2 Window batteries and stay N/A here.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; targets: {1} ({2} driver in domain); " +
                "include_segments_={3}; published intervals: {4}.",
                data.Result.RunId, count, drivers,
                includeSegments ? "True" : "False",
                segments.Targets.Length).AppendLine();
            BatteryStatus.AppendSummary(report, status);
            report.AppendLine(AnnualBatteryText.TargetOrderNote);
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new S1S2RoadResult
            {
                Status = status,
                Pass = BatteryStatus.PassFlags(status),
                TargetIds = CopyArray(data.Groups.Ids),
                DriverProhibited = prohibited,
                SegmentTargets = segments.Targets,
                SegmentTypes = segments.Types,
                SegmentStarts = segments.Starts,
                SegmentEnds = segments.Ends,
                SegmentMinutes = segments.Minutes,
                SegmentStartTrueSolar = segments.StartAt,
                SegmentEndTrueSolar = segments.EndAt,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        /// <summary>Flare S2 Window outputs (window targets; driver rows N/A status 2).</summary>
        public static S2WindowResult ReadS2Window(string runId,
            bool includeSegments = false)
        {
            var data = AnnualBatteryData.Read(runId, 2, includeSegments);
            var assessment = data.RequireAssessment();
            var s2 = assessment.S2;
            var count = data.Groups.Count;
            var status = new int[count];
            var timeFail = new bool[count];
            var luminanceFail = new bool[count];
            var timeMax = new double[count];
            var peakApplicable = new double[count];
            var peakViolation = new double[count];
            for (var group = 0; group < count; group++)
            {
                var inDomain = data.Groups.Types[group] == 0;
                status[group] = BatteryStatus.FromNative(
                    assessment.EvaluationVerdict[group],
                    assessment.CoverageStatus[group], inDomain);
                if (!inDomain)
                {
                    continue;
                }
                timeFail[group] = s2.TimeFail[group] != 0;
                luminanceFail[group] = s2.LuminanceFail[group] != 0;
                timeMax[group] = s2.TimeMaxContMin[group];
                peakApplicable[group] = s2.PeakBApplicable[group];
                peakViolation[group] = s2.PeakBViolation[group];
            }
            var segments = SegmentTable.Build(data,
                group => data.Groups.Types[group] == 0);
            var windows = 0;
            var timeFails = 0;
            var luminanceFails = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] != BatteryStatus.NotApplicable) windows++;
                if (timeFail[index]) timeFails++;
                if (luminanceFail[index]) luminanceFails++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S2 Window 1.12.6 (CN Shanghai 2024)");
            report.AppendLine("Rule: failure = duration OR luminance. Duration: " +
                "continuous >30 min strictly (30.0 min equals pass) on reflected " +
                "elevation 0-45 deg. Luminance: signed detector -> first-hit " +
                "elevation [0,15) deg B >= 2000 cd/m2, [15,30] deg B >= 4000 " +
                "cd/m2 (equality fails); >30 deg duration only. No direct-sun " +
                "exemption and view theta is not substituted for elevation. " +
                "Drivers follow Flare S1/S2 Road.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; targets: {1} ({2} window in domain); " +
                "time_fail: {3}; luminance_fail: {4}; include_segments_={5}; " +
                "published segments: {6}.",
                data.Result.RunId, count, windows, timeFails, luminanceFails,
                includeSegments ? "True" : "False",
                segments.Targets.Length).AppendLine();
            BatteryStatus.AppendSummary(report, status);
            report.AppendLine(AnnualBatteryText.TargetOrderNote);
            report.AppendLine("Worst-event evidence (peaks, tiers, source face, " +
                "times and worst segment) is published by Flare S2 Evidence.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new S2WindowResult
            {
                Status = status,
                Pass = BatteryStatus.PassFlags(status),
                TargetIds = CopyArray(data.Groups.Ids),
                TimeFail = timeFail,
                LuminanceFail = luminanceFail,
                TimeMaxContMin = timeMax,
                PeakBApplicable = peakApplicable,
                PeakBViolation = peakViolation,
                SegmentTargets = segments.Targets,
                SegmentTypes = segments.Types,
                SegmentStarts = segments.Starts,
                SegmentEnds = segments.Ends,
                SegmentMinutes = segments.Minutes,
                SegmentStartTrueSolar = segments.StartAt,
                SegmentEndTrueSolar = segments.EndAt,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        private static int SignedIndex(uint value)
        {
            return value == uint.MaxValue ? -1 : (int)value;
        }

        /// <summary>Flare S2 Evidence outputs (all formatted evidence fields, same as GH).</summary>
        public static S2EvidenceResult ReadS2Evidence(string runId)
        {
            var data = AnnualBatteryData.Read(runId, 2, false);
            var result = data.Result;
            var assessment = data.RequireAssessment();
            var count = data.Groups.Count;
            var evidenceStatus = new int[count];
            var peak0 = new double[count];
            var peak15 = new double[count];
            var worstB = new double[count];
            var worstLimit = new double[count];
            var worstRatio = new double[count];
            var worstElevation = new double[count];
            var worstTier = new int[count];
            var worstDetector = new int[count];
            var worstSequence = new int[count];
            var worstTimeIndex = new int[count];
            var worstTimeLst = new string[count];
            var worstTimeAt = new string[count];
            var worstFirstFace = new int[count];
            var worstSourceMesh = new int[count];
            var worstSourceMeshFace = new int[count];
            var worstSegmentStartLst = new string[count];
            var worstSegmentEndLst = new string[count];
            var worstSegmentStartAt = new string[count];
            var worstSegmentEndAt = new string[count];
            var source = MapSourceFaces(result, assessment.WorstFirstFace);
            var catalog = CatalogTable.Read(
                result.Bundle.Catalog.DangerousGetHandle(),
                result.CatalogSamples);
            var yearStart = new DateTime(result.Year, 1, 1);
            for (var group = 0; group < count; group++)
            {
                var inDomain = data.Groups.Types[group] == 0;
                if (!inDomain)
                {
                    evidenceStatus[group] = 2;
                    peak0[group] = double.NaN;
                    peak15[group] = double.NaN;
                    worstB[group] = double.NaN;
                    worstLimit[group] = double.NaN;
                    worstRatio[group] = double.NaN;
                    worstElevation[group] = double.NaN;
                    worstTier[group] = 0;
                    worstDetector[group] = -1;
                    worstSequence[group] = -1;
                    worstTimeIndex[group] = -1;
                    worstTimeLst[group] = string.Empty;
                    worstTimeAt[group] = string.Empty;
                    worstFirstFace[group] = -1;
                    worstSourceMesh[group] = -1;
                    worstSourceMeshFace[group] = -1;
                    worstSegmentStartLst[group] = string.Empty;
                    worstSegmentEndLst[group] = string.Empty;
                    worstSegmentStartAt[group] = string.Empty;
                    worstSegmentEndAt[group] = string.Empty;
                    continue;
                }
                evidenceStatus[group] = assessment.EvidenceStatus[group];
                peak0[group] = assessment.PeakB0To15[group];
                peak15[group] = assessment.PeakB15To30[group];
                worstB[group] = assessment.WorstB[group];
                worstLimit[group] = assessment.WorstLimit[group];
                worstRatio[group] = assessment.WorstExcessRatio[group];
                worstElevation[group] = assessment.WorstElevationDeg[group];
                worstTier[group] = assessment.WorstTier[group];
                worstDetector[group] = SignedIndex(assessment.WorstDetector[group]);
                worstSequence[group] = SignedIndex(assessment.WorstSequence[group]);
                worstTimeIndex[group] = SignedIndex(assessment.WorstTimeIndex[group]);
                worstTimeLst[group] = string.Empty;
                worstTimeAt[group] = string.Empty;
                var time = assessment.WorstTimeIndex[group];
                if (time != uint.MaxValue && time < (uint)catalog.Count)
                {
                    worstTimeLst[group] = catalog.IsoTime((int)time);
                    var moment = catalog.Moment((int)time);
                    var microseconds = (moment - yearStart).Ticks / 10L;
                    worstTimeAt[group] = FlareTimeTools.TrueSolarText(
                        result, microseconds);
                }
                worstFirstFace[group] = SignedIndex(assessment.WorstFirstFace[group]);
                worstSourceMesh[group] = SignedIndex(source.Mesh[group]);
                worstSourceMeshFace[group] = SignedIndex(source.Face[group]);
                worstSegmentStartLst[group] = string.Empty;
                worstSegmentEndLst[group] = string.Empty;
                worstSegmentStartAt[group] = string.Empty;
                worstSegmentEndAt[group] = string.Empty;
                var start = assessment.WorstSegmentStartMicroseconds[group];
                var end = assessment.WorstSegmentEndMicroseconds[group];
                if (start != 0 || end != 0)
                {
                    worstSegmentStartLst[group] =
                        FlareTimeTools.IsoFromMicroseconds(result.Year, start);
                    worstSegmentEndLst[group] =
                        FlareTimeTools.IsoFromMicroseconds(result.Year, end);
                    worstSegmentStartAt[group] =
                        FlareTimeTools.TrueSolarText(result, start);
                    worstSegmentEndAt[group] =
                        FlareTimeTools.TrueSolarText(result, end);
                }
            }
            var ruleVersion = FlareNative.RuleVersion();
            var complete = 0;
            var incomplete = 0;
            var na = 0;
            var unsupported = 0;
            for (var index = 0; index < evidenceStatus.Length; index++)
            {
                switch (evidenceStatus[index])
                {
                    case 0: complete++; break;
                    case 1: incomplete++; break;
                    case 2: na++; break;
                    default: unsupported++; break;
                }
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S2 Evidence 1.12.6 (CN Shanghai 2024)");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Rule version: {0}; run: {1}; target rows: {2}.",
                ruleVersion, result.RunId, count).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Evidence status counts: {0} complete, {1} incomplete, " +
                "{2} N/A (driver), {3} unsupported. Worst-event fields are " +
                "empty/NaN/-1 when absent; driver rows are always N/A. " +
                "The compact S2 duration/luminance verdict is in Flare S2 Window.",
                complete, incomplete, na, unsupported).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new S2EvidenceResult
            {
                TargetIds = CopyArray(data.Groups.Ids),
                EvidenceStatus = evidenceStatus,
                PeakB0To15 = peak0,
                PeakB15To30 = peak15,
                WorstB = worstB,
                WorstLimit = worstLimit,
                WorstExcessRatio = worstRatio,
                WorstElevationDeg = worstElevation,
                WorstTier = worstTier,
                WorstDetector = worstDetector,
                WorstSequence = worstSequence,
                WorstTimeIndex = worstTimeIndex,
                WorstTimeLST = worstTimeLst,
                WorstTimeAT = worstTimeAt,
                WorstFirstFace = worstFirstFace,
                WorstSourceMesh = worstSourceMesh,
                WorstSourceMeshFace = worstSourceMeshFace,
                WorstSegmentStartLST = worstSegmentStartLst,
                WorstSegmentEndLST = worstSegmentEndLst,
                WorstSegmentStartAT = worstSegmentStartAt,
                WorstSegmentEndAT = worstSegmentEndAt,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        /// <summary>Flare S3 Window outputs (derived duration verdict + segment table).</summary>
        public static S3WindowResult ReadS3Window(string runId,
            bool includeSegments = false)
        {
            var data = AnnualBatteryData.Read(runId, 3, includeSegments);
            var annual = data.RequireAnnual();
            var assessment = data.RequireAssessment();
            var count = data.Groups.Count;
            var status = new int[count];
            var maxDaily = new double[count];
            var annualHours = new double[count];
            for (var group = 0; group < count; group++)
            {
                var inDomain = data.Groups.Types[group] == 0;
                if (!inDomain)
                {
                    status[group] = BatteryStatus.NotApplicable;
                    continue;
                }
                maxDaily[group] = annual.MaxDailyMinutes[group];
                annualHours[group] = annual.AnnualHours[group];
                var fail = maxDaily[group] > 30.0 || annualHours[group] > 30.0;
                status[group] = BatteryStatus.FromCoverageAndFail(
                    fail, assessment.CoverageStatus[group], true);
            }
            var segments = SegmentTable.Build(data,
                group => data.Groups.Types[group] == 0);
            var windows = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] != BatteryStatus.NotApplicable) windows++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S3 Window 1.12.6 (German LAI fixed receptor)");
            report.AppendLine("Rule: DE BImSchG / LAI fixed-receptor window " +
                "events exclude the 10 deg direct-sun mask (ratio of directions) " +
                "and do not apply the CN 0-45 deg elevation cap. Fail when " +
                "max_daily_minutes > 30 min/day OR annual_hours > 30 h/year " +
                "(equality passes). Native Annual standard-3 EvaluationVerdict " +
                "stays Unknown by design; this battery's status is derived from " +
                "those masked durations and coverage (incomplete coverage without " +
                "an observed failure -> UNKNOWN).");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; targets: {1} ({2} window in domain); " +
                "include_segments_={3}; published segments: {4}.",
                data.Result.RunId, count, windows,
                includeSegments ? "True" : "False",
                segments.Targets.Length).AppendLine();
            BatteryStatus.AppendSummary(report, status);
            report.AppendLine(AnnualBatteryText.TargetOrderNote);
            report.AppendLine("S3 road FBA screening is a separate estimator " +
                "(Flare S3 Road, L_spec > 30,000 cd/m2) and is not mixed into " +
                "this LAI window verdict.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", data.Seconds,
                FlareResultStore.Describe());
            return new S3WindowResult
            {
                Status = status,
                Pass = BatteryStatus.PassFlags(status),
                TargetIds = CopyArray(data.Groups.Ids),
                MaxDailyMinutes = maxDaily,
                AnnualHours = annualHours,
                SegmentTargets = segments.Targets,
                SegmentTypes = segments.Types,
                SegmentStarts = segments.Starts,
                SegmentEnds = segments.Ends,
                SegmentMinutes = segments.Minutes,
                SegmentStartTrueSolar = segments.StartAt,
                SegmentEndTrueSolar = segments.EndAt,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = data.Seconds,
            };
        }

        /// <summary>Flare S3 Road outputs (per detector, driver targets only).</summary>
        public static S3RoadResult ReadS3Road(string runId)
        {
            var result = AnnualBatteryData.RequireResult(runId);
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var rows = ReadGeometryDetails(runId, 1);
            var seconds = clock.Elapsed.TotalSeconds;
            var types = result.TargetTypes ?? Array.Empty<byte>();
            if (types.Length != result.DetectorCount
                || rows.Length != result.DetectorCount)
            {
                throw new InvalidOperationException(
                    "Geometry rows or target types do not match detector count.");
            }
            var incomplete = result.Adaptive != null && result.Adaptive.Incomplete;
            var count = rows.Length;
            var status = new int[count];
            var maxLspec = new double[count];
            var roadFail = new bool[count];
            var noexemptDaily = new double[count];
            var noexemptHours = new double[count];
            var noexemptPass = new bool[count];
            for (var detector = 0; detector < count; detector++)
            {
                var row = rows[detector];
                noexemptDaily[detector] = row.S3NoexemptMaxDailyMin;
                noexemptHours[detector] = row.S3NoexemptAnnualHr;
                noexemptPass[detector] = row.S3NoexemptPass;
                var inDomain = detector < types.Length && types[detector] == 1;
                if (!inDomain)
                {
                    status[detector] = BatteryStatus.NotApplicable;
                    continue;
                }
                maxLspec[detector] = row.S3MaxLspecCdm2;
                roadFail[detector] = row.S3RoadFail;
                if (roadFail[detector])
                {
                    status[detector] = BatteryStatus.Fail;
                }
                else if (incomplete)
                {
                    status[detector] = BatteryStatus.Unknown;
                }
                else
                {
                    status[detector] = BatteryStatus.Pass;
                }
            }
            var drivers = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] != BatteryStatus.NotApplicable) drivers++;
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S3 Road 1.12.6 (German FBA 2025 screening)");
            report.AppendLine("Rule: per driver detector, fail when max L_spec > " +
                "30,000 cd/m2 for events with |horizontal| <= 30 deg " +
                "(L_spec = B * pi / Omega_sun * fill; equality passes). Native " +
                "window rows are N/A and are not failed. Adaptive coverage " +
                "incomplete without an observed failure -> UNKNOWN.");
            report.AppendLine("noexempt_* columns are native all-detector " +
                "conservative duration diagnostics (no CN 0-45 deg cap, no " +
                "10 deg sun mask); they are NOT the road status criterion and " +
                "the LAI fixed-receptor verdict lives in Flare S3 Window.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detectors: {1} ({2} driver in domain); adaptive " +
                "coverage incomplete: {3}.", result.RunId, count, drivers,
                incomplete ? "true" : "false").AppendLine();
            BatteryStatus.AppendSummary(report, status);
            report.AppendLine(AnnualBatteryText.TargetOrderNote);
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", seconds,
                FlareResultStore.Describe());
            return new S3RoadResult
            {
                Status = status,
                Pass = BatteryStatus.PassFlags(status),
                Points = CopyDetectorPoints(result),
                MaxLspecCdm2 = maxLspec,
                S3RoadFail = roadFail,
                NoexemptMaxDailyMinutes = noexemptDaily,
                NoexemptAnnualHours = noexemptHours,
                NoexemptPass = noexemptPass,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = seconds,
            };
        }

        private static double AdaptationLuminanceForPublic(
            int mode, double overrideLb)
        {
            if (overrideLb > 0.0)
            {
                return overrideLb;
            }
            switch (mode)
            {
                case 1: return 5.0;
                case 2: return 10.0;
                default: return 1000.0;
            }
        }

        private static S4Result ReadS4Aligned(string runId, byte domainTargetType,
            string domainName, double age, double lvThreshold, int adaptationMode,
            double adaptationLb, bool exemptDirectSun, double pigmentation,
            int model)
        {
            if (!(age >= 1.0 && age <= 120.0))
            {
                throw new InvalidOperationException("age_ must be within 1-120.");
            }
            if (!(pigmentation >= 0.0 && pigmentation <= 1.2))
            {
                throw new InvalidOperationException(
                    "pigmentation_ must be within 0.0-1.2.");
            }
            if (!(lvThreshold > 0.0))
            {
                throw new InvalidOperationException("lv_threshold_ must be positive.");
            }
            if (model < 0 || model > 1)
            {
                throw new InvalidOperationException(
                    "model_ must be 0 (CIE 146:2002) or 1 (Holladay/Hassall).");
            }
            FlareNative.EnsureAbi();
            var adaptation = AdaptationLuminanceForPublic(adaptationMode, adaptationLb);
            var result = AnnualBatteryData.RequireResult(runId);
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var detail = ReadS4DetailsCore(runId, model, age, pigmentation,
                lvThreshold, adaptation, exemptDirectSun, 1);
            var seconds = clock.Elapsed.TotalSeconds;
            if (detail.Count != result.DetectorCount
                || result.TargetTypes == null
                || result.TargetTypes.Length != result.DetectorCount)
            {
                throw new InvalidOperationException(
                    "Disability rows or target types do not match detector count.");
            }
            var count = result.DetectorCount;
            var maxLv = new double[count];
            var maxTi = new double[count];
            var peakIrr = new double[count];
            var exceeded = new double[count];
            var exceededPct = new double[count];
            var exempted = new double[count];
            var maxDailyExceeded = new double[count];
            var rawExceeded = new double[count];
            var maxDailyRaw = new double[count];
            var maxDailyExempt = new double[count];
            var peakProjected = new double[count];
            var projectionStatus = new int[count];
            for (var detector = 0; detector < count; detector++)
            {
                if (result.TargetTypes[detector] != domainTargetType)
                {
                    maxLv[detector] = double.NaN;
                    maxTi[detector] = double.NaN;
                    peakIrr[detector] = double.NaN;
                    exceeded[detector] = double.NaN;
                    exceededPct[detector] = double.NaN;
                    exempted[detector] = double.NaN;
                    maxDailyExceeded[detector] = double.NaN;
                    rawExceeded[detector] = double.NaN;
                    maxDailyRaw[detector] = double.NaN;
                    maxDailyExempt[detector] = double.NaN;
                    peakProjected[detector] = double.NaN;
                    projectionStatus[detector] = -1;
                    continue;
                }
                maxLv[detector] = detail.MaxLv[detector];
                maxTi[detector] = detail.MaxTi[detector];
                peakIrr[detector] = detail.PeakIrradiance[detector];
                exceeded[detector] = detail.ExceededMinutes[detector];
                exceededPct[detector] = detail.ExceededPct[detector];
                exempted[detector] = detail.ExemptedMinutes[detector];
                maxDailyExceeded[detector] = detail.MaxDailyExceededMinutes[detector];
                rawExceeded[detector] = detail.RawExceededMinutes[detector];
                maxDailyRaw[detector] = detail.MaxDailyRawExceededMinutes[detector];
                maxDailyExempt[detector] = detail.MaxDailyExemptedMinutes[detector];
                peakProjected[detector] = detail.PeakProjectedIrradiance[detector];
                projectionStatus[detector] = detail.ProjectionStatus[detector];
            }
            var exceeding = 0;
            var affected = 0;
            var globalMaxLv = 0.0;
            var globalMaxTi = 0.0;
            var globalMaxIrr = 0.0;
            var globalMaxDaily = 0.0;
            var lvIndex = -1;
            var irrIndex = -1;
            var globalExempted = 0.0;
            var inDomainCount = 0;
            for (var index = 0; index < count; index++)
            {
                if (projectionStatus[index] < 0) continue;
                inDomainCount++;
                if (exceeded[index] > 0.0) exceeding++;
                if (maxLv[index] > 0.0 || peakIrr[index] > 0.0) affected++;
                if (maxLv[index] > globalMaxLv)
                {
                    globalMaxLv = maxLv[index];
                    lvIndex = index;
                }
                if (maxTi[index] > globalMaxTi) globalMaxTi = maxTi[index];
                if (peakIrr[index] > globalMaxIrr)
                {
                    globalMaxIrr = peakIrr[index];
                    irrIndex = index;
                }
                if (maxDailyExceeded[index] > globalMaxDaily)
                    globalMaxDaily = maxDailyExceeded[index];
                if (exempted[index] > globalExempted)
                    globalExempted = exempted[index];
            }
            var report = new StringBuilder();
            report.AppendLine("Flare S4 " +
                (domainName == "driver" ? "Road" : "Window") +
                " 1.12.6 / " + (model == 1
                    ? "Holladay (1927) / Hassall (1991)"
                    : "CIE 146:2002"));
            report.AppendFormat(CultureInfo.InvariantCulture, "Surface: {0}",
                result.RoughFaceCount > 0
                    ? string.Format(CultureInfo.InvariantCulture,
                        "Specular + GPU GGX ({0} rough faces)",
                        result.RoughFaceCount)
                    : "Specular only").AppendLine();
            report.AppendLine(model == 1
                ? "Model: Holladay (1927) / Hassall (1991); Lv = 10 E / theta^2, " +
                  "theta clamped to [1.5, 60] deg; age_ and pigmentation_ ignored."
                : "Model: CIE 146:2002 general equation; age and pigmentation apply.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detectors: {1} ({2} {3} in domain; outside-domain " +
                "rows are NaN / projection_status -1); age {4:F0} y; " +
                "pigmentation {5:F2}; Lv threshold {6:F1} cd/m2; " +
                "Lb {7:F1} cd/m2 ({8}); direct-sun exemption {9}.",
                result.RunId, count, inDomainCount, domainName, age,
                pigmentation, lvThreshold, adaptation,
                adaptationMode == 0 ? "urban daytime"
                    : adaptationMode == 1 ? "roadway" : "twilight",
                exemptDirectSun ? "on" : "off").AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Exceeding {0} of {1} in-domain detectors; carrying reflections " +
                "{2}. Global maxima: Lv {3:F2} cd/m2{4}, TI {5:F2} %, reflected " +
                "irradiance {6:F2} W/m2{7}; max daily exceeded minutes {8:F1}.",
                exceeding, inDomainCount, affected, globalMaxLv,
                lvIndex >= 0 ? string.Format(CultureInfo.InvariantCulture,
                    " (detector {0})", lvIndex) : string.Empty,
                globalMaxTi, globalMaxIrr,
                irrIndex >= 0 ? string.Format(CultureInfo.InvariantCulture,
                    " (detector {0})", irrIndex) : string.Empty,
                globalMaxDaily).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Max single-detector exempted minutes: {0:F0}. S4 is a " +
                "measurement battery: no pass/status output is emitted by design.",
                globalExempted).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Query {0:F4} s. {1}", seconds,
                FlareResultStore.Describe());
            return new S4Result
            {
                MaxLv = maxLv,
                MaxTI = maxTi,
                PeakIrradiance = peakIrr,
                ExceededMinutes = exceeded,
                ExceededPct = exceededPct,
                Points = CopyDetectorPoints(result),
                ExemptedMinutes = exempted,
                MaxDailyExceededMinutes = maxDailyExceeded,
                RawExceededMinutes = rawExceeded,
                MaxDailyRawExceededMinutes = maxDailyRaw,
                MaxDailyExemptedMinutes = maxDailyExempt,
                PeakProjectedIrradiance = peakProjected,
                ProjectionStatus = projectionStatus,
                Report = report.ToString().TrimEnd(),
                ReadSeconds = seconds,
            };
        }

        /// <summary>
        /// Flare S4 Window outputs: GH defaults age 60 / urban Lb 1000 /
        /// no direct-sun exemption. Outside-domain rows are NaN with
        /// projection_status -1.
        /// </summary>
        public static S4Result ReadS4Window(string runId,
            double age = 60.0, double lvThreshold = 500.0,
            int adaptationMode = 0, double adaptationLb = 0.0,
            bool exemptDirectSun = false, double pigmentation = 0.5,
            int model = 0)
        {
            return ReadS4Aligned(runId, 0, "window", age, lvThreshold,
                adaptationMode, adaptationLb, exemptDirectSun, pigmentation, model);
        }

        /// <summary>
        /// Flare S4 Road outputs: GH defaults age 40 / roadway Lb 5 /
        /// direct-sun exemption enabled. Outside-domain rows are NaN with
        /// projection_status -1.
        /// </summary>
        public static S4Result ReadS4Road(string runId,
            double age = 40.0, double lvThreshold = 500.0,
            int adaptationMode = 1, double adaptationLb = 0.0,
            bool exemptDirectSun = true, double pigmentation = 0.5,
            int model = 0)
        {
            return ReadS4Aligned(runId, 1, "driver", age, lvThreshold,
                adaptationMode, adaptationLb, exemptDirectSun, pigmentation, model);
        }

        // -----------------------------------------------------------------
        // Detailed (low-level) APIs: preserve the extra native fields of the
        // former public API under explicit "Details" names.
        // -----------------------------------------------------------------

        internal static AnnualDetailResult ReadAnnualDetailsCore(string runId,
            int standardCode, int timeStride, bool includeSegments)
        {
            if (standardCode < 0 || standardCode > 3)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(standardCode), "standardCode must be 0..3");
            }
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            var result = AnnualBatteryData.RequireResult(runId);
            if (result.IsSummaryOnly && timeStride > 1)
            {
                throw new NotSupportedException(
                    "Summary-only results do not support time_stride > 1; " +
                    "use stride 1 or run Full.");
            }
            var groups = AnnualBatteryData.BuildGroups(result);
            var bundle = ReadAnnualBundle(
                result.Events.DangerousGetHandle(),
                result.Bundle.Catalog.DangerousGetHandle(),
                result.DetectorCount, groups.Indices, groups.Types,
                standardCode, includeSegments, timeStride,
                includeAnnual: true, includeAssessment: true,
                includeS2Evidence: true);
            var rows = bundle.Annual;
            var assessment = bundle.Assessment;
            if (assessment.RequestedTimeStride != (uint)timeStride
                || assessment.EffectiveTimeStride != (uint)timeStride)
            {
                throw new InvalidOperationException(string.Format(
                    "Native Annual assessment stride mismatch: requested {0}, " +
                    "effective {1}, expected {2}.",
                    assessment.RequestedTimeStride,
                    assessment.EffectiveTimeStride, timeStride));
            }
            var s2 = assessment.S2;
            var source = MapSourceFaces(result, assessment.WorstFirstFace);
            var detectorTargetIds = new string[result.DetectorCount];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var group = groups.Indices[detector];
                detectorTargetIds[detector] = group < (uint)groups.Count
                    ? groups.Ids[group] : string.Empty;
            }
            return new AnnualDetailResult
            {
                DetectorCount = rows.DetectorCount,
                GroupCount = rows.GroupCount,
                RequestedTimeStride = timeStride,
                EffectiveTimeStride = (int)assessment.EffectiveTimeStride,
                TargetIds = CopyArray(groups.Ids),
                DetectorTargetIds = detectorTargetIds,
                Points = CopyDetectorPoints(result),
                TotalMinutes = rows.TotalMinutes,
                SlightMinutes = rows.SlightMinutes,
                StrongMinutes = rows.StrongMinutes,
                RuleQualifiedMinutes = rows.RuleQualifiedMinutes,
                MaxB = rows.MaxB,
                TargetTypes = rows.TargetTypes,
                Over30Counts = rows.Over30Counts,
                MaxContinuousMinutes = rows.MaxContinuousMinutes,
                Prohibited = rows.Prohibited,
                MaxDailyMinutes = rows.MaxDailyMinutes,
                AnnualHours = rows.AnnualHours,
                // Detailed API always returns all native assessment fields,
                // including the auxiliary standard-2 evidence/channels, for
                // every selected standardCode (no mixed empty/populated S2).
                S2TimeFail = s2.TimeFail,
                S2LuminanceFail = s2.LuminanceFail,
                S2Pass = s2.Pass,
                S2TimeMaxContMin = s2.TimeMaxContMin,
                S2PeakBApplicable = s2.PeakBApplicable,
                S2PeakBViolation = s2.PeakBViolation,
                RuleVersion = FlareNative.RuleVersion(),
                RuleVersionCode = assessment.RuleVersion,
                Applicability = assessment.Applicability,
                CoverageStatus = assessment.CoverageStatus,
                EvaluationVerdict = assessment.EvaluationVerdict,
                EvidenceStatus = assessment.EvidenceStatus,
                AcceptedTotal = assessment.AcceptedTotal,
                RetainedRows = assessment.RetainedRows,
                SummarizedTotal = assessment.SummarizedTotal,
                S2PeakB0To15 = assessment.PeakB0To15,
                S2PeakB15To30 = assessment.PeakB15To30,
                S2WorstB = assessment.WorstB,
                S2WorstLimit = assessment.WorstLimit,
                S2WorstExcessRatio = assessment.WorstExcessRatio,
                S2WorstElevationDeg = assessment.WorstElevationDeg,
                S2WorstDetector = assessment.WorstDetector,
                S2WorstSequence = assessment.WorstSequence,
                S2WorstTimeIndex = assessment.WorstTimeIndex,
                S2WorstFirstFace = assessment.WorstFirstFace,
                S2WorstTier = assessment.WorstTier,
                S2WorstSourceMesh = source.Mesh,
                S2WorstSourceMeshFace = source.Face,
                S2WorstSegmentStartMicroseconds =
                    assessment.WorstSegmentStartMicroseconds,
                S2WorstSegmentEndMicroseconds =
                    assessment.WorstSegmentEndMicroseconds,
                SegmentTargets = rows.SegmentTargets,
                SegmentStarts = rows.SegmentStarts,
                SegmentEnds = rows.SegmentEnds,
                SegmentMinutes = rows.SegmentMinutes,
            };
        }

        /// <summary>
        /// Detailed Annual projection (former public API under a new name):
        /// includes raw native columns, S2 channels/evidence for every
        /// standard, assessment status/accounting and target metadata.
        /// timeStride=1 is formal; timeStride&gt;1 is Full-only exploratory.
        /// </summary>
        public static AnnualDetailResult ReadAnnualDetails(string runId,
            int standardCode, int timeStride = 1, bool includeSegments = false)
        {
            return ReadAnnualDetailsCore(runId, standardCode, timeStride,
                includeSegments);
        }

        internal static S4DetailResult ReadS4DetailsCore(string runId, int model,
            double age, double pigmentation, double lvThreshold,
            double adaptationLb, bool exemptDirectSun, int timeStride)
        {
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            var result = AnnualBatteryData.RequireResult(runId);
            if (result.IsSummaryOnly && timeStride > 1)
            {
                throw new NotSupportedException(
                    "Summary-only results do not support time_stride > 1; " +
                    "use stride 1 or run Full.");
            }
            var positions = new double[result.DetectorCount * 3];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var point = result.Points[detector];
                positions[detector * 3] = point.X;
                positions[detector * 3 + 1] = point.Y;
                positions[detector * 3 + 2] = point.Z;
            }
            var eyes = new double[result.DetectorCount * 3];
            var stored = result.EyeDirections ?? Array.Empty<double[]>();
            for (var detector = 0; detector < result.DetectorCount
                && detector < stored.Length; detector++)
            {
                var eye = stored[detector] ?? Array.Empty<double>();
                for (var axis = 0; axis < 3 && axis < eye.Length; axis++)
                {
                    eyes[detector * 3 + axis] = eye[axis];
                }
            }
            FlareSceneHandle scene = null;
            try
            {
                var scenePointer = IntPtr.Zero;
                if (exemptDirectSun && !result.IsSummaryOnly)
                {
                    if (result.Scene == null)
                    {
                        throw new InvalidOperationException(
                            "This run was stored without a packed scene; rerun " +
                            "the Solver to use the direct-sun exemption.");
                    }
                    scene = FlareSceneHandle.Create(result.Scene);
                    scenePointer = scene.DangerousGetHandle();
                }
                var rows = ReadDisability(
                    result.Events.DangerousGetHandle(),
                    result.Bundle.Catalog.DangerousGetHandle(),
                    scenePointer,
                    exemptDirectSun ? positions : Array.Empty<double>(),
                    exemptDirectSun ? eyes : Array.Empty<double>(),
                    result.DetectorCount, age, pigmentation, lvThreshold,
                    adaptationLb, exemptDirectSun, model, timeStride);
                return new S4DetailResult
                {
                    Count = rows.Count,
                    TargetIds = CopyArray(result.TargetIds ?? Array.Empty<string>()),
                    TargetTypes = CopyArray(result.TargetTypes ?? Array.Empty<byte>()),
                    Points = CopyDetectorPoints(result),
                    MaxLv = rows.MaxLv,
                    MaxTi = rows.MaxTi,
                    PeakIrradiance = rows.PeakIrradiance,
                    ExceededMinutes = rows.ExceededMinutes,
                    ExceededPct = rows.ExceededPct,
                    ExemptedMinutes = rows.ExemptedMinutes,
                    MaxDailyExceededMinutes = rows.MaxDailyExceededMinutes,
                    RawExceededMinutes = rows.RawExceededMinutes,
                    MaxDailyRawExceededMinutes = rows.MaxDailyRawExceededMinutes,
                    MaxDailyExemptedMinutes = rows.MaxDailyExemptedMinutes,
                    PeakProjectedIrradiance = rows.PeakProjectedIrradiance,
                    ProjectionStatus = rows.ProjectionStatus,
                };
            }
            finally
            {
                scene?.Dispose();
            }
        }

        /// <summary>
        /// Detailed S4 (Disability) projection (former public API under a new
        /// name): raw all-detector rows without domain masking, plus target
        /// metadata. Default adaptationLb=5.0/exempt=false match the former
        /// API; use ReadS4Window/ReadS4Road for GH-aligned defaults/masking.
        /// </summary>
        public static S4DetailResult ReadS4Details(string runId, int model,
            double age, double pigmentation, double lvThreshold,
            double adaptationLb = 5.0, bool exemptDirectSun = false,
            int timeStride = 1)
        {
            return ReadS4DetailsCore(runId, model, age, pigmentation,
                lvThreshold, adaptationLb, exemptDirectSun, timeStride);
        }

        internal static GeometryDetailRow[] ReadGeometryDetailsCore(
            string runId, int timeStride)
        {
            if (timeStride < 1)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeStride), "timeStride must be at least 1");
            }
            var result = AnnualBatteryData.RequireResult(runId);
            if (result.IsSummaryOnly && timeStride > 1)
            {
                throw new NotSupportedException(
                    "Summary-only results do not support time_stride > 1; " +
                    "use stride 1 or run Full.");
            }
            var native = ReadDetectorGeometryMetrics(
                result.Events.DangerousGetHandle(),
                result.Bundle.Catalog.DangerousGetHandle(),
                result.TargetTypes, timeStride);
            var rows = new GeometryDetailRow[native.Length];
            for (var index = 0; index < native.Length; index++)
            {
                var source = native[index];
                rows[index] = new GeometryDetailRow
                {
                    EventCount = source.EventCount,
                    TwoBounceEventCount = source.TwoBounceEventCount,
                    NegElevEventCount = source.NegElevEventCount,
                    MinDistM = source.MinDistM,
                    MeanFFill = source.MeanFFill,
                    MeanLog10OmegaRatio = source.MeanLog10OmegaRatio,
                    MinThetaViewDeg = source.MinThetaViewDeg,
                    MeanThetaElevDeg = source.MeanThetaElevDeg,
                    MinThetaElevDeg = source.MinThetaElevDeg,
                    MinThetaSunDeg = source.MinThetaSunDeg,
                    MaxNPanels = source.MaxNPanels,
                    S3MaxLspecCdm2 = source.S3MaxLspecCdm2,
                    S3NoexemptMaxDailyMin = source.S3NoexemptMaxDailyMin,
                    S3NoexemptAnnualHr = source.S3NoexemptAnnualHr,
                    S3RoadFail = source.S3RoadFail != 0,
                    S3NoexemptPass = source.S3NoexemptPass != 0,
                };
            }
            return rows;
        }

        /// <summary>
        /// Detailed per-detector geometry aggregates (former public API under
        /// a new name). GH S3 Road-aligned outputs are in ReadS3Road.
        /// </summary>
        public static GeometryDetailRow[] ReadGeometryDetails(string runId,
            int timeStride = 1)
        {
            return ReadGeometryDetailsCore(runId, timeStride);
        }
    }
}
