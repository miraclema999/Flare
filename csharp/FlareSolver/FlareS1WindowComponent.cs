using System;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Data;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    /// <summary>
    /// S1 CN National window battery (GB 55016-2021 / GB/T 18091-2015):
    /// reflected-light elevation 0-45 deg with the continuous >30 min rule;
    /// no luminance gate. Window targets are evaluated; driver targets are
    /// retained in the row order with status 2 (N/A) and are handled by
    /// Flare S1/S2 Road.
    /// </summary>
    public class FlareS1WindowComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InIncludeSegments = 1;
        private const int InTargetSegments = 2;

        private const int OutStatus = 0;
        private const int OutPass = 1;
        private const int OutTargetIds = 2;
        private const int OutOver30Counts = 3;
        private const int OutMaxContinuous = 4;
        private const int OutSegmentTargets = 5;
        private const int OutSegmentTypes = 6;
        private const int OutSegmentStarts = 7;
        private const int OutSegmentEnds = 8;
        private const int OutSegmentMinutes = 9;
        private const int OutSegmentStartAt = 10;
        private const int OutSegmentEndAt = 11;
        private const int OutReport = 12;

        private string _cachedKey;
        private S1WindowOutput _cached;

        public FlareS1WindowComponent()
            : base("Flare S1 Window", "FlareS1Window",
                   "S1 CN National window glare (GB 55016-2021 / GB/T 18091-2015): " +
                   "reflected elevation 0-45 deg and continuous duration; a run " +
                   "strictly longer than 30 min fails (exactly 30 min passes). " +
                   "No luminance gate. Window targets only; driver targets stay in " +
                   "the row order as N/A.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("78f3fe52-e91f-4d7f-93e2-de23c914e444");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S1Window;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs are supported " +
                "when each detector has a unique target id in summary mode.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("include_segments_", "S",
                AnnualBatteryText.IncludeSegmentsS1WindowTooltip,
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
            pManager.AddIntegerParameter("over30_counts", "O30",
                "Per target: number of continuous qualified window segments strictly " +
                "longer than 30 minutes. 0 for N/A driver rows. Always computed; " +
                "independent of include_segments_.", GH_ParamAccess.list);
            pManager.AddNumberParameter("max_continuous_minutes", "Mc",
                "Per target: longest continuous qualified window segment in minutes. " +
                "0 for N/A driver rows. Always computed; independent of " +
                "include_segments_.", GH_ParamAccess.list);
            pManager.AddTextParameter("segment_targets", "ST",
                "Qualified continuous segment target id. Populated only when " +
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
                "Rule summary, status counts, segment count and read time.",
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
                var output = new S1WindowOutput
                {
                    Key = key,
                    RunId = data.Result.RunId,
                    Status = status,
                    Pass = BatteryStatus.PassFlags(status),
                    TargetIds = (string[])data.Groups.Ids.Clone(),
                    Over30 = over30,
                    MaxContinuous = maxContinuous,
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

        private static void Publish(IGH_DataAccess DA, S1WindowOutput output)
        {
            DA.SetDataList(OutStatus, output.Status);
            DA.SetDataList(OutPass, output.Pass);
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutOver30Counts, output.Over30);
            DA.SetDataList(OutMaxContinuous, output.MaxContinuous);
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
            DA.SetDataList(OutOver30Counts, Array.Empty<int>());
            DA.SetDataList(OutMaxContinuous, Array.Empty<double>());
            DA.SetDataTree(OutSegmentTargets, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentTypes, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentStarts, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEnds, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentMinutes, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutSegmentStartAt, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEndAt, new GH_Structure<GH_String>());
            DA.SetData(OutReport, report);
        }

        private sealed class S1WindowOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal int[] Status = Array.Empty<int>();
            internal bool[] Pass = Array.Empty<bool>();
            internal string[] TargetIds = Array.Empty<string>();
            internal int[] Over30 = Array.Empty<int>();
            internal double[] MaxContinuous = Array.Empty<double>();
            internal SegmentTable Segments = new SegmentTable();
            internal SegmentTrees SegmentTrees = new SegmentTrees();
            internal bool IncludeSegments;
            internal bool TargetSegments;
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var windowCount = 0;
                for (var index = 0; index < Status.Length; index++)
                {
                    if (Status[index] != BatteryStatus.NotApplicable)
                    {
                        windowCount++;
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "PASS {0} / FAIL {1} / N/A {2} / UNK {3} | {4:F2} s",
                    BatteryStatus.Count(Status, BatteryStatus.Pass),
                    BatteryStatus.Count(Status, BatteryStatus.Fail),
                    BatteryStatus.Count(Status, BatteryStatus.NotApplicable),
                    BatteryStatus.Count(Status, BatteryStatus.Unknown), Seconds);
                var report = new StringBuilder();
                report.AppendLine("Flare S1 Window 1.12.6 (CN National)");
                report.AppendLine("Rule: GB 55016-2021 / GB/T 18091-2015 window: " +
                    "reflected elevation 0-45 deg, no luminance gate; a continuous " +
                    "qualified run strictly longer than 30 min fails (30.0 min equals " +
                    "pass). Drivers follow the separate S1/S2 Road battery.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Run: {0}; targets: {1} ({2} window in domain); " +
                    "include_segments_={3}; published segments: {4}; " +
                    "target_segments_={5}.",
                    RunId, Status.Length, windowCount,
                    IncludeSegments ? "True" : "False",
                    Segments.Targets.Length,
                    TargetSegments ? "True" : "False").AppendLine();
                report.AppendLine("Segments are QUALIFIED continuous runs " +
                    "(elevation 0-45 deg; no luminance gate), not failure-only rows; " +
                    "only segments strictly longer than 30 min fail S1.");
                report.AppendLine("Target branches: target_segments_=True writes " +
                    "one branch per Annual Basis target row (branch i = target_ids[i], " +
                    "sorted unique target IDs); detectors sharing a target_id merge " +
                    "into one target; use Annual Basis detector_target_ids to map a " +
                    "detector to its branch (04 has 462 unique targets, but branch " +
                    "order follows target_ids, not detector index).");
                BatteryStatus.AppendSummary(report, Status);
                report.AppendLine(AnnualBatteryText.TargetOrderNote);
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Read {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }
}
