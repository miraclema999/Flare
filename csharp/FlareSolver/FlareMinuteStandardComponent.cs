using System;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// Read-time per-minute S1-S4 Window compliance series for one detector.
    /// This battery never changes the Solver: it projects the stored
    /// EventStore standard flags / S4 math into a Minute Plot-ready Goo.
    /// </summary>
    public class FlareMinuteStandardComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InDetector = 1;
        private const int InStandard = 2;
        private const int InAge = 3;
        private const int InThreshold = 4;
        private const int InAdaptationMode = 5;
        private const int InAdaptationLb = 6;
        private const int InExempt = 7;
        private const int InPigmentation = 8;
        private const int InModel = 9;

        private const int OutSeries = 0;
        private const int OutTimes = 1;
        private const int OutIndices = 2;
        private const int OutCodes = 3;
        private const int OutValues = 4;
        private const int OutFlags = 5;
        private const int OutReport = 6;

        private MinuteStandardSeriesData _cached;
        private string _cachedKey;

        public FlareMinuteStandardComponent()
            : base("Flare Minute Standard", "FlareMinuteStandard",
                   "Per-minute S1-S4 Window compliance series of one detector " +
                   "(read-time only; connect its series output to Flare Minute Plot). " +
                   "S1/S2/S3 use stored event standard flags; S4 uses the same " +
                   "CIE 146 / Holladay veil-luminance math as Flare S4 Window. " +
                   "Targets: a detector is mapped to its Annual Basis target_id; " +
                   "detectors sharing one target_id are merged by the S batteries, " +
                   "while this minute series always shows this detector's own events.",
                   "Flare", "Results")
        {
        }

        public override void CreateAttributes()
        {
            m_attributes = new FlareMinuteStandardAttributes(this);
        }

        public override Guid ComponentGuid =>
            new Guid("b2e6a0d1-7f31-4d5a-9a7c-3c1e9b6f5a11");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.MinuteSeries;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Requires a Full solve (Summary-only keeps " +
                "no minute rows).",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("detector_", "Di",
                "Detector index (0-based). This is a per-detector view; see the " +
                "report for its detector -> target_id -> Annual Basis target row mapping.",
                GH_ParamAccess.item, 0);
            pManager.AddIntegerParameter("standard_", "Std",
                "Window standard: 1 = S1 Window (CN National), 2 = S2 Window " +
                "(CN Shanghai 2024), 3 = S3 Window (German LAI fixed receptor), " +
                "4 = S4 Window (CIE 146 / Holladay).",
                GH_ParamAccess.item, 1);
            pManager.AddNumberParameter("age_", "A",
                "S4 observer age (years, 1-120; default 60, matches S4 Window). " +
                "Ignored for S1-S3 and by the Holladay model.",
                GH_ParamAccess.item, 60.0);
            pManager.AddNumberParameter("lv_threshold_", "Lv",
                "S4 Lv reporting threshold (cd/m2; default 500, matches S4 Window). " +
                "Used only when standard_ = 4.",
                GH_ParamAccess.item, 500.0);
            pManager.AddIntegerParameter("adaptation_mode_", "Lb",
                "S4 background adaptation luminance preset for TI: 0 = urban " +
                "(1000 cd/m2), 1 = roadway (5), 2 = twilight (10). Default 0 " +
                "(S4 Window); ignored for S1-S3.",
                GH_ParamAccess.item, 0);
            pManager.AddNumberParameter("adaptation_Lb_", "LbV",
                "Custom background adaptation luminance Lb (cd/m2); >0 overrides " +
                "adaptation_mode_. Default 0 = preset. Ignored for S1-S3.",
                GH_ParamAccess.item, 0.0);
            pManager.AddBooleanParameter("exempt_direct_sun_", "Ex",
                "S4 direct-sun dominance exemption (default False, matches S4 " +
                "Window). Ignored for S1-S3.",
                GH_ParamAccess.item, false);
            pManager.AddNumberParameter("pigmentation_", "P",
                "S4 CIE 146 eye pigmentation p (0-1.2; default 0.5). Ignored " +
                "for S1-S3 and Holladay.",
                GH_ParamAccess.item, 0.5);
            pManager.AddIntegerParameter("model_", "Md",
                "S4 model: 0 = CIE 146:2002 (default), 1 = Holladay/Hassall. " +
                "Ignored for S1-S3.",
                GH_ParamAccess.item, 0);
            for (var index = 1; index < 10; index++)
            {
                pManager[index].Optional = true;
            }
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddGenericParameter("series", "S",
                "Minute-standard series object; connect to Flare Minute Plot's " +
                "_standard_series_ input.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("times", "T",
                "ISO local time of each emitted minute.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("indices", "I",
                "Catalog sample index of each emitted minute.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("codes", "C",
                "Per-minute compliance code (see standard-specific legend in " +
                "Flare Minute Plot / report).", GH_ParamAccess.list);
            pManager.AddNumberParameter("values", "V",
                "Per-minute S4 veiling luminance Lv (cd/m2); 0 for S1-S3.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("flags", "F",
                "Bit flags: 1 qualified, 2 time>30, 4 luminance fail, 8 day>30, " +
                "16 annual>30 h, 32 raw exceeded, 64 exempted.", GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var detector = 0;
            var standard = 1;
            var age = 60.0;
            var threshold = 500.0;
            var adaptationMode = 0;
            var adaptationOverride = 0.0;
            var exempt = false;
            var pigmentation = 0.5;
            var model = 0;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InDetector, ref detector);
            DA.GetData(InStandard, ref standard);
            DA.GetData(InAge, ref age);
            DA.GetData(InThreshold, ref threshold);
            DA.GetData(InAdaptationMode, ref adaptationMode);
            DA.GetData(InAdaptationLb, ref adaptationOverride);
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
                runId,
                detector.ToString(CultureInfo.InvariantCulture),
                standard.ToString(CultureInfo.InvariantCulture),
                age.ToString("R", CultureInfo.InvariantCulture),
                threshold.ToString("R", CultureInfo.InvariantCulture),
                adaptationMode.ToString(CultureInfo.InvariantCulture),
                adaptationOverride.ToString("R", CultureInfo.InvariantCulture),
                exempt ? "1" : "0",
                pigmentation.ToString("R", CultureInfo.InvariantCulture),
                model.ToString(CultureInfo.InvariantCulture),
            });
            if (_cached != null && _cachedKey == key)
            {
                Publish(DA, _cached);
                Message = _cached.Message;
                return;
            }
            try
            {
                if (standard < 1 || standard > 4)
                {
                    throw new InvalidOperationException(
                        "standard_ must be 1 (S1 Window), 2 (S2 Window), " +
                        "3 (S3 Window) or 4 (S4 Window).");
                }
                var result = AnnualBatteryData.RequireResult(runId);
                if (result.IsSummaryOnly)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "This result was solved with summary_only_: per-minute " +
                        "rows are not kept. Turn summary_only_ off and re-run.");
                    PublishEmpty(DA, "summary_only_ result: no per-minute rows.");
                    return;
                }
                if (detector < 0 || detector >= result.DetectorCount)
                {
                    throw new InvalidOperationException(string.Format(
                        "detector_ {0} is outside 0..{1}", detector,
                        result.DetectorCount - 1));
                }
                if (result.TargetTypes != null
                    && detector < result.TargetTypes.Length
                    && result.TargetTypes[detector] != 0)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "Minute Standard supports S1-S4 Window only; detector " +
                        detector + " is a driver target (not applicable).");
                    PublishEmpty(DA, "driver target: S1-S4 Window not applicable.");
                    return;
                }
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
                        "model_ must be 0 (CIE 146) or 1 (Holladay).");
                }
                FlareNative.EnsureAbi();
                var adaptation = FlareS4BatteryComponentBase.AdaptationLuminance(
                    adaptationMode, adaptationOverride);
                var parameters = new FlareDisabilityParams
                {
                    Age = age,
                    PigmentationP = pigmentation,
                    LvThreshold = threshold,
                    AdaptationLb = adaptation,
                    ExemptDirectSun = (byte)(exempt ? 1 : 0),
                };
                var clock = System.Diagnostics.Stopwatch.StartNew();
                FlareSceneHandle scene = null;
                FlareMinuteStandardRow[] rows;
                try
                {
                    var scenePointer = IntPtr.Zero;
                    if (standard == 4 && exempt)
                    {
                        if (result.Scene == null)
                        {
                            throw new InvalidOperationException(
                                "This run was stored without a packed scene; " +
                                "rerun the Solver to use the direct-sun exemption.");
                        }
                        scene = FlareSceneHandle.Create(result.Scene);
                        scenePointer = scene.DangerousGetHandle();
                    }
                    rows = FlareReaders.ReadMinuteStandardSeries(
                        result.Events.DangerousGetHandle(),
                        result.Bundle.Catalog.DangerousGetHandle(),
                        scenePointer, (uint)detector, (uint)standard,
                        parameters, (uint)model);
                }
                finally
                {
                    scene?.Dispose();
                }
                var table = CatalogTable.Read(
                    result.Bundle.Catalog.DangerousGetHandle(),
                    result.CatalogSamples);
                var data = new MinuteStandardSeriesData
                {
                    RunId = result.RunId,
                    Detector = detector,
                    Standard = standard,
                    StandardName = MinuteStandardSeriesData.NameOf(standard),
                    Times = new string[rows.Length],
                    Indices = new int[rows.Length],
                    Codes = new int[rows.Length],
                    Values = new double[rows.Length],
                    Flags = new int[rows.Length],
                };
                var codeCounts = new int[8];
                for (var index = 0; index < rows.Length; index++)
                {
                    var row = rows[index];
                    data.Times[index] = table.IsoTime((int)row.Time);
                    data.Indices[index] = (int)row.Time;
                    data.Codes[index] = (int)row.Code;
                    data.Values[index] = row.Value;
                    data.Flags[index] = (int)row.Flags;
                    if (row.Code < codeCounts.Length)
                    {
                        codeCounts[row.Code]++;
                    }
                }
                var targetIds = result.TargetIds ?? Array.Empty<string>();
                data.TargetId = detector < targetIds.Length
                    ? (targetIds[detector] ?? string.Empty) : string.Empty;
                data.SharedDetectorCount = string.IsNullOrEmpty(data.TargetId)
                    ? 1
                    : Math.Max(1, targetIds.Count(id => id == data.TargetId));
                try
                {
                    var groups = AnnualBatteryData.BuildGroups(result);
                    if (detector < groups.Indices.Length)
                    {
                        data.TargetRow = (int)groups.Indices[detector];
                    }
                }
                catch
                {
                    data.TargetRow = -1;
                }
                data.Report = BuildReport(data, codeCounts,
                    standard == 4 ? adaptation : 0.0, threshold, age,
                    pigmentation, model, exempt, adaptationMode,
                    adaptationOverride, clock.Elapsed.TotalSeconds);
                data.Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} det {1} · {2} rows",
                    MinuteStandardSeriesData.NameOf(standard).Split(' ')[0],
                    detector, rows.Length);
                _cachedKey = key;
                _cached = data;
                Publish(DA, data);
                Message = data.Message;
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException || error is FlareAbiException
                        ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private static string BuildReport(MinuteStandardSeriesData data,
            int[] codeCounts, double adaptation, double threshold, double age,
            double pigmentation, int model, bool exempt, int adaptationMode,
            double adaptationOverride, double seconds)
        {
            var report = new StringBuilder();
            report.AppendLine("Flare Minute Standard 1.12.7 (read-time window compliance)");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detector: {1}; standard: {2}; rows: {3}.",
                data.RunId, data.Detector, data.StandardName, data.Count)
                .AppendLine();
            report.AppendLine("Detector -> target rule: a detector maps to its " +
                "target_id; the Annual S batteries merge all detectors sharing " +
                "that target_id into one target row (target_ids are sorted " +
                "unique IDs). This minute series is per DETECTOR and does not " +
                "merge other detectors; in the 04 example each detector has one " +
                "unique target_id, but branch/row order follows target_ids, not " +
                "detector index. Map detector -> target with Annual Basis " +
                "detector_target_ids.");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Detector {0}: target_id '{1}', Annual target row {2}, shared " +
                "by {3} detector(s).",
                data.Detector, data.TargetId, data.TargetRow,
                data.SharedDetectorCount).AppendLine();
            switch (data.Standard)
            {
                case 1:
                    report.AppendLine("Rule: S1 Window (CN National): reflected " +
                        "elevation 0-45 deg, no luminance gate; continuous segment " +
                        ">30 min fails. Code 1 = qualified segment <=30 min; " +
                        "code 2 = qualified segment >30 min (FAIL contributor).");
                    break;
                case 2:
                    report.AppendLine("Rule: S2 Window (CN Shanghai 2024): time " +
                        "channel (elevation 0-45 deg, continuous >30 min) OR " +
                        "luminance channel (elevation tiers B >=2000/4000, equality " +
                        "fails). Code 1 = time qualified <=30 min; 2 = time >30 min; " +
                        "3 = luminance fail; 4 = time >30 min + luminance fail.");
                    break;
                case 3:
                    report.AppendLine("Rule: S3 Window (German LAI): events within " +
                        "the 10 deg direct-sun mask are excluded; no CN elevation " +
                        "cap/luminance gate; fail if max daily >30 min OR annual " +
                        ">30 h. Code 1 = qualified day <=30 min; 2 = qualified day " +
                        ">30 min; flags bit 16 marks annual >30 h.");
                    break;
                case 4:
                    report.AppendFormat(CultureInfo.InvariantCulture,
                        "Rule: S4 Window (measurement only, no pass/status): " +
                        "Lv > lv_threshold_={0:G6} cd/m2; age={1:G6}, Lb={2:G6} " +
                        "(mode {3}, override {4:G6}), pigmentation={5:G6}, " +
                        "model={6}, exempt_direct_sun={7}. Code 1 = below threshold; " +
                        "2 = exceeded; 3 = direct-sun exempted.",
                        threshold, age, adaptation, adaptationMode,
                        adaptationOverride, pigmentation,
                        model, exempt ? "True" : "False").AppendLine();
                    break;
            }
            for (var code = 1; code <= 4; code++)
            {
                if (codeCounts[code] > 0)
                {
                    report.AppendFormat(CultureInfo.InvariantCulture,
                        "Code {0} ({1}): {2} minutes.", code,
                        MinuteStandardSeriesData.CodeLabel(data.Standard, code),
                        codeCounts[code]).AppendLine();
                }
            }
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Read {0:F4} s. {1}", seconds, FlareResultStore.Describe());
            return report.ToString().TrimEnd();
        }

        private static void Publish(IGH_DataAccess DA, MinuteStandardSeriesData data)
        {
            DA.SetData(OutSeries, new FlareMinuteStandardSeriesGoo(data));
            DA.SetDataList(OutTimes, data.Times);
            DA.SetDataList(OutIndices, data.Indices);
            DA.SetDataList(OutCodes, data.Codes);
            DA.SetDataList(OutValues, data.Values);
            DA.SetDataList(OutFlags, data.Flags);
            DA.SetData(OutReport, data.Report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            var data = new MinuteStandardSeriesData
            {
                Report = report,
                Message = report,
            };
            DA.SetData(OutSeries, new FlareMinuteStandardSeriesGoo(data));
            DA.SetDataList(OutTimes, Array.Empty<string>());
            DA.SetDataList(OutIndices, Array.Empty<int>());
            DA.SetDataList(OutCodes, Array.Empty<int>());
            DA.SetDataList(OutValues, Array.Empty<double>());
            DA.SetDataList(OutFlags, Array.Empty<int>());
            DA.SetData(OutReport, report);
        }
    }
}
