using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text;

namespace FlareSolver
{
    /// <summary>Shared component tooltip / report wording for 1.12.1.</summary>
    internal static class AnnualBatteryText
    {
        internal const string StatusLegend =
            "Unified battery status code: 0 = PASS, 1 = FAIL, 2 = NOT_APPLICABLE " +
            "(target/detector is outside this battery's window/driver domain), " +
            "3 = UNKNOWN/INCOMPLETE (coverage incomplete or native verdict unavailable). " +
            "pass is true only when status == 0.";

        internal const string TargetOrderNote =
            "Output rows keep the full Flare Annual Basis target_ids order; " +
            "targets outside this battery's domain stay in the list with status 2 (N/A) " +
            "and neutral/zero metric values.";

        internal const string IncludeSegmentsTooltip =
            "Publish the QUALIFIED continuous-segment table (segment_* outputs) for the " +
            "targets in this battery's domain. Every listed segment is a qualified " +
            "continuous run of the battery's rule (not only >30 min or failing segments): " +
            "short segments are included too. False (default) leaves every segment_* " +
            "output empty and avoids building/wiring that table. It does NOT change " +
            "status, pass, over30_counts, max_continuous_minutes or any other non-segment " +
            "output: those are always computed from the full continuous-segment analysis. " +
            "Set True only when you need the per-segment rows: which target/type, local " +
            "standard time start/end (ISO), duration in minutes, and the matching true " +
            "solar time (AT, HH:mm:ss) start/end. Summary-only runs never retain " +
            "segments, so the segment_* outputs stay empty even when True; use a Full " +
            "run to export the table.";

        internal const string IncludeSegmentsS1WindowTooltip =
            "Publish the QUALIFIED continuous-segment table (segment_* outputs) for window " +
            "targets. S1 qualifies reflected events by elevation 0-45 deg (CN National " +
            "geometry; no luminance gate). ALL qualified continuous segments are listed, " +
            "including those of 30 min or less; they are not only failing segments. A " +
            "segment strictly longer than 30 min makes the target FAIL and is counted in " +
            "over30_counts. False (default) leaves segment_* empty; over30_counts, " +
            "max_continuous_minutes and status are always computed. Set target_segments_ " +
            "= True for one tree branch per Annual Basis target row. Summary-only runs " +
            "retain no segments (empty even when True); use Full.";

        internal const string IncludeSegmentsS2WindowTooltip =
            "Publish the QUALIFIED continuous-segment table (segment_* outputs) for window " +
            "targets. S2 segments are the TIME-CHANNEL qualified continuous runs: reflected " +
            "elevation 0-45 deg, with no luminance test. ALL such continuous segments are " +
            "listed, including short segments (not only >30 min failures). Luminance-tier " +
            "violations (B thresholds by elevation) are NOT represented in this table; " +
            "read luminance_fail, peak_B_* or Flare S2 Evidence for that channel. A time " +
            "segment strictly longer than 30 min makes time_fail true. False (default) " +
            "leaves segment_* empty; all status/channel outputs are always computed. Set " +
            "target_segments_ = True for one tree branch per Annual Basis target row. " +
            "Summary-only runs retain no segments (empty even when True); use Full.";

        internal const string IncludeSegmentsS3WindowTooltip =
            "Publish the QUALIFIED continuous-segment table (segment_* outputs) for window " +
            "targets. S3 qualifies DE/LAI fixed-receptor reflected events after excluding " +
            "events inside the 10 deg direct-sun mask; there is no CN 0-45 deg elevation " +
            "cap and no luminance gate. ALL qualified continuous segments are listed, " +
            "including short ones (not only failing segments). S3 failure is derived from " +
            "max_daily_minutes > 30 min/day OR annual_hours > 30 h/year (equality passes), " +
            "not by filtering this table. False (default) leaves segment_* empty. Set " +
            "target_segments_ = True for one tree branch per Annual Basis target row. " +
            "Summary-only runs retain no segments (empty even when True); use Full.";

        internal const string IncludeSegmentsRoadTooltip =
            "Publish the QUALIFIED continuous-segment table (segment_* outputs) for driver " +
            "targets. Each listed interval is a continuous run of qualifying driver events " +
            "(severity >= slight, driver horizontal/vertical geometry and finite minimum " +
            "distance). Driver intervals merge across midnight/day boundaries. Every listed " +
            "interval is a prohibited interval; driver_prohibited is true when any interval " +
            "exists. Window targets have no entries. False (default) leaves segment_* " +
            "empty. Set target_segments_ = True for one tree branch per Annual Basis target " +
            "row (window branches stay empty). Summary-only runs retain no segments " +
            "(empty even when True); use Full.";

        internal const string TargetSegmentsTooltip =
            "Only used when include_segments_ = True. False (default) publishes the flat " +
            "segment list in a single tree branch (same row order as before). True publishes " +
            "segment_* as a data tree with one branch per Annual Basis target row: branch i " +
            "corresponds to target_ids[i] (sorted unique IDs). In the 04 example there are " +
            "462 unique targets, but branch order follows target_ids, not detector index; " +
            "use Annual Basis detector_target_ids to map a detector. If several detectors " +
            "share one target_id, they merge into one target branch. Out-of-domain or empty " +
            "targets keep empty branches; Summary-only runs keep every branch empty. " +
            "Requires include_segments_ = True.";
    }

    /// <summary>
    /// Shared time helpers used by the annual batteries and the minute / HOY
    /// readers. Kept here (rather than on a removed component) so the
    /// 1.12.1 S-battery split has one canonical ISO / true-solar formatter.
    /// </summary>
    internal static class FlareTimeTools
    {
        internal static string IsoFromMicroseconds(int year, long microseconds)
        {
            var moment = MomentFromMicroseconds(year, microseconds);
            if (moment.Microsecond == 0)
            {
                return moment.ToString("yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture);
            }
            return moment.ToString("yyyy-MM-ddTHH:mm:ss.ffffff", CultureInfo.InvariantCulture);
        }

        internal static DateTime MomentFromMicroseconds(int year, long microseconds)
        {
            var baseTime = new DateTime(year, 1, 1, 0, 0, 0, DateTimeKind.Unspecified);
            return baseTime.AddTicks(microseconds * 10L);
        }

        /// <summary>HH:mm:ss in true solar time for one segment boundary.</summary>
        internal static string TrueSolarText(FlareResult result, long microseconds)
        {
            var moment = MomentFromMicroseconds(result.Year, microseconds);
            var seconds = moment.Hour * 3600.0 + moment.Minute * 60.0
                + moment.Second + moment.Millisecond / 1000.0;
            var hour = FlareNative.TrueSolarHour(
                moment.Year, moment.Month, moment.Day, seconds,
                result.Longitude, result.Timezone);
            var span = TimeSpan.FromHours(hour);
            var totalSeconds = (long)Math.Round(span.TotalSeconds)
                % (24 * 3600);
            if (totalSeconds < 0)
            {
                totalSeconds += 24 * 3600;
            }
            return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}",
                totalSeconds / 3600, (totalSeconds / 60) % 60, totalSeconds % 60);
        }
    }

    /// <summary>
    /// Unified 1.12.1 S-battery status codes. Status is intentionally shared
    /// by S1/S2/S3 window and S1/S2 road batteries; S4 has no verdict output
    /// because its legal meaning is a measured luminance / duration pair, not
    /// a single universal pass threshold.
    /// </summary>
    internal static class BatteryStatus
    {
        internal const int Pass = 0;
        internal const int Fail = 1;
        internal const int NotApplicable = 2;
        internal const int Unknown = 3;

        internal const byte CoverageComplete = 0;
        internal const byte CoverageIncomplete = 1;
        internal const byte CoverageNotApplicable = 2;
        internal const byte CoverageUnsupported = 3;

        internal const byte NativeVerdictPass = 0;
        internal const byte NativeVerdictFail = 1;
        internal const byte NativeVerdictUnknown = 2;

        internal static int FromNative(byte verdict, byte coverage, bool inDomain)
        {
            if (!inDomain)
            {
                return NotApplicable;
            }
            if (verdict == NativeVerdictFail)
            {
                return Fail;
            }
            if (verdict == NativeVerdictPass && coverage == CoverageComplete)
            {
                return Pass;
            }
            return Unknown;
        }

        internal static int FromCoverageAndFail(bool fail, byte coverage, bool inDomain)
        {
            if (!inDomain)
            {
                return NotApplicable;
            }
            if (fail)
            {
                return Fail;
            }
            if (coverage == CoverageComplete)
            {
                return Pass;
            }
            return Unknown;
        }

        internal static bool[] PassFlags(int[] status)
        {
            var result = new bool[status.Length];
            for (var index = 0; index < status.Length; index++)
            {
                result[index] = status[index] == Pass;
            }
            return result;
        }

        internal static int Count(int[] status, int code)
        {
            var count = 0;
            for (var index = 0; index < status.Length; index++)
            {
                if (status[index] == code)
                {
                    count++;
                }
            }
            return count;
        }

        internal static void AppendSummary(StringBuilder report, int[] status)
        {
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Status rows: {0} PASS, {1} FAIL, {2} N/A, {3} UNKNOWN/INCOMPLETE. " +
                "Codes: 0=PASS, 1=FAIL, 2=NOT_APPLICABLE, 3=UNKNOWN/INCOMPLETE; " +
                "pass is true only for status 0.",
                Count(status, Pass), Count(status, Fail),
                Count(status, NotApplicable), Count(status, Unknown)).AppendLine();
        }
    }

    /// <summary>Sorted unique target ids plus the detector-to-group map.</summary>
    internal sealed class TargetGroups
    {
        internal string[] Ids = Array.Empty<string>();
        internal byte[] Types = Array.Empty<byte>();
        internal uint[] Indices = Array.Empty<uint>();

        internal int Count => Ids.Length;

        internal string TypeName(int group)
        {
            return group >= 0 && group < Types.Length && Types[group] == 1
                ? "driver" : "window";
        }
    }

    /// <summary>Formatted continuous segment table for one annual standard.</summary>
    internal sealed class SegmentTable
    {
        internal string[] Targets = Array.Empty<string>();
        internal string[] Types = Array.Empty<string>();
        internal string[] Starts = Array.Empty<string>();
        internal string[] Ends = Array.Empty<string>();
        internal double[] Minutes = Array.Empty<double>();
        internal string[] StartAt = Array.Empty<string>();
        internal string[] EndAt = Array.Empty<string>();
        /// <summary>Annual target-group index for each flat segment row.</summary>
        internal int[] Groups = Array.Empty<int>();

        internal static SegmentTable Build(AnnualBatteryData data,
            Func<int, bool> includeGroup)
        {
            if (!data.IncludeSegments || data.Annual == null)
            {
                return new SegmentTable();
            }
            var targets = new List<string>();
            var types = new List<string>();
            var starts = new List<string>();
            var ends = new List<string>();
            var minutes = new List<double>();
            var startAt = new List<string>();
            var endAt = new List<string>();
            var groups = new List<int>();
            var result = data.Result;
            var annual = data.Annual;
            for (var index = 0; index < annual.SegmentTargets.Length; index++)
            {
                var group = (int)annual.SegmentTargets[index];
                if (group < 0 || group >= data.Groups.Count)
                {
                    continue;
                }
                if (includeGroup != null && !includeGroup(group))
                {
                    continue;
                }
                groups.Add(group);
                targets.Add(data.Groups.Ids[group]);
                types.Add(data.Groups.TypeName(group));
                starts.Add(FlareTimeTools.IsoFromMicroseconds(
                    result.Year, annual.SegmentStarts[index]));
                ends.Add(FlareTimeTools.IsoFromMicroseconds(
                    result.Year, annual.SegmentEnds[index]));
                minutes.Add(annual.SegmentMinutes[index]);
                startAt.Add(FlareTimeTools.TrueSolarText(
                    result, annual.SegmentStarts[index]));
                endAt.Add(FlareTimeTools.TrueSolarText(
                    result, annual.SegmentEnds[index]));
            }
            return new SegmentTable
            {
                Targets = targets.ToArray(),
                Types = types.ToArray(),
                Starts = starts.ToArray(),
                Ends = ends.ToArray(),
                Minutes = minutes.ToArray(),
                StartAt = startAt.ToArray(),
                EndAt = endAt.ToArray(),
                Groups = groups.ToArray(),
            };
        }
    }

    /// <summary>One cached native Annual bundle for a run (immutable arrays).</summary>
    internal sealed class AnnualBundlePayload
    {
        internal AnnualRows Annual;
        internal FlareReaders.AnnualAssessmentRows Assessment;
    }

    /// <summary>
    /// Per-FlareResult memoisation of the native bundle. Entries are keyed by
    /// standard / segment / assessment / S2-evidence flags; the detector group
    /// map is deterministic for a result. One Lazy per key coalesces concurrent
    /// GH component solves and keeps every array immutable after publication.
    /// </summary>
    internal sealed class AnnualBundleCache
    {
        private readonly object _gate = new object();
        private readonly Dictionary<string, Lazy<AnnualBundlePayload>> _entries =
            new Dictionary<string, Lazy<AnnualBundlePayload>>(StringComparer.Ordinal);

        internal AnnualBundlePayload GetOrAdd(string key,
            Func<AnnualBundlePayload> factory)
        {
            Lazy<AnnualBundlePayload> lazy;
            lock (_gate)
            {
                if (!_entries.TryGetValue(key, out lazy))
                {
                    lazy = new Lazy<AnnualBundlePayload>(factory,
                        System.Threading.LazyThreadSafetyMode.ExecutionAndPublication);
                    _entries[key] = lazy;
                }
            }
            try
            {
                return lazy.Value;
            }
            catch
            {
                lock (_gate)
                {
                    if (_entries.TryGetValue(key, out var current)
                        && ReferenceEquals(current, lazy))
                    {
                        _entries.Remove(key);
                    }
                }
                throw;
            }
        }

        internal void Clear()
        {
            lock (_gate)
            {
                _entries.Clear();
            }
        }
    }

    /// <summary>
    /// One component-side Annual reading. The component owns the group map
    /// (including the summary identity fast path) and calls the internal
    /// native readers directly, exactly like the pre-1.12 Annual battery did.
    /// This keeps detector order in summary mode and avoids a second grouping
    /// pass inside the public reader.
    /// </summary>
    internal sealed class AnnualBatteryData
    {
        internal FlareResult Result;
        internal TargetGroups Groups;
        internal AnnualRows Annual;
        internal FlareReaders.AnnualAssessmentRows Assessment;
        internal int Standard;
        internal bool IncludeSegments;
        internal double Seconds;

        internal static AnnualBatteryData Read(string runId, int standard,
            bool includeSegments, bool includeAssessment = true)
        {
            var result = RequireResult(runId);
            var groups = BuildGroups(result);
            // S1/S3 assessments consume only verdict/coverage, so their bundle
            // skips the separate standard-2 evidence sweep. S2 always derives
            // S2 channels and evidence from its own requested-standard analysis.
            var includeS2Evidence = includeAssessment && standard == 2;
            var key = string.Format(CultureInfo.InvariantCulture,
                "std={0}|seg={1}|assess={2}|s2={3}|stride=1",
                standard, includeSegments ? 1 : 0, includeAssessment ? 1 : 0,
                includeS2Evidence ? 1 : 0);
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var payload = result.AnnualCache.GetOrAdd(key, () =>
            {
                var bundle = FlareReaders.ReadAnnualBundle(
                    result.Events.DangerousGetHandle(),
                    result.Bundle.Catalog.DangerousGetHandle(),
                    result.DetectorCount, groups.Indices, groups.Types,
                    standard, includeSegments, 1,
                    includeAnnual: true, includeAssessment: includeAssessment,
                    includeS2Evidence: includeS2Evidence);
                if (bundle.Assessment != null
                    && (bundle.Assessment.RequestedTimeStride != 1
                        || bundle.Assessment.EffectiveTimeStride != 1))
                {
                    throw new InvalidOperationException(
                        "Formal annual batteries require stride 1; native assessment " +
                        "reported requested/effective stride " +
                        bundle.Assessment.RequestedTimeStride + "/" +
                        bundle.Assessment.EffectiveTimeStride + ".");
                }
                return new AnnualBundlePayload
                {
                    Annual = bundle.Annual,
                    Assessment = bundle.Assessment,
                };
            });
            return new AnnualBatteryData
            {
                Result = result,
                Groups = groups,
                Annual = payload.Annual,
                Assessment = payload.Assessment,
                Standard = standard,
                IncludeSegments = includeSegments,
                Seconds = clock.Elapsed.TotalSeconds,
            };
        }

        internal static FlareResult RequireResult(string runId)
        {
            if (string.IsNullOrEmpty(runId))
            {
                throw new InvalidOperationException(
                    "Connect _run_id (the Solver's run_id).");
            }
            var result = FlareResultStore.Get(runId);
            if (result == null)
            {
                throw new InvalidOperationException(string.Format(
                    "Unknown run_id '{0}'. The session store keeps the last 8 " +
                    "results; rerun the C# Solver if it was evicted.", runId));
            }
            return result;
        }

        /// <summary>
        /// Collapse target ids into sorted unique groups; multiple detectors
        /// sharing a target id are merged by the native reader. Summary runs
        /// require one target per detector and use an identity map so the
        /// O(D) read stays within its downstream budget.
        /// </summary>
        internal static TargetGroups BuildGroups(FlareResult result)
        {
            var ids = result.TargetIds ?? Array.Empty<string>();
            var kinds = result.TargetTypes ?? Array.Empty<byte>();
            if (ids.Length != result.DetectorCount || kinds.Length != result.DetectorCount)
            {
                throw new InvalidOperationException(
                    "Stored target ids/types do not match the detector count.");
            }
            if (result.IsSummaryOnly)
            {
                if (ids.Distinct(StringComparer.Ordinal).Count() < ids.Length)
                {
                    throw new InvalidOperationException(
                        "summary_only_ cannot merge several detectors into one physical " +
                        "receptor. Rerun with summary_only_ = false (or the approved " +
                        "Full fallback) before reading Annual/S2; shared target IDs are " +
                        "never replaced by an identity map.");
                }
                var identity = new uint[ids.Length];
                var identityTypes = new byte[ids.Length];
                for (var detector = 0; detector < ids.Length; detector++)
                {
                    identity[detector] = (uint)detector;
                    identityTypes[detector] = kinds[detector] == 1 ? (byte)1 : (byte)0;
                }
                return new TargetGroups
                {
                    Ids = ids,
                    Types = identityTypes,
                    Indices = identity,
                };
            }
            var unique = ids.Distinct(StringComparer.Ordinal)
                .OrderBy(id => id, StringComparer.Ordinal)
                .ToArray();
            var index = new Dictionary<string, int>(unique.Length, StringComparer.Ordinal);
            for (var slot = 0; slot < unique.Length; slot++)
            {
                index[unique[slot]] = slot;
            }
            var groupTypes = new byte[unique.Length];
            for (var slot = 0; slot < unique.Length; slot++)
            {
                groupTypes[slot] = 255;
            }
            var detectorGroups = new uint[result.DetectorCount];
            for (var detector = 0; detector < result.DetectorCount; detector++)
            {
                var group = index[ids[detector]];
                detectorGroups[detector] = (uint)group;
                var kind = kinds[detector] == 1 ? (byte)1 : (byte)0;
                if (groupTypes[group] == 255)
                {
                    groupTypes[group] = kind;
                }
                else if (groupTypes[group] != kind)
                {
                    throw new InvalidOperationException(string.Format(
                        "Target ID '{0}' has conflicting target_types (window vs driver).",
                        ids[detector]));
                }
            }
            return new TargetGroups
            {
                Ids = unique,
                Types = groupTypes,
                Indices = detectorGroups,
            };
        }

        internal AnnualRows RequireAnnual()
        {
            if (Annual == null)
            {
                throw new InvalidOperationException("Annual rows were not read.");
            }
            return Annual;
        }

        internal FlareReaders.AnnualAssessmentRows RequireAssessment()
        {
            if (Assessment == null)
            {
                throw new InvalidOperationException(
                    "Annual assessment rows were not read.");
            }
            return Assessment;
        }
    }
}
