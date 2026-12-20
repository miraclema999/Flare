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
    /// Merged S1/S2 road battery: the CN driver prohibition rule is identical
    /// in GB 55016-2021 / GB/T 18091-2015 (S1) and the Shanghai 2024 rule
    /// (S2). Driver targets only; window targets stay in the row order as N/A.
    /// </summary>
    public class FlareS1S2RoadComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InIncludeSegments = 1;
        private const int InTargetSegments = 2;

        private const int OutStatus = 0;
        private const int OutPass = 1;
        private const int OutTargetIds = 2;
        private const int OutDriverProhibited = 3;
        private const int OutSegmentTargets = 4;
        private const int OutSegmentTypes = 5;
        private const int OutSegmentStarts = 6;
        private const int OutSegmentEnds = 7;
        private const int OutSegmentMinutes = 8;
        private const int OutSegmentStartAt = 9;
        private const int OutSegmentEndAt = 10;
        private const int OutReport = 11;

        private string _cachedKey;
        private S1S2RoadOutput _cached;

        public FlareS1S2RoadComponent()
            : base("Flare S1/S2 Road", "FlareS1S2Road",
                   "Merged S1/S2 driver prohibition (GB 55016-2021 / " +
                   "GB/T 18091-2015 and CN Shanghai 2024 share the same driver " +
                   "rule): reflected glare within |horizontal| <= 30 deg and " +
                   "vertical 0-20 deg upward, severity >= slight, finite first-hit " +
                   "distance (no 100 m cap since 1.10.0); any qualifying driver " +
                   "interval fails. Driver targets only; window targets stay in " +
                   "the row order as N/A.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("3fd9a7a1-3acd-41a4-b0eb-3ee7310703af");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S1S2Road;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs are supported " +
                "when each detector has a unique target id in summary mode.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("include_segments_", "S",
                AnnualBatteryText.IncludeSegmentsRoadTooltip,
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
            pManager.AddBooleanParameter("driver_prohibited", "Dp",
                "Per target: true when the driver target has any qualified driver " +
                "event (S1 and S2 use the same prohibition). False for N/A window " +
                "rows. A true row fails; status additionally reflects coverage.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("segment_targets", "ST",
                "Qualified driver interval target id. Populated only when " +
                "include_segments_ = True; only driver targets are listed." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.",
                GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_types", "Sy",
                "Qualified interval target type (driver). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_starts", "Ss",
                "Interval start in local standard time (ISO). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_ends", "Se",
                "Interval end in local standard time (ISO). Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddNumberParameter("segment_minutes", "Sm",
                "Interval duration in minutes. Populated only when " +
                "include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_start_true_solar", "As",
                "Interval start in true solar time (AT, HH:mm:ss). Populated only " +
                "when include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("segment_end_true_solar", "Ae",
                "Interval end in true solar time (AT, HH:mm:ss). Populated only " +
                "when include_segments_ = True." + " All listed rows are QUALIFIED continuous segments (not failure-only); target_segments_=True publishes one tree branch per Annual Basis target row.", GH_ParamAccess.tree);
            pManager.AddTextParameter("report", "Rp",
                "Rule summary, status counts, interval count and read time.",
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
                // S1 (standard 1) and S2 (standard 2) assign the same driver
                // flag bits; reading standard 1 keeps one canonical surface.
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
                var output = new S1S2RoadOutput
                {
                    Key = key,
                    RunId = data.Result.RunId,
                    Status = status,
                    Pass = BatteryStatus.PassFlags(status),
                    TargetIds = (string[])data.Groups.Ids.Clone(),
                    Prohibited = prohibited,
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

        private static void Publish(IGH_DataAccess DA, S1S2RoadOutput output)
        {
            DA.SetDataList(OutStatus, output.Status);
            DA.SetDataList(OutPass, output.Pass);
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutDriverProhibited, output.Prohibited);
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
            DA.SetDataList(OutDriverProhibited, Array.Empty<bool>());
            DA.SetDataTree(OutSegmentTargets, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentTypes, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentStarts, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEnds, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentMinutes, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutSegmentStartAt, new GH_Structure<GH_String>());
            DA.SetDataTree(OutSegmentEndAt, new GH_Structure<GH_String>());
            DA.SetData(OutReport, report);
        }

        private sealed class S1S2RoadOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal int[] Status = Array.Empty<int>();
            internal bool[] Pass = Array.Empty<bool>();
            internal string[] TargetIds = Array.Empty<string>();
            internal bool[] Prohibited = Array.Empty<bool>();
            internal SegmentTable Segments = new SegmentTable();
            internal SegmentTrees SegmentTrees = new SegmentTrees();
            internal bool IncludeSegments;
            internal bool TargetSegments;
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var drivers = 0;
                for (var index = 0; index < Status.Length; index++)
                {
                    if (Status[index] != BatteryStatus.NotApplicable)
                    {
                        drivers++;
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "PASS {0} / FAIL {1} / N/A {2} / UNK {3} | {4:F2} s",
                    BatteryStatus.Count(Status, BatteryStatus.Pass),
                    BatteryStatus.Count(Status, BatteryStatus.Fail),
                    BatteryStatus.Count(Status, BatteryStatus.NotApplicable),
                    BatteryStatus.Count(Status, BatteryStatus.Unknown), Seconds);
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
                    "include_segments_={3}; published intervals: {4}; " +
                    "target_segments_={5}.",
                    RunId, Status.Length, drivers,
                    IncludeSegments ? "True" : "False",
                    Segments.Targets.Length,
                    TargetSegments ? "True" : "False").AppendLine();
                report.AppendLine("Intervals are QUALIFIED continuous driver " +
                    "runs; every listed interval is a prohibited interval, and " +
                    "window targets have no entries.");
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
