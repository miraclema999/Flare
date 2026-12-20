using System;
using System.Drawing;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Data;
using Grasshopper.Kernel.Types;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// HOY reader: one representative event per detector and requested HOY,
    /// with the geometric `sun_up` flag that separates night from
    /// not_computed rows. Pins mirror INTERFACE.md §3. The detail pins come
    /// from the shared single-detector / single-instant re-trace that the B
    /// battery also uses, so faces, visible distances and preview polylines
    /// match the Python component.
    /// </summary>
    public class FlareHoyComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InHoys = 1;
        private const int InDetail = 2;
        private const int InDetector = 3;
        private const int InTopN = 4;

        private const int OutValues = 0;
        private const int OutSeverities = 1;
        private const int OutThetas = 2;
        private const int OutEventCounts = 3;
        private const int OutPoints = 4;
        private const int OutHoys = 5;
        private const int OutStatuses = 6;
        private const int OutDetailTimes = 7;
        private const int OutDetailB = 8;
        private const int OutDetailTheta = 9;
        private const int OutDetailSeverity = 10;
        private const int OutDetailDistances = 11;
        private const int OutDetailFaces = 12;
        private const int OutPaths = 13;
        private const int OutReport = 14;

        private HoyOutput _cached;

        public FlareHoyComponent()
            : base("Flare HOY Glare", "FlareHOY",
                   "Hour-of-year glare values read from a C# Solver run_id.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid => new Guid("3b6e0d17-2f4a-4c85-9e61-8a7c5d4b0912");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.Hoy;

        public override void CreateAttributes()
        {
            m_attributes = new FlareHoyAttributes(this);
        }

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R", "Solver run_id (FLR-...).",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("_hoys", "H",
                "Ladybug fractional hour-of-year values; order and duplicates kept.",
                GH_ParamAccess.list);
            pManager.AddBooleanParameter("detail_", "D", "Also publish one detector's " +
                "top events with faces, visible distances and preview paths.",
                GH_ParamAccess.item, false);
            pManager.AddIntegerParameter("detector_", "Di",
                "Takes effect only when detail_ = True. 0-based index of the single " +
                "detector whose events are detailed (default 0). The detail outputs " +
                "(detail_times .. paths) cover THIS detector only: when it has no " +
                "reflected event at the requested HOYs the detail lists stay empty, " +
                "even though values/severity_codes show a hit in some OTHER detector's " +
                "branch. Use Flare Nearest Detector to map a viewpoint to detector_.",
                GH_ParamAccess.item, 0);
            pManager.AddIntegerParameter("top_n_", "N",
                "Detail event limit; also caps the preview polylines.",
                GH_ParamAccess.item, 20);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddNumberParameter("values", "V",
                "Representative event luminance B (cd/m2), one branch per requested " +
                "HOY and one item per detector, in detector order. For each " +
                "(HOY, detector) the representative event has the highest severity, " +
                "then the highest B, then the lowest event id; thetas comes from that " +
                "same event.",
                GH_ParamAccess.tree);
            pManager.AddIntegerParameter("severity_codes", "S",
                "0 acceptable, 1 slight, 2 strong.", GH_ParamAccess.tree);
            pManager.AddNumberParameter("thetas", "T",
                "View angle theta (degrees) of the SAME representative event as " +
                "values; the two are paired by construction, not an independent " +
                "linear series.",
                GH_ParamAccess.tree);
            pManager.AddIntegerParameter("event_counts", "C",
                "Number of reflected events per detector inside this HOY's tolerance " +
                "window (usually 1; >1 when one instant carries several reflection " +
                "sequences or duplicated samples).",
                GH_ParamAccess.tree);
            pManager.AddPointParameter("points", "P", "", GH_ParamAccess.list);
            pManager.AddNumberParameter("hoys", "H", "Requested HOYs.", GH_ParamAccess.list);
            pManager.AddTextParameter("statuses", "St",
                "computed / night / not_computed per HOY.", GH_ParamAccess.list);
            pManager.AddTextParameter("detail_times", "Dt",
                "ISO time of the detail events.", GH_ParamAccess.list);
            pManager.AddNumberParameter("detail_B", "Db", "", GH_ParamAccess.list);
            pManager.AddNumberParameter("detail_theta", "Dq", "", GH_ParamAccess.list);
            pManager.AddTextParameter("detail_severity", "Ds", "", GH_ParamAccess.list);
            pManager.AddNumberParameter("detail_distances", "Dd",
                "Visible first-hit distance in model units.", GH_ParamAccess.list);
            pManager.AddTextParameter("detail_faces", "Df",
                "Ordered mesh:face hit sequence per event.", GH_ParamAccess.list);
            pManager.AddCurveParameter("paths", "Pa",
                "Bounded preview polylines (top_n_); rows without a preview are " +
                "dropped.", GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var hoys = new List<double>();
            var detail = false;
            var detector = 0;
            var topN = 20;
            DA.GetData(InRunId, ref runId);
            DA.GetDataList(InHoys, hoys);
            DA.GetData(InDetail, ref detail);
            DA.GetData(InDetector, ref detector);
            DA.GetData(InTopN, ref topN);
            var previewLimit = Math.Max(topN, 0);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id) and _hoys.");
                return;
            }
            if (hoys.Count == 0)
            {
                PublishEmpty(DA, "Connect _hoys (fractional hour-of-year values).");
                return;
            }
            var key = string.Join("|", new[]
            {
                runId,
                string.Join(",", hoys.Select(value => value.ToString("R",
                    CultureInfo.InvariantCulture))),
                detail ? "1" : "0",
                detector.ToString(CultureInfo.InvariantCulture),
                topN.ToString(CultureInfo.InvariantCulture),
            });
            if (_cached != null && _cached.Key == key)
            {
                Publish(DA, _cached);
                return;
            }
            try
            {
                var result = FlareResultStore.Get(runId);
                if (result == null)
                {
                    throw new InvalidOperationException(string.Format(
                        "Unknown run_id '{0}'. The session store keeps the last 8 " +
                        "results; rerun the C# Solver if it was evicted.", runId));
                }
                if (result.IsSummaryOnly)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "This result was solved with summary_only_ (city-scale streaming): the raw " +
                        "minute rows are not kept, so HOY cannot answer. Turn " +
                        "summary_only_ off for the highlighted buildings and " +
                        "re-run the Solver.");
                    PublishEmpty(DA, "summary_only_ result: no raw event rows.");
                    return;
                }
                if (detector < 0 || (detail && detector >= result.DetectorCount))
                {
                    throw new InvalidOperationException(
                        "detail detector index is out of range");
                }
                var clock = System.Diagnostics.Stopwatch.StartNew();
                var rows = FlareReaders.ReadHoy(result.Events.DangerousGetHandle(),
                    result.Bundle.Catalog.DangerousGetHandle(), hoys.ToArray(),
                    result.DetectorCount);
                var output = new HoyOutput
                {
                    Key = key,
                    RunId = result.RunId,
                    Rows = rows,
                    Result = result,
                    Hoys = hoys.ToArray(),
                    DetailRequested = detail,
                    DetailDetector = detector,
                    PreviewLimit = previewLimit,
                };
                if (detail)
                {
                    if (result.Scene == null)
                    {
                        throw new InvalidOperationException(
                            "This run was stored without a packed scene; rerun the " +
                            "C# Solver to publish detail faces and paths.");
                    }
                    using var scene = FlareSceneHandle.Create(result.Scene);
                    var paths = FlareReaders.ReadDetailPaths(
                        result.Events.DangerousGetHandle(),
                        result.Bundle.Catalog.DangerousGetHandle(),
                        scene.DangerousGetHandle(),
                        (uint)detector, hoys.ToArray(), topN, previewLimit);
                    var table = CatalogTable.Read(
                        result.Bundle.Catalog.DangerousGetHandle(),
                        result.CatalogSamples);
                    output.Adopt(paths, table, result.Points[detector]);
                    output.TopN = topN;
                }
                output.Seconds = clock.Elapsed.TotalSeconds;
                output.Build();
                _cached = output;
                Publish(DA, output);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private static void Publish(IGH_DataAccess DA, HoyOutput output)
        {
            var rows = output.Rows;
            var values = new GH_Structure<GH_Number>();
            var severities = new GH_Structure<GH_Integer>();
            var thetas = new GH_Structure<GH_Number>();
            var counts = new GH_Structure<GH_Integer>();
            for (var row = 0; row < rows.Rows; row++)
            {
                var path = new GH_Path(row);
                if (output.Statuses[row] == "not_computed")
                {
                    values.EnsurePath(path);
                    severities.EnsurePath(path);
                    thetas.EnsurePath(path);
                    counts.EnsurePath(path);
                    continue;
                }
                for (var detector = 0; detector < output.Result.DetectorCount; detector++)
                {
                    var slot = row * output.Result.DetectorCount + detector;
                    values.Append(new GH_Number(rows.Values[slot]), path);
                    severities.Append(new GH_Integer((int)rows.Severities[slot]), path);
                    thetas.Append(new GH_Number(rows.Thetas[slot]), path);
                    counts.Append(new GH_Integer((int)rows.Counts[slot]), path);
                }
            }
            DA.SetDataTree(OutValues, values);
            DA.SetDataTree(OutSeverities, severities);
            DA.SetDataTree(OutThetas, thetas);
            DA.SetDataTree(OutEventCounts, counts);
            DA.SetDataList(OutPoints, output.Result.Points);
            DA.SetDataList(OutHoys, output.Hoys);
            DA.SetDataList(OutStatuses, output.Statuses);
            DA.SetDataList(OutDetailTimes, output.DetailTimes);
            DA.SetDataList(OutDetailB, output.DetailB);
            DA.SetDataList(OutDetailTheta, output.DetailTheta);
            DA.SetDataList(OutDetailSeverity, output.DetailSeverity);
            DA.SetDataList(OutDetailDistances, output.DetailDistances);
            DA.SetDataList(OutDetailFaces, output.DetailFaces);
            DA.SetDataList(OutPaths, output.Paths);
            DA.SetData(OutReport, output.Report);
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            DA.SetDataTree(OutValues, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutSeverities, new GH_Structure<GH_Integer>());
            DA.SetDataTree(OutThetas, new GH_Structure<GH_Number>());
            DA.SetDataTree(OutEventCounts, new GH_Structure<GH_Integer>());
            DA.SetDataList(OutPoints, Array.Empty<Point3d>());
            DA.SetDataList(OutHoys, Array.Empty<double>());
            DA.SetDataList(OutStatuses, Array.Empty<string>());
            DA.SetDataList(OutDetailTimes, Array.Empty<string>());
            DA.SetDataList(OutDetailB, Array.Empty<double>());
            DA.SetDataList(OutDetailTheta, Array.Empty<double>());
            DA.SetDataList(OutDetailSeverity, Array.Empty<string>());
            DA.SetDataList(OutDetailDistances, Array.Empty<double>());
            DA.SetDataList(OutDetailFaces, Array.Empty<string>());
            DA.SetDataList(OutPaths, Array.Empty<PolylineCurve>());
            DA.SetData(OutReport, report);
        }
    }

    internal sealed class HoyOutput
    {
        private static readonly string[] Names = { "acceptable", "slight", "strong" };

        internal string Key = string.Empty;
        internal string RunId = string.Empty;
        internal HoyRows Rows;
        internal FlareResult Result;
        internal double[] Hoys = Array.Empty<double>();
        internal string[] Statuses = Array.Empty<string>();
        internal bool DetailRequested;
        internal int DetailDetector;
        internal int TopN;
        internal int PreviewLimit;
        internal DetailPathRows Detail = new DetailPathRows();
        internal string[] DetailTimes = Array.Empty<string>();
        internal double[] DetailB = Array.Empty<double>();
        internal double[] DetailTheta = Array.Empty<double>();
        internal string[] DetailSeverity = Array.Empty<string>();
        internal double[] DetailDistances = Array.Empty<double>();
        internal string[] DetailFaces = Array.Empty<string>();
        internal PolylineCurve[] Paths = Array.Empty<PolylineCurve>();
        internal double Seconds;
        internal string Report = string.Empty;

        /// <summary>
        /// Decodes one path row set into the pin arrays. The preview polylines
        /// start at the detector point: the native re-trace reports hit points
        /// only, while Python's polyline_for_path prepends the ray origin.
        /// </summary>
        internal void Adopt(DetailPathRows detail, CatalogTable table, Point3d origin)
        {
            Detail = detail;
            var count = detail.Rows.Length;
            DetailTimes = new string[count];
            DetailB = new double[count];
            DetailTheta = new double[count];
            DetailSeverity = new string[count];
            DetailDistances = new double[count];
            DetailFaces = new string[count];
            var polylines = new List<PolylineCurve>(count);
            for (var index = 0; index < count; index++)
            {
                var row = detail.Rows[index];
                DetailTimes[index] = table.IsoTime((int)row.Time);
                DetailB[index] = row.Luminance;
                DetailTheta[index] = row.Theta;
                DetailSeverity[index] = row.Severity < 3
                    ? Names[(int)row.Severity]
                    : "unknown";
                DetailDistances[index] = row.Distance;
                DetailFaces[index] = FaceSequence(detail, row);
                var polyline = BuildPolyline(detail, row, origin);
                if (polyline != null)
                {
                    polylines.Add(polyline);
                }
            }
            Paths = polylines.ToArray();
        }

        private static string FaceSequence(DetailPathRows detail, FlareDetailPathRow row)
        {
            if (row.FaceCount == 0)
            {
                return string.Empty;
            }
            var text = new StringBuilder((int)row.FaceCount * 6);
            for (var index = 0; index < row.FaceCount; index++)
            {
                var offset = (int)row.FaceOffset + index * 2;
                if (index > 0)
                {
                    text.Append(';');
                }
                text.Append(detail.Faces[offset].ToString(CultureInfo.InvariantCulture));
                text.Append(':');
                text.Append(detail.Faces[offset + 1].ToString(CultureInfo.InvariantCulture));
            }
            return text.ToString();
        }

        /// <summary>
        /// One preview polyline. The native re-trace reports hit points only,
        /// while Python's polyline_for_path starts the polyline at the ray
        /// origin, so the detector point is prepended here.
        /// </summary>
        private static PolylineCurve BuildPolyline(DetailPathRows detail,
            FlareDetailPathRow row, Point3d origin)
        {
            if (row.PointCount < 2)
            {
                return null;
            }
            var points = new Point3d[row.PointCount + 1];
            points[0] = origin;
            for (var index = 0; index < row.PointCount; index++)
            {
                var offset = ((int)row.PointOffset + index) * 3;
                points[index + 1] = new Point3d(detail.Points[offset],
                    detail.Points[offset + 1], detail.Points[offset + 2]);
            }
            return new Polyline(points).ToPolylineCurve();
        }

        internal void Build()
        {
            var count = Rows.Rows;
            Statuses = new string[count];
            for (var row = 0; row < count; row++)
            {
                if (Rows.Computed[row] != 0)
                {
                    Statuses[row] = "computed";
                }
                else
                {
                    Statuses[row] = Rows.SunUp[row] != 0 ? "not_computed" : "night";
                }
            }
            var report = new StringBuilder();
            report.AppendLine("Flare HOY Glare 1.12.7");
            if (Result.RoughFaceCount > 0)
            {
                report.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Note: {0} rough GGX face(s) excluded from domestic B=rhoE/pi " +
                    "metrics; use Flare S4 Window / Flare S4 Road for rough-surface " +
                    "evaluation.",
                    Result.RoughFaceCount));
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; requested HOYs: {1}; rows: {2} (computed {3}, night {4}, " +
                "not_computed {5})",
                RunId, Hoys.Length, count,
                Statuses.Count(value => value == "computed"),
                Statuses.Count(value => value == "night"),
                Statuses.Count(value => value == "not_computed")).AppendLine();
            var events = 0L;
            for (var slot = 0; slot < Rows.Counts.Length; slot++)
            {
                events += Rows.Counts[slot];
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "values = max event B (cd/m2) per detector; severity 0/1/2; " +
                "events across rows: {0}", events).AppendLine();
            if (Hoys.Length > 0)
            {
                var shown = Math.Min(6, Hoys.Length);
                var labels = new string[shown];
                for (var index = 0; index < shown; index++)
                {
                    labels[index] = FlareTimeTools.TrueSolarText(
                        Result, (long)Math.Round(Hoys[index] * 3.6e9));
                }
                report.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "True solar time (AT) of the first {0} requested HOYs: {1}; the " +
                    "requested HOYs and detail_times stay CST.",
                    shown, string.Join(", ", labels)));
            }
            if (DetailRequested)
            {
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Detail: detector {0}, {1} event(s) (top_n_={2}); faces, visible " +
                    "distances and {3} preview polyline(s) (preview_limit_={4}) come " +
                    "from the host re-trace (same primitive as the B battery).",
                    DetailDetector, Detail.Rows.Length, TopN, Paths.Length,
                    PreviewLimit).AppendLine();
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "HOY read {0:F4} s. {1}", Seconds, FlareResultStore.Describe());
            Report = report.ToString().TrimEnd();
        }
    }
}
