using System;
using System.Drawing;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// Battery A: one detector's minute series from a stored run. `dense_`
    /// keeps every catalog minute (zeros where nothing happened), otherwise
    /// only minutes with events. Rows use the same representative rule as the
    /// HOY reader (severity, then B, then the earlier event), so a row equals
    /// the HOY row for that instant. Reads as soon as a run_id arrives.
    /// </summary>
    public class FlareMinuteSeriesComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InDetector = 1;
        private const int InDense = 2;

        private const int OutTimes = 0;
        private const int OutIndices = 1;
        private const int OutHoys = 2;
        private const int OutValues = 3;
        private const int OutThetas = 4;
        private const int OutSeverities = 5;
        private const int OutEventCounts = 6;
        private const int OutReport = 7;

        private MinuteOutput _cached;

        public FlareMinuteSeriesComponent()
            : base("Flare Minute Series", "FlareMinutes",
                   "Per-minute glare series of one detector read from a Solver run_id.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid => new Guid("6c1a9e02-4d7b-4f38-9b5e-0a1c2d3e4f50");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.MinuteSeries;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R", "Solver run_id (FLR-...).",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("detector_", "Di",
                "Detector index (0-based).", GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("dense_", "D",
                "True keeps every catalog minute; False keeps minutes with events only.",
                GH_ParamAccess.item, false);
            for (var index = 0; index < 3; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("times", "T", "ISO time of each row.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("indices", "I",
                "Catalog sample index of each row (use it for Face Luminance time_index_).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("hoys", "H",
                "Fractional hour-of-year of each row.", GH_ParamAccess.list);
            pManager.AddNumberParameter("values", "V",
                "Max event B in the minute (cd/m2).", GH_ParamAccess.list);
            pManager.AddNumberParameter("thetas", "Th",
                "Theta of the representative event in degrees.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("severities", "S",
                "0 acceptable, 1 slight, 2 strong.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("event_counts", "C",
                "Reflected events in the minute.", GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var detector = 0;
            var dense = false;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InDetector, ref detector);
            DA.GetData(InDense, ref dense);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            var key = string.Join("|", runId,
                detector.ToString(CultureInfo.InvariantCulture), dense ? "1" : "0");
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
                        "results; rerun the Solver if it was evicted.", runId));
                }
                if (result.IsSummaryOnly)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "This result was solved with summary_only_ (city-scale streaming): the raw " +
                        "minute rows are not kept, so Minute Series cannot answer. Turn " +
                        "summary_only_ off for the highlighted buildings and " +
                        "re-run the Solver.");
                    PublishEmpty(DA, "summary_only_ result: no raw minute rows.");
                    return;
                }
                if (detector < 0 || detector >= result.DetectorCount)
                {
                    throw new InvalidOperationException(string.Format(
                        "detector_ {0} is outside 0..{1}", detector,
                        result.DetectorCount - 1));
                }
                var clock = System.Diagnostics.Stopwatch.StartNew();
                var rows = FlareReaders.ReadMinuteSeries(
                    result.Events.DangerousGetHandle(),
                    result.Bundle.Catalog.DangerousGetHandle(),
                    (uint)detector, dense);
                var table = CatalogTable.Read(result.Bundle.Catalog.DangerousGetHandle(),
                    result.CatalogSamples);
                var output = new MinuteOutput
                {
                    Key = key,
                    RunId = result.RunId,
                    Result = result,
                    Detector = detector,
                    Dense = dense,
                    CatalogSamples = result.CatalogSamples,
                    Rows = rows,
                    Times = new string[rows.Length],
                    Indices = new int[rows.Length],
                    Hoys = new double[rows.Length],
                    Values = new double[rows.Length],
                    Thetas = new double[rows.Length],
                    Severities = new int[rows.Length],
                    EventCounts = new int[rows.Length],
                };
                var events = 0L;
                var maxB = 0.0f;
                for (var index = 0; index < rows.Length; index++)
                {
                    var row = rows[index];
                    output.Times[index] = table.IsoTime((int)row.Time);
                    output.Indices[index] = (int)row.Time;
                    output.Hoys[index] = table.Sample((int)row.Time).Hoy;
                    output.Values[index] = row.MaxB;
                    output.Thetas[index] = row.Theta;
                    output.Severities[index] = (int)row.Severity;
                    output.EventCounts[index] = (int)row.Count;
                    events += row.Count;
                    maxB = Math.Max(maxB, row.MaxB);
                }
                output.Seconds = clock.Elapsed.TotalSeconds;
                output.Events = events;
                output.MaxB = maxB;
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

        private static void Publish(IGH_DataAccess DA, MinuteOutput output)
        {
            DA.SetDataList(OutTimes, output.Times);
            DA.SetDataList(OutIndices, output.Indices);
            DA.SetDataList(OutHoys, output.Hoys);
            DA.SetDataList(OutValues, output.Values);
            DA.SetDataList(OutThetas, output.Thetas);
            DA.SetDataList(OutSeverities, output.Severities);
            DA.SetDataList(OutEventCounts, output.EventCounts);
            DA.SetData(OutReport, output.Report);
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            DA.SetDataList(OutTimes, Array.Empty<string>());
            DA.SetDataList(OutIndices, Array.Empty<int>());
            DA.SetDataList(OutHoys, Array.Empty<double>());
            DA.SetDataList(OutValues, Array.Empty<double>());
            DA.SetDataList(OutThetas, Array.Empty<double>());
            DA.SetDataList(OutSeverities, Array.Empty<int>());
            DA.SetDataList(OutEventCounts, Array.Empty<int>());
            DA.SetData(OutReport, report);
        }
    }

    internal sealed class MinuteOutput
    {
        internal string Key = string.Empty;
        internal string RunId = string.Empty;
        internal FlareResult Result;
        internal int Detector;
        internal bool Dense;
        internal int CatalogSamples;
        internal FlareMinuteRow[] Rows = Array.Empty<FlareMinuteRow>();
        internal string[] Times = Array.Empty<string>();
        internal int[] Indices = Array.Empty<int>();
        internal double[] Hoys = Array.Empty<double>();
        internal double[] Values = Array.Empty<double>();
        internal double[] Thetas = Array.Empty<double>();
        internal int[] Severities = Array.Empty<int>();
        internal int[] EventCounts = Array.Empty<int>();
        internal long Events;
        internal float MaxB;
        internal double Seconds;
        internal string Report = string.Empty;

        internal void Build()
        {
            var report = new StringBuilder();
            report.AppendLine("Flare Minute Series 1.12.7 / battery A");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detector {1}; catalog samples {2}; rows {3} ({4})",
                RunId, Detector, CatalogSamples, Rows.Length,
                Dense ? "dense" : "minutes with events").AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Events in the series: {0}; max B {1:G6} cd/m2. A row equals the " +
                "HOY row of the same instant (severity, then B, then the earlier " +
                "event).", Events, MaxB).AppendLine();
            if (Hoys.Length > 0 && Result != null)
            {
                var first = FlareTimeTools.TrueSolarText(
                    Result, (long)Math.Round(Hoys[0] * 3.6e9));
                var last = FlareTimeTools.TrueSolarText(
                    Result, (long)Math.Round(Hoys[Hoys.Length - 1] * 3.6e9));
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Time axis: ISO times are CST; true solar time (AT) spans " +
                    "{0} .. {1} (AT = CST + e - (120 - longitude)/15).", first, last)
                    .AppendLine();
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Native read {0:F4} s. {1}", Seconds, FlareResultStore.Describe());
            Report = report.ToString().TrimEnd();
        }
    }
}
