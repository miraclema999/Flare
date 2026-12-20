using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    // -----------------------------------------------------------------------
    // Setup batteries: they only carry plain values into the Solver, so the
    // canvas keeps one wire per concern instead of 13 loose sliders.
    // -----------------------------------------------------------------------

    public sealed class FlareLocation
    {
        internal int Year = 2026;
        internal double Latitude = 32.0;
        internal double Longitude = 113.0;
        internal double Timezone = 8.0;
    }

    public sealed class FlareLocationGoo : GH_Goo<FlareLocation>
    {
        public FlareLocationGoo()
        {
            Value = new FlareLocation();
        }

        public FlareLocationGoo(FlareLocation value)
        {
            Value = value;
        }

        public override bool IsValid => Value != null && Value.Year > 0;

        public override string TypeName => "Flare Location";

        public override string TypeDescription =>
            "Analysis year, latitude, longitude and UTC offset.";

        public override IGH_Goo Duplicate()
        {
            var value = Value ?? new FlareLocation();
            return new FlareLocationGoo(new FlareLocation
            {
                Year = value.Year,
                Latitude = value.Latitude,
                Longitude = value.Longitude,
                Timezone = value.Timezone,
            });
        }

        public override string ToString()
        {
            if (Value == null)
            {
                return "null";
            }
            return string.Format(CultureInfo.InvariantCulture,
                "{0} | Lat {1:F2}, Lon {2:F2}, UTC{3:+0.##;-0.##;0}",
                Value.Year, Value.Latitude, Value.Longitude, Value.Timezone);
        }
    }

    public sealed class FlarePeriod
    {
        internal const int PresetCustom = 0;
        internal const int PresetCn2001SolarTerms = 1;

        /// <summary>
        /// The 24 solar terms of the 2001 reference year used by
        /// GB 55016-2021 / GB/T 18091-2015 and the Shanghai/Shenzhen rules.
        /// </summary>
        internal static readonly int[] Cn2001SolarTermMonths =
        {
            1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
            7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        };

        internal static readonly int[] Cn2001SolarTermDays =
        {
            5, 20, 4, 18, 5, 20, 5, 20, 5, 21, 5, 21,
            7, 23, 7, 23, 7, 23, 8, 23, 7, 22, 7, 22,
        };

        internal int[] Months = Array.Empty<int>();
        internal int[] Days = Array.Empty<int>();
        internal int[] Hours = Array.Empty<int>();
        /// <summary>0 = custom months/days, 1 = CN 2001 24 solar terms.</summary>
        internal int PresetKind = PresetCustom;

        internal bool IsCnSolarTerms => PresetKind == PresetCn2001SolarTerms;
    }

    public sealed class FlarePeriodGoo : GH_Goo<FlarePeriod>
    {
        public FlarePeriodGoo()
        {
            Value = new FlarePeriod();
        }

        public FlarePeriodGoo(FlarePeriod value)
        {
            Value = value;
        }

        public override bool IsValid => Value != null;

        public override string TypeName => "Flare Analysis Period";

        public override string TypeDescription =>
            "Month / day-of-month / hour filter, or the CN 2001 24-solar-term preset.";

        public override IGH_Goo Duplicate()
        {
            var value = Value ?? new FlarePeriod();
            return new FlarePeriodGoo(new FlarePeriod
            {
                Months = (int[])value.Months.Clone(),
                Days = (int[])value.Days.Clone(),
                Hours = (int[])value.Hours.Clone(),
                PresetKind = value.PresetKind,
            });
        }

        public override string ToString()
        {
            if (Value == null)
            {
                return "null";
            }
            if (Value.IsCnSolarTerms)
            {
                return "CN 2001 24 solar terms; hours " +
                       Describe(Value.Hours, "0-23");
            }
            return string.Format(CultureInfo.InvariantCulture,
                "months {0}; days {1}; hours {2}",
                Describe(Value.Months, "all"), Describe(Value.Days, "all"),
                Describe(Value.Hours, "0-23"));
        }

        private static string Describe(int[] values, string empty)
        {
            if (values == null || values.Length == 0)
            {
                return empty;
            }
            var sorted = values.Distinct().OrderBy(value => value).ToArray();
            return string.Join(",", sorted);
        }
    }

    public sealed class FlareSettings
    {
        internal int MaxBounces = 3;
        internal int Samples = 64;
        internal double MinThroughput = 0.001;
        internal double SolarDiskDegrees = 0.266;
        internal double MinAltitude;
        internal double TimeStepMinutes = 1.0;
        /// <summary>1.6.0: GPU fused-cull VRAM budget in MB (0 = auto tier).</summary>
        internal int VramBudgetMb;
        /// <summary>1.6.0: O(D) streaming summary instead of the raw store.</summary>
        internal bool SummaryOnly;
        /// <summary>1.6.2: face-map memory budget in MB (0 = auto by RAM).</summary>
        internal int FaceMapBudgetMb;
        /// <summary>1.7.0: paint the solar-disk footprint of every event.</summary>
        internal bool DiskIntegration;
        /// <summary>1.9.0: fine-facet solid-angle conservation (default on).</summary>
        internal bool CurvedFineFacet = true;
        /// <summary>1.11.0: bounded supplemental sequence-discovery rounds (0 = off).</summary>
        internal int AdaptiveRounds;
        /// <summary>1.12.4 supplement six: per-solve GPU mixed-cull toggle (1.12.5 default on).</summary>
        internal bool MixedCull = true;
    }

    public sealed class FlareSettingsGoo : GH_Goo<FlareSettings>
    {
        public FlareSettingsGoo()
        {
            Value = new FlareSettings();
        }

        public FlareSettingsGoo(FlareSettings value)
        {
            Value = value;
        }

        public override bool IsValid => Value != null;

        public override string TypeName => "Flare Solver Settings";

        public override string TypeDescription =>
            "Solver settings: bounces, coarse samples, reflectance cutoff, solar " +
            "disk, minimum altitude, time step, VRAM and face-map budgets, " +
            "summary streaming, solar-disk integration, fine-facet conservation, " +
            "adaptive rounds and GPU mixed culling.";

        public override IGH_Goo Duplicate()
        {
            var value = Value ?? new FlareSettings();
            return new FlareSettingsGoo(new FlareSettings
            {
                MaxBounces = value.MaxBounces,
                Samples = value.Samples,
                MinThroughput = value.MinThroughput,
                SolarDiskDegrees = value.SolarDiskDegrees,
                MinAltitude = value.MinAltitude,
                TimeStepMinutes = value.TimeStepMinutes,
                VramBudgetMb = value.VramBudgetMb,
                SummaryOnly = value.SummaryOnly,
                FaceMapBudgetMb = value.FaceMapBudgetMb,
                DiskIntegration = value.DiskIntegration,
                CurvedFineFacet = value.CurvedFineFacet,
                AdaptiveRounds = value.AdaptiveRounds,
                MixedCull = value.MixedCull,
            });
        }

        public override string ToString()
        {
            if (Value == null)
            {
                return "null";
            }
            return string.Format(CultureInfo.InvariantCulture,
                "bounces {0}; samples {1}; cutoff {2:G4}; disk {3:G5} deg; " +
                "min alt {4:G4}; step {5:G4} min",
                Value.MaxBounces, Value.Samples, Value.MinThroughput,
                Value.SolarDiskDegrees, Value.MinAltitude, Value.TimeStepMinutes);
        }
    }

    /// <summary>Year / latitude / longitude / timezone as one wire.</summary>
    public class FlareLocationComponent : GH_Component
    {
        private const int InYear = 0;
        private const int InLatitude = 1;
        private const int InLongitude = 2;
        private const int InTimezone = 3;
        private const int OutLocation = 0;

        public FlareLocationComponent()
            : base("Flare Location", "FlareLoc",
                   "Analysis year, latitude, longitude and UTC offset for the Flare solver.",
                   "Flare", "Setup")
        {
        }

        public override Guid ComponentGuid => new Guid("1f0c5a11-7b3e-4c2d-8a91-6d4f2b7e0a31");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.Location;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddIntegerParameter("_year", "Y", "Analysis year.", GH_ParamAccess.item);
            pManager.AddNumberParameter("_latitude", "La", "Latitude in degrees.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("_longitude", "Lo", "Longitude in degrees.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("_timezone", "Tz", "UTC offset in hours.",
                GH_ParamAccess.item);
            for (var index = 0; index < 4; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddGenericParameter("location", "L",
                "Flare Location for the Solver's _location input.", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var year = 0;
            var latitude = 0.0;
            var longitude = 0.0;
            var timezone = 0.0;
            if (!DA.GetData(InYear, ref year))
            {
                Message = "year?";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Connect _year (and _latitude/_longitude/_timezone).");
                return;
            }
            if (!DA.GetData(InLatitude, ref latitude)
                || !DA.GetData(InLongitude, ref longitude)
                || !DA.GetData(InTimezone, ref timezone))
            {
                Message = "lat/lon/tz?";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                    "Connect _latitude, _longitude and _timezone.");
                return;
            }
            try
            {
                if (year < 1 || year > 9999)
                {
                    throw new InvalidOperationException("_year is out of range.");
                }
                if (!(-90.0 <= latitude && latitude <= 90.0))
                {
                    throw new InvalidOperationException("_latitude must be within [-90, 90].");
                }
                if (!(-180.0 <= longitude && longitude <= 180.0))
                {
                    throw new InvalidOperationException("_longitude must be within [-180, 180].");
                }
                if (!(-12.0 <= timezone && timezone <= 14.0))
                {
                    throw new InvalidOperationException("_timezone must be within [-12, 14].");
                }
                var goo = new FlareLocationGoo(new FlareLocation
                {
                    Year = year,
                    Latitude = latitude,
                    Longitude = longitude,
                    Timezone = timezone,
                });
                DA.SetData(OutLocation, goo);
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} | {1:F2},{2:F2} UTC{3:+0.##;-0.##;0}",
                    year, latitude, longitude, timezone);
            }
            catch (Exception error)
            {
                Message = "error";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error, error.Message);
            }
        }
    }

    /// <summary>Optional month / day / hour filter as one wire.</summary>
    public class FlarePeriodComponent : GH_Component
    {
        private const int InMonths = 0;
        private const int InDays = 1;
        private const int InHours = 2;
        private const int InPreset = 3;
        private const int OutPeriod = 0;

        public FlarePeriodComponent()
            : base("Flare Analysis Period", "FlarePeriod",
                   "Optional month / day / hour filter, or the CN 2001 24-solar-term " +
                   "typical-day preset required by GB 55016 / GB/T 18091.",
                   "Flare", "Setup")
        {
        }

        public override Guid ComponentGuid => new Guid("2a1d6b22-8c4f-4d3e-9b02-7e5a3c8f1b42");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.Period;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddIntegerParameter("months_", "Mo", "Months 1-12; empty means all.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("days_", "Da",
                "Days of month; empty means every valid day.", GH_ParamAccess.list);
            pManager.AddIntegerParameter("hours_", "Ho", "Hours 0-23; empty means all.",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("preset_", "Ps",
                "0 (default) = custom months_ / days_ / hours_ filter." + Environment.NewLine +
                "1 = CN 2001 24 solar terms: locks the exact (month, day) list of the " +
                "national typical days (GB 55016-2021, GB/T 18091-2015, Shanghai 2024, " +
                "Shenzhen 2025) and ignores months_ / days_. hours_ still filters the " +
                "daily window." + Environment.NewLine +
                "With preset 1 and no explicit min_altitude_, the Solver applies the " +
                "national 10 degree minimum automatically; set _location._year = 2001 " +
                "for the exact reference-year declination.",
                GH_ParamAccess.item, 0);
            for (var index = 0; index < 4; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddGenericParameter("period", "P",
                "Flare Analysis Period for the Solver's period_ input.",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var months = new List<int>();
            var days = new List<int>();
            var hours = new List<int>();
            var preset = 0;
            DA.GetDataList(InMonths, months);
            DA.GetDataList(InDays, days);
            DA.GetDataList(InHours, hours);
            DA.GetData(InPreset, ref preset);
            try
            {
                foreach (var month in months)
                {
                    if (month < 1 || month > 12)
                    {
                        throw new InvalidOperationException(
                            "months_ must be within 1..12");
                    }
                }
                foreach (var day in days)
                {
                    if (day < 1 || day > 31)
                    {
                        throw new InvalidOperationException("days_ must be within 1..31");
                    }
                }
                foreach (var hour in hours)
                {
                    if (hour < 0 || hour > 23)
                    {
                        throw new InvalidOperationException("hours_ must be within 0..23");
                    }
                }
                if (preset < 0 || preset > 1)
                {
                    throw new InvalidOperationException(
                        "preset_ must be 0 (custom) or 1 (CN 2001 24 solar terms).");
                }
                var goo = new FlarePeriodGoo(new FlarePeriod
                {
                    Months = months.ToArray(),
                    Days = days.ToArray(),
                    Hours = hours.ToArray(),
                    PresetKind = preset,
                });
                DA.SetData(OutPeriod, goo);
                Message = preset == FlarePeriod.PresetCn2001SolarTerms
                    ? "CN 2001 24 terms"
                    : months.Count == 0 && days.Count == 0 && hours.Count == 0
                        ? "whole year"
                        : string.Format(CultureInfo.InvariantCulture, "M{0} D{1} H{2}",
                            months.Count, days.Count, hours.Count);
            }
            catch (Exception error)
            {
                Message = "error";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error, error.Message);
            }
        }
    }

    /// <summary>Optional physics / time-step settings as one wire.</summary>
    public class FlareSettingsComponent : GH_Component
    {
        private const int InMaxBounces = 0;
        private const int InSamples = 1;
        private const int InMinThroughput = 2;
        private const int InSolarDisk = 3;
        private const int InMinAltitude = 4;
        private const int InTimeStep = 5;
        private const int InVramBudget = 6;
        private const int InSummaryOnly = 7;
        private const int InFaceMapBudget = 8;
        private const int InDiskIntegration = 9;
        private const int InCurvedFineFacet = 10;
        private const int InAdaptiveRounds = 11;
        private const int InMixedCull = 12;
        private const int OutSettings = 0;

        public FlareSettingsComponent()
            : base("Flare Solver Settings", "FlareSettings",
                   "Optional solver settings: physics, memory budgets, streaming, " +
                   "face maps, fine facets and adaptive rounds. Defaults match the " +
                   "validated pipeline; leave inputs unconnected for defaults.",
                   "Flare", "Setup")
        {
        }

        public override Guid ComponentGuid => new Guid("3b2e7c33-9d5a-4e4f-8c13-8f6b4d9a2c53");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.Settings;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddIntegerParameter("max_bounces_", "Mb",
                "Maximum specular bounces.", GH_ParamAccess.item, 3);
            pManager.AddIntegerParameter("samples_", "S",
                "Coarse topology samples per point.", GH_ParamAccess.item, 64);
            pManager.AddNumberParameter("min_throughput_", "Mt",
                "Cumulative reflectance cutoff; must stay > 0 (occlusion relies on it).",
                GH_ParamAccess.item, 0.001);
            pManager.AddNumberParameter("solar_disk_degrees_", "Sd",
                "Solar disk angular radius (0 < value <= 1).",
                GH_ParamAccess.item, 0.266);
            pManager.AddNumberParameter("min_altitude_", "Al",
                "Minimum sun altitude in degrees.", GH_ParamAccess.item, 0.0);
            pManager.AddNumberParameter("time_step_minutes_", "Ts",
                "Continuous analysis step in minutes (0 < step <= 1).",
                GH_ParamAccess.item, 1.0);
            pManager.AddIntegerParameter("vram_budget_mb_", "Vb",
                "GPU fused-pipeline VRAM budget ceiling in MB (default 0 = pick " +
                "automatically from the card)." + Environment.NewLine +
                "• 0 (auto): < 6 GB of VRAM uses 512 MB; 6-10 GB uses 1024 MB; " +
                ">= 10 GB uses 4096 MB (1.8.0 city-scale worklist)." + Environment.NewLine +
                "• Manual (e.g. 1024, 2048): clamped to " +
                "[256, min(4096, 60% of device memory)]. A larger budget reduces " +
                "the halving retries of heavy scenes.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("summary_only_", "So",
                "City-scale streaming mode: aggregate every detector chunk " +
                "immediately and keep only O(D) per-detector summaries instead of " +
                "the raw minute rows (50,000 detectors x full year stays under " +
                "3.5 GiB). Keeps geometry metrics, Flare Annual Basis, the S1-S4 " +
                "batteries (S2 channels/evidence, S3 road diagnostics, S4 canonical " +
                "presets) and the stored face-severity map when it fits the " +
                "face-map budget. Summary runs require one unique target id per " +
                "detector. HOY / Minute Series / Face Luminance still need the " +
                "full store; turn this off for the highlighted buildings. " +
                "Detectors > 5,000 with > 10,000 catalog samples switch " +
                "automatically unless FLARE_FORCE_FULL_EVENTS=1.",
                GH_ParamAccess.item, false);
            pManager.AddIntegerParameter("face_map_budget_mb_", "Fm",
                "Memory budget for the per-face severity map in MB " +
                "(default 0 = automatic by physical RAM; 1 MB holds 1000 x 1000 " +
                "cells at 1 byte per (detector, face))." + Environment.NewLine +
                "\u2022 0 (auto): < 16 GiB RAM uses 1,024 MB; 16-32 GiB uses " +
                "4,096 MB; >= 32 GiB uses 8,192 MB." + Environment.NewLine +
                "\u2022 Manual: clamped to [256, 8192] MB. When D x faces exceeds " +
                "the budget the map degrades to one value per face (worst over all " +
                "detectors), so the all-detector view still works at city scale.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("disk_integration_", "Di",
                "Solar-disk integration for the face maps (1.7.0, default off). " +
                "Off: every sampled mirror path colours only the face it hits " +
                "(fast, but the map is a lattice of points with holes between the " +
                "sun samples)." + Environment.NewLine +
                "On: every event paints the whole solar-disk image on its " +
                "reflecting plane (an ellipse about d*tan(0.266 deg) wide), so the " +
                "Glare Map loses its holes; the Face Luminance Map then integrates " +
                "the disk per vertex and draws the true ~d*0.0093 m sun spot " +
                "instead of one panel. Costs extra solve time (face map) and a " +
                "slower luminance query.",
                GH_ParamAccess.item, false);
            pManager.AddBooleanParameter("curved_fine_facet_", "Cf",
                "Fine-facet solid-angle conservation for curved facades (1.9.0, " +
                "default on)." + Environment.NewLine +
                "On: every unmerged triangle is accepted with the conservative " +
                "2*beta solar-disk window (beta = angular radius of the facet about " +
                "its centroid) and its fill is the exact conserved fraction " +
                "min(1, c * Omega / Omega_sun) instead of the centroid-only " +
                "patch_fill_ratio. Curved curtain walls stop losing facets between " +
                "samples; flat, coplanar-merged scenes are unchanged." + Environment.NewLine +
                "Off: exact 1.8.0 behaviour (centroid ray only, legacy fill)." + Environment.NewLine +
                "Note: 1.11.1+ allows fine + Summary together (Summary+fine, " +
                "aggregate-only); only retain_candidates_=1 or missing per-event " +
                "capabilities switch to Full. fine is never silently disabled.",
                GH_ParamAccess.item, true);
            pManager.AddIntegerParameter("adaptive_rounds_", "Ar",
                "Bounded supplemental sequence-discovery rounds (1.11.0): 0 = off and " +
                "bit-compatible with 1.10.0; 1-4 adds independent batches and small-face " +
                "directed probes. Exhausting the budget while sequences still grow returns " +
                "results with Incomplete coverage, never a convergence claim.",
                GH_ParamAccess.item, 0);
            pManager.AddBooleanParameter("mixed_cull_", "Mx",
                "GPU mixed culling (default on since 1.12.5). On: eligible dense first " +
                "groups use shared direction-page group culling, while single-triangle/" +
                "zenith-risk pairs keep the per-triangle legacy path. Off restores the " +
                "pre-mixed automatic path; explicit FLARE_GPU_CULL_ALGO remains a " +
                "process-level override (legacy/c2 disable, mixed enable). Changing " +
                "this switch changes the run cache key.",
                GH_ParamAccess.item, true);
            for (var index = 0; index < 13; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddGenericParameter("settings", "S",
                "Flare Solver Settings for the Solver's settings_ input.",
                GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var settings = new FlareSettings();
            DA.GetData(InMaxBounces, ref settings.MaxBounces);
            DA.GetData(InSamples, ref settings.Samples);
            DA.GetData(InMinThroughput, ref settings.MinThroughput);
            DA.GetData(InSolarDisk, ref settings.SolarDiskDegrees);
            DA.GetData(InMinAltitude, ref settings.MinAltitude);
            DA.GetData(InTimeStep, ref settings.TimeStepMinutes);
            DA.GetData(InVramBudget, ref settings.VramBudgetMb);
            DA.GetData(InSummaryOnly, ref settings.SummaryOnly);
            DA.GetData(InFaceMapBudget, ref settings.FaceMapBudgetMb);
            DA.GetData(InDiskIntegration, ref settings.DiskIntegration);
            DA.GetData(InCurvedFineFacet, ref settings.CurvedFineFacet);
            DA.GetData(InAdaptiveRounds, ref settings.AdaptiveRounds);
            DA.GetData(InMixedCull, ref settings.MixedCull);
            try
            {
                if (settings.AdaptiveRounds < 0 || settings.AdaptiveRounds > 4)
                {
                    throw new InvalidOperationException("adaptive_rounds_ must be within 0..4.");
                }
                if (settings.MaxBounces < 0 || settings.Samples <= 0)
                {
                    throw new InvalidOperationException(
                        "max_bounces_ must be >= 0 and samples_ positive.");
                }
                if (!(settings.TimeStepMinutes > 0.0 && settings.TimeStepMinutes <= 1.0))
                {
                    throw new InvalidOperationException(
                        "time_step_minutes_ must be within (0, 1].");
                }
                if (!(settings.SolarDiskDegrees > 0.0 && settings.SolarDiskDegrees <= 1.0))
                {
                    throw new InvalidOperationException(
                        "solar_disk_degrees_ must be within (0, 1].");
                }
                if (settings.FaceMapBudgetMb < 0)
                {
                    throw new InvalidOperationException(
                        "face_map_budget_mb_ must be >= 0 (0 = automatic).");
                }
                if (settings.VramBudgetMb < 0)
                {
                    throw new InvalidOperationException(
                        "vram_budget_mb_ must be >= 0 (0 = automatic).");
                }
                if (!(settings.MinAltitude >= 0.0 && settings.MinAltitude < 90.0))
                {
                    throw new InvalidOperationException(
                        "min_altitude_ must be within [0, 90).");
                }
                DA.SetData(OutSettings, new FlareSettingsGoo(settings));
                Message = string.Format(CultureInfo.InvariantCulture,
                    "b{0} s{1} disk {2:G4}{3}", settings.MaxBounces, settings.Samples,
                    settings.SolarDiskDegrees,
                    settings.AdaptiveRounds > 0 ? " a" + settings.AdaptiveRounds : string.Empty);
            }
            catch (Exception error)
            {
                Message = "error";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error, error.Message);
            }
        }
    }
}
