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
    /// S3 fixed-receptor window battery: German LAI / BImSchG duration rule
    /// with the 10 degree direct-sun mask. A window target fails when its
    /// calendar-day cumulative qualified duration exceeds 30 min/day OR its
    /// annual cumulative qualifies exceeds 30 h/year; equality passes.
    /// Native Annual standard 3 deliberately keeps EvaluationVerdict Unknown;
    /// this battery derives the LAI duration verdict from those two native
    /// masked duration channels and the run coverage state.
    /// </summary>
    public class FlareS3WindowComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InIncludeSegments = 1;
        private const int InTargetSegments = 2;

        private const int OutStatus = 0;
        private const int OutPass = 1;
        private const int OutTargetIds = 2;
        private const int OutMaxDailyMinutes = 3;
        private const int OutAnnualHours = 4;
        private const int OutSegmentTargets = 5;
        private const int OutSegmentTypes = 6;
        private const int OutSegmentStarts = 7;
        private const int OutSegmentEnds = 8;
        private const int OutSegmentMinutes = 9;
        private const int OutSegmentStartAt = 10;
        private const int OutSegmentEndAt = 11;
        private const int OutReport = 12;

        private string _cachedKey;
        private S3WindowOutput _cached;

        public FlareS3WindowComponent()
            : base("Flare S3 Window", "FlareS3Window",
                   "S3 German LAI / BImSchG fixed-receptor window rule: events " +
                   "within 10 deg of the direct sun are excluded, with no CN 0-45 " +
                   "deg elevation cap. A window target fails when calendar-day " +
                   "cumulative duration > 30 min/day OR annual cumulative > 30 h/year " +
                   "(equality passes). The native Annual standard-3 verdict stays " +
                   "Unknown by design; this battery derives the duration verdict " +
                   "from the native masked durations and coverage. Window targets " +
                   "only; driver targets stay N/A.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("42d355e3-59a3-4e28-93e9-e9418b3fe490");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S3Window;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs are supported " +
                "when each detector has a unique target id in summary mode.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("include_segments_", "S",
                AnnualBatteryText.IncludeSegmentsS3WindowTooltip,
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
                AnnualBatteryText.StatusLegend + " FAIL is derived when " +
                "max_daily_minutes > 30 or annual_hours > 30 (equality passes); " +
                "UNKNOWN is returned when coverage is incomplete and no failure " +
                "was observed. " + AnnualBatteryText.TargetOrderNote,
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("pass", "Pa",
                "Per target boolean shorthand for status == 0; false for FAIL, " +
                "N/A and UNKNOWN/INCOMPLETE.", GH_ParamAccess.list);
            pManager.AddTextParameter("target_ids", "T",
                "Target id for each row (same order as Flare Annual Basis).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("max_daily_minutes", "Dm",
                "Per window target: largest cumulative qualified minutes in one " +
                "calendar day (after the 10 deg direct-sun mask). 0 for N/A driver " +
                "rows. LAI limit: <= 30 min/day.", GH_ParamAccess.list);
            pManager.AddNumberParameter("annual_hours", "Ah",
                "Per window target: cumulative qualified minutes over the year / 60 " +
                "(after the 10 deg direct-sun mask). 0 for N/A driver rows. LAI " +
                "limit: <= 30 h/year.", GH_ParamAccess.list);
            pManager.AddTextParameter("segment_targets", "ST",
                "Qualified S3 window segment target id. Populated only when " +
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
                "Rule summary, derived-verdict note, status counts and read time.",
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
                var output = new S3WindowOutput
                {
                    Key = key,
                    RunId = data.Result.RunId,
                    Status = status,
                    Pass = BatteryStatus.PassFlags(status),
                    TargetIds = (string[])data.Groups.Ids.Clone(),
                    MaxDailyMinutes = maxDaily,
                    AnnualHours = annualHours,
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

        private static void Publish(IGH_DataAccess DA, S3WindowOutput output)
        {
            DA.SetDataList(OutStatus, output.Status);
            DA.SetDataList(OutPass, output.Pass);
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutMaxDailyMinutes, output.MaxDailyMinutes);
            DA.SetDataList(OutAnnualHours, output.AnnualHours);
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
            DA.SetDataList(OutMaxDailyMinutes, Array.Empty<double>());
            DA.SetDataList(OutAnnualHours, Array.Empty<double>());
            DA.SetDataTree(OutSegmentTargets, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentTypes, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentStarts, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEnds, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentMinutes, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutSegmentStartAt, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEndAt, new GH_Structure<GH_String>());
            DA.SetData(OutReport, report);
        }

        private sealed class S3WindowOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal int[] Status = Array.Empty<int>();
            internal bool[] Pass = Array.Empty<bool>();
            internal string[] TargetIds = Array.Empty<string>();
            internal double[] MaxDailyMinutes = Array.Empty<double>();
            internal double[] AnnualHours = Array.Empty<double>();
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
                for (var index = 0; index < Status.Length; index++)
                {
                    if (Status[index] != BatteryStatus.NotApplicable)
                    {
                        windows++;
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "PASS {0} / FAIL {1} / N/A {2} / UNK {3} | {4:F2} s",
                    BatteryStatus.Count(Status, BatteryStatus.Pass),
                    BatteryStatus.Count(Status, BatteryStatus.Fail),
                    BatteryStatus.Count(Status, BatteryStatus.NotApplicable),
                    BatteryStatus.Count(Status, BatteryStatus.Unknown), Seconds);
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
                    "include_segments_={3}; published segments: {4}; " +
                    "target_segments_={5}.",
                    RunId, Status.Length, windows,
                    IncludeSegments ? "True" : "False",
                    Segments.Targets.Length,
                    TargetSegments ? "True" : "False").AppendLine();
                report.AppendLine("Segments are QUALIFIED continuous runs after " +
                    "the 10 deg direct-sun mask, not failure-only rows; S3 failure " +
                    "is computed from max_daily_minutes > 30 min/day OR " +
                    "annual_hours > 30 h/year.");
                report.AppendLine("Target branches: target_segments_=True writes " +
                    "one branch per Annual Basis target row (branch i = target_ids[i], " +
                    "sorted unique target IDs); detectors sharing a target_id merge " +
                    "into one target; use Annual Basis detector_target_ids to map a " +
                    "detector to its branch (04 has 462 unique targets, but branch " +
                    "order follows target_ids, not detector index).");
                BatteryStatus.AppendSummary(report, Status);
                report.AppendLine(AnnualBatteryText.TargetOrderNote);
                report.AppendLine("S3 road FBA screening is a separate estimator " +
                    "(Flare S3 Road, L_spec > 30,000 cd/m2) and is not mixed into " +
                    "this LAI window verdict.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Read {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }
}
