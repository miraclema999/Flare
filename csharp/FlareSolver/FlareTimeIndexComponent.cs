using System;
using System.Drawing;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// 1.7.0: local calendar date/time -> the run's catalog sample index.
    ///
    /// The Face Luminance Map and Minute Series take a 0-based catalog index;
    /// this battery finds it from the year/month/day/hour/minute the user sees
    /// in the report, without counting daylight samples by hand. The run's
    /// catalog already excludes night and below-min-altitude samples, so the
    /// nearest row is reported and `found` says whether the requested minute is
    /// actually present.
    /// </summary>
    public class FlareTimeIndexComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InYear = 1;
        private const int InMonth = 2;
        private const int InDay = 3;
        private const int InHour = 4;
        private const int InMinute = 5;

        private const int OutIndex = 0;
        private const int OutTimestamp = 1;
        private const int OutHoy = 2;
        private const int OutFound = 3;
        private const int OutReport = 4;

        public FlareTimeIndexComponent()
            : base("Flare Solar Time Index", "FlareTimeIndex",
                   "Local calendar time -> catalog sample index for the instant " +
                   "readers (Face Luminance, Minute Series).",
                   "Flare", "Setup")
        {
        }

        public override Guid ComponentGuid => new Guid("0a7c4d52-3e91-4f6b-9c28-5d1e7b8a4f03");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.TimeIndex;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...); its catalog defines the available samples.",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("_year", "Y",
                "Local year; 0 uses the run's year.", GH_ParamAccess.item, 0);
            pManager.AddIntegerParameter("_month", "M", "Local month 1-12.",
                GH_ParamAccess.item, 1);
            pManager.AddIntegerParameter("_day", "D", "Local day of month.",
                GH_ParamAccess.item, 1);
            pManager.AddIntegerParameter("_hour", "H", "Local hour 0-23.",
                GH_ParamAccess.item, 12);
            pManager.AddIntegerParameter("_minute", "Mi", "Local minute 0-59.",
                GH_ParamAccess.item, 0);
            for (var index = 0; index < 6; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddIntegerParameter("time_index", "Ti",
                "Catalog sample index for the instant readers (0-based).",
                GH_ParamAccess.item);
            pManager.AddTextParameter("timestamp", "Ts",
                "Timestamp of the selected sample (ISO, local time).",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("hoy", "Hoy",
                "Hour of year of the selected sample.", GH_ParamAccess.item);
            pManager.AddBooleanParameter("found", "F",
                "True when a catalog sample exists at the requested minute " +
                "(false at night, below min_altitude_, or between samples).",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var year = 0;
            var month = 1;
            var day = 1;
            var hour = 12;
            var minute = 0;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InYear, ref year);
            DA.GetData(InMonth, ref month);
            DA.GetData(InDay, ref day);
            DA.GetData(InHour, ref hour);
            DA.GetData(InMinute, ref minute);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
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
                if (result.CatalogSamples <= 0)
                {
                    throw new InvalidOperationException(
                        "This run has no solar catalog samples.");
                }
                var table = CatalogTable.Read(
                    result.Bundle.Catalog.DangerousGetHandle(), result.CatalogSamples);
                var runYear = table.Sample(0).Year;
                if (year <= 0)
                {
                    year = runYear;
                }
                if (month < 1 || month > 12 || day < 1 || day > 31
                    || hour < 0 || hour > 23 || minute < 0 || minute > 59)
                {
                    throw new InvalidOperationException(
                        "date/time out of range (month 1-12, day 1-31, hour 0-23, " +
                        "minute 0-59).");
                }
                var requested = new DateTime(year, month, day, hour, minute, 0,
                    DateTimeKind.Unspecified);
                var nearest = NearestIndex(table, requested);
                var moment = table.Moment(nearest);
                var difference = (moment - requested).TotalSeconds;
                var tolerance = ToleranceSeconds(table);
                var found = Math.Abs(difference) <= tolerance;
                var sample = table.Sample(nearest);
                var report = new StringBuilder();
                report.AppendLine("Flare Solar Time Index 1.12.6");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Requested {0:yyyy-MM-ddTHH:mm} (local); run {1}.",
                    requested, runId).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Catalog sample {0} = {1} (HOY {2:F6}, delta {3:+0.0;-0.0;0.0} min).",
                    nearest, table.IsoTime(nearest), sample.Hoy,
                    difference / 60.0).AppendLine();
                if (!found)
                {
                    report.AppendFormat(CultureInfo.InvariantCulture,
                        "No sample within {0:F1} min: the requested time is outside " +
                        "the run's daylight / min_altitude_ window, or falls between " +
                        "samples. The nearest sample is returned for inspection.",
                        tolerance / 60.0).AppendLine();
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "No catalog sample at the requested minute; returning the " +
                        "nearest one (see report).");
                }
                DA.SetData(OutIndex, nearest);
                DA.SetData(OutTimestamp, table.IsoTime(nearest));
                DA.SetData(OutHoy, sample.Hoy);
                DA.SetData(OutFound, found);
                DA.SetData(OutReport, report.ToString().TrimEnd());
                Message = found
                    ? "index " + nearest.ToString(CultureInfo.InvariantCulture)
                    : "nearest " + nearest.ToString(CultureInfo.InvariantCulture);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error, error.Message);
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        /// <summary>Binary search on the monotonic sample timestamps.</summary>
        private static int NearestIndex(CatalogTable table, DateTime requested)
        {
            var low = 0;
            var high = table.Count - 1;
            while (low < high)
            {
                var middle = (low + high) / 2;
                if (table.Moment(middle) < requested)
                {
                    low = middle + 1;
                }
                else
                {
                    high = middle;
                }
            }
            if (low > 0)
            {
                var before = (requested - table.Moment(low - 1)).TotalSeconds;
                var after = (table.Moment(low) - requested).TotalSeconds;
                if (before <= after)
                {
                    return low - 1;
                }
            }
            return low;
        }

        /// <summary>
        /// Half a catalog step plus one second: a requested whole minute that
        /// sits between two samples still counts as found. The median of the
        /// first 60 gaps ignores night/solstice jumps.
        /// </summary>
        private static double ToleranceSeconds(CatalogTable table)
        {
            var count = Math.Min(60, Math.Max(table.Count - 1, 0));
            if (count <= 0)
            {
                return 31.0;
            }
            var gaps = new double[count];
            for (var index = 0; index < count; index++)
            {
                gaps[index] = (table.Moment(index + 1) - table.Moment(index))
                    .TotalSeconds;
            }
            Array.Sort(gaps);
            var median = gaps[count / 2];
            return Math.Max(31.0, median * 0.5 + 1.0);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetData(OutIndex, 0);
            DA.SetData(OutTimestamp, string.Empty);
            DA.SetData(OutHoy, 0.0);
            DA.SetData(OutFound, false);
            DA.SetData(OutReport, report);
        }
    }
}
