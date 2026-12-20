using System;
using System.Runtime.InteropServices;

/// <summary>1.9.6 corrected S2 ABI check on the solved event store.</summary>
internal static unsafe class AnnualS2Smoke
{
    [StructLayout(LayoutKind.Sequential)]
    private struct Buffers
    {
        public uint StructSize;
        public uint GroupCount;
        public byte* TimeFail;
        public byte* LuminanceFail;
        public byte* Pass;
        public double* TimeMaxContMin;
        public float* PeakApplicable;
        public float* PeakViolation;
    }

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint flare_annual_s2_abi();

    [DllImport("flare_ffi", CallingConvention = CallingConvention.Cdecl)]
    private static extern int flare_annual_s2_v1(
        IntPtr events, IntPtr catalog, uint* detectorGroups, uint groupCount,
        byte* targetTypes, uint timeStride, Buffers* buffers);

    internal static int Run(IntPtr events, IntPtr catalog)
    {
        if (flare_annual_s2_abi() != 1)
        {
            Console.WriteLine("S2 ABI mismatch");
            return 1;
        }
        var timeFail = new byte[1];
        var luminanceFail = new byte[1];
        var pass = new byte[1];
        var continuous = new double[1];
        var applicable = new float[1];
        var violation = new float[1];
        var types = new byte[] { 0 };
        int status;
        fixed (byte* time = timeFail)
        fixed (byte* luminance = luminanceFail)
        fixed (byte* passPointer = pass)
        fixed (double* cont = continuous)
        fixed (float* peakApplicable = applicable)
        fixed (float* peakViolation = violation)
        fixed (byte* typePointer = types)
        {
            var buffers = new Buffers
            {
                StructSize = (uint)Marshal.SizeOf<Buffers>(),
                GroupCount = 1,
                TimeFail = time,
                LuminanceFail = luminance,
                Pass = passPointer,
                TimeMaxContMin = cont,
                PeakApplicable = peakApplicable,
                PeakViolation = peakViolation,
            };
            status = flare_annual_s2_v1(
                events, catalog, null, 1, typePointer, 1, &buffers);
        }
        var coherent = pass[0] == (byte)((timeFail[0] != 0 || luminanceFail[0] != 0) ? 0 : 1);
        Console.WriteLine(
            $"annual-s2: status={status}, time_fail={timeFail[0]}, " +
            $"luminance_fail={luminanceFail[0]}, pass={pass[0]}, " +
            $"max_cont={continuous[0]:F1}, violation_peak={violation[0]:F1}, " +
            $"coherent={coherent}");
        return status == 0 && coherent ? 0 : 1;
    }
}
