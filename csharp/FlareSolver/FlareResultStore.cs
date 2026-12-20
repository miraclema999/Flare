using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Shared native handles for results that differ only by the solar disk:
    /// re-accepting candidates produces a new event store over the same
    /// catalog and candidate columns, so the bundle is reference counted and
    /// released when its last result leaves the store.
    /// </summary>
    internal sealed class HandleBundle : IDisposable
    {
        private int _references;

        internal HandleBundle(FlareCatalogHandle catalog, FlareCandidatesHandle candidates)
        {
            Catalog = catalog;
            Candidates = candidates;
            _references = 1;
        }

        internal FlareCatalogHandle Catalog { get; }

        internal FlareCandidatesHandle Candidates { get; }

        internal HandleBundle AddReference()
        {
            _references++;
            return this;
        }

        public void Dispose()
        {
            _references--;
            if (_references > 0)
            {
                return;
            }
            Candidates?.Dispose();
            Catalog?.Dispose();
        }
    }

    /// <summary>One solved (or re-accepted) run held by the session store.</summary>
    internal sealed class FlareResult : IDisposable
    {
        internal string RunId = string.Empty;
        internal string BaseKey = string.Empty;
        internal double SolarDiskDegrees;
        internal HandleBundle Bundle;
        internal FlareEventsHandle Events;
        internal int DetectorCount;
        internal int CatalogSamples;
        internal double TimeStepMinutes;
        internal int Year;
        /// <summary>1.7.1: site longitude / UTC offset for true solar time.</summary>
        internal double Longitude = 113.0;
        internal double Latitude = 32.0;
        internal double Timezone = 8.0;
        internal int PeriodPreset;
        internal int[] PeriodMonths = Array.Empty<int>();
        internal int[] PeriodDays = Array.Empty<int>();
        internal int[] PeriodHours = Array.Empty<int>();
        internal bool MinAltitudeAuto;
        internal double MinAltitude;
        internal Point3d[] Points = Array.Empty<Point3d>();
        internal string[] TargetIds = Array.Empty<string>();
        internal byte[] TargetTypes = Array.Empty<byte>();
        /// <summary>Gaze forward per detector (unit-ish), for the CIE 146 exemption.</summary>
        internal double[][] EyeDirections = Array.Empty<double[]>();
        internal long RayCount;
        internal AdaptiveSamplingResult Adaptive;
        internal SolveDiagnosticsResult Diagnostics;
        internal long EventCount;
        internal bool Retained;
        internal bool Reaccepted;
        /// <summary>1.4.1 O5: auto-switched to streaming because D > 2,000.</summary>
        internal bool AutoStreaming;
        internal FlareSolveStats Stats;
        /// <summary>1.4.1 Step 0: separated target-build / ingest / accept seconds.</summary>
        internal FlareSolveTimingDetail TimingDetail;
        /// <summary>1.5.0: which cull track ran and its stage timings.</summary>
        internal FlareCullInfo CullInfo;
        /// <summary>1.12.5: GPU stage timings, trace counts and Scheme C2 status.</summary>
        internal FlareCullInfoV2 CullInfoV2;
        /// <summary>1.12.1: which FlareSolveStats fields were actually collected.</summary>
        internal uint StatsAvailability;
        /// <summary>1.6.0: the result carries only O(D) summaries.</summary>
        internal bool IsSummaryOnly;
        /// <summary>1.11.4: Summary+fine aggregate-only mode.</summary>
        internal bool SummaryFine;
        /// <summary>1.6.0: the VRAM budget and stream pools the cull used.</summary>
        internal FlarePoolCaps PoolCaps;
        /// <summary>1.6.2: 0 off, 1 per-detector face map, 2 face-only aggregate.</summary>
        internal int FaceMapMode;
        /// <summary>1.7.0: the solve painted solar-disk footprints.</summary>
        internal bool DiskIntegration;
        /// <summary>1.9.0: fine-facet solid-angle conservation was active.</summary>
        internal bool CurvedFineFacet;
        /// <summary>1.12.4 supplement six: GPU mixed cull requested by Settings.</summary>
        internal bool MixedCull;
        internal double SceneSeconds;
        internal double SolveSeconds;
        internal bool EnableGgx;
        internal int RoughFaceCount;
        internal long RoughMomentCount;
        internal double RoughVisSeconds;
        internal double RoughShadowSeconds;
        internal double RoughReduceSeconds;
        internal double AcceptSeconds;
        internal int SourceFaceCount;
        internal int TriangleCount;
        internal int MeshCount;
        internal int OccluderMeshCount;
        /// <summary>
        /// CPU-side packed scene, kept so the B battery and the HOY detail
        /// re-trace can commit a FlareSceneHandle on demand instead of holding
        /// a GPU scene for every stored result.
        /// </summary>
        internal PackedScene Scene;
        /// <summary>Input meshes, so the C battery can colour them without a second wire.</summary>
        internal Mesh[] SourceMeshes = Array.Empty<Mesh>();
        /// <summary>1.8.0: approximate resident bytes of `SourceMeshes`.</summary>
        internal long SourceMeshBytes;
        internal long Bytes;
        internal string Report = string.Empty;
        internal DateTime LastAccess = DateTime.UtcNow;
        /// <summary>1.12.2: shared Annual bundle cache for all readings of this run.</summary>
        internal readonly AnnualBundleCache AnnualCache = new AnnualBundleCache();

        internal void Touch()
        {
            LastAccess = DateTime.UtcNow;
        }

        public void Dispose()
        {
            AnnualCache.Clear();
            Events?.Dispose();
            Events = null;
            Bundle?.Dispose();
            Bundle = null;
            Scene = null;
            SourceMeshes = Array.Empty<Mesh>();
            SourceMeshBytes = 0L;
        }

        internal string StatusCounts()
        {
            return string.Format(CultureInfo.InvariantCulture,
                "escaped:{0};max_bounces:{1};below_threshold:{2};invalid_reflection:{3}",
                Stats.Status0, Stats.Status1, Stats.Status2, Stats.Status3);
        }
    }

    /// <summary>
    /// In-process result store: at most 8 runs and a byte budget
    /// (`FLARE_MAX_STORE_MB`, default 4096). Least recently used results are
    /// disposed, which releases their event store, candidates and catalog.
    /// </summary>
    public static class FlareResultStore
    {
        private const int MaxEntries = 8;
        private static readonly object Gate = new object();
        private static readonly Dictionary<string, FlareResult> Entries =
            new Dictionary<string, FlareResult>(StringComparer.Ordinal);

        private static long ReadBudget()
        {
            var raw = Environment.GetEnvironmentVariable("FLARE_MAX_STORE_MB");
            if (double.TryParse(raw, NumberStyles.Float, CultureInfo.InvariantCulture,
                    out var megabytes) && megabytes > 0.0)
            {
                return (long)(megabytes * 1024.0 * 1024.0);
            }
            return 4096L * 1024L * 1024L;
        }

        internal static FlareResult Get(string runId)
        {
            if (string.IsNullOrEmpty(runId))
            {
                return null;
            }
            lock (Gate)
            {
                if (!Entries.TryGetValue(runId, out var result))
                {
                    return null;
                }
                result.Touch();
                return result;
            }
        }

        internal static void Put(FlareResult result)
        {
            lock (Gate)
            {
                if (Entries.TryGetValue(result.RunId, out var existing)
                    && !ReferenceEquals(existing, result))
                {
                    existing.Dispose();
                }
                result.Touch();
                Entries[result.RunId] = result;
                Evict(result.RunId);
            }
        }

        private static void Evict(string keep)
        {
            // 1.8.0: re-read the environment budget on every write so a batch
            // script can shrink the cache without restarting Rhino.
            var budget = ReadBudget();
            while (true)
            {
                var bytes = Entries.Values.Sum(entry => entry.Bytes);
                if (Entries.Count <= MaxEntries && bytes <= budget)
                {
                    return;
                }
                var victim = Entries.Values
                    .Where(entry => !string.Equals(entry.RunId, keep, StringComparison.Ordinal))
                    .OrderBy(entry => entry.LastAccess)
                    .FirstOrDefault();
                if (victim == null)
                {
                    // The entry just added alone exceeds the budget: keep it.
                    return;
                }
                Entries.Remove(victim.RunId);
                victim.Dispose();
            }
        }

        internal static int Count
        {
            get
            {
                lock (Gate)
                {
                    return Entries.Count;
                }
            }
        }

        internal static long Bytes
        {
            get
            {
                lock (Gate)
                {
                    return Entries.Values.Sum(entry => entry.Bytes);
                }
            }
        }

        internal static long Budget => ReadBudget();

        /// <summary>
        /// 1.8.0: release one run immediately. Returns false when the id is not
        /// in the session store (already evicted or from another process).
        /// </summary>
        public static bool Release(string runId)
        {
            if (string.IsNullOrEmpty(runId))
            {
                return false;
            }
            lock (Gate)
            {
                if (!Entries.TryGetValue(runId, out var result))
                {
                    return false;
                }
                Entries.Remove(runId);
                result.Dispose();
                return true;
            }
        }

        /// <summary>1.8.0: release every cached run and return the count.</summary>
        public static int ReleaseAll()
        {
            lock (Gate)
            {
                var count = Entries.Count;
                foreach (var result in Entries.Values)
                {
                    result.Dispose();
                }
                Entries.Clear();
                return count;
            }
        }

        internal static string Describe()
        {
            lock (Gate)
            {
                var bytes = Entries.Values.Sum(entry => entry.Bytes);
                return string.Format(CultureInfo.InvariantCulture,
                    "Store: {0}/{1} result(s), {2:F1} MB of {3:F0} MB (FLARE_MAX_STORE_MB)",
                    Entries.Count, MaxEntries, bytes / (1024.0 * 1024.0),
                    Budget / (1024.0 * 1024.0));
            }
        }
    }
}
