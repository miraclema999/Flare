using System;

namespace FlareSolver
{
    /// <summary>
    /// Astronomy shared by the sky disc and its sun-path reference curves.
    ///
    /// The formulas are the exact ones the native solver uses
    /// (`engine/crates/flare-core/src/solar.rs`: Spencer declination series,
    /// Flare equation of time), so the disc and a Flare Solver run speak the
    /// same sun. Directions are Rhino's east/north/up frame (+X east, +Y north,
    /// +Z zenith); the astronomical azimuth convention (0 = south, westward
    /// positive) is internal to <see cref="SunDirection"/>.
    /// </summary>
    internal readonly struct SolarSkySite
    {
        internal readonly int Year;
        internal readonly double LatitudeDegrees;
        internal readonly double LongitudeDegrees;
        internal readonly double TimezoneHours;
        internal readonly double StandardMeridian;
        internal readonly double SinLatitude;
        internal readonly double CosLatitude;

        internal SolarSkySite(int year, double latitudeDegrees,
            double longitudeDegrees, double timezoneHours)
        {
            Year = year;
            LatitudeDegrees = latitudeDegrees;
            LongitudeDegrees = longitudeDegrees;
            TimezoneHours = timezoneHours;
            StandardMeridian = 15.0 * timezoneHours;
            var latitude = latitudeDegrees * Math.PI / 180.0;
            SinLatitude = Math.Sin(latitude);
            CosLatitude = Math.Cos(latitude);
        }

        internal double SinDeclination(double rx, double ry, double rz)
        {
            return Math.Clamp(SinLatitude * rz + CosLatitude * ry, -1.0, 1.0);
        }

        internal double DeclinationRadians(double rx, double ry, double rz)
        {
            return Math.Asin(SinDeclination(rx, ry, rz));
        }

        /// <summary>
        /// Direction -> equivalent (declination, hour angle, mean local
        /// standard clock hour). This is the continuous colour field used by
        /// SPEC 02; it deliberately omits the equation of time, so a given
        /// direction maps to exactly one (season, clock) pair.
        /// </summary>
        internal void ToSolarCoordinates(double rx, double ry, double rz,
            out double declinationDegrees, out double hourAngleDegrees,
            out double clockHour)
        {
            var sinDeclination = SinDeclination(rx, ry, rz);
            var declination = Math.Asin(sinDeclination);
            var cosDeclination = Math.Sqrt(Math.Max(1.0e-12,
                1.0 - sinDeclination * sinDeclination));
            var sinHour = -rx / cosDeclination;
            var cosHour = (CosLatitude * rz - SinLatitude * ry) / cosDeclination;
            var hourAngle = Math.Atan2(sinHour, cosHour);
            declinationDegrees = declination * (180.0 / Math.PI);
            hourAngleDegrees = hourAngle * (180.0 / Math.PI);
            clockHour = 12.0 + hourAngleDegrees / 15.0
                - (LongitudeDegrees - StandardMeridian) / 15.0;
        }

        /// <summary>
        /// Local standard time -> sun direction. Day 1 is 1 January.
        /// </summary>
        internal void SunDirection(int dayOfYear, double localStandardHour,
            out double altitudeDegrees, out double x, out double y, out double z)
        {
            var declination = SolarSkyMath.SolarDeclinationRadians(dayOfYear, Year);
            var equation = SolarSkyMath.EquationOfTimeMinutes(dayOfYear);
            var apparent = localStandardHour + equation / 60.0
                + (LongitudeDegrees - StandardMeridian) / 15.0;
            var hourAngle = 15.0 * (apparent - 12.0) * Math.PI / 180.0;
            var sinAltitude = SinLatitude * Math.Sin(declination)
                + CosLatitude * Math.Cos(declination) * Math.Cos(hourAngle);
            var altitude = Math.Asin(Math.Clamp(sinAltitude, -1.0, 1.0));
            var cosAltitude = Math.Max(Math.Cos(altitude), 1.0e-15);
            var sinAzimuth = Math.Cos(declination) * Math.Sin(hourAngle)
                / cosAltitude;
            var cosAzimuth = (Math.Cos(hourAngle) * Math.Cos(declination)
                * SinLatitude - Math.Sin(declination) * CosLatitude) / cosAltitude;
            var azimuth = Math.Atan2(sinAzimuth, cosAzimuth);
            x = -Math.Sin(azimuth) * cosAltitude;
            y = -Math.Cos(azimuth) * cosAltitude;
            z = Math.Sin(altitude);
            var length = Math.Sqrt(x * x + y * y + z * z);
            if (length > 0.0)
            {
                x /= length;
                y /= length;
                z /= length;
            }
            altitudeDegrees = altitude * (180.0 / Math.PI);
        }
    }

    /// <summary>Purely numeric helpers: astronomy, projections, date tables.</summary>
    internal static class SolarSkyMath
    {
        internal const double SolarDiskDegrees = 0.266;
        internal const double MaxDeclinationDegrees =
            SolarSkyColor.MaxDeclinationDegrees;

        /// <summary>sin(0.266 deg): the horizon clip keeps reflections at or above it.</summary>
        internal static readonly double SinHorizon =
            Math.Sin(SolarDiskDegrees * Math.PI / 180.0);

        internal static bool IsLeapYear(int year)
        {
            return year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        }

        internal static int DaysInMonth(int year, int month)
        {
            switch (month)
            {
                case 1:
                case 3:
                case 5:
                case 7:
                case 8:
                case 10:
                case 12:
                    return 31;
                case 4:
                case 6:
                case 9:
                case 11:
                    return 30;
                case 2:
                    return IsLeapYear(year) ? 29 : 28;
                default:
                    return 0;
            }
        }

        internal static int DayOfYear(int year, int month, int day)
        {
            var total = day;
            for (var value = 1; value < month; value++)
            {
                total += DaysInMonth(year, value);
            }
            return total;
        }

        /// <summary>Spencer series, identical to flare-core `solar_declination`.</summary>
        internal static double SolarDeclinationRadians(int annualDay, int year)
        {
            var n0 = 79.6764 + 0.2422 * (year - 1985)
                - Math.Floor((year - 1985) / 4.0);
            var theta = 2.0 * Math.PI * (annualDay - n0) / 365.2422;
            var delta = 0.3723
                + 23.2567 * Math.Sin(theta)
                + 0.1149 * Math.Sin(2.0 * theta)
                - 0.1712 * Math.Sin(3.0 * theta)
                - 0.758 * Math.Cos(theta)
                + 0.3656 * Math.Cos(2.0 * theta)
                + 0.0201 * Math.Cos(3.0 * theta);
            return delta * Math.PI / 180.0;
        }

        /// <summary>Flare equation of time in minutes, identical to `solar.rs`.</summary>
        internal static double EquationOfTimeMinutes(int annualDay)
        {
            var tau = 360.0 * (annualDay - 1) / 365.0 * Math.PI / 180.0;
            return 2.2918 * (0.0075 + 0.1868 * Math.Cos(tau)
                - 3.2077 * Math.Sin(tau)
                - 1.4615 * Math.Cos(2.0 * tau)
                - 4.089 * Math.Sin(2.0 * tau));
        }

        /// <summary>
        /// Unit direction -> disc coordinates. `ux, uy` is the horizontal unit
        /// vector in the disc plane (+X east, +Y north), `rho` the normalised
        /// polar radius in [0, 1]. 0 = equidistant, 1 = stereographic.
        /// </summary>
        internal static void ProjectToDisc(double rx, double ry, double rz,
            int projection, out double ux, out double uy, out double rho)
        {
            var clamped = Math.Clamp(rz, 0.0, 1.0);
            var altitude = Math.Asin(clamped);
            var horizontal = Math.Sqrt(rx * rx + ry * ry);
            if (horizontal > 1.0e-9)
            {
                ux = rx / horizontal;
                uy = ry / horizontal;
            }
            else
            {
                ux = 0.0;
                uy = 0.0;
            }
            rho = projection == 0
                ? 1.0 - altitude / (Math.PI / 2.0)
                : Math.Tan((Math.PI / 2.0 - altitude) / 2.0);
        }
    }
}
