using System;
using System.Runtime.InteropServices;
using Grasshopper.Kernel;

namespace FlareFfiProbe
{
    /// <summary>
    /// Minimal .gha probe: verifies that a net8.0 Grasshopper component loads
    /// inside Rhino 8's .NET runtime and can call the flare-ffi C ABI.
    /// </summary>
    public class ProbeComponent : GH_Component
    {
        private const string Dll = @"D:\Flare\dist\flare_ffi.dll";

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        private static extern uint flare_ffi_abi();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        private static extern IntPtr flare_last_error();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        private static extern int flare_catalog_create(
            int year, double latitude, double longitude, double timezone,
            uint[] months, nuint monthsLen, uint[] days, nuint daysLen,
            uint[]? hours, nuint hoursLen, double minAltitude,
            double timeStepMinutes, out IntPtr handle);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        private static extern int flare_catalog_count(IntPtr handle, out uint count);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        private static extern void flare_catalog_release(IntPtr handle);

        public ProbeComponent()
            : base("Flare FFI Probe", "FFIProbe",
                   "Verifies the flare_ffi C ABI inside Rhino/Grasshopper.",
                   "Flare", "Diagnostics")
        {
        }

        public override Guid ComponentGuid =>
            new Guid("5b3a34b2-4f1e-4d0b-9f3e-2a6d7c8e9f01");

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("report", "R", "FFI probe report", GH_ParamAccess.item);
        }

        protected override void SolveInstance(IGH_DataAccess dataAccess)
        {
            dataAccess.SetData(0, SelfTest());
        }

        public static string SelfTest()
        {
            if (flare_ffi_abi() != 1)
            {
                return "ABI mismatch: " + flare_ffi_abi();
            }
            var months = new uint[] { 9 };
            var days = new uint[] { 25, 26, 27, 28, 29 };
            int status = flare_catalog_create(
                2026, 32.0, 113.0, 8.0,
                months, (nuint)months.Length, days, (nuint)days.Length,
                null, 0, 0.0, 1.0, out var handle);
            if (status != 0)
            {
                return "create failed: " + Marshal.PtrToStringUTF8(flare_last_error());
            }
            flare_catalog_count(handle, out var count);
            flare_catalog_release(handle);
            return string.Format(
                "Flare FFI ABI {0}: T0 catalog {1} samples, runtime {2}",
                flare_ffi_abi(), count,
                RuntimeInformation.FrameworkDescription);
        }
    }

    public class ProbeInfo : GH_AssemblyInfo
    {
        public override string Name => "Flare FFI Probe";
        public override string Description => "0.7 C ABI load probe";
        public override Guid Id => new Guid("b1b0b1a8-1d5e-4f76-9a6c-3c1b2f9d8e42");
    }
}
