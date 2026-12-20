using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;
using Rhino.DocObjects;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Annual minute / hourly heat-map. One mesh cell per minute (or per
    /// hour in lightweight mode); only cells that have a catalog data row
    /// are emitted, so night/not-computed minutes are omitted.
    /// </summary>
    public class FlareMinutePlotComponent : GH_Component
    {
        private const int InTimes = 0;
        private const int InValues = 1;
        private const int InHourly = 2;
        private const int InXSize = 3;
        private const int InYSize = 4;
        private const int InReverseY = 5;
        private const int InMaxValue = 6;
        private const int InOrigin = 7;
        private const int InStandardSeries = 8;

        private const int OutMesh = 0;
        private const int OutLabels = 1;
        private const int OutLegendMesh = 2;
        private const int OutLegendLabels = 3;
        private const int OutGrid = 4;
        private const int OutReport = 5;

        private const int MinutesPerDay = 24 * 60;
        private const int HoursPerDay = 24;
        private const double DefaultXSize = 1825.0; // 365 days * 5 units
        private const double CellAspect = 5.0;      // width : height

        private static readonly double[] StopPositions =
            { 0.0, 0.25, 0.5, 0.75, 1.0 };

        private static readonly Color[] StopColors =
        {
            Color.FromArgb(40, 55, 130),
            Color.FromArgb(0, 160, 200),
            Color.FromArgb(60, 180, 90),
            Color.FromArgb(245, 205, 60),
            Color.FromArgb(220, 45, 35),
        };

        private static readonly Color[] SeverityColors =
        {
            Color.FromArgb(70, 120, 190),
            Color.FromArgb(60, 170, 90),
            Color.FromArgb(255, 165, 0),
            Color.FromArgb(215, 40, 40),
        };

        private static readonly Color[] CountColors =
        {
            Color.FromArgb(235, 241, 250),
            Color.FromArgb(166, 206, 227),
            Color.FromArgb(31, 120, 180),
            Color.FromArgb(178, 223, 138),
            Color.FromArgb(51, 160, 44),
            Color.FromArgb(251, 154, 153),
            Color.FromArgb(227, 26, 28),
            Color.FromArgb(128, 0, 38),
        };

        public FlareMinutePlotComponent()
            : base("Flare Minute Plot", "FlareMinutePlot",
                   "Annual minute/hour heat-map from Flare Minute Series; " +
                   "night and no-data cells are omitted.",
                   "Flare", "Analyze")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("3686907f-4b20-42b1-b0bb-88ee3c4c8d4c");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.MinuteSeries;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_times", "T",
                "ISO local times from Flare Minute Series.times.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("_values", "V",
                "Series from Flare Minute Series: values (B), thetas, " +
                "severities or event_counts. The type is inferred from the " +
                "connected output name.", GH_ParamAccess.list);
            pManager.AddBooleanParameter("hourly_", "H",
                "Aggregate minutes to hours. The overall chart size stays " +
                "identical; each hour cell is the merged 60-minute column.",
                GH_ParamAccess.item, false);
            pManager.AddNumberParameter("x_size_", "X",
                "Overall mesh width in model units; default 1825 gives " +
                "5-unit minute cells for a 365-day year.", GH_ParamAccess.item,
                DefaultXSize);
            pManager.AddNumberParameter("y_size_", "Y",
                "Overall mesh height in model units; 0 = automatic minute-" +
                "scale height (5:1 minute cells). Hourly mode keeps the " +
                "same height and merges 60 rows per hour.", GH_ParamAccess.item,
                0.0);
            pManager.AddBooleanParameter("reverse_y_", "Ry",
                "True puts 00:00 at the top and 23:59 at the bottom.",
                GH_ParamAccess.item, false);
            pManager.AddNumberParameter("max_value_", "Mx",
                "Fixed upper value for continuous B/theta maps; 0 = auto " +
                "from input values. Ignored for severity/count maps.",
                GH_ParamAccess.item, 0.0);
            pManager.AddPointParameter("origin_", "O",
                "Lower-left origin of the plot; default world origin.",
                GH_ParamAccess.item);
            pManager.AddGenericParameter("_standard_series_", "SS",
                "Optional series from Flare Minute Standard. When connected, " +
                "the plot renders that S1-S4 Window compliance map (per-minute " +
                "codes, fixed legend and standard title) and ignores " +
                "_times/_values; existing B/theta/severity/count plots stay " +
                "unchanged when this input is empty.",
                GH_ParamAccess.item);
            pManager[0].Optional = true;
            pManager[1].Optional = true;
            for (var index = 2; index < 9; index++)
            {
                pManager[index].Optional = true;
            }
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddMeshParameter("mesh", "M",
                "False-colour heat-map; only minutes with a data row are " +
                "emitted, so the mesh is not rectangular.",
                GH_ParamAccess.item);
            pManager.AddGeometryParameter("labels", "L",
                "Hour, month and title text in model space.",
                GH_ParamAccess.list);
            pManager.AddMeshParameter("legend_mesh", "Lm",
                "Colour bar for the active mode.",
                GH_ParamAccess.item);
            pManager.AddGeometryParameter("legend_labels", "Ll",
                "Legend value labels in model space.",
                GH_ParamAccess.list);
            pManager.AddCurveParameter("grid", "G",
                "Month separators (vertical) and hour separators (horizontal).",
                GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp", "",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var times = new List<string>();
            var values = new List<double>();
            var hourly = false;
            var xSize = DefaultXSize;
            var ySizeInput = 0.0;
            var reverseY = false;
            var maxValueInput = 0.0;
            var origin = Point3d.Origin;

            FlareMinuteStandardSeriesGoo standardGoo = null;
            DA.GetData(InStandardSeries, ref standardGoo);
            var standardData = standardGoo?.Value;
            var standard = standardData == null ? 0 : standardData.Standard;
            if (standardData != null)
            {
                if (standardData.Count == 0)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        string.IsNullOrEmpty(standardData.Report)
                            ? "Flare Minute Standard produced no rows."
                            : standardData.Report);
                    PublishEmpty(DA, string.IsNullOrEmpty(standardData.Report)
                        ? "Flare Minute Standard produced no rows."
                        : standardData.Report);
                    return;
                }
                times.AddRange(standardData.Times);
                values.AddRange(standardData.Codes.Select(code => (double)code));
            }
            else
            {
                DA.GetDataList(InTimes, times);
                DA.GetDataList(InValues, values);
                if (times.Count == 0 || values.Count == 0)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "Connect _standard_series_ (Flare Minute Standard) or " +
                        "_times/_values from Flare Minute Series.");
                    PublishEmpty(DA, "Connect _times and _values.");
                    return;
                }
            }
            if (times.Count != values.Count)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "times and values must have the same length.");
                PublishEmpty(DA, "times/values length mismatch.");
                return;
            }

            DA.GetData(InHourly, ref hourly);
            DA.GetData(InXSize, ref xSize);
            DA.GetData(InYSize, ref ySizeInput);
            DA.GetData(InReverseY, ref reverseY);
            DA.GetData(InMaxValue, ref maxValueInput);
            DA.GetData(InOrigin, ref origin);

            if (!(xSize > 0.0) || !double.IsFinite(xSize))
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "x_size_ must be positive.");
                return;
            }
            var series = standardData != null
                ? "standard"
                : DetectSeries(Params.Input[InValues]);

            var clock = System.Diagnostics.Stopwatch.StartNew();
            var years = new List<int>();
            var parsedTimes = new DateTime[times.Count];
            for (var index = 0; index < times.Count; index++)
            {
                DateTime stamp;
                if (!TryParseTime(times[index], out stamp))
                {
                    continue;
                }
                parsedTimes[index] = stamp;
                if (!years.Contains(stamp.Year))
                {
                    years.Add(stamp.Year);
                }
            }
            if (years.Count == 0)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "No valid ISO timestamps in _times.");
                PublishEmpty(DA, "No valid timestamps.");
                return;
            }
            if (years.Count > 1)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Multiple years in _times; only " + years[0] +
                    " is plotted.");
            }

            var year = years[0];
            var days = DateTime.IsLeapYear(year) ? 366 : 365;
            var rows = hourly ? HoursPerDay : MinutesPerDay;
            var cellCount = days * rows;
            var valuesGrid = new double[cellCount];
            var hasData = new bool[cellCount];
            for (var index = 0; index < cellCount; index++)
            {
                valuesGrid[index] = double.NaN;
            }

            var inputRows = 0;
            var dataCells = 0;
            var skippedYear = 0;
            var useFixedMax = standardData == null && maxValueInput > 0.0;
            var maxValue = useFixedMax ? maxValueInput : 0.0;
            for (var index = 0; index < times.Count; index++)
            {
                var stamp = parsedTimes[index];
                if (stamp == default(DateTime))
                {
                    continue;
                }
                if (stamp.Year != year)
                {
                    skippedYear++;
                    continue;
                }
                var day = stamp.DayOfYear - 1;
                var row = hourly
                    ? stamp.Hour
                    : stamp.Hour * 60 + stamp.Minute;
                if (day < 0 || day >= days || row < 0 || row >= rows)
                {
                    continue;
                }
                var value = values[index];
                if (!double.IsFinite(value))
                {
                    continue;
                }
                var cell = day * rows + row;
                if (!hasData[cell])
                {
                    hasData[cell] = true;
                    dataCells++;
                    valuesGrid[cell] = value;
                }
                else
                {
                    valuesGrid[cell] = standard > 0
                        ? MergeStandardHourly(standard, valuesGrid[cell], value)
                        : Math.Max(valuesGrid[cell], value);
                }
                if (standard == 0 && !useFixedMax)
                {
                    maxValue = Math.Max(maxValue, value);
                }
                inputRows++;
            }
            if (standard > 0)
            {
                maxValue = StandardMaxCode(standard);
            }
            else if (!(maxValue > 0.0))
            {
                maxValue = 1.0;
            }

            var cellWidth = xSize / days;
            // The automatic height always uses the minute scale, so hourly
            // mode merely merges 60 rows into one cell and keeps the overall
            // chart size identical.
            var ySize = ySizeInput > 0.0
                ? ySizeInput
                : cellWidth * MinutesPerDay / CellAspect;
            if (!(ySize > 0.0) || !double.IsFinite(ySize))
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "y_size_ must be positive, or 0 for automatic height.");
                return;
            }
            var cellHeight = ySize / rows;

            var mesh = new Mesh();
            var vertices = mesh.Vertices;
            var colors = mesh.VertexColors;
            var faces = mesh.Faces;
            for (var day = 0; day < days; day++)
            {
                var x0 = origin.X + day * cellWidth;
                var x1 = x0 + cellWidth;
                for (var row = 0; row < rows; row++)
                {
                    var cell = day * rows + row;
                    if (!hasData[cell])
                    {
                        continue;
                    }
                    var displayRow = reverseY ? rows - 1 - row : row;
                    var y0 = origin.Y + displayRow * cellHeight;
                    var y1 = y0 + cellHeight;
                    var color = SeriesColor(series, valuesGrid[cell], maxValue,
                        standard);
                    var first = vertices.Count;
                    vertices.Add(new Point3d(x0, y0, origin.Z));
                    vertices.Add(new Point3d(x1, y0, origin.Z));
                    vertices.Add(new Point3d(x1, y1, origin.Z));
                    vertices.Add(new Point3d(x0, y1, origin.Z));
                    colors.Add(color);
                    colors.Add(color);
                    colors.Add(color);
                    colors.Add(color);
                    faces.AddFace(first, first + 1, first + 2, first + 3);
                }
            }
            mesh.Normals.ComputeNormals();
            mesh.Compact();

            var textHeight = Math.Max(1.0,
                Math.Min(xSize, ySize) * 0.012);
            var standardTitle = standard > 0
                ? MinuteStandardSeriesData.NameOf(standard)
                : null;
            var labels = BuildLabels(year, days, rows, xSize, ySize,
                cellWidth, cellHeight, reverseY, textHeight, origin,
                standardTitle);
            var legend = BuildLegend(series, maxValue, xSize, ySize,
                textHeight, origin, standard);
            var grid = BuildGrid(year, days, xSize, ySize, cellWidth,
                reverseY, origin);
            clock.Stop();

            var report = new StringBuilder();
            if (standard > 0)
            {
                report.AppendLine("Flare Minute Plot 1.12.7 / standard " +
                    "compliance heat-map");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Standard: {0}; year {1}; {2} days; {3} rows/day ({4}); " +
                    "cells {5}",
                    standardData.StandardName, year, days, rows,
                    hourly ? "hourly" : "minute", cellCount).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Detector: {0}; target_id: '{1}'; Annual target row: {2}; " +
                    "shared detectors: {3}.",
                    standardData.Detector, standardData.TargetId,
                    standardData.TargetRow, standardData.SharedDetectorCount)
                    .AppendLine();
                report.AppendLine("Detector -> target rule: this is a " +
                    "per-detector view; Annual S batteries merge detectors with " +
                    "the same target_id, and target rows follow sorted unique " +
                    "target_ids (not detector index). Map with Annual Basis " +
                    "detector_target_ids in the 04 example.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Input rows {0}; data cells {1}; omitted {2}; skipped " +
                    "other-year {3}", inputRows, dataCells,
                    cellCount - dataCells, skippedYear).AppendLine();
                var codeCounts = new int[8];
                for (var index = 0; index < values.Count; index++)
                {
                    var code = (int)Math.Round(values[index]);
                    if (code >= 0 && code < codeCounts.Length)
                    {
                        codeCounts[code]++;
                    }
                }
                for (var code = 1; code <= 4; code++)
                {
                    if (codeCounts[code] > 0)
                    {
                        report.AppendFormat(CultureInfo.InvariantCulture,
                            "Code {0} ({1}): {2} minutes.", code,
                            MinuteStandardSeriesData.CodeLabel(standard, code),
                            codeCounts[code]).AppendLine();
                    }
                }
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Series {0}; x {1:G5}; y {2:G5}; cell {3:G4}×{4:G4}; " +
                    "reverseY {5}; build {6:F3} s",
                    standardData.StandardName, xSize, ySize, cellWidth,
                    cellHeight, reverseY, clock.Elapsed.TotalSeconds)
                    .AppendLine();
                if (!string.IsNullOrEmpty(standardData.Report))
                {
                    report.AppendLine(standardData.Report);
                }
                report.Append("Only rule-relevant / event minutes returned by " +
                    "Flare Minute Standard are drawn; night and no-row cells " +
                    "are omitted.");
            }
            else
            {
                report.AppendLine("Flare Minute Plot 1.12.7 / annual heat-map");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Year {0}; {1} days; {2} rows/day ({3}); cells {4}",
                    year, days, rows, hourly ? "hourly" : "minute", cellCount)
                    .AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Input rows {0}; data cells {1}; omitted {2}; skipped " +
                    "other-year {3}", inputRows, dataCells,
                    cellCount - dataCells, skippedYear).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Series {0}; x {1:G5}; y {2:G5}; cell {3:G4}×{4:G4}; " +
                    "reverseY {5}; max {6:G6}; build {7:F3} s",
                    SeriesLabel(series), xSize, ySize, cellWidth, cellHeight,
                    reverseY, maxValue, clock.Elapsed.TotalSeconds).AppendLine();
                report.Append("Night / not-computed / non-catalog cells are " +
                    "omitted (mesh is not rectangular). Use Flare Minute Series " +
                    "dense_=True for all daytime minutes.");
            }

            DA.SetData(OutMesh, mesh);
            DA.SetDataList(OutLabels, labels);
            DA.SetData(OutLegendMesh, legend.Mesh);
            DA.SetDataList(OutLegendLabels, legend.Labels);
            DA.SetDataList(OutGrid, grid);
            DA.SetData(OutReport, report.ToString().TrimEnd());
            Message = string.Format(CultureInfo.InvariantCulture,
                "{0} {1} · {2}", dataCells, hourly ? "hour" : "minute",
                standard > 0
                    ? MinuteStandardSeriesData.NameOf(standard).Split(' ')[0] +
                      " compliance"
                    : SeriesLabel(series));
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetData(OutMesh, new Mesh());
            DA.SetDataList(OutLabels, new List<TextEntity>());
            DA.SetData(OutLegendMesh, new Mesh());
            DA.SetDataList(OutLegendLabels, new List<TextEntity>());
            DA.SetDataList(OutGrid, new List<Curve>());
            DA.SetData(OutReport, report);
        }

        private static List<TextEntity> BuildLabels(int year, int days,
            int rows, double xSize, double ySize, double cellWidth,
            double cellHeight, bool reverseY, double textHeight,
            Point3d origin, string standardTitle = null)
        {
            var labels = new List<TextEntity>();
            var title = standardTitle != null
                ? string.Format(CultureInfo.InvariantCulture,
                    "Flare {0} minute compliance — {1}", standardTitle, year)
                : string.Format(CultureInfo.InvariantCulture,
                    "Flare annual {0} plot — {1}",
                    rows == HoursPerDay ? "hourly" : "minute", year);
            labels.Add(Text(title, origin.X, origin.Y + ySize +
                textHeight * 2.0, origin.Z, textHeight * 1.35,
                TextHorizontalAlignment.Left, TextVerticalAlignment.Bottom));
            labels.Add(Text("minute/hour of day", origin.X,
                origin.Y - textHeight * 2.4, origin.Z, textHeight * 0.8,
                TextHorizontalAlignment.Left, TextVerticalAlignment.Top));

            for (var hour = 0; hour <= 24; hour += 3)
            {
                var row = rows == HoursPerDay ? hour : hour * 60;
                var y = reverseY
                    ? origin.Y + (rows - row) * cellHeight
                    : origin.Y + row * cellHeight;
                labels.Add(Text(string.Format(CultureInfo.InvariantCulture,
                        "{0:00}:00", hour), origin.X - textHeight * 0.8, y,
                    origin.Z, textHeight * 0.9,
                    TextHorizontalAlignment.Right,
                    TextVerticalAlignment.Middle));
            }

            for (var month = 1; month <= 12; month++)
            {
                var start = new DateTime(year, month, 1).DayOfYear;
                var end = month == 12
                    ? days + 1
                    : new DateTime(year, month + 1, 1).DayOfYear;
                var center = 0.5 * (start + end - 1) - 0.5;
                var x = origin.X + (center + 0.5) * cellWidth;
                labels.Add(Text(new DateTime(year, month, 1).ToString(
                        "MMM", CultureInfo.InvariantCulture), x,
                    origin.Y - textHeight * 0.8, origin.Z,
                    textHeight * 0.9, TextHorizontalAlignment.Center,
                    TextVerticalAlignment.Top));
            }

            return labels;
        }

        private sealed class LegendResult
        {
            internal Mesh Mesh;
            internal List<TextEntity> Labels;
        }

        private static LegendResult BuildLegend(string series, double maxValue,
            double xSize, double ySize, double textHeight, Point3d origin,
            int standard = 0)
        {
            var result = new LegendResult
            {
                Mesh = new Mesh(),
                Labels = new List<TextEntity>(),
            };
            var gap = textHeight * 2.5;
            var x0 = origin.X + xSize + gap;
            var width = Math.Max(textHeight * 1.2, xSize * 0.012);
            var height = ySize * 0.30;
            var discrete = standard > 0 || series == "severities"
                || series == "event_counts";
            var steps = standard > 0
                ? StandardMaxCode(standard)
                : series == "event_counts"
                    ? CountLegendSteps(maxValue)
                    : series == "severities" ? 3 : 64;
            for (var step = 0; step < steps; step++)
            {
                var t0 = step / (double)steps;
                var t1 = (step + 1) / (double)steps;
                var color = standard > 0
                    ? StandardColor(standard, step + 1)
                    : series == "severities"
                        ? SeverityColor(step)
                        : series == "event_counts"
                            ? CountColor(step)
                            : Ramp(0.5 * (t0 + t1));
                var first = result.Mesh.Vertices.Count;
                result.Mesh.Vertices.Add(new Point3d(x0,
                    origin.Y + height * t0, origin.Z));
                result.Mesh.Vertices.Add(new Point3d(x0 + width,
                    origin.Y + height * t0, origin.Z));
                result.Mesh.Vertices.Add(new Point3d(x0 + width,
                    origin.Y + height * t1, origin.Z));
                result.Mesh.Vertices.Add(new Point3d(x0,
                    origin.Y + height * t1, origin.Z));
                result.Mesh.VertexColors.Add(color);
                result.Mesh.VertexColors.Add(color);
                result.Mesh.VertexColors.Add(color);
                result.Mesh.VertexColors.Add(color);
                result.Mesh.Faces.AddFace(first, first + 1, first + 2,
                    first + 3);
            }
            result.Mesh.Normals.ComputeNormals();

            result.Labels.Add(Text(standard > 0
                    ? MinuteStandardSeriesData.NameOf(standard)
                    : SeriesLabel(series), x0,
                origin.Y + height + textHeight * 1.2, origin.Z,
                textHeight * 0.9, TextHorizontalAlignment.Left,
                TextVerticalAlignment.Bottom));
            if (!discrete)
            {
                for (var index = 0; index <= 4; index++)
                {
                    var t = index / 4.0;
                    result.Labels.Add(Text(
                        string.Format(CultureInfo.InvariantCulture, "{0:G4}",
                            maxValue * t),
                        x0 + width + textHeight * 0.6,
                        origin.Y + height * t, origin.Z,
                        textHeight * 0.8, TextHorizontalAlignment.Left,
                        TextVerticalAlignment.Middle));
                }
            }
            else
            {
                for (var index = 0; index < steps; index++)
                {
                    var t = steps == 1 ? 0.0 : index / (double)(steps - 1);
                    var label = standard > 0
                        ? StandardLegendLabel(standard, index + 1)
                        : series == "event_counts"
                            ? (index == 7 ? "7+" : index.ToString(
                                CultureInfo.InvariantCulture))
                            : index.ToString(CultureInfo.InvariantCulture);
                    result.Labels.Add(Text(label,
                        x0 + width + textHeight * 0.6,
                        origin.Y + height * t, origin.Z,
                        textHeight * 0.8, TextHorizontalAlignment.Left,
                        TextVerticalAlignment.Middle));
                }
            }
            return result;
        }

        private static int CountLegendSteps(double maxValue)
        {
            var maxCount = Math.Max(0, (int)Math.Ceiling(maxValue));
            return Math.Min(8, maxCount + 1);
        }

        private static List<Curve> BuildGrid(int year, int days, double xSize,
            double ySize, double cellWidth, bool reverseY, Point3d origin)
        {
            var grid = new List<Curve>();
            for (var month = 1; month <= 12; month++)
            {
                var day = new DateTime(year, month, 1).DayOfYear - 1;
                var x = origin.X + day * cellWidth;
                grid.Add(new LineCurve(
                    new Point3d(x, origin.Y, origin.Z),
                    new Point3d(x, origin.Y + ySize, origin.Z)));
            }
            grid.Add(new LineCurve(
                new Point3d(origin.X + xSize, origin.Y, origin.Z),
                new Point3d(origin.X + xSize, origin.Y + ySize, origin.Z)));

            for (var hour = 0; hour <= 24; hour++)
            {
                var y = reverseY
                    ? origin.Y + (24 - hour) / 24.0 * ySize
                    : origin.Y + hour / 24.0 * ySize;
                grid.Add(new LineCurve(
                    new Point3d(origin.X, y, origin.Z),
                    new Point3d(origin.X + xSize, y, origin.Z)));
            }
            return grid;
        }

        private static string DetectSeries(IGH_Param input)
        {
            var source = input?.Sources?.FirstOrDefault();
            var name = ((source?.Name ?? string.Empty) + "|" +
                (source?.NickName ?? string.Empty)).ToLowerInvariant();
            if (name.Contains("event_counts"))
            {
                return "event_counts";
            }
            if (name.Contains("severit"))
            {
                return "severities";
            }
            if (name.Contains("theta"))
            {
                return "thetas";
            }
            return "values";
        }

        private static string SeriesLabel(string series)
        {
            switch (series)
            {
                case "thetas":
                    return "θ (deg)";
                case "severities":
                    return "Severity";
                case "event_counts":
                    return "Event count";
                default:
                    return "B (cd/m²)";
            }
        }

        private static Color SeriesColor(string series, double value,
            double maxValue, int standard = 0)
        {
            if (standard > 0)
            {
                return StandardColor(standard, (int)Math.Round(value));
            }
            switch (series)
            {
                case "thetas":
                    return Ramp(maxValue > 0.0
                        ? Math.Max(0.0, value) / maxValue
                        : 0.0);
                case "severities":
                    return SeverityColor((int)Math.Round(value));
                case "event_counts":
                    return CountColor((int)Math.Round(value));
                default:
                    return Ramp(Math.Sqrt(maxValue > 0.0
                        ? Math.Max(0.0, value) / maxValue
                        : 0.0));
            }
        }

        private static Color CountColor(int count)
        {
            var index = Math.Max(0, Math.Min(CountColors.Length - 1, count));
            return CountColors[index];
        }

        private static TextEntity Text(string value, double x, double y,
            double z, double height, TextHorizontalAlignment horizontal,
            TextVerticalAlignment vertical)
        {
            return new TextEntity
            {
                Plane = new Plane(new Point3d(x, y, z),
                    Vector3d.XAxis, Vector3d.YAxis),
                Text = value,
                TextHeight = height,
                TextHorizontalAlignment = horizontal,
                TextVerticalAlignment = vertical,
            };
        }

        private static bool TryParseTime(string text, out DateTime stamp)
        {
            if (string.IsNullOrWhiteSpace(text))
            {
                stamp = default(DateTime);
                return false;
            }
            var formats = new[]
            {
                "yyyy-MM-dd'T'HH:mm:ss",
                "yyyy-MM-dd'T'HH:mm",
                "yyyy-MM-dd HH:mm:ss",
                "yyyy-MM-dd HH:mm",
            };
            return DateTime.TryParseExact(text.Trim(), formats,
                CultureInfo.InvariantCulture, DateTimeStyles.None,
                out stamp)
                || DateTime.TryParse(text.Trim(), CultureInfo.InvariantCulture,
                    DateTimeStyles.None, out stamp);
        }

        private static int StandardMaxCode(int standard)
        {
            switch (standard)
            {
                case 2: return 4;
                case 4: return 3;
                default: return 2;
            }
        }

        private static string StandardLegendLabel(int standard, int code)
        {
            switch (standard)
            {
                case 1:
                    return code == 2 ? "2 >30min" : "1 <=30min";
                case 2:
                    switch (code)
                    {
                        case 2: return "2 time>30";
                        case 3: return "3 lum fail";
                        case 4: return "4 both";
                        default: return "1 time<=30";
                    }
                case 3:
                    return code == 2 ? "2 day>30" : "1 qual";
                case 4:
                    switch (code)
                    {
                        case 2: return "2 exceed";
                        case 3: return "3 exempt";
                        default: return "1 below";
                    }
                default:
                    return code.ToString(CultureInfo.InvariantCulture);
            }
        }

        private static Color StandardColor(int standard, int code)
        {
            switch (standard)
            {
                case 1:
                    return code == 2
                        ? Color.FromArgb(220, 45, 35)
                        : Color.FromArgb(70, 140, 220);
                case 2:
                    switch (code)
                    {
                        case 2: return Color.FromArgb(245, 160, 40);
                        case 3: return Color.FromArgb(220, 45, 35);
                        case 4: return Color.FromArgb(130, 40, 150);
                        default: return Color.FromArgb(70, 140, 220);
                    }
                case 3:
                    return code == 2
                        ? Color.FromArgb(220, 45, 35)
                        : Color.FromArgb(70, 140, 220);
                case 4:
                    switch (code)
                    {
                        case 2: return Color.FromArgb(220, 45, 35);
                        case 3: return Color.FromArgb(120, 170, 120);
                        default: return Color.FromArgb(100, 175, 230);
                    }
                default:
                    return Color.FromArgb(205, 205, 205);
            }
        }

        private static double MergeStandardHourly(int standard, double existing,
            double incoming)
        {
            if (standard != 4)
            {
                return Math.Max(existing, incoming);
            }
            // S4 hourly priority: exceeded (2) > below threshold (1) >
            // exempted (3); an hour with any exceeded minute never becomes
            // "exempted" merely because 3 > 2 numerically.
            var a = (int)Math.Round(existing);
            var b = (int)Math.Round(incoming);
            if (a == 2 || b == 2) return 2;
            if (a == 1 || b == 1) return 1;
            return 3;
        }

        private static Color SeverityColor(int severity)
        {
            if (severity < 0)
            {
                return Color.FromArgb(205, 205, 205);
            }
            var index = Math.Max(0, Math.Min(SeverityColors.Length - 1,
                severity));
            return SeverityColors[index];
        }

        private static Color Ramp(double value)
        {
            var t = Math.Max(0.0, Math.Min(1.0, value));
            for (var index = 1; index < StopPositions.Length; index++)
            {
                if (t > StopPositions[index])
                {
                    continue;
                }
                var span = StopPositions[index] - StopPositions[index - 1];
                var local = span > 0.0
                    ? (t - StopPositions[index - 1]) / span
                    : 0.0;
                var first = StopColors[index - 1];
                var second = StopColors[index];
                return Color.FromArgb(
                    (int)Math.Round(first.R + (second.R - first.R) * local),
                    (int)Math.Round(first.G + (second.G - first.G) * local),
                    (int)Math.Round(first.B + (second.B - first.B) * local));
            }
            return StopColors[StopColors.Length - 1];
        }
    }
}
