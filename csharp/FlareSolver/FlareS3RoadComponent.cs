using System;
using System.Drawing;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// S3 road FBA screening battery. Per detector (driver targets only):
    /// L_spec > 30,000 cd/m2 within |horizontal| <= 30 deg fails. The native
    /// no-exempt duration columns (no 0-45 deg cap and no 10 deg sun mask) are
    /// published as all-detector conservative diagnostics and do not change the
    /// road status, because S3's Annual, geometry-FBA and no-exempt metrics are
    /// distinct estimators and must not be conflated.
    /// </summary>
    public class FlareS3RoadComponent : GH_Component
    {
        private const int InRunId = 0;

        private const int OutStatus = 0;
        private const int OutPass = 1;
        private const int OutPoints = 2;
        private const int OutMaxLspec = 3;
        private const int OutRoadFail = 4;
        private const int OutNoexemptMaxDaily = 5;
        private const int OutNoexemptAnnualHours = 6;
        private const int OutNoexemptPass = 7;
        private const int OutReport = 8;

        private string _cachedKey;
        private S3RoadOutput _cached;

        public FlareS3RoadComponent()
            : base("Flare S3 Road", "FlareS3Road",
                   "S3 German FBA 2025 road screening (per detector, driver " +
                   "targets only): fail when max L_spec > 30,000 cd/m2 for events " +
                   "within |horizontal| <= 30 deg (native geometry metric). Also " +
                   "publishes the all-detector conservative no-exempt duration " +
                   "diagnostic (no 0-45 deg cap, no 10 deg sun mask) without " +
                   "mixing it into the road status. Window detectors stay in the " +
                   "row order with status 2 (N/A) for road status.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("bbd186f1-4493-4700-8e0d-c58a4936709f");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S3Road;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs both provide " +
                "the geometry metrics used here.",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddIntegerParameter("status", "St",
                "Per detector in Solver _points order. " +
                AnnualBatteryText.StatusLegend + " FAIL means driver target with " +
                "s3_road_fail = true; window detectors are status 2 (N/A).",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("pass", "Pa",
                "Per detector boolean shorthand for status == 0; false for FAIL, " +
                "N/A and UNKNOWN/INCOMPLETE.", GH_ParamAccess.list);
            pManager.AddPointParameter("points", "P",
                "Detector positions in Solver _points order.", GH_ParamAccess.list);
            pManager.AddNumberParameter("max_lspec_cdm2", "Ls",
                "Per driver detector: maximum FBA equivalent sun-image luminance " +
                "L_spec = B * pi / Omega_sun * fill over events with |horizontal| " +
                "<= 30 deg (cd/m2). 0 for N/A window rows.",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("s3_road_fail", "Rf",
                "Per driver detector: native road fail flag, true when max_lspec " +
                "is strictly > 30,000 cd/m2 (equality passes). False for N/A " +
                "window rows.", GH_ParamAccess.list);
            pManager.AddNumberParameter("noexempt_max_daily_minutes", "Dm",
                "Per detector (ALL targets, independent conservative diagnostic): " +
                "largest single-day cumulative event minutes without the CN " +
                "elevation cap and without the 10 deg sun mask. Does not affect " +
                "this battery's status.", GH_ParamAccess.list);
            pManager.AddNumberParameter("noexempt_annual_hours", "Ah",
                "Per detector (ALL targets, independent conservative diagnostic): " +
                "annual cumulative event hours without the elevation cap and " +
                "without the 10 deg sun mask. Does not affect status.",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("noexempt_pass", "Np",
                "Per detector (ALL targets): native no-exempt pass flag, true when " +
                "noexempt_max_daily_minutes <= 30 AND noexempt_annual_hours <= 30 " +
                "(equality passes). Diagnostic only; not the road verdict.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp",
                "Rule summary, status counts, run coverage and read time.",
                GH_ParamAccess.item);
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
                var clock = System.Diagnostics.Stopwatch.StartNew();
                var result = AnnualBatteryData.RequireResult(runId);
                var rows = FlareReaders.ReadGeometryDetails(runId, 1);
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
                var points = result.Points ?? Array.Empty<Point3d>();
                if (points.Length != count)
                {
                    var copy = new Point3d[count];
                    Array.Copy(points, copy, Math.Min(points.Length, copy.Length));
                    points = copy;
                }
                var output = new S3RoadOutput
                {
                    Key = runId,
                    RunId = result.RunId,
                    Status = status,
                    Pass = BatteryStatus.PassFlags(status),
                    Points = points,
                    MaxLspec = maxLspec,
                    RoadFail = roadFail,
                    NoexemptMaxDaily = noexemptDaily,
                    NoexemptAnnualHours = noexemptHours,
                    NoexemptPass = noexemptPass,
                    Incomplete = incomplete,
                    Seconds = seconds,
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

        private static void Publish(IGH_DataAccess DA, S3RoadOutput output)
        {
            DA.SetDataList(OutStatus, output.Status);
            DA.SetDataList(OutPass, output.Pass);
            DA.SetDataList(OutPoints, output.Points);
            DA.SetDataList(OutMaxLspec, output.MaxLspec);
            DA.SetDataList(OutRoadFail, output.RoadFail);
            DA.SetDataList(OutNoexemptMaxDaily, output.NoexemptMaxDaily);
            DA.SetDataList(OutNoexemptAnnualHours, output.NoexemptAnnualHours);
            DA.SetDataList(OutNoexemptPass, output.NoexemptPass);
            DA.SetData(OutReport, output.Report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutStatus, Array.Empty<int>());
            DA.SetDataList(OutPass, Array.Empty<bool>());
            DA.SetDataList(OutPoints, Array.Empty<Point3d>());
            DA.SetDataList(OutMaxLspec, Array.Empty<double>());
            DA.SetDataList(OutRoadFail, Array.Empty<bool>());
            DA.SetDataList(OutNoexemptMaxDaily, Array.Empty<double>());
            DA.SetDataList(OutNoexemptAnnualHours, Array.Empty<double>());
            DA.SetDataList(OutNoexemptPass, Array.Empty<bool>());
            DA.SetData(OutReport, report);
        }

        private sealed class S3RoadOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal int[] Status = Array.Empty<int>();
            internal bool[] Pass = Array.Empty<bool>();
            internal Point3d[] Points = Array.Empty<Point3d>();
            internal double[] MaxLspec = Array.Empty<double>();
            internal bool[] RoadFail = Array.Empty<bool>();
            internal double[] NoexemptMaxDaily = Array.Empty<double>();
            internal double[] NoexemptAnnualHours = Array.Empty<double>();
            internal bool[] NoexemptPass = Array.Empty<bool>();
            internal bool Incomplete;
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
                    "PASS {0} / FAIL {1} / N/A {2} / UNK {3}",
                    BatteryStatus.Count(Status, BatteryStatus.Pass),
                    BatteryStatus.Count(Status, BatteryStatus.Fail),
                    BatteryStatus.Count(Status, BatteryStatus.NotApplicable),
                    BatteryStatus.Count(Status, BatteryStatus.Unknown));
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
                    "coverage incomplete: {3}.", RunId, Status.Length, drivers,
                    Incomplete ? "true" : "false").AppendLine();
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
