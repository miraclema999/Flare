using System;
using System.Drawing;

namespace FlareSolver
{
    /// <summary>
    /// Two-dimensional time/season colour maps (SPEC 02b). Three schemes share
    /// the same normalised coordinates:
    ///   u = (clockHour - 5) / 14      (0 = 05:00, 0.5 = 12:00, 1 = 19:00)
    ///   v = (declination + 23.439) / 46.878
    ///                                 (0 = winter solstice, 0.5 = equinox,
    ///                                  1 = summer solstice)
    /// Scheme 0 (A) is an Oklab 3x3 anchor bilinear ramp, 1 (B) a cool->warm
    /// Oklch hue ramp with a time-driven lightness, 2 (C) an Oklab a*/b*
    /// opponent plane with a central lightness lift. All three go through the
    /// same 16-step Cartesian gamut clip, which keeps L and hue and only lowers
    /// chroma until sRGB is reachable.
    /// </summary>
    internal static class SolarSkyColor
    {
        /// <summary>Solar disk angular radius used by the band and horizon clips.</summary>
        internal const double SolarDiskDegrees = 0.266;

        /// <summary>Earth axial tilt, the single-valued season coordinate.</summary>
        internal const double AxialTiltDegrees = 23.439;

        /// <summary>Declination band half-width including the solar disk radius.</summary>
        internal const double MaxDeclinationDegrees = AxialTiltDegrees + SolarDiskDegrees;

        /// <summary>Out-of-band reflection / risk-free facade colour (#B4B9C0).</summary>
        internal static readonly Color OutOfBand = Color.FromArgb(180, 185, 192);

        /// <summary>Disc background plate colour (#E2E5E8).</summary>
        internal static readonly Color DiscBackground = Color.FromArgb(226, 229, 232);

        /// <summary>Sun-path wire colour (#2B2F36).</summary>
        internal static readonly Color Wire = Color.FromArgb(43, 47, 54);

        /// <summary>Soft wire colour for the dome shell (#8A9099).</summary>
        internal static readonly Color WireSoft = Color.FromArgb(138, 144, 153);

        /// <summary>Accent colour for the +/-23.705 deg solar-band boundary.</summary>
        internal static readonly Color Accent = Color.FromArgb(232, 115, 74);

        /// <summary>Clock-hour window covered by every colour ramp.</summary>
        internal const double FirstHour = 5.0;
        internal const double HourSpan = 14.0;

        /// <summary>Number of colour schemes exposed by color_scheme_.</summary>
        internal const int SchemeCount = 3;

        // Scheme A: 3 seasons (rows: winter, equinox, summer) x 3 times
        // (columns: 05:00, 12:00, 19:00), Oklab (L, a, b). The anchors are the
        // exact sRGB landmarks #0D47A1 ... #D50000 converted to Oklab.
        private static readonly double[,,] SchemeAAnchors =
        {
            {
                { 0.421717, -0.027483, -0.154499 },
                { 0.382085, 0.002678, -0.153892 },
                { 0.420179, 0.117176, -0.149771 },
            },
            {
                { 0.604538, -0.107247, -0.006343 },
                { 0.523432, -0.109172, 0.078832 },
                { 0.489817, 0.186666, 0.008241 },
            },
            {
                { 0.936448, -0.036752, 0.161611 },
                { 0.755379, 0.089691, 0.153401 },
                { 0.548218, 0.196310, 0.109866 },
            },
        };

        /// <summary>Colour of a reflected direction for the chosen scheme.</summary>
        internal static Color EvalColor(int scheme, double clockHour,
            double declinationDegrees)
        {
            var u = Math.Clamp((clockHour - FirstHour) / HourSpan, 0.0, 1.0);
            var v = Math.Clamp(
                (declinationDegrees + AxialTiltDegrees) / (2.0 * AxialTiltDegrees),
                0.0, 1.0);
            switch (scheme)
            {
                case 1:
                    return SchemeB(u, v);
                case 2:
                    return SchemeC(u, v);
                default:
                    return SchemeA(u, v);
            }
        }

        private static Color SchemeA(double u, double v)
        {
            var uu = u * 2.0;
            var vv = v * 2.0;
            var ix = Math.Min((int)Math.Floor(uu), 1);
            var iy = Math.Min((int)Math.Floor(vv), 1);
            var fx = uu - ix;
            var fy = vv - iy;
            var l = Bilinear(0, ix, iy, fx, fy);
            var a = Bilinear(1, ix, iy, fx, fy);
            var b = Bilinear(2, ix, iy, fx, fy);
            return FromOklab(l, a, b);
        }

        private static double Bilinear(int component, int ix, int iy,
            double fx, double fy)
        {
            return (1.0 - fx) * (1.0 - fy) * SchemeAAnchors[iy, ix, component]
                + fx * (1.0 - fy) * SchemeAAnchors[iy, ix + 1, component]
                + (1.0 - fx) * fy * SchemeAAnchors[iy + 1, ix, component]
                + fx * fy * SchemeAAnchors[iy + 1, ix + 1, component];
        }

        private static Color SchemeB(double u, double v)
        {
            var hueBase = 255.0 - 220.0 * v;
            var hue = (hueBase + 32.0 * (0.5 - u)) % 360.0;
            if (hue < 0.0)
            {
                hue += 360.0;
            }
            var radians = hue * Math.PI / 180.0;
            var lightness = 0.86 - 0.48 * u;
            const double chroma = 0.16;
            return FromOklab(lightness, chroma * Math.Cos(radians),
                chroma * Math.Sin(radians));
        }

        private static Color SchemeC(double u, double v)
        {
            var a = -0.17 + 0.34 * u;
            var b = -0.16 + 0.34 * v;
            var radiusSquared = (u - 0.5) * (u - 0.5) + (v - 0.5) * (v - 0.5);
            var lightness = 0.54 + 0.24 * v
                + 0.16 * Math.Exp(-radiusSquared * 10.0);
            return FromOklab(lightness, a, b);
        }

        /// <summary>Oklab -> gamut-clipped, gamma-encoded sRGB.</summary>
        private static Color FromOklab(double lightness, double a, double b)
        {
            OklabToLinear(lightness, a, b, out var red, out var green,
                out var blue);
            if (!InGamut(red, green, blue))
            {
                // 16-step bisection that only scales (a, b), so L and the hue
                // angle stay untouched.
                var low = 0.0;
                var high = 1.0;
                for (var step = 0; step < 16; step++)
                {
                    var middle = 0.5 * (low + high);
                    OklabToLinear(lightness, a * middle, b * middle,
                        out var redTest, out var greenTest, out var blueTest);
                    if (InGamut(redTest, greenTest, blueTest))
                    {
                        low = middle;
                    }
                    else
                    {
                        high = middle;
                    }
                }
                OklabToLinear(lightness, a * low, b * low, out red, out green,
                    out blue);
            }
            return Color.FromArgb(Encode(red), Encode(green), Encode(blue));
        }

        private static bool InGamut(double red, double green, double blue)
        {
            const double slack = 1.0e-9;
            return red >= -slack && red <= 1.0 + slack
                && green >= -slack && green <= 1.0 + slack
                && blue >= -slack && blue <= 1.0 + slack;
        }

        /// <summary>Ottosson 2020 Oklab -> linear sRGB matrix.</summary>
        private static void OklabToLinear(double lightness, double a, double b,
            out double red, out double green, out double blue)
        {
            var lPrime = lightness + 0.3963377774 * a + 0.2158037573 * b;
            var mPrime = lightness - 0.1055613458 * a - 0.0638541728 * b;
            var sPrime = lightness - 0.0894841775 * a - 1.2914855480 * b;
            var l = lPrime * lPrime * lPrime;
            var m = mPrime * mPrime * mPrime;
            var s = sPrime * sPrime * sPrime;
            red = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
            green = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
            blue = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
        }

        private static int Encode(double linear)
        {
            var value = Math.Clamp(linear, 0.0, 1.0);
            var encoded = value <= 0.0031308
                ? 12.92 * value
                : 1.055 * Math.Pow(value, 1.0 / 2.4) - 0.055;
            return (int)Math.Round(Math.Clamp(encoded, 0.0, 1.0) * 255.0);
        }
    }
}
