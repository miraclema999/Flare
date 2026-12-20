using System;
using System.Globalization;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    /// <summary>
    /// Immutable per-minute S1-S4 Window series of one detector, shared by
    /// Flare Minute Standard and Flare Minute Plot through a tiny Goo wrapper.
    /// </summary>
    public sealed class MinuteStandardSeriesData
    {
        public string RunId = string.Empty;
        public int Detector;
        public int Standard;
        public string StandardName = string.Empty;
        public string TargetId = string.Empty;
        public int TargetRow = -1;
        public int SharedDetectorCount = 1;
        public string[] Times = Array.Empty<string>();
        public int[] Indices = Array.Empty<int>();
        public int[] Codes = Array.Empty<int>();
        public double[] Values = Array.Empty<double>();
        public int[] Flags = Array.Empty<int>();
        public string Report = string.Empty;
        public string Message = string.Empty;

        public int Count => Codes.Length;

        public static string NameOf(int standard)
        {
            switch (standard)
            {
                case 1: return "S1 Window (CN National)";
                case 2: return "S2 Window (CN Shanghai 2024)";
                case 3: return "S3 Window (German LAI fixed receptor)";
                case 4: return "S4 Window (CIE 146 / Holladay)";
                default: return "Unknown standard";
            }
        }

        public static string CodeLabel(int standard, int code)
        {
            switch (standard)
            {
                case 1:
                    return code == 2
                        ? "qualified segment >30 min (S1 FAIL contributor)"
                        : "qualified segment <=30 min";
                case 2:
                    switch (code)
                    {
                        case 2: return "time channel >30 min (time_fail contributor)";
                        case 3: return "luminance channel fail";
                        case 4: return "time >30 min + luminance fail";
                        default: return "time channel qualified (<=30 min)";
                    }
                case 3:
                    return code == 2
                        ? "qualified, calendar day >30 min"
                        : "qualified (calendar day <=30 min)";
                case 4:
                    switch (code)
                    {
                        case 2: return "Lv > threshold (exceeded)";
                        case 3: return "direct-sun exempted";
                        default: return "Lv <= threshold";
                    }
                default:
                    return code.ToString(CultureInfo.InvariantCulture);
            }
        }

        public string Summary()
        {
            if (Count == 0)
            {
                return StandardName + " detector " + Detector +
                    " (no rows)" + (string.IsNullOrEmpty(Message) ? "" : " — " + Message);
            }
            return StandardName + " detector " + Detector + " · " +
                Count + " minutes";
        }
    }

    public sealed class FlareMinuteStandardSeriesGoo :
        GH_Goo<MinuteStandardSeriesData>
    {
        public FlareMinuteStandardSeriesGoo()
        {
            Value = null;
        }

        public FlareMinuteStandardSeriesGoo(MinuteStandardSeriesData value)
        {
            Value = value;
        }

        public override bool IsValid => Value != null;

        public override string TypeName => "Flare Minute Standard Series";

        public override string TypeDescription =>
            "Per-minute S1-S4 Window compliance series of one detector for " +
            "Flare Minute Plot.";

        public override IGH_Goo Duplicate()
        {
            return new FlareMinuteStandardSeriesGoo(Value);
        }

        public override string ToString()
        {
            return Value == null
                ? "Flare Minute Standard Series (recompute the analysis)"
                : Value.Summary();
        }
    }
}
