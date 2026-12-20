using System;
using System.Runtime.InteropServices;
using FlareSolver;
using Rhino.Geometry;

/// <summary>
/// G173-03/G173-05 C# gate: solves one full-store scene, registers a FlareResult
/// and calls the public FlareReaders methods (geometry metrics, strided Annual,
/// strided Disability). Usage: FlareMetricsCheck.exe [flare_ffi.dll]
/// </summary>
internal static unsafe class Program
{
    private static string _dll = string.Empty;

    private static int Main(string[] args)
    {
        _dll = args.Length > 0
            ? args[0]
            : @"D:\Flare\dist\flare_ffi.dll";
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly,
            (name, assembly, path) => NativeLibrary.Load(_dll));
        FlareNative.EnsureAbi();
        Check(Marshal.SizeOf<FlareSolveParams>() == 88, "ABI 4 solve params must be 88 bytes");
        Check(Marshal.SizeOf<FlareAnnualAssessmentBuffersV1>()
            == (int)FlareNative.flare_annual_assessment_v1_size(),
            "Annual assessment Rust/C# layout mismatch");
        Check(Marshal.SizeOf<FlareCatalogCoverageRowV1>()
            == (int)FlareNative.flare_catalog_coverage_row_v1_size(),
            "Catalog coverage Rust/C# layout mismatch");
        Check(FlareAutoSummary.Decide(false, 5000, 10001, 5000, false)
            == AutoSummaryDecision.None, "5000 points must not auto-switch");
        Check(FlareAutoSummary.Decide(false, 5001, 10000, 5000, false)
            == AutoSummaryDecision.None, "10000 samples must not auto-switch");
        Check(FlareAutoSummary.Decide(false, 5001, 10001, 5000, false)
            == AutoSummaryDecision.SwitchToSummary, "5001 points / 10001 samples must switch");
        Check(FlareAutoSummary.Decide(false, 5001, 10001, 5000, true)
            == AutoSummaryDecision.ForcedFull, "force-full must override the switch");
        Check(FlareAutoSummary.Decide(true, 5001, 10001, 5000, false)
            == AutoSummaryDecision.None, "an explicit summary request must stay untouched");
        Console.WriteLine("auto-summary boundaries: 5000/5001 points, 10000/10001 samples PASS");
        Console.WriteLine("native: " + FlareNative.Version());

        var catalog = FlareCatalogHandle.Create(
            2026, 32.0, 113.0, 8.0,
            new uint[] { 12 }, new uint[] { 21 },
            new uint[] { 9, 10, 11, 12, 13, 14, 15 },
            0.0, 60.0);
        uint sampleCount;
        FlareNative.Check(FlareNative.flare_catalog_count(
            catalog.DangerousGetHandle(), out sampleCount));
        Check(sampleCount == 7, "expected seven catalog samples");

        var packed = new PackedScene
        {
            Vertices = new float[]
            {
                -2000, -2000, 0, 2000, -2000, 0, 2000, 2000, 0, -2000, 2000, 0,
            },
            Triangles = new uint[] { 0, 1, 2, 0, 2, 3 },
            TriangleMaterials = new uint[] { 0, 0 },
            SourceFaces = new uint[] { 0, 0, 0, 0 },
            MeshRanges = new uint[] { 0, 2 },
            FaceOffsets = new uint[] { 0 },
            Materials = new[] { new FlareMaterialV3 { Model = 0, Value = 0.5 } },
            Tolerance = 1.0e-6f,
            Epsilon = 2.0e-6f,
            SourceFaceCount = 1,
        };
        var detectors = new[]
        {
            new FlareDetector
            {
                PositionX = 0.0, PositionY = 0.0, PositionZ = 1.0,
                AxisX = 0.0, AxisY = 0.0, AxisZ = -1.0,
                EyeX = 0.0, EyeY = -0.866, EyeZ = -0.5,
                DetectorId = 0, TargetType = 0,
            },
            new FlareDetector
            {
                PositionX = 2.0, PositionY = 0.0, PositionZ = 1.0,
                AxisX = 0.0, AxisY = 0.0, AxisZ = -1.0,
                EyeX = 0.0, EyeY = -0.866, EyeZ = -0.5,
                DetectorId = 1, TargetType = 0,
            },
        };
        IntPtr candidatesPointer;
        IntPtr eventsPointer;
        FlareSolveStats stats;
        using (var scene = FlareSceneHandle.Create(packed))
        {
            fixed (FlareDetector* detectorPointer = detectors)
            {
                var parameters = new FlareSolveParams
                {
                    SolarDiskDegrees = 0.266,
                    TimeStepMinutes = 60.0,
                    MaxDistance = 0.0,
                    RetainCandidates = 1,
                    ChunkDetectors = 128,
                    MaxBounces = 1,
                    MinThroughput = 0.0f,
                    BatchRays = 500_000,
                    CoarseSamples = 64,
                    CoarseSeed = 0,
                };
                var adaptiveOptions = new FlareAdaptiveOptionsV1
                {
                    StructSize = (uint)Marshal.SizeOf<FlareAdaptiveOptionsV1>(),
                    MaxRounds = 1,
                    MaxSupplementalRays = 16_000_000,
                    MaxSequences = 100_000,
                    SmallFaceOmegaRatio = 4.0,
                };
                FlareNative.Check(FlareNative.flare_prepare_and_solve_v3(
                    scene.DangerousGetHandle(), catalog.DangerousGetHandle(),
                    detectorPointer, (nuint)detectors.Length, null, 0, &parameters,
                    &adaptiveOptions, out candidatesPointer, out eventsPointer, out stats));
            }
        }
        ulong eventCount;
        FlareNative.Check(FlareNative.flare_event_count(eventsPointer, out eventCount));
        Console.WriteLine("events: " + eventCount);
        Check(eventCount > 0, "the solve must produce events for this gate");
        var statsMask = FlareNative.EventStatsAvailability(eventsPointer);
        var cullInfo = FlareNative.EventCullInfo(eventsPointer);
        Check((statsMask & 4u) != 0,
            "max accepted angle availability bit must be reported");
        Check(stats.MaxAngleError > 0.0,
            "max accepted angle must be collected on both tracks");
        Check(cullInfo.Active != 0
                ? (statsMask & 3u) == 0
                : (statsMask & 3u) == 3u,
            "GPU fused must report status/sequence counts unavailable");

        var result = new FlareResult
        {
            RunId = "metrics-check",
            SolarDiskDegrees = 0.266,
            DetectorCount = detectors.Length,
            CatalogSamples = (int)sampleCount,
            TimeStepMinutes = 60.0,
            Year = 2026,
            Points = new[]
            {
                new Point3d(0.0, 0.0, 1.0),
                new Point3d(2.0, 0.0, 1.0),
            },
            EyeDirections = new[]
            {
                new[] { 0.0, -0.866, -0.5 },
                new[] { 0.0, -0.866, -0.5 },
            },
            TargetIds = new[] { "glass_a", "glass_b" },
            TargetTypes = new byte[] { 0, 0 },
            Scene = packed,
            EventCount = (long)eventCount,
            Retained = true,
            Events = new FlareEventsHandle(eventsPointer),
            Bundle = new HandleBundle(
                catalog, new FlareCandidatesHandle(candidatesPointer)),
            Bytes = 1_000_000,
        };
        FlareResultStore.Put(result);

        var geometry = FlareReaders.ReadDetectorGeometryMetrics("metrics-check");
        Check(geometry.Length == detectors.Length, "geometry row count");
        ulong covered = 0;
        foreach (var row in geometry)
        {
            covered += row.EventCount;
        }
        Check(covered == eventCount, "geometry coverage must be 100%");
        Console.WriteLine(string.Format(
            "geometry: rows {0}, events {1}, two-bounce {2}, min dist {3:F4} m",
            geometry.Length, covered, geometry[0].TwoBounceEventCount,
            geometry[0].MinDistM));

        var annualOne = FlareReaders.ReadAnnualWithStandardStrided(
            "metrics-check", 0, 1);
        Check(annualOne.RequestedTimeStride == 1 && annualOne.EffectiveTimeStride == 1,
            "formal stride 1 metadata");
        var formalStrideRejected = false;
        try
        {
            FlareReaders.ReadAnnualWithStandardStrided("metrics-check", 0, 2);
        }
        catch (ArgumentException)
        {
            formalStrideRejected = true;
        }
        Check(formalStrideRejected, "formal reader must reject stride > 1");
        var annualTwo = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 0, 2);
        Check(annualTwo.RequestedTimeStride == 2 && annualTwo.EffectiveTimeStride == 2,
            "exploratory stride must be effective");
        Check(annualOne.DetectorCount == detectors.Length, "annual detector rows");
        Console.WriteLine(string.Format(
            "annual detail: total {0:F3}, slight {1:F3}, strong {2:F3}, maxB {3:F1}",
            annualOne.TotalMinutes[0], annualOne.SlightMinutes[0],
            annualOne.StrongMinutes[0], annualOne.MaxB[0]));
        Check(annualOne.TotalMinutes[0] > 0.0, "annual minutes must be positive");
        Check(annualTwo.TotalMinutes[0] <= annualOne.TotalMinutes[0],
            "stride 2 cannot exceed stride 1 minutes");
        Console.WriteLine(string.Format(
            "annual: stride1 {0:F3} min, stride2 {1:F3} min",
            annualOne.TotalMinutes[0], annualTwo.TotalMinutes[0]));

        var assessment = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 2, 5);
        Check(assessment.RequestedTimeStride == 5 && assessment.EffectiveTimeStride == 5,
            "exploratory assessment must use the requested stride");
        Check(assessment.RuleVersion.Contains("1.11.0"), "assessment rule version");

        var s1Five = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 1, 5);
        var s1One = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 1, 1);
        var s2One = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 2, 1);
        var s3One = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 3, 1);
        var s3Five = FlareReaders.ReadAnnualWithStandardExploratoryStrided(
            "metrics-check", 3, 5);
        Check(s1One.EffectiveTimeStride == 1 && s1Five.EffectiveTimeStride == 5,
            "S1 exploratory stride metadata");
        Check(s3One.EffectiveTimeStride == 1 && s3Five.EffectiveTimeStride == 5,
            "S3 exploratory stride metadata");
        // The synthetic ground scene's reflected direction is below the 0..45
        // window band, so S1/S2 have no qualified events at either stride; the
        // expected no-difference is explicit here while S3 durations do change.
        Check(s1One.RuleQualifiedMinutes[0] == 0.0
            && s1One.RuleQualifiedMinutes[0] == s1Five.RuleQualifiedMinutes[0]
            && s2One.S2PeakBApplicable[0] == 0.0
            && s2One.S2Pass[0] == assessment.S2Pass[0],
            "synthetic scene S1/S2 no-qualified-event expectation");
        bool s2Changed =
            s2One.S2TimeMaxContMin[0] != assessment.S2TimeMaxContMin[0]
            || s2One.S2Pass[0] != assessment.S2Pass[0]
            || s2One.S2PeakBApplicable[0] != assessment.S2PeakBApplicable[0]
            || s2One.S2WorstTimeIndex[0] != assessment.S2WorstTimeIndex[0];
        bool s3Changed =
            s3One.MaxDailyMinutes[0] != s3Five.MaxDailyMinutes[0]
            || s3One.AnnualHours[0] != s3Five.AnnualHours[0];
        Check(s3Changed, "strided S3 duration fields must differ from stride 1 on this run");
        Console.WriteLine(string.Format(
            "strided S1: stride1 qual {0:F1} cont {1:F1} over30 {2} daily {3:F1} hr {4:F3} -> " +
            "stride5 qual {5:F1} cont {6:F1} over30 {7} daily {8:F1} hr {9:F3}",
            s1One.RuleQualifiedMinutes[0], s1One.MaxContinuousMinutes[0],
            s1One.Over30Counts[0], s1One.MaxDailyMinutes[0], s1One.AnnualHours[0],
            s1Five.RuleQualifiedMinutes[0], s1Five.MaxContinuousMinutes[0],
            s1Five.Over30Counts[0], s1Five.MaxDailyMinutes[0], s1Five.AnnualHours[0]));
        Console.WriteLine(string.Format(
            "strided S2: stride1 cont {0:F1} pass {1} peak {2:F1} worstIdx {3} -> " +
            "stride5 cont {4:F1} pass {5} peak {6:F1} worstIdx {7} (changed={8})",
            s2One.S2TimeMaxContMin[0], s2One.S2Pass[0],
            s2One.S2PeakBApplicable[0], s2One.S2WorstTimeIndex[0],
            assessment.S2TimeMaxContMin[0], assessment.S2Pass[0],
            assessment.S2PeakBApplicable[0], assessment.S2WorstTimeIndex[0], s2Changed));
        Console.WriteLine(string.Format(
            "strided S3: stride1 daily {0:F1} hr {1:F3} -> stride5 daily {2:F1} hr {3:F3} (changed={4})",
            s3One.MaxDailyMinutes[0], s3One.AnnualHours[0],
            s3Five.MaxDailyMinutes[0], s3Five.AnnualHours[0], s3Changed));
        Check(assessment.GroupCount == 2 && assessment.CoverageStatus.Length == 2,
            "assessment target rows");
        ulong accepted = 0;
        ulong retained = 0;
        foreach (var value in assessment.AcceptedTotal) accepted += value;
        foreach (var value in assessment.RetainedRows) retained += value;
        Check(accepted == eventCount && retained == eventCount,
            "assessment accepted/retained accounting");
        Check(assessment.S2PeakB0To15.Length == 2 && assessment.S2WorstFirstFace.Length == 2,
            "assessment S2 evidence arrays");
        var diagnostics = FlareReaders.ReadSolveDiagnostics("metrics-check");
        Check(diagnostics.DiskAccepted == eventCount && diagnostics.Stored == eventCount,
            "diagnostics disk/stored accounting");
        Check(diagnostics.Summarized == 0, "full solve has no summarized rows");
        var adaptive = FlareReaders.ReadAdaptiveSampling("metrics-check");
        Check(adaptive.Enabled, "v3 solve must execute adaptive sampling");
        Check(adaptive.BaselineRays == 2UL * 64UL && adaptive.TotalRays >= adaptive.BaselineRays,
            "adaptive baseline/supplemental ray accounting");
        Console.WriteLine(
            $"assessment: rule {assessment.RuleVersion}, accepted {accepted}, " +
            $"baseline rays {adaptive.BaselineRays}, status {string.Join(",", assessment.CoverageStatus)}");

        var groupDirectory = System.IO.Path.Combine(
            System.IO.Path.GetTempPath(), "flare_metrics_check");
        System.IO.Directory.CreateDirectory(groupDirectory);
        var groupInfo = System.IO.Path.Combine(groupDirectory, "groups.csv");
        var groupMap = System.IO.Path.Combine(groupDirectory, "group_map.csv");
        System.IO.File.WriteAllText(groupInfo,
            "group_code,group_name,receptor_domain,receptor_type,group_id,group_detector_count\n" +
            "G1,metrics,0,0,0,2\n");
        System.IO.File.WriteAllText(groupMap,
            "group_code,detector_index\nG1,0\nG1,1\n");
        var sparsePath = System.IO.Path.Combine(groupDirectory, "group_minutes.csv");
        var groupExport = FlareReaders.ExportGroupMinutesV2(
            "metrics-check", groupMap, groupInfo,
            new GroupMinuteOptions
            {
                TimeBasis = 0,
                CompressSparse = false,
                ApplyDirectSunExemption = false,
            }, sparsePath);
        Check(groupExport.RowCount > 0, "group-minute v2 export rows");
        Check(groupExport.RuleVersion.Contains("1.11.0"), "group-minute rule version");
        Check(System.IO.File.Exists(groupExport.CoveragePath),
            "group-minute coverage sidecar was not written");
        Check(System.IO.File.Exists(groupExport.RunManifestPath),
            "group-minute run metadata was not written");
        var coverageLines = System.IO.File.ReadAllLines(groupExport.CoveragePath);
        Check(coverageLines.Length > 1, "coverage sidecar has no samples");
        Console.WriteLine(string.Format(
            "group minutes: rows {0}, coverage {1}, manifest {2}",
            groupExport.RowCount, coverageLines.Length - 1, groupExport.RunManifestPath));

        var disability = FlareReaders.ReadDisabilityStrided(
            "metrics-check", 0, 60.0, 0.5, 500.0);
        Check(disability.Count == detectors.Length, "disability row count");
        Check(disability.MaxLv[0] > 0.0, "max Lv must be positive");
        Check(disability.ProjectionStatus.Length == detectors.Length
            && disability.ProjectionStatus[0] == 0,
            "empty receiver_normals_ must materialize axis projection");
        Check(disability.PeakProjectedIrradiance[0] > 0.0,
            "projected irradiance must be available under the axis fallback");
        Console.WriteLine(string.Format(
            "disability: max Lv {0:F3} cd/m2, exceeded {1:F3} min",
            disability.MaxLv[0], disability.ExceededMinutes[0]));

        var strided = FlareReaders.ReadDetectorGeometryMetrics("metrics-check", 2);
        Check(strided[0].EventCount <= geometry[0].EventCount,
            "stride 2 cannot exceed stride 1 geometry events");

        // 1.11.1: Summary+fine must be accepted by the native path, with the
        // result explicitly marked Summary-only.
        FlareNative.SetFineFacetMode(1, 1.0);
        try
        {
            IntPtr summaryCandidates;
            IntPtr summaryEvents;
            FlareSolveStats summaryStats;
            using (var summaryScene = FlareSceneHandle.Create(packed))
            {
                fixed (FlareDetector* detectorPointer = detectors)
                {
                    var summaryParameters = new FlareSolveParams
                    {
                        SolarDiskDegrees = 0.266,
                        TimeStepMinutes = 60.0,
                        MaxDistance = 0.0,
                        RetainCandidates = 0,
                        ChunkDetectors = 128,
                        MaxBounces = 1,
                        MinThroughput = 0.0f,
                        BatchRays = 500_000,
                        CoarseSamples = 64,
                        CoarseSeed = 0,
                        EnableGgx = 0,
                        VramBudgetMb = 0,
                        SummaryOnly = 1,
                    };
                    FlareNative.Check(FlareNative.flare_prepare_and_solve(
                        summaryScene.DangerousGetHandle(), catalog.DangerousGetHandle(),
                        detectorPointer, (nuint)detectors.Length, &summaryParameters,
                        out summaryCandidates, out summaryEvents, out summaryStats));
                }
            }
            Check(FlareNative.EventIsSummaryOnly(summaryEvents),
                "Summary+fine must report Summary-only storage");
            FlareNative.flare_candidate_release(summaryCandidates);
            var summaryResult = new FlareResult
            {
                RunId = "metrics-summary",
                SolarDiskDegrees = 0.266,
                DetectorCount = detectors.Length,
                CatalogSamples = (int)sampleCount,
                TimeStepMinutes = 60.0,
                Year = 2026,
                Points = result.Points,
                EyeDirections = result.EyeDirections,
                TargetIds = new[] { "glass_a", "glass_b" },
                TargetTypes = new byte[] { 0, 0 },
                EventCount = (long)summaryStats.Accepted,
                IsSummaryOnly = true,
                CurvedFineFacet = true,
                SummaryFine = true,
                Events = new FlareEventsHandle(summaryEvents),
                Bundle = result.Bundle.AddReference(),
                Bytes = 1_000_000,
            };
            FlareResultStore.Put(summaryResult);
            var summaryStrideRejected = false;
            try
            {
                FlareReaders.ReadAnnualWithStandardExploratoryStrided(
                    "metrics-summary", 1, 2);
            }
            catch (NotSupportedException)
            {
                summaryStrideRejected = true;
            }
            Check(summaryStrideRejected,
                "Summary exploratory stride>1 must throw NotSupportedException");
            var summaryFormal = FlareReaders.ReadAnnualWithStandardStrided(
                "metrics-summary", 1, 1);
            Check(summaryFormal.EffectiveTimeStride == 1,
                "Summary formal read must stay stride 1");
            FlareResultStore.Release("metrics-summary");
            Console.WriteLine("summary+fine native smoke: PASS");
        }
        finally
        {
            FlareNative.SetFineFacetMode(0, 1.0);
        }

        // 1.12.2 S-battery status / grouping / reader contract.
        Check(BatteryStatus.FromNative(0, 0, false) == BatteryStatus.NotApplicable,
            "window status must be N/A outside domain");
        Check(BatteryStatus.FromNative(1, 1, true) == BatteryStatus.Fail,
            "native FAIL must stay FAIL with incomplete coverage");
        Check(BatteryStatus.FromNative(0, 0, true) == BatteryStatus.Pass,
            "native PASS with complete coverage must be PASS");
        Check(BatteryStatus.FromNative(0, 1, true) == BatteryStatus.Unknown,
            "native PASS with incomplete coverage must be UNKNOWN");
        Check(BatteryStatus.FromNative(2, 0, true) == BatteryStatus.Unknown,
            "native UNKNOWN must map to UNKNOWN");
        Check(BatteryStatus.FromCoverageAndFail(false, 0, true) == BatteryStatus.Pass
            && BatteryStatus.FromCoverageAndFail(false, 1, true) == BatteryStatus.Unknown
            && BatteryStatus.FromCoverageAndFail(true, 1, true) == BatteryStatus.Fail
            && BatteryStatus.FromCoverageAndFail(false, 0, false) == BatteryStatus.NotApplicable,
            "S3 derived status mapping");
        var batteryGroups = AnnualBatteryData.BuildGroups(result);
        Check(batteryGroups.Count == 2
            && batteryGroups.Ids[0] == "glass_a"
            && batteryGroups.Ids[1] == "glass_b"
            && batteryGroups.Indices.Length == 2,
            "battery target grouping/order");
        var s1Battery = AnnualBatteryData.Read("metrics-check", 1, false);
        Check(s1Battery.Groups.Count == 2
            && s1Battery.Assessment.CoverageStatus.Length == 2
            && s1Battery.Annual.Over30Counts.Length == 2,
            "S1 battery native read contract");
        var s2Battery = AnnualBatteryData.Read("metrics-check", 2, false);
        Check(s2Battery.Assessment.S2.Pass.Length == 2
            && s2Battery.Assessment.S2.PeakBViolation.Length == 2,
            "S2 battery native read contract");
        var s3Battery = AnnualBatteryData.Read("metrics-check", 3, false);
        Check(s3Battery.Annual.MaxDailyMinutes.Length == 2
            && s3Battery.Annual.AnnualHours.Length == 2,
            "S3 battery native read contract");
        Check(SegmentTable.Build(s1Battery, group => true).Targets.Length == 0,
            "include_segments_=false must publish an empty segment table");
        var s1Again = AnnualBatteryData.Read("metrics-check", 1, false);
        Check(ReferenceEquals(s1Battery.Annual, s1Again.Annual)
            && ReferenceEquals(s1Battery.Assessment, s1Again.Assessment),
            "Annual bundle cache must be reused within a run");
        var s2Again = AnnualBatteryData.Read("metrics-check", 2, false);
        Check(ReferenceEquals(s2Battery.Annual, s2Again.Annual)
            && ReferenceEquals(s2Battery.Assessment, s2Again.Assessment),
            "S2 Annual bundle cache must be reused within a run");
        var s1Public = FlareReaders.ReadAnnualWithStandardStrided(
            "metrics-check", 1, 1);
        Check(s1Public.EvaluationVerdict.Length == s1Battery.Assessment.EvaluationVerdict.Length
            && s1Public.CoverageStatus.Length == s1Battery.Assessment.CoverageStatus.Length
            && s1Public.EvaluationVerdict[0] == s1Battery.Assessment.EvaluationVerdict[0]
            && s1Public.CoverageStatus[0] == s1Battery.Assessment.CoverageStatus[0]
            && s1Public.AcceptedTotal[0] == s1Battery.Assessment.AcceptedTotal[0],
            "bundle assessment core fields must match the public reader");

        // 1.12.4: GH-aligned public APIs + detailed APIs under new names.
        var basis = FlareReaders.ReadAnnualBasis("metrics-check");
        Check(basis.TargetIds.Length == 2 && basis.TargetTypes.Length == 2
            && basis.Points.Length == 2 && basis.TotalMinutes.Length == 2
            && basis.MaxB.Length == 2 && basis.DetectorTargetIds.Length == 2,
            "Annual Basis aligned API shape");
        var s1Aligned = FlareReaders.ReadS1Window("metrics-check", true);
        var s2Aligned = FlareReaders.ReadS2Window("metrics-check", true);
        var roadAligned = FlareReaders.ReadS1S2Road("metrics-check", true);
        var s3Aligned = FlareReaders.ReadS3Window("metrics-check", true);
        Check(s1Aligned.Status.Length == 2 && s1Aligned.Over30Counts.Length == 2
            && s2Aligned.Status.Length == 2 && s2Aligned.TimeFail.Length == 2
            && roadAligned.DriverProhibited.Length == 2
            && s3Aligned.MaxDailyMinutes.Length == 2,
            "S1/S2/S3 aligned API shapes");
        var s2EvidenceAligned = FlareReaders.ReadS2Evidence("metrics-check");
        Check(s2EvidenceAligned.TargetIds.Length == 2
            && s2EvidenceAligned.EvidenceStatus.Length == 2
            && s2EvidenceAligned.WorstTimeLST.Length == 2
            && s2EvidenceAligned.Report.Contains("1.11.0"),
            "S2 Evidence aligned API shape");
        var s3RoadAligned = FlareReaders.ReadS3Road("metrics-check");
        Check(s3RoadAligned.Status.Length == 2 && s3RoadAligned.Points.Length == 2
            && s3RoadAligned.NoexemptPass.Length == 2,
            "S3 Road aligned API shape");
        var s4WindowAligned = FlareReaders.ReadS4Window("metrics-check");
        var s4RoadAligned = FlareReaders.ReadS4Road("metrics-check");
        Check(s4WindowAligned.Points.Length == 2
            && s4WindowAligned.MaxLv.Length == 2
            && s4WindowAligned.ProjectionStatus.Length == 2,
            "S4 aligned API shape");
        Check(s4WindowAligned.MaxLv[0] > 0.0
            && s4WindowAligned.ProjectionStatus[0] == 0,
            "S4 Window aligned values");
        Check(double.IsNaN(s4RoadAligned.MaxLv[0])
            && s4RoadAligned.ProjectionStatus[0] == -1,
            "S4 Road outside-domain row must be NaN with projection_status -1");
        var annualDetails = FlareReaders.ReadAnnualDetails(
            "metrics-check", 1, 1, true);
        Check(annualDetails.TargetIds.Length == 2
            && annualDetails.DetectorTargetIds.Length == 2
            && annualDetails.Points.Length == 2
            && annualDetails.S2TimeFail.Length == 2
            && annualDetails.S2PeakBApplicable.Length == 2
            && annualDetails.S2WorstB.Length == 2,
            "Annual details API shape and consistent S2 channels/evidence");
        var s4Details = FlareReaders.ReadS4Details(
            "metrics-check", 0, 60.0, 0.5, 500.0, adaptationLb: 1000.0);
        Check(s4Details.Count == 2 && s4Details.TargetIds.Length == 2
            && s4Details.Points.Length == 2,
            "S4 details API shape");
        var geometryDetails = FlareReaders.ReadGeometryDetails("metrics-check");
        Check(geometryDetails.Length == 2
            && geometryDetails[0].EventCount == geometry[0].EventCount,
            "Geometry details API shape");

        // 1.12.4 parity: aligned layer == shared battery data + GH semantics.
        var basisBattery = AnnualBatteryData.Read("metrics-check", 0, false,
            includeAssessment: false);
        var basisAnnual = basisBattery.RequireAnnual();
        var basisMatch = basis.TargetIds.Length == basisBattery.Groups.Count;
        for (var i = 0; basisMatch && i < basis.TargetIds.Length; i++)
        {
            basisMatch = basis.TargetIds[i] == basisBattery.Groups.Ids[i];
        }
        for (var i = 0; basisMatch && i < basis.TotalMinutes.Length; i++)
        {
            basisMatch = basis.TotalMinutes[i] == basisAnnual.TotalMinutes[i]
                && basis.SlightMinutes[i] == basisAnnual.SlightMinutes[i]
                && basis.StrongMinutes[i] == basisAnnual.StrongMinutes[i]
                && (float)basis.MaxB[i] == basisAnnual.MaxB[i];
        }
        Check(basisMatch, "Annual Basis aligned values must match battery data");

        var s1Full = AnnualBatteryData.Read("metrics-check", 1, true);
        var s1Annual = s1Full.RequireAnnual();
        var s1Assessment = s1Full.RequireAssessment();
        var s1Segments = SegmentTable.Build(s1Full,
            group => s1Full.Groups.Types[group] == 0);
        var s1Match = s1Aligned.Status.Length == s1Full.Groups.Count
            && s1Aligned.SegmentTargets.Length == s1Segments.Targets.Length
            && s1Aligned.SegmentStarts.Length == s1Segments.Starts.Length;
        for (var g = 0; s1Match && g < s1Aligned.Status.Length; g++)
        {
            var inDomain = s1Full.Groups.Types[g] == 0;
            var expected = BatteryStatus.FromNative(
                s1Assessment.EvaluationVerdict[g],
                s1Assessment.CoverageStatus[g], inDomain);
            s1Match = s1Aligned.Status[g] == expected
                && s1Aligned.Pass[g] == (expected == 0)
                && s1Aligned.Over30Counts[g] ==
                    (inDomain ? (int)s1Annual.Over30Counts[g] : 0)
                && s1Aligned.MaxContinuousMinutes[g] ==
                    (inDomain ? s1Annual.MaxContinuousMinutes[g] : 0.0);
        }
        for (var seg = 0; s1Match && seg < s1Aligned.SegmentTargets.Length; seg++)
        {
            s1Match = s1Aligned.SegmentTargets[seg] == s1Segments.Targets[seg]
                && s1Aligned.SegmentStarts[seg] == s1Segments.Starts[seg]
                && s1Aligned.SegmentEnds[seg] == s1Segments.Ends[seg]
                && s1Aligned.SegmentMinutes[seg] == s1Segments.Minutes[seg]
                && s1Aligned.SegmentStartTrueSolar[seg] == s1Segments.StartAt[seg]
                && s1Aligned.SegmentEndTrueSolar[seg] == s1Segments.EndAt[seg];
        }
        Check(s1Match, "S1 Window aligned outputs must match battery logic");

        var s2BatteryFull = AnnualBatteryData.Read("metrics-check", 2, true);
        var s2Assessment = s2BatteryFull.RequireAssessment();
        var s2EvidenceMatch = s2EvidenceAligned.TargetIds.Length ==
            s2BatteryFull.Groups.Count
            && s2EvidenceAligned.WorstTimeLST.Length == s2BatteryFull.Groups.Count
            && s2EvidenceAligned.WorstSourceMesh.Length == s2BatteryFull.Groups.Count;
        for (var g = 0; s2EvidenceMatch && g < s2EvidenceAligned.TargetIds.Length; g++)
        {
            var inDomain = s2BatteryFull.Groups.Types[g] == 0;
            s2EvidenceMatch = s2EvidenceAligned.TargetIds[g] ==
                    s2BatteryFull.Groups.Ids[g]
                && Same(s2EvidenceAligned.PeakB0To15[g],
                    inDomain ? s2Assessment.PeakB0To15[g] : double.NaN)
                && Same(s2EvidenceAligned.WorstB[g],
                    inDomain ? s2Assessment.WorstB[g] : double.NaN)
                && Same(s2EvidenceAligned.WorstLimit[g],
                    inDomain ? s2Assessment.WorstLimit[g] : double.NaN)
                && s2EvidenceAligned.WorstDetector[g] ==
                    (inDomain
                        ? (s2Assessment.WorstDetector[g] == uint.MaxValue
                            ? -1 : (int)s2Assessment.WorstDetector[g])
                        : -1)
                && s2Aligned.TimeFail[g] ==
                    (inDomain && s2Assessment.S2.TimeFail[g] != 0)
                && s2Aligned.LuminanceFail[g] ==
                    (inDomain && s2Assessment.S2.LuminanceFail[g] != 0);
        }
        Check(s2EvidenceMatch, "S2 aligned channel/evidence outputs must match battery logic");

        var s3RoadMatch = true;
        for (var d = 0; d < geometryDetails.Length; d++)
        {
            s3RoadMatch = s3RoadMatch
                && s3RoadAligned.NoexemptMaxDailyMinutes[d] ==
                    geometryDetails[d].S3NoexemptMaxDailyMin
                && s3RoadAligned.NoexemptAnnualHours[d] ==
                    geometryDetails[d].S3NoexemptAnnualHr
                && s3RoadAligned.NoexemptPass[d] ==
                    geometryDetails[d].S3NoexemptPass;
        }
        Check(s3RoadMatch, "S3 Road aligned diagnostics must match geometry details");

        var s4Match = true;
        for (var d = 0; d < s4WindowAligned.Points.Length; d++)
        {
            s4Match = s4Match
                && s4WindowAligned.MaxLv[d] == s4Details.MaxLv[d]
                && s4WindowAligned.MaxTI[d] == s4Details.MaxTi[d]
                && s4WindowAligned.PeakIrradiance[d] == s4Details.PeakIrradiance[d]
                && s4WindowAligned.ExceededMinutes[d] == s4Details.ExceededMinutes[d]
                && s4WindowAligned.ExemptedMinutes[d] == s4Details.ExemptedMinutes[d]
                && s4WindowAligned.RawExceededMinutes[d] ==
                    s4Details.RawExceededMinutes[d]
                && s4WindowAligned.MaxDailyExemptedMinutes[d] ==
                    s4Details.MaxDailyExemptedMinutes[d]
                && s4WindowAligned.PeakProjectedIrradiance[d] ==
                    s4Details.PeakProjectedIrradiance[d]
                && s4WindowAligned.ProjectionStatus[d] ==
                    s4Details.ProjectionStatus[d];
        }
        Check(s4Match, "S4 Window aligned values must match S4 details");
        Check(s2EvidenceAligned.Report.Contains("Flare S2 Evidence 1.12.6")
            && s1Aligned.Report.Contains("Flare S1 Window 1.12.6")
            && s4WindowAligned.Report.Contains("Flare S4 Window 1.12.6")
            && basis.Report.Contains("Flare Annual Basis 1.12.6"),
            "aligned reports carry 1.12.6 battery headers");
        Console.WriteLine("public readers check: PASS");
        return 0;
    }

    private static bool Same(double a, double b)
    {
        return double.IsNaN(a) ? double.IsNaN(b) : a == b;
    }

    private static void Check(bool condition, string what)
    {
        if (!condition)
        {
            throw new InvalidOperationException("check failed: " + what);
        }
    }
}
