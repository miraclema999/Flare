using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Standard-independent annual basis shared by the seven S batteries:
    /// target ordering/types, detector points, all-event duration/luminance
    /// measurements and the detector -> target mapping. The S batteries reuse
    /// the same target order so their status lists can be wired side by side.
    /// </summary>
    public class FlareAnnualBasisComponent : GH_Component
    {
        private const int InRunId = 0;

        private const int OutTargetIds = 0;
        private const int OutTargetTypes = 1;
        private const int OutPoints = 2;
        private const int OutTotalMinutes = 3;
        private const int OutSlightMinutes = 4;
        private const int OutStrongMinutes = 5;
        private const int OutMaxB = 6;
        private const int OutDetectorTargetIds = 7;
        private const int OutReport = 8;

        private string _cachedKey;
        private BasisOutput _cached;

        public FlareAnnualBasisComponent()
            : base("Flare Annual Basis", "FlareAnnualBasis",
                   "Shared standard-independent annual basis: target order/types, " +
                   "detector points, all-event minutes/peak B and the detector -> " +
                   "target mapping used by all seven Flare S batteries.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("c982a693-6c7e-4c89-88fe-7d7f9dd66094");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.Annual;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Accepts Full and summary_only_ runs " +
                "(summary requires one unique target id per detector).",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("target_ids", "T",
                "Unique target ids in the canonical row order used by every Flare S " +
                "battery. Full runs sort unique ids ordinally; summary runs keep " +
                "detector order (one unique target per detector).",
                GH_ParamAccess.list);
            pManager.AddTextParameter("target_types", "Ty",
                "window / driver for each target_ids row.", GH_ParamAccess.list);
            pManager.AddPointParameter("points", "P",
                "Detector positions in Solver _points order (same order as the " +
                "per-detector outputs below).", GH_ParamAccess.list);
            pManager.AddNumberParameter("total_minutes", "V",
                "Per detector: union of slight + strong impact minutes over all " +
                "reflected events, independent of S1-S4 rule selection.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("slight_minutes", "Sl",
                "Per detector: slight-event impact minutes (all events).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("strong_minutes", "St",
                "Per detector: strong-event impact minutes (all events).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("max_B", "B",
                "Per detector: peak event luminance B in cd/m2 (all events, " +
                "including acceptable-severity events).", GH_ParamAccess.list);
            pManager.AddTextParameter("detector_target_ids", "DT",
                "Per detector: target id (group) that detector belongs to; use it " +
                "to map per-detector metrics onto a target-level S-battery status.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp",
                "Basis summary: run, target/detector counts, window/driver split, " +
                "read time and store state.", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            DA.GetData(InRunId, ref runId);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            if (_cached != null && _cached.Key == runId)
            {
                Publish(DA, _cached);
                Message = _cached.Message;
                return;
            }
            try
            {
                var data = AnnualBatteryData.Read(runId, 0, false,
                    includeAssessment: false);
                var result = data.Result;
                var annual = data.RequireAnnual();
                var detectorIds = new string[result.DetectorCount];
                for (var detector = 0; detector < result.DetectorCount; detector++)
                {
                    var group = data.Groups.Indices[detector];
                    detectorIds[detector] = group < (uint)data.Groups.Count
                        ? data.Groups.Ids[group] : string.Empty;
                }
                var targetTypes = new string[data.Groups.Count];
                for (var group = 0; group < targetTypes.Length; group++)
                {
                    targetTypes[group] = data.Groups.TypeName(group);
                }
                var points = result.Points ?? Array.Empty<Point3d>();
                if (points.Length != result.DetectorCount)
                {
                    var copy = new Point3d[result.DetectorCount];
                    Array.Copy(points, copy, Math.Min(points.Length, copy.Length));
                    points = copy;
                }
                var output = new BasisOutput
                {
                    Key = runId,
                    RunId = result.RunId,
                    TargetIds = data.Groups.Ids,
                    TargetTypes = targetTypes,
                    Points = points,
                    TotalMinutes = annual.TotalMinutes,
                    SlightMinutes = annual.SlightMinutes,
                    StrongMinutes = annual.StrongMinutes,
                    MaxB = annual.MaxB.Select(value => (double)value).ToArray(),
                    DetectorTargetIds = detectorIds,
                    DetectorCount = result.DetectorCount,
                    SummaryOnly = result.IsSummaryOnly,
                    Seconds = data.Seconds,
                };
                output.Build();
                _cachedKey = runId;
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

        private static void Publish(IGH_DataAccess DA, BasisOutput output)
        {
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutTargetTypes, output.TargetTypes);
            DA.SetDataList(OutPoints, output.Points);
            DA.SetDataList(OutTotalMinutes, output.TotalMinutes);
            DA.SetDataList(OutSlightMinutes, output.SlightMinutes);
            DA.SetDataList(OutStrongMinutes, output.StrongMinutes);
            DA.SetDataList(OutMaxB, output.MaxB);
            DA.SetDataList(OutDetectorTargetIds, output.DetectorTargetIds);
            DA.SetData(OutReport, output.Report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutTargetIds, Array.Empty<string>());
            DA.SetDataList(OutTargetTypes, Array.Empty<string>());
            DA.SetDataList(OutPoints, Array.Empty<Point3d>());
            DA.SetDataList(OutTotalMinutes, Array.Empty<double>());
            DA.SetDataList(OutSlightMinutes, Array.Empty<double>());
            DA.SetDataList(OutStrongMinutes, Array.Empty<double>());
            DA.SetDataList(OutMaxB, Array.Empty<double>());
            DA.SetDataList(OutDetectorTargetIds, Array.Empty<string>());
            DA.SetData(OutReport, report);
        }

        private sealed class BasisOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal string[] TargetIds = Array.Empty<string>();
            internal string[] TargetTypes = Array.Empty<string>();
            internal Point3d[] Points = Array.Empty<Point3d>();
            internal double[] TotalMinutes = Array.Empty<double>();
            internal double[] SlightMinutes = Array.Empty<double>();
            internal double[] StrongMinutes = Array.Empty<double>();
            internal double[] MaxB = Array.Empty<double>();
            internal string[] DetectorTargetIds = Array.Empty<string>();
            internal int DetectorCount;
            internal bool SummaryOnly;
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var windows = 0;
                var drivers = 0;
                foreach (var type in TargetTypes)
                {
                    if (type == "driver")
                    {
                        drivers++;
                    }
                    else
                    {
                        windows++;
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} targets / {1} points | {2:F2} s",
                    TargetIds.Length, DetectorCount, Seconds);
                var report = new StringBuilder();
                report.AppendLine("Flare Annual Basis 1.12.6 (standard-independent)");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Run: {0}; storage: {1}; detectors: {2}; targets: {3} " +
                    "({4} window, {5} driver).",
                    RunId, SummaryOnly ? "Summary-only" : "Full",
                    DetectorCount, TargetIds.Length, windows, drivers).AppendLine();
                report.AppendLine(
                    "Target ids define the canonical row order used by every Flare " +
                    "S battery. Full runs use ordinal-sorted unique ids; summary runs " +
                    "keep detector order (one unique target per detector).");
                report.AppendLine(
                    "total_minutes / slight_minutes / strong_minutes / max_B are " +
                    "all-event measurements and do not select an S1-S4 rule; use an " +
                    "S battery for rule-qualified status and durations.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Read {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }
}
