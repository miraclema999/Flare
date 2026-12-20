using System;
using System.Drawing;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Data;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    /// <summary>
    /// S2 CN Shanghai 2024 window battery. Failure is the OR of the duration
    /// channel (continuous > 30 min) and luminance tiers based on the signed
    /// detector -> first-hit elevation: [0,15) B >= 2000, [15,30] B >= 4000;
    /// above 30 deg duration only. Window targets only; driver targets stay
    /// in the row order as N/A and are handled by Flare S1/S2 Road.
    /// </summary>
    public class FlareS2WindowComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InIncludeSegments = 1;
        private const int InTargetSegments = 2;

        private const int OutStatus = 0;
        private const int OutPass = 1;
        private const int OutTargetIds = 2;
        private const int OutTimeFail = 3;
        private const int OutLuminanceFail = 4;
        private const int OutTimeMaxCont = 5;
        private const int OutPeakApplicable = 6;
        private const int OutPeakViolation = 7;
        private const int OutSegmentTargets = 8;
        private const int OutSegmentTypes = 9;
        private const int OutSegmentStarts = 10;
        private const int OutSegmentEnds = 11;
        private const int OutSegmentMinutes = 12;
        private const int OutSegmentStartAt = 13;
        private const int OutSegmentEndAt = 14;
        private const int OutReport = 15;

        private string _cachedKey;
        private S2WindowOutput _cached;

        public FlareS2WindowComponent()
            : base("Flare S2 Window", "FlareS2Window",
                   "S2 CN Shanghai 2024 window glare (Hu Huan Ping [2024] 98): " +
                   "failure is duration OR luminance. Duration: continuous > 30 min " +
                   "(strictly over 30; 30.0 min passes) with reflected elevation " +
                   "0-45 deg. Luminance by signed detector -> first-hit elevation: " +
                   "[0,15) deg B >= 2000 cd/m2, [15,30] deg B >= 4000 cd/m2 " +
                   "(equality is a violation), >30 deg duration only. No direct-sun " +
                   "exemption. Window targets only; driver targets stay N/A.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("98033cac-785a-4fca-aece-5cb42cd7abba");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S2Window;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs are supported " +
                "when each detector has a unique target id in summary mode.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("include_segments_", "S",
                AnnualBatteryText.IncludeSegmentsS2WindowTooltip,
                GH_ParamAccess.item, false);
            pManager.AddBooleanParameter("target_segments_", "TS",
                AnnualBatteryText.TargetSegmentsTooltip,
                GH_ParamAccess.item, false);
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddIntegerParameter("status", "St",
                "Per target in Flare Annual Basis target_ids order. " +
                AnnualBatteryText.StatusLegend + " " +
                AnnualBatteryText.TargetOrderNote, GH_ParamAccess.list);
            pManager.AddBooleanParameter("pass", "Pa",
                "Per target boolean shorthand for status == 0; false for FAIL, " +
                "N/A and UNKNOWN/INCOMPLETE.", GH_ParamAccess.list);
            pManager.AddTextParameter("target_ids", "T",
                "Target id for each row (same order as Flare Annual Basis).",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("time_fail", "Tf",
                "Per target: S2 duration channel violation (continuous window " +
                "segment strictly > 30 min). False for N/A driver rows.",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("luminance_fail", "Lf",
                "Per target: S2 luminance-tier violation on at least one event " +
                "([0,15) >= 2000 or [15,30] >= 4000 cd/m2; equality fails). False " +
                "for N/A driver rows. S2 fails when time_fail OR luminance_fail.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("time_max_cont_min", "Mc",
                "Per target: maximum continuous S2 duration in minutes (same " +
                "geometry-qualified event set as the duration channel).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_B_applicable", "Bapp",
                "Per target: peak event B (cd/m2) over S2-applicable events in the " +
                "signed 0-45 deg window; not the global max B.", GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_B_violation", "Bviol",
                "Per target: peak event B (cd/m2) among luminance-violating events; " +
                "0 when no luminance violation. Detailed worst-event evidence is in " +
                "Flare S2 Evidence.", GH_ParamAccess.list);
            pManager.AddTextParameter("segment_targets", "ST",
                "Qualified S2 duration-segment target id. Populated only when " +
                "include_segments_ = True; only window targets are listed." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.",
                GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_types", "Sy",
                "Qualified segment target type (window). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_starts", "Ss",
                "Segment start in local standard time (ISO). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_ends", "Se",
                "Segment end in local standard time (ISO). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddNumberParameter("segment_minutes", "Sm",
                "Segment duration in minutes. Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_start_true_solar", "As",
                "Segment start in true solar time (AT, HH:mm:ss). Populated only " +
                "when include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_end_true_solar", "Ae",
                "Segment end in true solar time (AT, HH:mm:ss). Populated only " +
                "when include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("report", "Rp",
                "Rule summary, status/channel counts, segment count and read time.",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var includeSegments = false;
            var targetSegments = false;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InIncludeSegments, ref includeSegments);
            DA.GetData(InTargetSegments, ref targetSegments);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            var key = runId + "|seg=" + (includeSegments ? "1" : "0") +
                "|tree=" + (targetSegments ? "1" : "0");
            if (_cached != null && _cached.Key == key)
            {
                Publish(DA, _cached);
                Message = _cached.Message;
                return;
            }
            if (targetSegments && !includeSegments)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "target_segments_=True requires include_segments_=True; " +
                    "segment_* outputs are empty.");
            }
            try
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
                var output = new S2WindowOutput
                {
                    Key = key,
                    RunId = data.Result.RunId,
                    Status = status,
                    Pass = BatteryStatus.PassFlags(status),
                    TargetIds = (string[])data.Groups.Ids.Clone(),
                    TimeFail = timeFail,
                    LuminanceFail = luminanceFail,
                    TimeMaxCont = timeMax,
                    PeakApplicable = peakApplicable,
                    PeakViolation = peakViolation,
                    Segments = segments,
                    IncludeSegments = includeSegments,
                    Seconds = data.Seconds,
                };
                output.SegmentTrees = SegmentTrees.Build(
                    data, segments, includeSegments && targetSegments);
                output.TargetSegments = targetSegments;
                output.Build();
                _cachedKey = key;
                _cached = output;
                Publish(DA, output);
                Message = output.Message;
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException || error is FlareAbiException
                        ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private static void Publish(IGH_DataAccess DA, S2WindowOutput output)
        {
            DA.SetDataList(OutStatus, output.Status);
            DA.SetDataList(OutPass, output.Pass);
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutTimeFail, output.TimeFail);
            DA.SetDataList(OutLuminanceFail, output.LuminanceFail);
            DA.SetDataList(OutTimeMaxCont, output.TimeMaxCont);
            DA.SetDataList(OutPeakApplicable, output.PeakApplicable);
            DA.SetDataList(OutPeakViolation, output.PeakViolation);
            DA.SetDataTree(OutSegmentTargets, output.SegmentTrees.Targets);
            DA.SetDataTree(OutSegmentTypes, output.SegmentTrees.Types);
            DA.SetDataTree(OutSegmentStarts, output.SegmentTrees.Starts);
            DA.SetDataTree(OutSegmentEnds, output.SegmentTrees.Ends);
            DA.SetDataTree(OutSegmentMinutes, output.SegmentTrees.Minutes);
            DA.SetDataTree(OutSegmentStartAt, output.SegmentTrees.StartAt);
            DA.SetDataTree(OutSegmentEndAt, output.SegmentTrees.EndAt);
            DA.SetData(OutReport, output.Report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutStatus, Array.Empty<int>());
            DA.SetDataList(OutPass, Array.Empty<bool>());
            DA.SetDataList(OutTargetIds, Array.Empty<string>());
            DA.SetDataList(OutTimeFail, Array.Empty<bool>());
            DA.SetDataList(OutLuminanceFail, Array.Empty<bool>());
            DA.SetDataList(OutTimeMaxCont, Array.Empty<double>());
            DA.SetDataList(OutPeakApplicable, Array.Empty<double>());
            DA.SetDataList(OutPeakViolation, Array.Empty<double>());
            DA.SetDataTree(OutSegmentTargets, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentTypes, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentStarts, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEnds, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentMinutes, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutSegmentStartAt, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEndAt, new GH_Structure<GH_String>());
            DA.SetData(OutReport, report);
        }

        private sealed class S2WindowOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal int[] Status = Array.Empty<int>();
            internal bool[] Pass = Array.Empty<bool>();
            internal string[] TargetIds = Array.Empty<string>();
            internal bool[] TimeFail = Array.Empty<bool>();
            internal bool[] LuminanceFail = Array.Empty<bool>();
            internal double[] TimeMaxCont = Array.Empty<double>();
            internal double[] PeakApplicable = Array.Empty<double>();
            internal double[] PeakViolation = Array.Empty<double>();
            internal SegmentTable Segments = new SegmentTable();
            internal SegmentTrees SegmentTrees = new SegmentTrees();
            internal bool IncludeSegments;
            internal bool TargetSegments;
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var windows = 0;
                var timeFails = 0;
                var luminanceFails = 0;
                for (var index = 0; index < Status.Length; index++)
                {
                    if (Status[index] != BatteryStatus.NotApplicable)
                    {
                        windows++;
                    }
                    if (TimeFail[index]) timeFails++;
                    if (LuminanceFail[index]) luminanceFails++;
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "PASS {0} / FAIL {1} / N/A {2} / UNK {3} | {4:F2} s",
                    BatteryStatus.Count(Status, BatteryStatus.Pass),
                    BatteryStatus.Count(Status, BatteryStatus.Fail),
                    BatteryStatus.Count(Status, BatteryStatus.NotApplicable),
                    BatteryStatus.Count(Status, BatteryStatus.Unknown), Seconds);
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
                    "published segments: {6}; target_segments_={7}.",
                    RunId, Status.Length, windows, timeFails, luminanceFails,
                    IncludeSegments ? "True" : "False",
                    Segments.Targets.Length,
                    TargetSegments ? "True" : "False").AppendLine();
                report.AppendLine("Segments are QUALIFIED continuous time-channel " +
                    "runs (elevation 0-45 deg), not failure-only rows; luminance " +
                    "violations are not in this table (see luminance_fail and " +
                    "Flare S2 Evidence). Only time segments strictly longer than " +
                    "30 min set time_fail.");
                report.AppendLine("Target branches: target_segments_=True writes " +
                    "one branch per Annual Basis target row (branch i = target_ids[i], " +
                    "sorted unique target IDs); detectors sharing a target_id merge " +
                    "into one target; use Annual Basis detector_target_ids to map a " +
                    "detector to its branch (04 has 462 unique targets, but branch " +
                    "order follows target_ids, not detector index).");
                BatteryStatus.AppendSummary(report, Status);
                report.AppendLine(AnnualBatteryText.TargetOrderNote);
                report.AppendLine("Worst-event evidence (peaks, tiers, source face, " +
                    "times and worst segment) is published by Flare S2 Evidence.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Read {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }
}
