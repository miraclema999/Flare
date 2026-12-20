using System;
using System.Runtime.InteropServices;

/// <summary>1.9.2 end-to-end checks for the additive group-minute ABI.</summary>
internal static unsafe class GroupMinutesSmoke
{
    [StructLayout(LayoutKind.Sequential)]
    private struct GroupInfo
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
    private struct Options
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
    private struct Row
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
        public uint S1;
        public uint S2;
        public uint S3;
        public uint S4Lv;
        public uint S4Failed;
        public uint S4FailedNoexempt;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MaskRow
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

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int Callback(Row* rows, uint rowCount, IntPtr userData);

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint flare_group_minutes_abi();

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_group_minutes_v1(
        IntPtr events, IntPtr catalog, uint* detectorGroup,
        uint detectorCount, GroupInfo* groups, uint groupCount,
        Options* options, Callback callback, IntPtr userData,
        out ulong outRows);

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint flare_calendar_mask_abi();

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_calendar_daylight_mask_v1(
        IntPtr catalog, MaskRow* output, nuint capacity, out nuint outCount);

    private static ulong _rows;
    private static ulong _events;
    private static bool _bad;
    private static bool _allowInactive;

    private static int OnRows(Row* rows, uint rowCount, IntPtr userData)
    {
        for (var index = 0; index < rowCount; index++)
        {
            var row = rows[index];
            var structural = row.StructSize != 216
                || row.GroupId != 0
                || row.GroupDetectorCount == 0
                || row.AvailableDetectors != row.GroupDetectorCount
                || row.ActiveDetectors > row.AvailableDetectors;
            if (_allowInactive && row.ActiveDetectors == 0)
            {
                if (!structural
                    && row.EventCount == 0
                    && double.IsNaN(row.MinThetaViewDeg))
                {
                    continue;
                }
                _bad = true;
                continue;
            }
            if (structural
                || row.ActiveDetectors == 0
                || row.EventCount == 0
                || double.IsNaN(row.MinThetaViewDeg)
                || row.P50LvCie40Cdm2 > row.P95LvCie40Cdm2 + 1.0e-9
                || row.P95LvCie40Cdm2 > row.MaxLvCie40Cdm2 + 1.0e-9
                || row.MeanLvCie40Cdm2 > row.MaxLvCie40Cdm2 + 1.0e-9)
            {
                _bad = true;
            }
            _events += row.EventCount;
        }
        _rows += rowCount;
        return 0;
    }

    internal static int Run(
        IntPtr events, IntPtr catalog, int detectorCount, int catalogSamples)
    {
        var failures = 0;
        if (detectorCount < 1)
        {
            Console.WriteLine("group-minute smoke: no detectors");
            return 1;
        }
        if (flare_group_minutes_abi() != 1 || flare_calendar_mask_abi() != 1)
        {
            Console.WriteLine("group-minute smoke: ABI mismatch");
            return 1;
        }
        var map = new uint[detectorCount];
        var groups = new GroupInfo[1]
        {
            new GroupInfo
            {
                StructSize = 32,
                GroupId = 0,
                DetectorCount = (uint)detectorCount,
                ReceptorDomain = 0,
                ReceptorType = 0,
            },
        };
        var callback = new Callback(OnRows);
        ulong outRows;
        int status;
        fixed (uint* mapPointer = map)
        fixed (GroupInfo* groupPointer = groups)
        {
            status = flare_group_minutes_v1(
                events, catalog, mapPointer, (uint)detectorCount,
                groupPointer, 1, null, callback, IntPtr.Zero, out outRows);
        }
        Console.WriteLine(
            $"group-minutes: {outRows} sparse row(s), {_events} event(s), " +
            $"active>0 all rows={( _bad ? "no" : "yes")} (status {status})");
        failures += status == 0 && outRows > 0 && outRows == _rows && _events > 0
            && !_bad ? 0 : 1;

        // include_inactive=1 must emit one row per daylight catalog minute,
        // with available=group_detector_count and min_theta = NaN.
        var inactiveRows = outRows;
        _rows = 0;
        _events = 0;
        _bad = false;
        _allowInactive = true;
        var options = new Options
        {
            StructSize = 32,
            TimeBasis = 0,
            DomainMask = uint.MaxValue,
            IncludeInactive = 1,
            StartDayIndex = uint.MaxValue,
            EndDayIndex = uint.MaxValue,
        };
        fixed (uint* mapPointer = map)
        fixed (GroupInfo* groupPointer = groups)
        {
            status = flare_group_minutes_v1(
                events, catalog, mapPointer, (uint)detectorCount,
                groupPointer, 1, &options, callback, IntPtr.Zero, out outRows);
        }
        Console.WriteLine(
            $"group-minutes dense-of-catalog: {outRows} row(s), " +
            $"inactive rows valid={(_bad ? "no" : "yes")} (status {status})");
        failures += status == 0
            && outRows == (ulong)catalogSamples
            && outRows >= inactiveRows
            && !_bad ? 0 : 1;
        _allowInactive = false;

        nuint maskCount;
        status = flare_calendar_daylight_mask_v1(catalog, null, 0, out maskCount);
        var expected = (nuint)(365 * 1440);
        var masks = new MaskRow[maskCount];
        fixed (MaskRow* maskPointer = masks)
        {
            status |= flare_calendar_daylight_mask_v1(
                catalog, maskPointer, maskCount, out maskCount);
        }
        long daylight = 0;
        long terms = 0;
        var consistent = true;
        for (var index = 0; index < masks.Length; index++)
        {
            var row = masks[index];
            daylight += row.IsDaylight;
            terms += row.IsCn24TermDay;
            if (row.StructSize != 40
                || (row.IsHGe10 != 0 && row.IsDaylight == 0)
                || row.TimeBasis != 2)
            {
                consistent = false;
            }
        }
        Console.WriteLine(
            $"calendar-mask: {maskCount} row(s), {daylight} daylight, {terms} term-day " +
            $"row(s), consistent={consistent} (status {status})");
        failures += status == 0 && maskCount == expected && daylight > 0
            && terms == 0 && consistent ? 0 : 1;
        return failures;
    }
}
