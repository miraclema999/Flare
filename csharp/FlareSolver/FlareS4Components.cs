using System;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Shared implementation of the two S4 batteries (window and road). S4 is
    /// CIE 146:2002 / Holladay disability glare and deliberately publishes
    /// measurements only: no pass/status or threshold pass boolean is emitted,
    /// because the legal interpretation depends on the project threshold and
    /// the chosen observer/adaptation parameters. Each battery filters the
    /// per-detector rows to its window/driver domain while retaining the full
    /// detector order; outside-domain rows are NaN (projection_status = -1).
    /// </summary>
    public abstract class FlareS4BatteryComponentBase : GH_Component
    {
        private const int InRunId = 0;
        private const int InAge = 1;
        private const int InThreshold = 2;
        private const int InAdaptationMode = 3;
        private const int InAdaptationLb = 4;
        private const int InExempt = 5;
        private const int InPigmentation = 6;
        private const int InModel = 7;

        private const int OutMaxLv = 0;
        private const int OutMaxTi = 1;
        private const int OutPeakIrradiance = 2;
        private const int OutExceededMinutes = 3;
        private const int OutExceededPct = 4;
        private const int OutPoints = 5;
        private const int OutExemptedMinutes = 6;
        private const int OutReport = 7;
        private const int OutMaxDailyExceeded = 8;
        private const int OutRawExceeded = 9;
        private const int OutMaxDailyRaw = 10;
        private const int OutMaxDailyExempt = 11;
        private const int OutPeakProjected = 12;
        private const int OutProjectionStatus = 13;

        private S4Output _cached;

        protected FlareS4BatteryComponentBase(string name, string nickname,
            string description)
            : base(name, nickname, description, "Flare", "Results")
        {
        }

        /// <summary>0 = window targets, 1 = driver targets.</summary>
        protected abstract byte DomainTargetType { get; }
        protected abstract string DomainName { get; }
        protected abstract double DefaultAge { get; }
        protected abstract int DefaultAdaptationMode { get; }
        protected abstract bool DefaultExempt { get; }

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.DisabilityGlare;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Accepts Full and summary_only_ runs; " +
                "summary_only_ supports only the seven canonical S4 presets " +
                "and stride 1. This battery filters the rows to " + DomainName +
                " targets; the other domain is NaN / projection_status -1.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("age_", "A",
                "Observer age in years (1-120, default " + DefaultAge.ToString(
                    "G", CultureInfo.InvariantCulture) + "). Drives the CIE 146:2002 " +
                "ageing scatter factor (1 + (A/62.5)^4); ignored by Holladay.",
                GH_ParamAccess.item, DefaultAge);
            pManager.AddNumberParameter("lv_threshold_", "Lv",
                "Equivalent veiling luminance Lv reporting threshold (cd/m^2, " +
                "default 500). Used for exceeded_minutes / exceeded_pct; S4 does " +
                "not emit a pass/status output because the applicable limit is " +
                "project-specific.", GH_ParamAccess.item, 500.0);
            pManager.AddIntegerParameter("adaptation_mode_", "Lb",
                "Background adaptation luminance preset for TI (%): 0 = urban " +
                "daytime (1000 cd/m^2), 1 = roadway driving (5 cd/m^2), " +
                "2 = twilight/overcast (10 cd/m^2). Default for this battery is " +
                DefaultAdaptationMode.ToString(CultureInfo.InvariantCulture) +
                ". adaptation_Lb_ > 0 overrides it.", GH_ParamAccess.item,
                DefaultAdaptationMode);
            pManager.AddNumberParameter("adaptation_Lb_", "LbV",
                "Custom background adaptation luminance Lb (cd/m^2). Positive " +
                "overrides adaptation_mode_; 0 uses the preset.",
                GH_ParamAccess.item, 0.0);
            pManager.AddBooleanParameter("exempt_direct_sun_", "Ex",
                "Direct-sun dominance exemption: a minute is exempted when the " +
                "unblocked direct sun produces Lv_sun > Lv_refl. Default for this " +
                "battery is " + (DefaultExempt ? "True" : "False") + ". The " +
                "window default matches the CIE 60-year no-exempt preset; the " +
                "road default matches the canonical age-40 / Lb-5 / exempt driver " +
                "preset.", GH_ParamAccess.item, DefaultExempt);
            pManager.AddNumberParameter("pigmentation_", "P",
                "CIE 146:2002 eye pigmentation factor p (0.0-1.2, default 0.5): " +
                "0.0 very dark brown, 0.5 regular dark brown, 1.0 light eyes, " +
                "1.2 very light blue. Mainly affects theta > 30 deg.",
                GH_ParamAccess.item, 0.5);
            pManager.AddIntegerParameter("model_", "Md",
                "0 (default) = CIE 146:2002 general equation (age and pigmentation " +
                "apply). 1 = Holladay (1927) / Hassall (1991), the Sydney DCP " +
                "baseline: Lv = 10 * E_glare / theta^2 with theta clamped to " +
                "[1.5, 60] deg; age_ and pigmentation_ are ignored and noted in " +
                "report.", GH_ParamAccess.item, 0);
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddNumberParameter("max_Lv", "Lv",
                "Annual maximum equivalent veiling luminance Lv per detector " +
                "(cd/m^2, coplanar reflections at the same instant added " +
                "physically). Outside this battery's " + DomainName +
                " domain: NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("max_TI", "TI",
                "Annual maximum threshold increment TI (%) per detector from Lv " +
                "and Lb using the CIE 31 / EN 13201 two-slope form (Lb <= 5: " +
                "65 Lv / Lb^0.8; Lb > 5: 95 Lv / Lb^1.05). Outside domain: NaN.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_irradiance", "Irr",
                "Annual peak reflected solar irradiance per detector (W/m^2, " +
                "summed over reflecting groups of the same instant). Outside " +
                "domain: NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("exceeded_minutes", "Em",
                "Union of effective minutes with Lv > lv_threshold_ per detector " +
                "(exempted minutes removed when exemption is on). Outside domain: " +
                "NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("exceeded_pct", "Ep",
                "Share of annual daytime catalog minutes above the threshold (%). " +
                "Outside domain: NaN.", GH_ParamAccess.list);
            pManager.AddPointParameter("points", "P",
                "All detector positions in Solver _points order (same row order " +
                "as every numeric output; outside-domain rows are still present).",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("exempted_minutes", "Exm",
                "Minutes exempted by direct-sun dominance when exempt_direct_sun_ " +
                "is on; all zero when off. Outside domain: NaN.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp",
                "Parameters, domain row count, affected/exceeding counts, global " +
                "maxima and query time. S4 has no pass/status output by design.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("max_daily_exceeded_minutes", "Dm",
                "Largest daily net over-threshold minutes after exemptions, per " +
                "detector. Outside domain: NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("raw_exceeded_minutes", "Raw",
                "Annual over-threshold minutes before exemptions; raw = net + " +
                "exempt. Outside domain: NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("max_daily_raw_exceeded_minutes", "Draw",
                "Largest daily raw over-threshold minutes before exemptions. " +
                "Outside domain: NaN.", GH_ParamAccess.list);
            pManager.AddNumberParameter("max_daily_exempted_minutes", "Dexm",
                "Largest daily direct-sun-exempted minutes. Outside domain: NaN.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_projected_irradiance", "Pirr",
                "Specular-only irradiance projected onto receiver_normal; NaN " +
                "when projection data is unavailable or outside this battery's " +
                "domain.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("projection_status", "Pst",
                "0 = receiver projection complete; 1 = unavailable (not a computed " +
                "zero); -1 = outside this battery's " + DomainName + " domain.",
                GH_ParamAccess.list);
            FlarePins.UseFullNames(this);
        }

        internal static double AdaptationLuminance(int mode, double overrideLb)
        {
            if (overrideLb > 0.0)
            {
                return overrideLb;
            }
            switch (mode)
            {
                case 1:
                    return 5.0;
                case 2:
                    return 10.0;
                default:
                    return 1000.0;
            }
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var age = DefaultAge;
            var threshold = 500.0;
            var mode = DefaultAdaptationMode;
            var overrideLb = 0.0;
            var exempt = DefaultExempt;
            var pigmentation = 0.5;
            var model = 0;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InAge, ref age);
            DA.GetData(InThreshold, ref threshold);
            DA.GetData(InAdaptationMode, ref mode);
            DA.GetData(InAdaptationLb, ref overrideLb);
            DA.GetData(InExempt, ref exempt);
            DA.GetData(InPigmentation, ref pigmentation);
            DA.GetData(InModel, ref model);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            var key = string.Join("|", new[]
            {
                GetType().Name,
                DomainTargetType.ToString(CultureInfo.InvariantCulture),
                runId,
                age.ToString("R", CultureInfo.InvariantCulture),
                threshold.ToString("R", CultureInfo.InvariantCulture),
                mode.ToString(CultureInfo.InvariantCulture),
                overrideLb.ToString("R", CultureInfo.InvariantCulture),
                exempt ? "1" : "0",
                pigmentation.ToString("R", CultureInfo.InvariantCulture),
                model.ToString(CultureInfo.InvariantCulture),
            });
            if (_cached != null && _cached.Key == key)
            {
                Publish(DA, _cached);
                Message = _cached.Message;
                return;
            }
            try
            {
                FlareNative.EnsureAbi();
                if (!(age >= 1.0 && age <= 120.0))
                {
                    throw new InvalidOperationException("age_ must be within 1-120.");
                }
                if (!(pigmentation >= 0.0 && pigmentation <= 1.2))
                {
                    throw new InvalidOperationException(
                        "pigmentation_ must be within 0.0-1.2.");
                }
                if (!(threshold > 0.0))
                {
                    throw new InvalidOperationException("lv_threshold_ must be positive.");
                }
                if (model < 0 || model > 1)
                {
                    throw new InvalidOperationException(
                        "model_ must be 0 (CIE 146:2002) or 1 (Holladay/Hassall).");
                }
                var adaptation = AdaptationLuminance(mode, overrideLb);
                var result = AnnualBatteryData.RequireResult(runId);
                var clock = System.Diagnostics.Stopwatch.StartNew();
                var rows = FlareReaders.ReadS4Details(
                    runId, model, age, pigmentation, threshold, adaptation,
                    exempt, 1);
                if (rows.Count != result.DetectorCount
                    || result.TargetTypes == null
                    || result.TargetTypes.Length != result.DetectorCount)
                {
                    throw new InvalidOperationException(
                        "Disability rows or target types do not match detector count.");
                }
                var count = rows.Count;
                var maxLv = new double[count];
                var maxTi = new double[count];
                var peakIrr = new double[count];
                var exceeded = new double[count];
                var exceededPct = new double[count];
                var exempted = new double[count];
                var maxDailyExceeded = new double[count];
                var rawExceeded = new double[count];
                var maxDailyRaw = new double[count];
                var maxDailyExempt = new double[count];
                var peakProjected = new double[count];
                var projectionStatus = new int[count];
                var inDomainCount = 0;
                for (var detector = 0; detector < count; detector++)
                {
                    var inDomain = result.TargetTypes[detector] == DomainTargetType;
                    if (!inDomain)
                    {
                        maxLv[detector] = double.NaN;
                        maxTi[detector] = double.NaN;
                        peakIrr[detector] = double.NaN;
                        exceeded[detector] = double.NaN;
                        exceededPct[detector] = double.NaN;
                        exempted[detector] = double.NaN;
                        maxDailyExceeded[detector] = double.NaN;
                        rawExceeded[detector] = double.NaN;
                        maxDailyRaw[detector] = double.NaN;
                        maxDailyExempt[detector] = double.NaN;
                        peakProjected[detector] = double.NaN;
                        projectionStatus[detector] = -1;
                        continue;
                    }
                    inDomainCount++;
                    maxLv[detector] = rows.MaxLv[detector];
                    maxTi[detector] = rows.MaxTi[detector];
                    peakIrr[detector] = rows.PeakIrradiance[detector];
                    exceeded[detector] = rows.ExceededMinutes[detector];
                    exceededPct[detector] = rows.ExceededPct[detector];
                    exempted[detector] = rows.ExemptedMinutes[detector];
                    maxDailyExceeded[detector] = rows.MaxDailyExceededMinutes[detector];
                    rawExceeded[detector] = rows.RawExceededMinutes[detector];
                    maxDailyRaw[detector] = rows.MaxDailyRawExceededMinutes[detector];
                    maxDailyExempt[detector] = rows.MaxDailyExemptedMinutes[detector];
                    peakProjected[detector] = rows.PeakProjectedIrradiance[detector];
                    projectionStatus[detector] = rows.ProjectionStatus[detector];
                }
                var points = result.Points ?? Array.Empty<Point3d>();
                if (points.Length != count)
                {
                    var copy = new Point3d[count];
                    Array.Copy(points, copy, Math.Min(points.Length, copy.Length));
                    points = copy;
                }
                var output = new S4Output
                {
                    Key = key,
                    RunId = result.RunId,
                    DomainName = DomainName,
                    MaxLv = maxLv,
                    MaxTi = maxTi,
                    PeakIrradiance = peakIrr,
                    ExceededMinutes = exceeded,
                    ExceededPct = exceededPct,
                    Points = points,
                    ExemptedMinutes = exempted,
                    MaxDailyExceeded = maxDailyExceeded,
                    RawExceeded = rawExceeded,
                    MaxDailyRaw = maxDailyRaw,
                    MaxDailyExempt = maxDailyExempt,
                    PeakProjected = peakProjected,
                    ProjectionStatus = projectionStatus,
                    InDomainCount = inDomainCount,
                    TotalCount = count,
                    Age = age,
                    Pigmentation = pigmentation,
                    Threshold = threshold,
                    Adaptation = adaptation,
                    Mode = mode,
                    Exempt = exempt,
                    Model = model,
                    RoughFaceCount = result.RoughFaceCount,
                    Seconds = clock.Elapsed.TotalSeconds,
                };
                output.Build();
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

        private static void Publish(IGH_DataAccess DA, S4Output output)
        {
            DA.SetDataList(OutMaxLv, output.MaxLv);
            DA.SetDataList(OutMaxTi, output.MaxTi);
            DA.SetDataList(OutPeakIrradiance, output.PeakIrradiance);
            DA.SetDataList(OutExceededMinutes, output.ExceededMinutes);
            DA.SetDataList(OutExceededPct, output.ExceededPct);
            DA.SetDataList(OutPoints, output.Points);
            DA.SetDataList(OutExemptedMinutes, output.ExemptedMinutes);
            DA.SetData(OutReport, output.Report);
            DA.SetDataList(OutMaxDailyExceeded, output.MaxDailyExceeded);
            DA.SetDataList(OutRawExceeded, output.RawExceeded);
            DA.SetDataList(OutMaxDailyRaw, output.MaxDailyRaw);
            DA.SetDataList(OutMaxDailyExempt, output.MaxDailyExempt);
            DA.SetDataList(OutPeakProjected, output.PeakProjected);
            DA.SetDataList(OutProjectionStatus, output.ProjectionStatus);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutMaxLv, Array.Empty<double>());
            DA.SetDataList(OutMaxTi, Array.Empty<double>());
            DA.SetDataList(OutPeakIrradiance, Array.Empty<double>());
            DA.SetDataList(OutExceededMinutes, Array.Empty<double>());
            DA.SetDataList(OutExceededPct, Array.Empty<double>());
            DA.SetDataList(OutPoints, Array.Empty<Point3d>());
            DA.SetDataList(OutExemptedMinutes, Array.Empty<double>());
            DA.SetData(OutReport, report);
            DA.SetDataList(OutMaxDailyExceeded, Array.Empty<double>());
            DA.SetDataList(OutRawExceeded, Array.Empty<double>());
            DA.SetDataList(OutMaxDailyRaw, Array.Empty<double>());
            DA.SetDataList(OutMaxDailyExempt, Array.Empty<double>());
            DA.SetDataList(OutPeakProjected, Array.Empty<double>());
            DA.SetDataList(OutProjectionStatus, Array.Empty<int>());
        }

        private sealed class S4Output
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal string DomainName = string.Empty;
            internal double[] MaxLv = Array.Empty<double>();
            internal double[] MaxTi = Array.Empty<double>();
            internal double[] PeakIrradiance = Array.Empty<double>();
            internal double[] ExceededMinutes = Array.Empty<double>();
            internal double[] ExceededPct = Array.Empty<double>();
            internal Point3d[] Points = Array.Empty<Point3d>();
            internal double[] ExemptedMinutes = Array.Empty<double>();
            internal double[] MaxDailyExceeded = Array.Empty<double>();
            internal double[] RawExceeded = Array.Empty<double>();
            internal double[] MaxDailyRaw = Array.Empty<double>();
            internal double[] MaxDailyExempt = Array.Empty<double>();
            internal double[] PeakProjected = Array.Empty<double>();
            internal int[] ProjectionStatus = Array.Empty<int>();
            internal int InDomainCount;
            internal int TotalCount;
            internal double Age;
            internal double Pigmentation;
            internal double Threshold;
            internal double Adaptation;
            internal int Mode;
            internal bool Exempt;
            internal int Model;
            internal int RoughFaceCount;
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var exceeding = 0;
                var affected = 0;
                var maxLv = 0.0;
                var maxTi = 0.0;
                var maxIrr = 0.0;
                var maxDaily = 0.0;
                var lvIndex = -1;
                var irrIndex = -1;
                var exempted = 0.0;
                for (var index = 0; index < TotalCount; index++)
                {
                    if (ProjectionStatus[index] < 0)
                    {
                        continue;
                    }
                    if (ExceededMinutes[index] > 0.0)
                    {
                        exceeding++;
                    }
                    if (MaxLv[index] > 0.0 || PeakIrradiance[index] > 0.0)
                    {
                        affected++;
                    }
                    if (MaxLv[index] > maxLv)
                    {
                        maxLv = MaxLv[index];
                        lvIndex = index;
                    }
                    if (MaxTi[index] > maxTi)
                    {
                        maxTi = MaxTi[index];
                    }
                    if (PeakIrradiance[index] > maxIrr)
                    {
                        maxIrr = PeakIrradiance[index];
                        irrIndex = index;
                    }
                    if (MaxDailyExceeded[index] > maxDaily)
                    {
                        maxDaily = MaxDailyExceeded[index];
                    }
                    if (ExemptedMinutes[index] > exempted)
                    {
                        exempted = ExemptedMinutes[index];
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0}: {1}/{2} > {3:G6} cd/m2 | {4:F2} s",
                    DomainName, exceeding, InDomainCount, Threshold, Seconds);
                var report = new StringBuilder();
                report.AppendLine("Flare S4 " +
                    (DomainName == "driver" ? "Road" : "Window") +
                    " 1.12.6 / " + (Model == 1
                        ? "Holladay (1927) / Hassall (1991)"
                        : "CIE 146:2002"));
                report.AppendFormat(CultureInfo.InvariantCulture, "Surface: {0}",
                    RoughFaceCount > 0
                        ? string.Format(CultureInfo.InvariantCulture,
                            "Specular + GPU GGX ({0} rough faces)", RoughFaceCount)
                        : "Specular only").AppendLine();
                report.AppendLine(Model == 1
                    ? "Model: Holladay (1927) / Hassall (1991); Lv = 10 E / theta^2, " +
                      "theta clamped to [1.5, 60] deg; age_ and pigmentation_ ignored."
                    : "Model: CIE 146:2002 general equation; age and pigmentation apply.");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Run: {0}; detectors: {1} ({2} {3} in domain; outside-domain " +
                    "rows are NaN / projection_status -1); age {4:F0} y; " +
                    "pigmentation {5:F2}; Lv threshold {6:F1} cd/m2; " +
                    "Lb {7:F1} cd/m2 ({8}); direct-sun exemption {9}.",
                    RunId, TotalCount, InDomainCount, DomainName, Age, Pigmentation,
                    Threshold, Adaptation,
                    Mode == 0 ? "urban daytime" : Mode == 1 ? "roadway" : "twilight",
                    Exempt ? "on" : "off").AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Exceeding {0} of {1} in-domain detectors; carrying reflections " +
                    "{2}. Global maxima: Lv {3:F2} cd/m2{4}, TI {5:F2} %, reflected " +
                    "irradiance {6:F2} W/m2{7}; max daily exceeded minutes {8:F1}.",
                    exceeding, InDomainCount, affected, maxLv,
                    lvIndex >= 0 ? string.Format(CultureInfo.InvariantCulture,
                        " (detector {0})", lvIndex) : string.Empty,
                    maxTi, maxIrr,
                    irrIndex >= 0 ? string.Format(CultureInfo.InvariantCulture,
                        " (detector {0})", irrIndex) : string.Empty,
                    maxDaily).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Max single-detector exempted minutes: {0:F0}. S4 is a " +
                    "measurement battery: no pass/status output is emitted by design.",
                    exempted).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Query {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }

    /// <summary>S4 disability glare for window targets (CIE 146 default).</summary>
    public class FlareS4WindowComponent : FlareS4BatteryComponentBase
    {
        public FlareS4WindowComponent()
            : base("Flare S4 Window", "FlareS4Window",
                   "S4 CIE 146:2002 / Holladay disability glare for window " +
                   "targets: Lv, TI, reflected irradiance, raw/net/exempt " +
                   "minutes and projected irradiance. Full detector order is " +
                   "kept; driver rows are NaN (projection_status -1). No " +
                   "pass/status output by design. Window default: age 60, " +
                   "urban Lb 1000 cd/m2, no direct-sun exemption (canonical " +
                   "summary preset).")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("cf74301f-6606-4654-8d48-ef023750ffd4");

        protected override Bitmap Icon => FlareIcons.S4Window;

        protected override byte DomainTargetType => 0;
        protected override string DomainName => "window";
        protected override double DefaultAge => 60.0;
        protected override int DefaultAdaptationMode => 0;
        protected override bool DefaultExempt => false;
    }

    /// <summary>S4 disability glare for driver targets (roadway adaptation).</summary>
    public class FlareS4RoadComponent : FlareS4BatteryComponentBase
    {
        public FlareS4RoadComponent()
            : base("Flare S4 Road", "FlareS4Road",
                   "S4 CIE 146:2002 / Holladay disability glare for driver " +
                   "targets: Lv, TI, reflected irradiance, raw/net/exempt " +
                   "minutes and projected irradiance. Full detector order is " +
                   "kept; window rows are NaN (projection_status -1). No " +
                   "pass/status output by design. Road default: age 40, " +
                   "roadway Lb 5 cd/m2, direct-sun exemption on (canonical " +
                   "driver summary preset).")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("1ed42fe9-49ab-4b7a-bf76-1e297c08eb75");

        protected override Bitmap Icon => FlareIcons.S4Road;

        protected override byte DomainTargetType => 1;
        protected override string DomainName => "driver";
        protected override double DefaultAge => 40.0;
        protected override int DefaultAdaptationMode => 1;
        protected override bool DefaultExempt => true;
    }
}
