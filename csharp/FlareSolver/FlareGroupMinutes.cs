using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace FlareSolver
{
    /// <summary>
    /// 1.9.4: options for <see cref="FlareReaders.ExportGroupMinutes"/>. The
    /// defaults export every active group-minute of the whole catalog in the
    /// catalog's native local-standard clock.
    /// </summary>
    public sealed class GroupMinuteOptions
    {
        /// <summary>0 = native catalog clock, 1 = apparent solar (AT), 2 = local standard.</summary>
        public int TimeBasis;
        /// <summary>bit0 facade, bit1 plaza, bit2 driver; -1 means all.</summary>
        public int DomainMask = -1;
        /// <summary>Also emit active=0 daylight rows for every group.</summary>
        public bool IncludeInactive;
        /// <summary>Inclusive 0-based day-of-year index; -1 means the first day.</summary>
        public int StartDayIndex = -1;
        /// <summary>Inclusive 0-based day-of-year index; -1 means the last day.</summary>
        public int EndDayIndex = -1;
        /// <summary>Skip minutes below this solar altitude; 0 disables it.</summary>
        public double MinAltitudeDegrees;
        /// <summary>
        /// Apply the same direct-sun S4 exemption as Flare S4 Window / S4 Road
        /// when the run still holds its packed scene. Off reports the raw
        /// threshold in both S4 columns.
        /// </summary>
        public bool ApplyDirectSunExemption = true;
        /// <summary>Scenario id written to the sparse table; defaults to runId.</summary>
        public string ScenarioId;
        /// <summary>Scenario metadata; written to the sparse table when supplied.</summary>
        public string Prototype;
        public string Material;
        public double Latitude = double.NaN;
        public double RhoNormal = double.NaN;
        /// <summary>
        /// 1.9.4: when outputPath ends in .csv, write .csv.gz instead and
        /// return the actual compressed path. Default true; set false only
        /// when an uncompressed CSV is explicitly required.
        /// </summary>
        public bool CompressSparse = true;
    }

    /// <summary>1.9.4: result of a sparse group-minute export.</summary>
    public sealed class GroupMinuteExportResult
    {
        public string Path;
        public string GroupsPath;
        public string Schema = "flare.group_minutes.v1";
        public ulong RowCount;
        public int GroupCount;
        public int TimeBasis;
        public long EventCount;
        public bool ExemptionApplied;
        public bool Compressed;
        public string Sha256;
        public string CoveragePath = string.Empty;
        public string RunManifestPath = string.Empty;
        public string RuleVersion = string.Empty;
    }

    public sealed class CatalogCoverageExportResult
    {
        public string Path = string.Empty;
        public int RowCount;
        public int TimeBasis;
        public string Sha256 = string.Empty;
    }

    /// <summary>1.9.4: result of a full-year solar-calendar mask export.</summary>
    public sealed class CalendarMaskExportResult
    {
        public string Path;
        public int RowCount;
        public int Year;
        public int TimeBasis;
        public double Latitude;
        public string Sha256;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareGroupInfoV1
    {
        public uint StructSize;
        public uint GroupId;
        public uint DetectorCount;
        public byte ReceptorDomain;
        public byte ReceptorType;
        public ushort Pad;
        public IntPtr GroupCodeUtf8;
        public IntPtr GroupNameUtf8;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareGroupMinuteOptionsV1
    {
        public uint StructSize;
        public uint TimeBasis;
        public uint DomainMask;
        public uint IncludeInactive;
        public uint StartDayIndex;
        public uint EndDayIndex;
        public int MinAltitudeMdeg;
        public uint Reserved;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareGroupMinuteOptionsV1Ext
    {
        public FlareGroupMinuteOptionsV1 Base;
        public IntPtr Scene;
        public IntPtr DetectorPositions;
        public IntPtr EyeDirections;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareGroupMinuteRowV1
    {
        public uint StructSize;
        public uint GroupId;
        public uint CatalogTimeIndex;
        public ushort Year;
        public byte Month;
        public byte Day;
        public byte Hour;
        public byte Minute;
        public ushort MinuteOfDay;
        public ushort DayOfYear;
        public ushort Pad0;
        public uint GroupDetectorCount;
        public uint AvailableDetectors;
        public uint ActiveDetectors;
        public uint Pad1;
        public ulong EventCount;
        public uint TwoBounceEventCount;
        public uint NegElevEventCount;
        public uint MaxNPanels;
        public uint Pad2;
        public double SolarAltitudeDeg;
        public double MaxBCdm2;
        public double MeanLvCie20Cdm2;
        public double MaxLvCie20Cdm2;
        public double MeanLvCie40Cdm2;
        public double P50LvCie40Cdm2;
        public double P95LvCie40Cdm2;
        public double MaxLvCie40Cdm2;
        public double MeanLvCie60Cdm2;
        public double MaxLvCie60Cdm2;
        public double MeanLvHolladayCdm2;
        public double MaxLvHolladayCdm2;
        public double MeanIreflWm2;
        public double MaxIreflWm2;
        public double MaxLspecCdm2;
        public double MinThetaViewDeg;
        public uint S1ActiveDetectors;
        public uint S2ActiveDetectors;
        public uint S3QualifiedDetectors;
        public uint S4LvExceededDetectors;
        public uint S4FailedDetectors;
        public uint S4FailedNoexemptDetectors;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareCalendarMaskRowV1
    {
        public uint StructSize;
        public uint TimeBasis;
        public ushort Year;
        public ushort DayOfYear;
        public ushort MinuteOfDay;
        public byte Month;
        public byte Day;
        public byte Hour;
        public byte Minute;
        public byte IsDaylight;
        public byte IsHGe10;
        public byte IsCn24TermDay;
        public byte Pad0;
        public byte Pad1;
        public byte Pad2;
        public double SolarAltitudeDeg;
        public double SolarAzimuthDeg;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareCatalogCoverageRowV1
    {
        public uint StructSize;
        public uint TimeBasis;
        public uint CatalogTimeIndex;
        public ushort Year;
        public byte Month;
        public byte Day;
        public byte Hour;
        public byte Minute;
        public ushort MinuteOfDay;
        public ushort DayOfYear;
        public ushort Pad;
        public double CoveredMinutes;
        public double Hoy;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FlareGroupMinuteRowV2
    {
        public uint StructSize;
        public uint GroupId;
        public uint CatalogTimeIndex;
        public ushort Year;
        public byte Month;
        public byte Day;
        public byte Hour;
        public byte Minute;
        public ushort MinuteOfDay;
        public ushort DayOfYear;
        public ushort Pad0;
        public uint GroupDetectorCount;
        public uint AvailableDetectors;
        public uint ActiveDetectors;
        public uint Pad1;
        public ulong EventCount;
        public double SolarAltitudeDeg;
        public double MaxBCdm2;
        public double MeanLvCie20Cdm2;
        public double MaxLvCie20Cdm2;
        public double MeanLvCie40Cdm2;
        public double MaxLvCie40Cdm2;
        public double MeanLvCie60Cdm2;
        public double MaxLvCie60Cdm2;
        public double MeanLvHolladayCdm2;
        public double MaxLvHolladayCdm2;
        public double MeanIreflWm2;
        public double MaxIreflWm2;
        public double PeakProjectedIreflWm2;
        public double MaxLspecCdm2;
        public double MinThetaViewDeg;
        public double CoveredMinutes;
        public double RawS4ExceededMinutes;
        public double NetS4ExceededMinutes;
        public double ExemptS4Minutes;
        public uint S1ActiveDetectors;
        public uint S2TimeQualifiedDetectors;
        public uint S2LuminanceExceededDetectors;
        public uint S3QualifiedDetectors;
        public uint S4RawExceededDetectors;
        public uint S4NetFailedDetectors;
        public byte CoverageStatus;
        public byte RoughCoverage;
        public byte ExemptionModel;
        public byte Pad2;
        public byte Pad3;
        public byte Pad4;
    }

    internal static unsafe partial class FlareNative
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        internal delegate int FlareGroupMinuteCallbackV1(
            FlareGroupMinuteRowV1* rows, uint rowCount, IntPtr userData);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_group_minutes_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern nuint flare_group_minute_row_v1_size();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern nuint flare_group_minute_options_v1_size();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_group_minutes_v1(
            IntPtr events, IntPtr catalog, uint* detectorGroup,
            uint detectorCount, FlareGroupInfoV1* groups, uint groupCount,
            FlareGroupMinuteOptionsV1* options,
            FlareGroupMinuteCallbackV1 callback, IntPtr userData,
            out ulong outRows);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        internal delegate int FlareGroupMinuteCallbackV2(
            FlareGroupMinuteRowV2* rows, uint rowCount, IntPtr userData);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_group_minutes_v2_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern nuint flare_group_minute_row_v2_size();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_group_minutes_v2(
            IntPtr events, IntPtr catalog, uint* detectorGroup,
            uint detectorCount, FlareGroupInfoV1* groups, uint groupCount,
            FlareGroupMinuteOptionsV1* options,
            FlareGroupMinuteCallbackV2 callback, IntPtr userData,
            out ulong outRows);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_calendar_mask_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_calendar_daylight_mask_v1(
            IntPtr catalog, FlareCalendarMaskRowV1* output, nuint capacity,
            out nuint outCount);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_calendar_daylight_mask_with_basis_v1(
            IntPtr catalog, uint timeBasis, FlareCalendarMaskRowV1* output,
            nuint capacity, out nuint outCount);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint flare_catalog_coverage_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern nuint flare_catalog_coverage_row_v1_size();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int flare_catalog_coverage_v1(
            IntPtr catalog, uint timeBasis, double timeStepMinutes,
            FlareCatalogCoverageRowV1* output, nuint capacity, out nuint outCount);
    }

    public static unsafe partial class FlareReaders
    {
        private sealed class GroupSpec
        {
            internal int GroupId;
            internal string Code = string.Empty;
            internal string Name = string.Empty;
            internal byte Domain;
            internal byte ReceptorType;
            internal int DetectorCount;
        }

        private sealed class CsvSink
        {
            internal StreamWriter Writer;
            internal string ScenarioId = string.Empty;
            internal string RunId = string.Empty;
            internal string Prototype = string.Empty;
            internal string Material = string.Empty;
            internal double Latitude = double.NaN;
            internal double RhoNormal = double.NaN;
            internal int TimeBasis = 2;
            internal GroupSpec[] Groups = Array.Empty<GroupSpec>();
            internal long EventCount;
            internal Exception Failure;

            internal int OnRows(
                FlareGroupMinuteRowV1* rows, uint rowCount, IntPtr userData)
            {
                try
                {
                    for (var index = 0; index < rowCount; index++)
                    {
                        WriteRow(rows[index]);
                    }
                    Writer.Flush();
                    return 0;
                }
                catch (Exception error)
                {
                    Failure = error;
                    return 1;
                }
            }

            private void WriteRow(FlareGroupMinuteRowV1 row)
            {
                var group = Groups[row.GroupId];
                var line = new StringBuilder(320);
                Field(line, ScenarioId);
                Field(line, RunId);
                Field(line, Prototype);
                Field(line, Material);
                Real(line, Latitude);
                Real(line, RhoNormal);
                Number(line, row.GroupId);
                Field(line, group.Code);
                Field(line, group.Name);
                Number(line, group.Domain);
                Number(line, group.ReceptorType);
                Number(line, row.GroupDetectorCount);
                Number(line, row.CatalogTimeIndex);
                Field(line, string.Format(CultureInfo.InvariantCulture,
                    "{0:D4}-{1:D2}-{2:D2}", row.Year, row.Month, row.Day));
                Number(line, row.Year);
                Number(line, row.Month);
                Number(line, row.Day);
                Number(line, row.Hour);
                Number(line, row.Minute);
                Number(line, row.MinuteOfDay);
                Number(line, row.DayOfYear);
                Number(line, TimeBasis);
                Number(line, row.AvailableDetectors);
                Number(line, row.ActiveDetectors);
                Unsigned(line, row.EventCount);
                Number(line, row.TwoBounceEventCount);
                Number(line, row.NegElevEventCount);
                Number(line, row.MaxNPanels);
                Real(line, row.SolarAltitudeDeg);
                Real(line, row.MaxBCdm2);
                Real(line, row.MeanLvCie20Cdm2);
                Real(line, row.MaxLvCie20Cdm2);
                Real(line, row.MeanLvCie40Cdm2);
                Real(line, row.P50LvCie40Cdm2);
                Real(line, row.P95LvCie40Cdm2);
                Real(line, row.MaxLvCie40Cdm2);
                Real(line, row.MeanLvCie60Cdm2);
                Real(line, row.MaxLvCie60Cdm2);
                Real(line, row.MeanLvHolladayCdm2);
                Real(line, row.MaxLvHolladayCdm2);
                Real(line, row.MeanIreflWm2);
                Real(line, row.MaxIreflWm2);
                Real(line, row.MaxLspecCdm2);
                Real(line, row.MinThetaViewDeg);
                Number(line, row.S1ActiveDetectors);
                Number(line, row.S2ActiveDetectors);
                Number(line, row.S3QualifiedDetectors);
                Number(line, row.S4LvExceededDetectors);
                Number(line, row.S4FailedDetectors);
                Number(line, row.S4FailedNoexemptDetectors);
                EventCount = checked(EventCount + (long)row.EventCount);
                Writer.WriteLine(line.ToString());
            }
        }

        private sealed class CsvSinkV2
        {
            internal StreamWriter Writer;
            internal string ScenarioId = string.Empty;
            internal string RunId = string.Empty;
            internal string Prototype = string.Empty;
            internal string Material = string.Empty;
            internal double Latitude = double.NaN;
            internal double RhoNormal = double.NaN;
            internal int TimeBasis = 2;
            internal GroupSpec[] Groups = Array.Empty<GroupSpec>();
            internal long EventCount;
            internal Exception Failure;

            internal int OnRows(
                FlareGroupMinuteRowV2* rows, uint rowCount, IntPtr userData)
            {
                try
                {
                    for (var index = 0; index < rowCount; index++)
                    {
                        WriteRow(rows[index]);
                    }
                    Writer.Flush();
                    return 0;
                }
                catch (Exception error)
                {
                    Failure = error;
                    return 1;
                }
            }

            private void WriteRow(FlareGroupMinuteRowV2 row)
            {
                var group = Groups[row.GroupId];
                var line = new StringBuilder(360);
                Field(line, ScenarioId);
                Field(line, RunId);
                Field(line, Prototype);
                Field(line, Material);
                Real(line, Latitude);
                Real(line, RhoNormal);
                Number(line, row.GroupId);
                Field(line, group.Code);
                Field(line, group.Name);
                Number(line, group.Domain);
                Number(line, group.ReceptorType);
                Number(line, row.GroupDetectorCount);
                Number(line, row.CatalogTimeIndex);
                Field(line, string.Format(CultureInfo.InvariantCulture,
                    "{0:D4}-{1:D2}-{2:D2}", row.Year, row.Month, row.Day));
                Number(line, row.Year);
                Number(line, row.Month);
                Number(line, row.Day);
                Number(line, row.Hour);
                Number(line, row.Minute);
                Number(line, row.MinuteOfDay);
                Number(line, row.DayOfYear);
                Number(line, TimeBasis);
                Number(line, row.AvailableDetectors);
                Number(line, row.ActiveDetectors);
                Unsigned(line, row.EventCount);
                Real(line, row.SolarAltitudeDeg);
                Real(line, row.MaxBCdm2);
                Real(line, row.MeanLvCie20Cdm2);
                Real(line, row.MaxLvCie20Cdm2);
                Real(line, row.MeanLvCie40Cdm2);
                Real(line, row.MaxLvCie40Cdm2);
                Real(line, row.MeanLvCie60Cdm2);
                Real(line, row.MaxLvCie60Cdm2);
                Real(line, row.MeanLvHolladayCdm2);
                Real(line, row.MaxLvHolladayCdm2);
                Real(line, row.MeanIreflWm2);
                Real(line, row.MaxIreflWm2);
                Real(line, row.PeakProjectedIreflWm2);
                Real(line, row.MaxLspecCdm2);
                Real(line, row.MinThetaViewDeg);
                Real(line, row.CoveredMinutes);
                Real(line, row.RawS4ExceededMinutes);
                Real(line, row.NetS4ExceededMinutes);
                Real(line, row.ExemptS4Minutes);
                Number(line, row.S1ActiveDetectors);
                Number(line, row.S2TimeQualifiedDetectors);
                Number(line, row.S2LuminanceExceededDetectors);
                Number(line, row.S3QualifiedDetectors);
                Number(line, row.S4RawExceededDetectors);
                Number(line, row.S4NetFailedDetectors);
                Number(line, row.CoverageStatus);
                Number(line, row.RoughCoverage);
                Number(line, row.ExemptionModel);
                EventCount = checked(EventCount + (long)row.EventCount);
                Writer.WriteLine(line.ToString());
            }
        }

        private const string GroupMinuteHeader =
            "scenario_id,run_id,prototype,material,latitude,rho_normal," +
            "group_id,group_code,group_name," +
            "receptor_domain,receptor_type,group_detector_count," +
            "catalog_time_index,date,year,month,day,hour,minute,minute_of_day," +
            "day_of_year,time_basis,available_detectors,active_detectors,event_count," +
            "two_bounce_event_count,neg_elev_event_count,max_n_panels," +
            "solar_altitude_deg,max_b_cdm2,mean_lv_cie20_cdm2,max_lv_cie20_cdm2," +
            "mean_lv_cie40_cdm2,p50_lv_cie40_cdm2,p95_lv_cie40_cdm2," +
            "max_lv_cie40_cdm2,mean_lv_cie60_cdm2,max_lv_cie60_cdm2," +
            "mean_lv_holladay_cdm2,max_lv_holladay_cdm2,mean_irefl_wm2," +
            "max_irefl_wm2,max_lspec_cdm2,min_theta_view_deg," +
            "s1_active_detectors,s2_active_detectors,s3_qualified_detectors," +
            "s4_lv_exceeded_detectors,s4_failed_detectors," +
            "s4_failed_noexempt_detectors";

        private const string GroupMinuteHeaderV2 =
            "scenario_id,run_id,prototype,material,latitude,rho_normal," +
            "group_id,group_code,group_name," +
            "receptor_domain,receptor_type,group_detector_count," +
            "catalog_time_index,date,year,month,day,hour,minute,minute_of_day," +
            "day_of_year,time_basis,available_detectors,active_detectors,event_count," +
            "solar_altitude_deg,max_b_cdm2,mean_lv_cie20_cdm2,max_lv_cie20_cdm2," +
            "mean_lv_cie40_cdm2,max_lv_cie40_cdm2,mean_lv_cie60_cdm2,max_lv_cie60_cdm2," +
            "mean_lv_holladay_cdm2,max_lv_holladay_cdm2,mean_irefl_wm2,max_irefl_wm2," +
            "peak_projected_irefl_wm2,max_lspec_cdm2,min_theta_view_deg,covered_minutes," +
            "raw_s4_exceeded_minutes,net_s4_exceeded_minutes,exempt_s4_minutes," +
            "s1_active_detectors,s2_time_qualified_detectors," +
            "s2_luminance_exceeded_detectors,s3_qualified_detectors," +
            "s4_raw_exceeded_detectors,s4_net_failed_detectors," +
            "coverage_status,rough_coverage,exemption_model";

        /// <summary>
        /// 1.9.4: stream a live run's full event store into a sparse
        /// group-minute CSV (plain `.csv` or gzip `.csv.gz`). Call it before
        /// the run leaves the session store. The companion `out.groups.csv`
        /// keeps group metadata even when a group has no active minute all year.
        /// </summary>
        public static GroupMinuteExportResult ExportGroupMinutes(
            string runId, string groupMapCsv, string groupInfoCsv,
            GroupMinuteOptions options, string outputPath)
        {
            if (string.IsNullOrWhiteSpace(runId))
            {
                throw new ArgumentException("runId is required", nameof(runId));
            }
            if (string.IsNullOrWhiteSpace(groupMapCsv)
                || !File.Exists(groupMapCsv))
            {
                throw new FileNotFoundException(
                    "group map CSV was not found", groupMapCsv);
            }
            if (string.IsNullOrWhiteSpace(groupInfoCsv)
                || !File.Exists(groupInfoCsv))
            {
                throw new FileNotFoundException(
                    "group info CSV was not found", groupInfoCsv);
            }
            if (string.IsNullOrWhiteSpace(outputPath))
            {
                throw new ArgumentException("outputPath is required", nameof(outputPath));
            }
            options ??= new GroupMinuteOptions();
            // 1.9.4: compressed sparse spool is the default. A caller that
            // passes "...csv" gets the actual "...csv.gz" path back in
            // GroupMinuteExportResult.Path.
            if (options.CompressSparse
                && outputPath.EndsWith(".csv", StringComparison.OrdinalIgnoreCase)
                && !outputPath.EndsWith(".csv.gz", StringComparison.OrdinalIgnoreCase))
            {
                outputPath += ".gz";
            }
            if (!outputPath.EndsWith(".csv", StringComparison.OrdinalIgnoreCase)
                && !outputPath.EndsWith(".csv.gz", StringComparison.OrdinalIgnoreCase))
            {
                throw new NotSupportedException(
                    "ExportGroupMinutes writes sparse CSV or .csv.gz in-process. " +
                    "Use a .csv.gz path (default recommended), then convert it " +
                    "offline with `python -m flare_export convert --input " +
                    "<sparse.csv.gz> --out <sparse.parquet>`.");
            }
            var result = Require(runId);
            if (result.IsSummaryOnly)
            {
                throw new InvalidOperationException(
                    "Group-minute export needs the full event store; rerun the " +
                    "Solver with summary_only_ off.");
            }
            FlareNative.EnsureGroupMinutesAbi();

            var groups = ReadGroupInfo(groupInfoCsv);
            var detectorGroup = ReadGroupMap(groupMapCsv, groups, result.DetectorCount);
            var scenarioId = string.IsNullOrWhiteSpace(options.ScenarioId)
                ? runId
                : options.ScenarioId;
            var timeBasis = options.TimeBasis == 0 ? 2 : options.TimeBasis;

            var codePointers = new IntPtr[groups.Count];
            var namePointers = new IntPtr[groups.Count];
            FlareSceneHandle sceneHandle = null;
            var positions = new double[result.DetectorCount * 3];
            var eyes = new double[result.DetectorCount * 3];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var point = result.Points[detector];
                positions[detector * 3] = point.X;
                positions[detector * 3 + 1] = point.Y;
                positions[detector * 3 + 2] = point.Z;
                var stored = result.EyeDirections ?? Array.Empty<double[]>();
                var eye = detector < stored.Length
                    ? stored[detector] ?? Array.Empty<double>()
                    : Array.Empty<double>();
                for (var axis = 0; axis < 3 && axis < eye.Length; axis++)
                {
                    eyes[detector * 3 + axis] = eye[axis];
                }
            }

            try
            {
                for (var index = 0; index < groups.Count; index++)
                {
                    codePointers[index] =
                        Marshal.StringToCoTaskMemUTF8(groups[index].Code);
                    namePointers[index] =
                        Marshal.StringToCoTaskMemUTF8(groups[index].Name);
                }
                var groupInfos = new FlareGroupInfoV1[groups.Count];
                for (var index = 0; index < groups.Count; index++)
                {
                    groupInfos[index] = new FlareGroupInfoV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareGroupInfoV1>(),
                        GroupId = (uint)groups[index].GroupId,
                        DetectorCount = (uint)groups[index].DetectorCount,
                        ReceptorDomain = groups[index].Domain,
                        ReceptorType = groups[index].ReceptorType,
                        GroupCodeUtf8 = codePointers[index],
                        GroupNameUtf8 = namePointers[index],
                    };
                }

                var hasEyeDirections = result.EyeDirections != null
                    && result.EyeDirections.Length >= result.DetectorCount;
                var applyExemption = options.ApplyDirectSunExemption
                    && result.Scene != null
                    && hasEyeDirections;
                IntPtr scenePointer = IntPtr.Zero;
                if (applyExemption)
                {
                    sceneHandle = FlareSceneHandle.Create(result.Scene);
                    scenePointer = sceneHandle.DangerousGetHandle();
                }

                var sink = new CsvSink
                {
                    ScenarioId = scenarioId,
                    RunId = runId,
                    Prototype = options.Prototype ?? string.Empty,
                    Material = options.Material ?? string.Empty,
                    Latitude = options.Latitude,
                    RhoNormal = options.RhoNormal,
                    TimeBasis = timeBasis,
                    Groups = groups.ToArray(),
                };
                var call = new FlareNative.FlareGroupMinuteCallbackV1(sink.OnRows);
                var optionsExt = new FlareGroupMinuteOptionsV1Ext
                {
                    Base = new FlareGroupMinuteOptionsV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareGroupMinuteOptionsV1Ext>(),
                        TimeBasis = (uint)Math.Max(0, options.TimeBasis),
                        DomainMask = unchecked((uint)options.DomainMask),
                        IncludeInactive = options.IncludeInactive ? 1u : 0u,
                        StartDayIndex = options.StartDayIndex < 0
                            ? uint.MaxValue
                            : (uint)options.StartDayIndex,
                        EndDayIndex = options.EndDayIndex < 0
                            ? uint.MaxValue
                            : (uint)options.EndDayIndex,
                        MinAltitudeMdeg = double.IsNaN(options.MinAltitudeDegrees)
                            || double.IsInfinity(options.MinAltitudeDegrees)
                            ? 0
                            : (int)Math.Round(
                                Math.Max(0.0, options.MinAltitudeDegrees) * 1000.0),
                        Reserved = 0,
                    },
                    Scene = scenePointer,
                };

                ulong rows = 0;
                using (var writer = CreateCsvWriter(outputPath))
                {
                    sink.Writer = writer;
                    writer.WriteLine(GroupMinuteHeader);
                    int status;
                    fixed (uint* map = detectorGroup)
                    fixed (FlareGroupInfoV1* infos = groupInfos)
                    fixed (double* positionsPointer = positions)
                    fixed (double* eyesPointer = eyes)
                    {
                        optionsExt.DetectorPositions = applyExemption
                            ? (IntPtr)positionsPointer
                            : IntPtr.Zero;
                        optionsExt.EyeDirections = applyExemption
                            ? (IntPtr)eyesPointer
                            : IntPtr.Zero;
                        status = FlareNative.flare_group_minutes_v1(
                            result.Events.DangerousGetHandle(),
                            result.Bundle.Catalog.DangerousGetHandle(),
                            map, (uint)detectorGroup.Length,
                            infos, (uint)groupInfos.Length,
                            (FlareGroupMinuteOptionsV1*)&optionsExt,
                            call, IntPtr.Zero, out rows);
                    }
                    if (status != 0)
                    {
                        if (sink.Failure != null)
                        {
                            throw new InvalidOperationException(
                                "Group-minute CSV write failed.", sink.Failure);
                        }
                        FlareNative.Check(status);
                    }
                    if (sink.Failure != null)
                    {
                        throw new InvalidOperationException(
                            "Group-minute CSV write failed.", sink.Failure);
                    }
                }
                WriteGroupSidecar(outputPath, groups);
                return new GroupMinuteExportResult
                {
                    Path = outputPath,
                    GroupsPath = GroupSidecarPath(outputPath),
                    RowCount = rows,
                    GroupCount = groups.Count,
                    TimeBasis = timeBasis,
                    EventCount = sink.EventCount,
                    ExemptionApplied = applyExemption,
                    Compressed = outputPath.EndsWith(".gz", StringComparison.OrdinalIgnoreCase),
                    Sha256 = ComputeSha256(outputPath),
                };
            }
            finally
            {
                sceneHandle?.Dispose();
                for (var index = 0; index < codePointers.Length; index++)
                {
                    if (codePointers[index] != IntPtr.Zero)
                    {
                        Marshal.FreeCoTaskMem(codePointers[index]);
                    }
                    if (namePointers[index] != IntPtr.Zero)
                    {
                        Marshal.FreeCoTaskMem(namePointers[index]);
                    }
                }
            }
        }

        /// <summary>Export the independent per-instant group-minute v2 schema.</summary>
        public static GroupMinuteExportResult ExportGroupMinutesV2(
            string runId, string groupMapCsv, string groupInfoCsv,
            GroupMinuteOptions options, string outputPath)
        {
            if (string.IsNullOrWhiteSpace(runId))
            {
                throw new ArgumentException("runId is required", nameof(runId));
            }
            if (string.IsNullOrWhiteSpace(groupMapCsv) || !File.Exists(groupMapCsv))
            {
                throw new FileNotFoundException("group map CSV was not found", groupMapCsv);
            }
            if (string.IsNullOrWhiteSpace(groupInfoCsv) || !File.Exists(groupInfoCsv))
            {
                throw new FileNotFoundException("group info CSV was not found", groupInfoCsv);
            }
            if (string.IsNullOrWhiteSpace(outputPath))
            {
                throw new ArgumentException("outputPath is required", nameof(outputPath));
            }
            options ??= new GroupMinuteOptions();
            if (options.CompressSparse
                && outputPath.EndsWith(".csv", StringComparison.OrdinalIgnoreCase)
                && !outputPath.EndsWith(".csv.gz", StringComparison.OrdinalIgnoreCase))
            {
                outputPath += ".gz";
            }
            if (!outputPath.EndsWith(".csv", StringComparison.OrdinalIgnoreCase)
                && !outputPath.EndsWith(".csv.gz", StringComparison.OrdinalIgnoreCase))
            {
                throw new NotSupportedException(
                    "ExportGroupMinutesV2 writes sparse CSV or .csv.gz in-process.");
            }
            var result = Require(runId);
            if (result.IsSummaryOnly)
            {
                throw new InvalidOperationException(
                    "Group-minute v2 needs the full event store; rerun with summary_only_ off.");
            }
            if (FlareNative.flare_group_minutes_v2_abi() != 2)
            {
                throw new FlareAbiException("flare_group_minutes_v2_abi must be 2");
            }

            var groups = ReadGroupInfo(groupInfoCsv);
            var detectorGroup = ReadGroupMap(groupMapCsv, groups, result.DetectorCount);
            var scenarioId = string.IsNullOrWhiteSpace(options.ScenarioId)
                ? runId
                : options.ScenarioId;
            var timeBasis = options.TimeBasis == 0 ? 2 : options.TimeBasis;
            var codePointers = new IntPtr[groups.Count];
            var namePointers = new IntPtr[groups.Count];
            FlareSceneHandle sceneHandle = null;
            var positions = new double[result.DetectorCount * 3];
            var eyes = new double[result.DetectorCount * 3];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var point = result.Points[detector];
                positions[detector * 3] = point.X;
                positions[detector * 3 + 1] = point.Y;
                positions[detector * 3 + 2] = point.Z;
                var stored = result.EyeDirections ?? Array.Empty<double[]>();
                var eye = detector < stored.Length
                    ? stored[detector] ?? Array.Empty<double>()
                    : Array.Empty<double>();
                for (var axis = 0; axis < 3 && axis < eye.Length; axis++)
                {
                    eyes[detector * 3 + axis] = eye[axis];
                }
            }

            try
            {
                for (var index = 0; index < groups.Count; index++)
                {
                    codePointers[index] = Marshal.StringToCoTaskMemUTF8(groups[index].Code);
                    namePointers[index] = Marshal.StringToCoTaskMemUTF8(groups[index].Name);
                }
                var groupInfos = new FlareGroupInfoV1[groups.Count];
                for (var index = 0; index < groups.Count; index++)
                {
                    groupInfos[index] = new FlareGroupInfoV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareGroupInfoV1>(),
                        GroupId = (uint)groups[index].GroupId,
                        DetectorCount = (uint)groups[index].DetectorCount,
                        ReceptorDomain = groups[index].Domain,
                        ReceptorType = groups[index].ReceptorType,
                        GroupCodeUtf8 = codePointers[index],
                        GroupNameUtf8 = namePointers[index],
                    };
                }

                var hasEyeDirections = result.EyeDirections != null
                    && result.EyeDirections.Length >= result.DetectorCount;
                var applyExemption = options.ApplyDirectSunExemption
                    && result.Scene != null
                    && hasEyeDirections;
                IntPtr scenePointer = IntPtr.Zero;
                if (applyExemption)
                {
                    sceneHandle = FlareSceneHandle.Create(result.Scene);
                    scenePointer = sceneHandle.DangerousGetHandle();
                }

                var sink = new CsvSinkV2
                {
                    ScenarioId = scenarioId,
                    RunId = runId,
                    Prototype = options.Prototype ?? string.Empty,
                    Material = options.Material ?? string.Empty,
                    Latitude = options.Latitude,
                    RhoNormal = options.RhoNormal,
                    TimeBasis = timeBasis,
                    Groups = groups.ToArray(),
                };
                var call = new FlareNative.FlareGroupMinuteCallbackV2(sink.OnRows);
                var optionsExt = new FlareGroupMinuteOptionsV1Ext
                {
                    Base = new FlareGroupMinuteOptionsV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareGroupMinuteOptionsV1Ext>(),
                        TimeBasis = (uint)Math.Max(0, options.TimeBasis),
                        DomainMask = unchecked((uint)options.DomainMask),
                        IncludeInactive = options.IncludeInactive ? 1u : 0u,
                        StartDayIndex = options.StartDayIndex < 0
                            ? uint.MaxValue
                            : (uint)options.StartDayIndex,
                        EndDayIndex = options.EndDayIndex < 0
                            ? uint.MaxValue
                            : (uint)options.EndDayIndex,
                        MinAltitudeMdeg = double.IsNaN(options.MinAltitudeDegrees)
                            || double.IsInfinity(options.MinAltitudeDegrees)
                            ? 0
                            : (int)Math.Round(
                                Math.Max(0.0, options.MinAltitudeDegrees) * 1000.0),
                        Reserved = 0,
                    },
                    Scene = scenePointer,
                };

                ulong rows = 0;
                using (var writer = CreateCsvWriter(outputPath))
                {
                    sink.Writer = writer;
                    writer.WriteLine(GroupMinuteHeaderV2);
                    int status;
                    fixed (uint* map = detectorGroup)
                    fixed (FlareGroupInfoV1* infos = groupInfos)
                    fixed (double* positionsPointer = positions)
                    fixed (double* eyesPointer = eyes)
                    {
                        optionsExt.DetectorPositions = applyExemption
                            ? (IntPtr)positionsPointer
                            : IntPtr.Zero;
                        optionsExt.EyeDirections = applyExemption
                            ? (IntPtr)eyesPointer
                            : IntPtr.Zero;
                        status = FlareNative.flare_group_minutes_v2(
                            result.Events.DangerousGetHandle(),
                            result.Bundle.Catalog.DangerousGetHandle(),
                            map, (uint)detectorGroup.Length,
                            infos, (uint)groupInfos.Length,
                            (FlareGroupMinuteOptionsV1*)&optionsExt,
                            call, IntPtr.Zero, out rows);
                    }
                    if (status != 0)
                    {
                        if (sink.Failure != null)
                        {
                            throw new InvalidOperationException(
                                "Group-minute v2 CSV write failed.", sink.Failure);
                        }
                        FlareNative.Check(status);
                    }
                    if (sink.Failure != null)
                    {
                        throw new InvalidOperationException(
                            "Group-minute v2 CSV write failed.", sink.Failure);
                    }
                }
                WriteGroupSidecar(outputPath, groups);
                var groupsPath = GroupSidecarPath(outputPath);
                var coverage = ExportCatalogCoverage(
                    runId, outputPath + ".coverage.csv", timeBasis);
                var manifestPath = WriteRunManifest(
                    result, options, timeBasis, "flare.group_minutes.v2",
                    outputPath, groupsPath, coverage.Path);
                return new GroupMinuteExportResult
                {
                    Path = outputPath,
                    GroupsPath = groupsPath,
                    CoveragePath = coverage.Path,
                    RunManifestPath = manifestPath,
                    RuleVersion = FlareNative.RuleVersion(),
                    Schema = "flare.group_minutes.v2",
                    RowCount = rows,
                    GroupCount = groups.Count,
                    TimeBasis = timeBasis,
                    EventCount = sink.EventCount,
                    ExemptionApplied = applyExemption,
                    Compressed = outputPath.EndsWith(".gz", StringComparison.OrdinalIgnoreCase),
                    Sha256 = ComputeSha256(outputPath),
                };
            }
            finally
            {
                sceneHandle?.Dispose();
                for (var index = 0; index < codePointers.Length; index++)
                {
                    if (codePointers[index] != IntPtr.Zero)
                    {
                        Marshal.FreeCoTaskMem(codePointers[index]);
                    }
                    if (namePointers[index] != IntPtr.Zero)
                    {
                        Marshal.FreeCoTaskMem(namePointers[index]);
                    }
                }
            }
        }

        public static CatalogCoverageExportResult ExportCatalogCoverage(
            string runId, string outputPath, int timeBasis)
        {
            if (timeBasis == 0)
            {
                timeBasis = 2;
            }
            if (timeBasis != 1 && timeBasis != 2)
            {
                throw new ArgumentOutOfRangeException(nameof(timeBasis));
            }
            var result = Require(runId);
            FlareNative.EnsureAbi();
            if (FlareNative.flare_catalog_coverage_abi() != 1
                || Marshal.SizeOf<FlareCatalogCoverageRowV1>()
                    != (int)FlareNative.flare_catalog_coverage_row_v1_size())
            {
                throw new FlareAbiException("Catalog coverage ABI/row layout mismatch");
            }
            nuint count;
            FlareNative.Check(FlareNative.flare_catalog_coverage_v1(
                result.Bundle.Catalog.DangerousGetHandle(), (uint)timeBasis,
                result.TimeStepMinutes, null, 0, out count));
            var rows = new FlareCatalogCoverageRowV1[count];
            fixed (FlareCatalogCoverageRowV1* pointer = rows)
            {
                FlareNative.Check(FlareNative.flare_catalog_coverage_v1(
                    result.Bundle.Catalog.DangerousGetHandle(), (uint)timeBasis,
                    result.TimeStepMinutes, pointer, count, out count));
            }
            using (var writer = CreateCsvWriter(outputPath))
            {
                writer.WriteLine(
                    "catalog_time_index,date,year,month,day,day_of_year,hour,minute," +
                    "minute_of_day,time_basis,covered_minutes,hoy");
                for (var index = 0; index < rows.Length; index++)
                {
                    var row = rows[index];
                    var line = new StringBuilder(128);
                    Number(line, row.CatalogTimeIndex);
                    Field(line, string.Format(CultureInfo.InvariantCulture,
                        "{0:D4}-{1:D2}-{2:D2}", row.Year, row.Month, row.Day));
                    Number(line, row.Year);
                    Number(line, row.Month);
                    Number(line, row.Day);
                    Number(line, row.DayOfYear);
                    Number(line, row.Hour);
                    Number(line, row.Minute);
                    Number(line, row.MinuteOfDay);
                    Number(line, row.TimeBasis);
                    Real(line, row.CoveredMinutes);
                    Real(line, row.Hoy);
                    writer.WriteLine(line.ToString());
                }
            }
            return new CatalogCoverageExportResult
            {
                Path = outputPath,
                RowCount = rows.Length,
                TimeBasis = timeBasis,
                Sha256 = ComputeSha256(outputPath),
            };
        }

        /// <summary>
        /// 1.9.4: write the catalog's full-year solar-calendar mask on the
        /// native local-standard clock (365 x 1,440 rows for 2001).
        /// </summary>
        public static CalendarMaskExportResult ExportCalendarDaylightMask(
            string runId, string outputPath)
        {
            return ExportCalendarDaylightMask(runId, outputPath, 2);
        }

        /// <summary>
        /// 1.9.4: write the full-year solar-calendar mask on an explicit
        /// time basis: 1 = apparent solar time (AT), 2 = local standard.
        /// The AT mask computes 15*(AT/60-12) directly.
        /// </summary>
        public static CalendarMaskExportResult ExportCalendarDaylightMask(
            string runId, string outputPath, int timeBasis)
        {
            if (string.IsNullOrWhiteSpace(runId))
            {
                throw new ArgumentException("runId is required", nameof(runId));
            }
            if (string.IsNullOrWhiteSpace(outputPath))
            {
                throw new ArgumentException("outputPath is required", nameof(outputPath));
            }
            if (timeBasis == 0)
            {
                timeBasis = 2;
            }
            if (timeBasis != 1 && timeBasis != 2)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(timeBasis), "timeBasis must be 1 (AT) or 2 (local standard).");
            }
            if (!outputPath.EndsWith(".csv", StringComparison.OrdinalIgnoreCase)
                && !outputPath.EndsWith(".csv.gz", StringComparison.OrdinalIgnoreCase))
            {
                throw new NotSupportedException(
                    "ExportCalendarDaylightMask writes CSV (optionally .csv.gz) " +
                    "in-process; convert it to Parquet offline with the " +
                    "flare-export CLI.");
            }
            var result = Require(runId);
            FlareNative.EnsureGroupMinutesAbi();
            nuint count;
            FlareNative.Check(FlareNative.flare_calendar_daylight_mask_with_basis_v1(
                result.Bundle.Catalog.DangerousGetHandle(), (uint)timeBasis,
                null, 0, out count));
            var rows = new FlareCalendarMaskRowV1[count];
            fixed (FlareCalendarMaskRowV1* pointer = rows)
            {
                FlareNative.Check(FlareNative.flare_calendar_daylight_mask_with_basis_v1(
                    result.Bundle.Catalog.DangerousGetHandle(), (uint)timeBasis,
                    pointer, count, out count));
            }
            using (var writer = CreateCsvWriter(outputPath))
            {
                writer.WriteLine(
                    "latitude,date,year,month,day,day_of_year,hour,minute," +
                    "minute_of_day,time_basis,solar_altitude_deg," +
                    "solar_azimuth_deg,is_daylight,is_h_ge_10,is_cn24_term_day");
                for (var index = 0; index < rows.Length; index++)
                {
                    var row = rows[index];
                    var line = new StringBuilder(128);
                    Real(line, result.Latitude);
                    Field(line, string.Format(CultureInfo.InvariantCulture,
                        "{0:D4}-{1:D2}-{2:D2}", row.Year, row.Month, row.Day));
                    Number(line, row.Year);
                    Number(line, row.Month);
                    Number(line, row.Day);
                    Number(line, row.DayOfYear);
                    Number(line, row.Hour);
                    Number(line, row.Minute);
                    Number(line, row.MinuteOfDay);
                    Number(line, row.TimeBasis);
                    Real(line, row.SolarAltitudeDeg);
                    Real(line, row.SolarAzimuthDeg);
                    Number(line, row.IsDaylight);
                    Number(line, row.IsHGe10);
                    Number(line, row.IsCn24TermDay);
                    writer.WriteLine(line.ToString());
                }
            }
            return new CalendarMaskExportResult
            {
                Path = outputPath,
                RowCount = rows.Length,
                Year = result.Year,
                TimeBasis = timeBasis,
                Latitude = result.Latitude,
                Sha256 = ComputeSha256(outputPath),
            };
        }

        private static List<GroupSpec> ReadGroupInfo(string path)
        {
            var lines = File.ReadAllLines(path);
            if (lines.Length < 2)
            {
                throw new InvalidDataException(
                    "group info CSV needs a header and at least one group row.");
            }
            var header = SplitCsv(lines[0].TrimStart('\uFEFF'));
            var column = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            for (var index = 0; index < header.Length; index++)
            {
                column[header[index].Trim()] = index;
            }
            if (!column.TryGetValue("group_code", out var codeColumn))
            {
                throw new InvalidDataException(
                    "group info CSV needs a 'group_code' column.");
            }
            var nameColumn = ColumnOr(column, "group_name", -1);
            var domainColumn = ColumnOr(column, "receptor_domain", -1);
            var typeColumn = ColumnOr(column, "receptor_type", -1);
            var idColumn = ColumnOr(column, "group_id", -1);
            var countColumn = ColumnOr(column, "group_detector_count", -1);
            if (domainColumn < 0 || typeColumn < 0)
            {
                throw new InvalidDataException(
                    "group info CSV needs 'receptor_domain' and 'receptor_type'.");
            }
            var groups = new List<GroupSpec>();
            for (var line = 1; line < lines.Length; line++)
            {
                if (string.IsNullOrWhiteSpace(lines[line]))
                {
                    continue;
                }
                var fields = SplitCsv(lines[line]);
                var spec = new GroupSpec
                {
                    GroupId = idColumn >= 0
                        ? ParseInt(fields, idColumn, "group_id")
                        : groups.Count,
                    Code = ParseString(fields, codeColumn, "group_code"),
                    Name = nameColumn >= 0
                        ? ParseString(fields, nameColumn, "group_name")
                        : string.Empty,
                    Domain = ParseDomain(ParseString(
                        fields, domainColumn, "receptor_domain")),
                    ReceptorType = ParseReceptorType(ParseString(
                        fields, typeColumn, "receptor_type")),
                    DetectorCount = countColumn >= 0
                        ? ParseInt(fields, countColumn, "group_detector_count")
                        : -1,
                };
                if (string.IsNullOrWhiteSpace(spec.Code))
                {
                    throw new InvalidDataException(
                        string.Format("group info line {0} has an empty group_code.",
                            line + 1));
                }
                groups.Add(spec);
            }
            groups.Sort((first, second) => first.GroupId.CompareTo(second.GroupId));
            for (var index = 0; index < groups.Count; index++)
            {
                if (groups[index].GroupId != index)
                {
                    throw new InvalidDataException(
                        "group_id values must be contiguous 0..group_count-1.");
                }
            }
            return groups;
        }

        private static uint[] ReadGroupMap(
            string path, List<GroupSpec> groups, int detectorCount)
        {
            var lines = File.ReadAllLines(path);
            if (lines.Length < 1)
            {
                throw new InvalidDataException("group map CSV is empty.");
            }
            var header = SplitCsv(lines[0].TrimStart('\uFEFF'));
            var column = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            for (var index = 0; index < header.Length; index++)
            {
                column[header[index].Trim()] = index;
            }
            if (!column.TryGetValue("group_code", out var codeColumn))
            {
                throw new InvalidDataException(
                    "group map CSV needs a 'group_code' column.");
            }
            var indexColumn = ColumnOr(column, "detector_index", -1);
            var idColumn = ColumnOr(column, "detector_id", -1);
            if (indexColumn < 0 && idColumn < 0)
            {
                throw new InvalidDataException(
                    "group map CSV needs 'detector_index' or 'detector_id'.");
            }
            var byCode = new Dictionary<string, int>(StringComparer.Ordinal);
            for (var index = 0; index < groups.Count; index++)
            {
                if (byCode.ContainsKey(groups[index].Code))
                {
                    throw new InvalidDataException(string.Format(
                        "duplicate group_code '{0}'.", groups[index].Code));
                }
                byCode[groups[index].Code] = index;
            }
            var map = new uint[detectorCount];
            var assigned = new bool[detectorCount];
            var counts = new int[groups.Count];
            for (var line = 1; line < lines.Length; line++)
            {
                if (string.IsNullOrWhiteSpace(lines[line]))
                {
                    continue;
                }
                var fields = SplitCsv(lines[line]);
                var detector = indexColumn >= 0
                    ? ParseInt(fields, indexColumn, "detector_index")
                    : ParseInt(fields, idColumn, "detector_id");
                if (detector < 0 || detector >= detectorCount)
                {
                    throw new InvalidDataException(string.Format(
                        "group map line {0}: detector {1} is outside 0..{2}.",
                        line + 1, detector, detectorCount - 1));
                }
                if (assigned[detector])
                {
                    throw new InvalidDataException(string.Format(
                        "detector {0} is mapped twice in the group map.", detector));
                }
                var code = ParseString(fields, codeColumn, "group_code");
                if (!byCode.TryGetValue(code, out var group))
                {
                    throw new InvalidDataException(string.Format(
                        "group map line {0}: unknown group_code '{1}'.",
                        line + 1, code));
                }
                map[detector] = (uint)group;
                assigned[detector] = true;
                counts[group]++;
            }
            for (var detector = 0; detector < detectorCount; detector++)
            {
                if (!assigned[detector])
                {
                    throw new InvalidDataException(string.Format(
                        "detector {0} has no group. Every detector must map to one group.",
                        detector));
                }
            }
            for (var index = 0; index < groups.Count; index++)
            {
                if (groups[index].DetectorCount >= 0
                    && groups[index].DetectorCount != counts[index])
                {
                    throw new InvalidDataException(string.Format(
                        "group '{0}' declares {1} detectors, the map assigns {2}.",
                        groups[index].Code, groups[index].DetectorCount,
                        counts[index]));
                }
                if (counts[index] == 0)
                {
                    throw new InvalidDataException(string.Format(
                        "group '{0}' has no detectors.", groups[index].Code));
                }
                groups[index].DetectorCount = counts[index];
            }
            return map;
        }

        private static void WriteGroupSidecar(string outputPath, List<GroupSpec> groups)
        {
            using (var writer = new StreamWriter(
                GroupSidecarPath(outputPath), false, new UTF8Encoding(false)))
            {
                writer.WriteLine(
                    "group_id,group_code,group_name,receptor_domain," +
                    "receptor_type,group_detector_count");
                foreach (var group in groups)
                {
                    var line = new StringBuilder(128);
                    Number(line, group.GroupId);
                    Field(line, group.Code);
                    Field(line, group.Name);
                    Number(line, group.Domain);
                    Number(line, group.ReceptorType);
                    Number(line, group.DetectorCount);
                    writer.WriteLine(line.ToString());
                }
            }
        }

        private static string GroupSidecarPath(string outputPath)
        {
            var directory = Path.GetDirectoryName(outputPath);
            var name = Path.GetFileNameWithoutExtension(outputPath) + ".groups.csv";
            return string.IsNullOrEmpty(directory)
                ? name
                : Path.Combine(directory, name);
        }

        private static StreamWriter CreateCsvWriter(string path)
        {
            Stream stream = new FileStream(
                path, FileMode.Create, FileAccess.Write, FileShare.ReadWrite);
            if (path.EndsWith(".gz", StringComparison.OrdinalIgnoreCase))
            {
                stream = new GZipStream(stream, CompressionLevel.Optimal);
            }
            return new StreamWriter(stream, new UTF8Encoding(false), 1 << 20);
        }

        private static string WriteRunManifest(
            FlareResult result,
            GroupMinuteOptions options,
            int timeBasis,
            string schema,
            string sparsePath,
            string groupsPath,
            string coveragePath)
        {
            static double? Optional(double value)
                => double.IsFinite(value) ? value : (double?)null;
            var catalog = CatalogTable.Read(
                result.Bundle.Catalog.DangerousGetHandle(), result.CatalogSamples);
            var payload = new
            {
                schema_version = "flare.run_metadata.v1",
                rule_version = FlareNative.RuleVersion(),
                run_id = result.RunId,
                group_minute_schema = schema,
                time_basis = timeBasis,
                catalog = new
                {
                    year = result.Year,
                    latitude = Optional(result.Latitude),
                    longitude = Optional(result.Longitude),
                    timezone = Optional(result.Timezone),
                    sample_count = result.CatalogSamples,
                    time_step_minutes = Optional(result.TimeStepMinutes),
                    sha256 = catalog.ContentSha256(),
                },
                period = new
                {
                    preset = result.PeriodPreset,
                    months = result.PeriodMonths,
                    days = result.PeriodDays,
                    hours = result.PeriodHours,
                    min_altitude = Optional(result.MinAltitude),
                    min_altitude_auto = result.MinAltitudeAuto,
                },
                files = new
                {
                    sparse = Path.GetFileName(sparsePath),
                    sparse_sha256 = ComputeSha256(sparsePath),
                    groups = Path.GetFileName(groupsPath),
                    groups_sha256 = ComputeSha256(groupsPath),
                    coverage = Path.GetFileName(coveragePath),
                    coverage_sha256 = ComputeSha256(coveragePath),
                },
                scenario_id = options.ScenarioId,
                prototype = options.Prototype,
                material = options.Material,
                latitude = Optional(options.Latitude),
                rho_normal = Optional(options.RhoNormal),
                export_window = new
                {
                    start_day_index = options.StartDayIndex,
                    end_day_index = options.EndDayIndex,
                    min_altitude_degrees = Optional(options.MinAltitudeDegrees),
                    domain_mask = options.DomainMask,
                },
            };
            var path = sparsePath + ".run.json";
            File.WriteAllText(path, JsonSerializer.Serialize(payload,
                new JsonSerializerOptions { WriteIndented = true }) + Environment.NewLine,
                new UTF8Encoding(false));
            return path;
        }

        private static string ComputeSha256(string path)
        {
            using (var stream = File.OpenRead(path))
            using (var sha = SHA256.Create())
            {
                var hash = sha.ComputeHash(stream);
                var text = new StringBuilder(hash.Length * 2);
                foreach (var value in hash)
                {
                    text.Append(value.ToString("x2", CultureInfo.InvariantCulture));
                }
                return text.ToString();
            }
        }

        private static int ColumnOr(
            Dictionary<string, int> columns, string name, int fallback)
        {
            return columns.TryGetValue(name, out var index) ? index : fallback;
        }

        private static string[] SplitCsv(string line)
        {
            var fields = new List<string>();
            var field = new StringBuilder();
            var quoted = false;
            for (var index = 0; index < line.Length; index++)
            {
                var character = line[index];
                if (quoted)
                {
                    if (character == '"')
                    {
                        if (index + 1 < line.Length && line[index + 1] == '"')
                        {
                            field.Append('"');
                            index++;
                        }
                        else
                        {
                            quoted = false;
                        }
                    }
                    else
                    {
                        field.Append(character);
                    }
                }
                else if (character == '"')
                {
                    quoted = true;
                }
                else if (character == ',')
                {
                    fields.Add(field.ToString());
                    field.Clear();
                }
                else
                {
                    field.Append(character);
                }
            }
            fields.Add(field.ToString());
            return fields.ToArray();
        }

        private static string ParseString(string[] fields, int column, string name)
        {
            if (column < 0 || column >= fields.Length)
            {
                throw new InvalidDataException(
                    string.Format("row has no '{0}' field.", name));
            }
            return fields[column].Trim();
        }

        private static int ParseInt(string[] fields, int column, string name)
        {
            var text = ParseString(fields, column, name);
            if (!int.TryParse(text, NumberStyles.Integer,
                    CultureInfo.InvariantCulture, out var value))
            {
                throw new InvalidDataException(string.Format(
                    "'{0}' is '{1}', expected an integer.", name, text));
            }
            return value;
        }

        private static byte ParseDomain(string text)
        {
            if (byte.TryParse(text, NumberStyles.Integer,
                    CultureInfo.InvariantCulture, out var numeric))
            {
                if (numeric <= 2)
                {
                    return numeric;
                }
            }
            switch (text.Trim().ToUpperInvariant())
            {
                case "FACADE_WINDOW":
                case "WINDOW":
                    return 0;
                case "STATIONARY_PLAZA":
                case "PLAZA":
                    return 1;
                case "DRIVER_ROAD":
                case "ROAD":
                case "DRIVER":
                    return 2;
                default:
                    throw new InvalidDataException(string.Format(
                        "unknown receptor_domain '{0}' (use FACADE_WINDOW, " +
                        "STATIONARY_PLAZA or DRIVER_ROAD).", text));
            }
        }

        private static byte ParseReceptorType(string text)
        {
            if (byte.TryParse(text, NumberStyles.Integer,
                    CultureInfo.InvariantCulture, out var numeric))
            {
                if (numeric <= 3)
                {
                    return numeric;
                }
            }
            switch (text.Trim().ToUpperInvariant())
            {
                case "WINDOW":
                    return 0;
                case "PLAZA":
                    return 1;
                case "ROAD_FLAT":
                case "FLAT":
                    return 2;
                case "ROAD_SLOPE":
                case "SLOPE":
                    return 3;
                default:
                    throw new InvalidDataException(string.Format(
                        "unknown receptor_type '{0}' (use WINDOW, PLAZA, " +
                        "ROAD_FLAT or ROAD_SLOPE).", text));
            }
        }

        private static void Field(StringBuilder line, string value)
        {
            if (line.Length > 0)
            {
                line.Append(',');
            }
            line.Append('"');
            line.Append((value ?? string.Empty).Replace("\"", "\"\""));
            line.Append('"');
        }

        private static void Number(StringBuilder line, long value)
        {
            if (line.Length > 0)
            {
                line.Append(',');
            }
            line.Append(value.ToString(CultureInfo.InvariantCulture));
        }

        private static void Unsigned(StringBuilder line, ulong value)
        {
            if (line.Length > 0)
            {
                line.Append(',');
            }
            line.Append(value.ToString(CultureInfo.InvariantCulture));
        }

        private static void Real(StringBuilder line, double value)
        {
            if (line.Length > 0)
            {
                line.Append(',');
            }
            if (double.IsNaN(value) || double.IsInfinity(value))
            {
                return;
            }
            line.Append(value.ToString("G17", CultureInfo.InvariantCulture));
        }
    }
}
