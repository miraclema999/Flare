using System;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Text;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// S2 evidence detail battery: keeps the worst-event / tier / source-face /
    /// time / segment evidence out of the compact S2 Window verdict battery.
    /// One row per target in Flare Annual Basis target order; driver targets
    /// are N/A.
    /// </summary>
    public class FlareS2EvidenceComponent : GH_Component
    {
        private const int InRunId = 0;

        private const int OutTargetIds = 0;
        private const int OutEvidenceStatus = 1;
        private const int OutPeakB0To15 = 2;
        private const int OutPeakB15To30 = 3;
        private const int OutWorstB = 4;
        private const int OutWorstLimit = 5;
        private const int OutWorstExcessRatio = 6;
        private const int OutWorstElevationDeg = 7;
        private const int OutWorstTier = 8;
        private const int OutWorstDetector = 9;
        private const int OutWorstSequence = 10;
        private const int OutWorstTimeIndex = 11;
        private const int OutWorstTimeLst = 12;
        private const int OutWorstTimeAt = 13;
        private const int OutWorstFirstFace = 14;
        private const int OutWorstSourceMesh = 15;
        private const int OutWorstSourceMeshFace = 16;
        private const int OutWorstSegmentStartLst = 17;
        private const int OutWorstSegmentEndLst = 18;
        private const int OutWorstSegmentStartAt = 19;
        private const int OutWorstSegmentEndAt = 20;
        private const int OutReport = 21;

        private string _cachedKey;
        private S2EvidenceOutput _cached;

        public FlareS2EvidenceComponent()
            : base("Flare S2 Evidence", "FlareS2Evidence",
                   "Detailed Shanghai S2 worst-event evidence, one row per target " +
                   "in Flare Annual Basis target order: tier peaks, B/limit worst " +
                   "event, signed elevation, detector/sequence/time index, source " +
                   "mesh face, LST/AT timestamps and the worst contiguous segment. " +
                   "Use Flare S2 Window for the compact status/pass and channel " +
                   "booleans. Driver targets are N/A.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("3da49050-d3da-4afe-be34-3c6e1c5e708e");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.S2Evidence;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R",
                "Solver run_id (FLR-...). Full and summary_only_ runs are supported; " +
                "summary runs require one unique target id per detector.",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("target_ids", "T",
                "Target id for each row (same order as Flare Annual Basis).",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("evidence_status", "Es",
                "Native S2 evidence coverage code per target: 0 = complete, " +
                "1 = incomplete, 2 = NOT_APPLICABLE (driver target), " +
                "3 = unsupported. This is the evidence-status code, not the " +
                "unified status code of the S1/S2/S3 verdict batteries.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_B_0_15", "B0",
                "Peak event B (cd/m2) in the exact [0,15) deg luminance tier.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("peak_B_15_30", "B15",
                "Peak event B (cd/m2) in the exact [15,30] deg luminance tier.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("worst_B", "WB",
                "B (cd/m2) of the event with maximum B/limit excess ratio.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("worst_limit", "WL",
                "Luminance limit (2000 or 4000 cd/m2) of that worst-ratio event.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("worst_excess_ratio", "WR",
                "B/limit of the worst-ratio event; >= 1 is a violation.",
                GH_ParamAccess.list);
            pManager.AddNumberParameter("worst_elevation_deg", "WE",
                "Signed detector -> first-hit elevation of the worst event, deg.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_tier", "Wt",
                "1 = [0,15) deg tier; 2 = [15,30] deg tier; 0 = absent/N/A.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_detector", "Wd",
                "Source detector index of the worst event; -1 when absent/N/A.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_sequence", "Ws",
                "Source sequence index; -1 when absent/N/A.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_time_index", "Wi",
                "Catalog time index; -1 when absent/N/A.", GH_ParamAccess.list);
            pManager.AddTextParameter("worst_time_LST", "WtL",
                "Local-standard ISO timestamp of the worst event; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("worst_time_AT", "WtA",
                "True-solar time (HH:mm:ss) of the worst event; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_first_face", "Wf",
                "Flat original face id of the worst event; -1 when absent/N/A.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_source_mesh", "Wm",
                "Rhino source mesh index; -1 when absent/N/A.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("worst_source_mesh_face", "Wmf",
                "Rhino source mesh face index; -1 when absent/N/A.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("worst_segment_start_LST", "WsL",
                "Worst S2 continuous-segment start, local standard ISO; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("worst_segment_end_LST", "WeL",
                "Worst S2 continuous-segment end, local standard ISO; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("worst_segment_start_AT", "WsA",
                "Worst S2 continuous-segment start, true solar HH:mm:ss; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("worst_segment_end_AT", "WeA",
                "Worst S2 continuous-segment end, true solar HH:mm:ss; empty when absent.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("report", "Rp",
                "Evidence availability counts, rule version and read time.",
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
                var data = AnnualBatteryData.Read(runId, 2, false);
                var result = data.Result;
                var assessment = data.RequireAssessment();
                var count = data.Groups.Count;
                var targetIds = (string[])data.Groups.Ids.Clone();
                var evidenceStatus = new int[count];
                var peak0 = new double[count];
                var peak15 = new double[count];
                var worstB = new double[count];
                var worstLimit = new double[count];
                var worstRatio = new double[count];
                var worstElevation = new double[count];
                var worstTier = new int[count];
                var worstDetector = new int[count];
                var worstSequence = new int[count];
                var worstTimeIndex = new int[count];
                var worstTimeLst = new string[count];
                var worstTimeAt = new string[count];
                var worstFirstFace = new int[count];
                var worstSourceMesh = new int[count];
                var worstSourceMeshFace = new int[count];
                var worstSegmentStartLst = new string[count];
                var worstSegmentEndLst = new string[count];
                var worstSegmentStartAt = new string[count];
                var worstSegmentEndAt = new string[count];
                var source = FlareReaders.MapSourceFaces(
                    result, assessment.WorstFirstFace);
                var catalog = CatalogTable.Read(
                    result.Bundle.Catalog.DangerousGetHandle(),
                    result.CatalogSamples);
                var yearStart = new DateTime(result.Year, 1, 1);
                for (var group = 0; group < count; group++)
                {
                    var inDomain = data.Groups.Types[group] == 0;
                    if (!inDomain)
                    {
                        evidenceStatus[group] = 2;
                        peak0[group] = double.NaN;
                        peak15[group] = double.NaN;
                        worstB[group] = double.NaN;
                        worstLimit[group] = double.NaN;
                        worstRatio[group] = double.NaN;
                        worstElevation[group] = double.NaN;
                        worstTier[group] = 0;
                        worstDetector[group] = -1;
                        worstSequence[group] = -1;
                        worstTimeIndex[group] = -1;
                        worstTimeLst[group] = string.Empty;
                        worstTimeAt[group] = string.Empty;
                        worstFirstFace[group] = -1;
                        worstSourceMesh[group] = -1;
                        worstSourceMeshFace[group] = -1;
                        worstSegmentStartLst[group] = string.Empty;
                        worstSegmentEndLst[group] = string.Empty;
                        worstSegmentStartAt[group] = string.Empty;
                        worstSegmentEndAt[group] = string.Empty;
                        continue;
                    }
                    evidenceStatus[group] = assessment.EvidenceStatus[group];
                    peak0[group] = assessment.PeakB0To15[group];
                    peak15[group] = assessment.PeakB15To30[group];
                    worstB[group] = assessment.WorstB[group];
                    worstLimit[group] = assessment.WorstLimit[group];
                    worstRatio[group] = assessment.WorstExcessRatio[group];
                    worstElevation[group] = assessment.WorstElevationDeg[group];
                    worstTier[group] = assessment.WorstTier[group];
                    worstDetector[group] = ToSigned(assessment.WorstDetector[group]);
                    worstSequence[group] = ToSigned(assessment.WorstSequence[group]);
                    worstTimeIndex[group] = ToSigned(assessment.WorstTimeIndex[group]);
                    worstTimeLst[group] = string.Empty;
                    worstTimeAt[group] = string.Empty;
                    var time = assessment.WorstTimeIndex[group];
                    if (time != uint.MaxValue && time < (uint)catalog.Count)
                    {
                        worstTimeLst[group] = catalog.IsoTime((int)time);
                        var moment = catalog.Moment((int)time);
                        var microseconds = (moment - yearStart).Ticks / 10L;
                        worstTimeAt[group] = FlareTimeTools.TrueSolarText(
                            result, microseconds);
                    }
                    worstFirstFace[group] = ToSigned(assessment.WorstFirstFace[group]);
                    worstSourceMesh[group] = ToSigned(source.Mesh[group]);
                    worstSourceMeshFace[group] = ToSigned(source.Face[group]);
                    worstSegmentStartLst[group] = string.Empty;
                    worstSegmentEndLst[group] = string.Empty;
                    worstSegmentStartAt[group] = string.Empty;
                    worstSegmentEndAt[group] = string.Empty;
                    var start = assessment.WorstSegmentStartMicroseconds[group];
                    var end = assessment.WorstSegmentEndMicroseconds[group];
                    if (start != 0 || end != 0)
                    {
                        worstSegmentStartLst[group] =
                            FlareTimeTools.IsoFromMicroseconds(result.Year, start);
                        worstSegmentEndLst[group] =
                            FlareTimeTools.IsoFromMicroseconds(result.Year, end);
                        worstSegmentStartAt[group] =
                            FlareTimeTools.TrueSolarText(result, start);
                        worstSegmentEndAt[group] =
                            FlareTimeTools.TrueSolarText(result, end);
                    }
                }
                var output = new S2EvidenceOutput
                {
                    Key = runId,
                    RunId = result.RunId,
                    RuleVersion = FlareNative.RuleVersion(),
                    TargetIds = targetIds,
                    EvidenceStatus = evidenceStatus,
                    PeakB0To15 = peak0,
                    PeakB15To30 = peak15,
                    WorstB = worstB,
                    WorstLimit = worstLimit,
                    WorstExcessRatio = worstRatio,
                    WorstElevationDeg = worstElevation,
                    WorstTier = worstTier,
                    WorstDetector = worstDetector,
                    WorstSequence = worstSequence,
                    WorstTimeIndex = worstTimeIndex,
                    WorstTimeLst = worstTimeLst,
                    WorstTimeAt = worstTimeAt,
                    WorstFirstFace = worstFirstFace,
                    WorstSourceMesh = worstSourceMesh,
                    WorstSourceMeshFace = worstSourceMeshFace,
                    WorstSegmentStartLst = worstSegmentStartLst,
                    WorstSegmentEndLst = worstSegmentEndLst,
                    WorstSegmentStartAt = worstSegmentStartAt,
                    WorstSegmentEndAt = worstSegmentEndAt,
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

        private static int ToSigned(uint value)
        {
            return value == uint.MaxValue ? -1 : (int)value;
        }

        private static void Publish(IGH_DataAccess DA, S2EvidenceOutput output)
        {
            DA.SetDataList(OutTargetIds, output.TargetIds);
            DA.SetDataList(OutEvidenceStatus, output.EvidenceStatus);
            DA.SetDataList(OutPeakB0To15, output.PeakB0To15);
            DA.SetDataList(OutPeakB15To30, output.PeakB15To30);
            DA.SetDataList(OutWorstB, output.WorstB);
            DA.SetDataList(OutWorstLimit, output.WorstLimit);
            DA.SetDataList(OutWorstExcessRatio, output.WorstExcessRatio);
            DA.SetDataList(OutWorstElevationDeg, output.WorstElevationDeg);
            DA.SetDataList(OutWorstTier, output.WorstTier);
            DA.SetDataList(OutWorstDetector, output.WorstDetector);
            DA.SetDataList(OutWorstSequence, output.WorstSequence);
            DA.SetDataList(OutWorstTimeIndex, output.WorstTimeIndex);
            DA.SetDataList(OutWorstTimeLst, output.WorstTimeLst);
            DA.SetDataList(OutWorstTimeAt, output.WorstTimeAt);
            DA.SetDataList(OutWorstFirstFace, output.WorstFirstFace);
            DA.SetDataList(OutWorstSourceMesh, output.WorstSourceMesh);
            DA.SetDataList(OutWorstSourceMeshFace, output.WorstSourceMeshFace);
            DA.SetDataList(OutWorstSegmentStartLst, output.WorstSegmentStartLst);
            DA.SetDataList(OutWorstSegmentEndLst, output.WorstSegmentEndLst);
            DA.SetDataList(OutWorstSegmentStartAt, output.WorstSegmentStartAt);
            DA.SetDataList(OutWorstSegmentEndAt, output.WorstSegmentEndAt);
            DA.SetData(OutReport, output.Report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetDataList(OutTargetIds, Array.Empty<string>());
            DA.SetDataList(OutEvidenceStatus, Array.Empty<int>());
            DA.SetDataList(OutPeakB0To15, Array.Empty<double>());
            DA.SetDataList(OutPeakB15To30, Array.Empty<double>());
            DA.SetDataList(OutWorstB, Array.Empty<double>());
            DA.SetDataList(OutWorstLimit, Array.Empty<double>());
            DA.SetDataList(OutWorstExcessRatio, Array.Empty<double>());
            DA.SetDataList(OutWorstElevationDeg, Array.Empty<double>());
            DA.SetDataList(OutWorstTier, Array.Empty<int>());
            DA.SetDataList(OutWorstDetector, Array.Empty<int>());
            DA.SetDataList(OutWorstSequence, Array.Empty<int>());
            DA.SetDataList(OutWorstTimeIndex, Array.Empty<int>());
            DA.SetDataList(OutWorstTimeLst, Array.Empty<string>());
            DA.SetDataList(OutWorstTimeAt, Array.Empty<string>());
            DA.SetDataList(OutWorstFirstFace, Array.Empty<int>());
            DA.SetDataList(OutWorstSourceMesh, Array.Empty<int>());
            DA.SetDataList(OutWorstSourceMeshFace, Array.Empty<int>());
            DA.SetDataList(OutWorstSegmentStartLst, Array.Empty<string>());
            DA.SetDataList(OutWorstSegmentEndLst, Array.Empty<string>());
            DA.SetDataList(OutWorstSegmentStartAt, Array.Empty<string>());
            DA.SetDataList(OutWorstSegmentEndAt, Array.Empty<string>());
            DA.SetData(OutReport, report);
        }

        private sealed class S2EvidenceOutput
        {
            internal string Key = string.Empty;
            internal string RunId = string.Empty;
            internal string RuleVersion = string.Empty;
            internal string[] TargetIds = Array.Empty<string>();
            internal int[] EvidenceStatus = Array.Empty<int>();
            internal double[] PeakB0To15 = Array.Empty<double>();
            internal double[] PeakB15To30 = Array.Empty<double>();
            internal double[] WorstB = Array.Empty<double>();
            internal double[] WorstLimit = Array.Empty<double>();
            internal double[] WorstExcessRatio = Array.Empty<double>();
            internal double[] WorstElevationDeg = Array.Empty<double>();
            internal int[] WorstTier = Array.Empty<int>();
            internal int[] WorstDetector = Array.Empty<int>();
            internal int[] WorstSequence = Array.Empty<int>();
            internal int[] WorstTimeIndex = Array.Empty<int>();
            internal string[] WorstTimeLst = Array.Empty<string>();
            internal string[] WorstTimeAt = Array.Empty<string>();
            internal int[] WorstFirstFace = Array.Empty<int>();
            internal int[] WorstSourceMesh = Array.Empty<int>();
            internal int[] WorstSourceMeshFace = Array.Empty<int>();
            internal string[] WorstSegmentStartLst = Array.Empty<string>();
            internal string[] WorstSegmentEndLst = Array.Empty<string>();
            internal string[] WorstSegmentStartAt = Array.Empty<string>();
            internal string[] WorstSegmentEndAt = Array.Empty<string>();
            internal double Seconds;
            internal string Message = string.Empty;
            internal string Report = string.Empty;

            internal void Build()
            {
                var complete = 0;
                var incomplete = 0;
                var na = 0;
                var unsupported = 0;
                for (var index = 0; index < EvidenceStatus.Length; index++)
                {
                    switch (EvidenceStatus[index])
                    {
                        case 0: complete++; break;
                        case 1: incomplete++; break;
                        case 2: na++; break;
                        default: unsupported++; break;
                    }
                }
                Message = string.Format(CultureInfo.InvariantCulture,
                    "evidence {0} complete / {1} incomplete / {2} N/A | {3:F2} s",
                    complete, incomplete, na, Seconds);
                var report = new StringBuilder();
                report.AppendLine("Flare S2 Evidence 1.12.7 (CN Shanghai 2024)");
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Rule version: {0}; run: {1}; target rows: {2}.",
                    RuleVersion, RunId, TargetIds.Length).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Evidence status counts: {0} complete, {1} incomplete, " +
                    "{2} N/A (driver), {3} unsupported. Worst-event fields are " +
                    "empty/NaN/-1 when absent; driver rows are always N/A. " +
                    "The compact S2 duration/luminance verdict is in Flare S2 Window.",
                    complete, incomplete, na, unsupported).AppendLine();
                report.AppendFormat(CultureInfo.InvariantCulture,
                    "Read {0:F4} s. {1}", Seconds,
                    FlareResultStore.Describe());
                Report = report.ToString().TrimEnd();
            }
        }
    }
}
