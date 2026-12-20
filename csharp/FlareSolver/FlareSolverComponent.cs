using System;
using System.Drawing;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Data;
using Grasshopper.Kernel.Types;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Flare Reverse Glare Solver: Rhino meshes to flat SceneData, then
    /// flare_ffi prepare_scene + solve_glare. The result (native event store,
    /// retained candidates and catalog handles) lives in the session
    /// <see cref="FlareResultStore"/>; all reader batteries read it by run_id.
    /// </summary>
    public class FlareSolverComponent : GH_Component
    {
        private const int InMeshes = 0;
        private const int InOccluders = 1;
        private const int InMaterials = 2;
        private const int InFaceMaterials = 3;
        private const int InPoints = 4;
        private const int InEyes = 5;
        private const int InDirections = 6;
        private const int InTargetIds = 7;
        private const int InTargetTypes = 8;
        private const int InLocation = 9;
        private const int InPeriod = 10;
        private const int InMaxDistance = 11;
        private const int InSettings = 12;
        private const int InEnableGgx = 13;
        private const int InRun = 14;
        private const int InReceiverNormals = 15;

        private const int OutRunId = 0;
        private const int OutDetectorCount = 1;
        private const int OutEventCount = 2;
        private const int OutReport = 3;

        // 1.12.1 flare_events_stats_availability_v1 mask bits.
        private const uint StatStatusCounts = 1u;
        private const uint StatSequenceRejected = 2u;
        private const uint StatMaxAngleError = 4u;

        private static readonly Dictionary<string, string> LastRunByBase =
            new Dictionary<string, string>(StringComparer.Ordinal);

        /// <summary>Instance-level so a second Solver never shows this run's bar.</summary>
        internal readonly FlareProgressState Progress = new FlareProgressState();

        private int _chunkCounter;
        private bool _inSolve;

        public FlareSolverComponent()
            : base("Flare Reverse Glare Solver", "FlareSolver",
                   "Runs the native Flare glare solve through flare_ffi and stores the " +
                   "result (run_id) for the reader batteries: Flare Annual Basis, " +
                   "S1-S4, HOY, Minute Series and the face maps.",
                   "Flare", "Run")
        {
        }

        public override void CreateAttributes()
        {
            m_attributes = new FlareSolverAttributes(this);
        }

        public override Guid ComponentGuid => new Guid("8f0f9a51-6a4c-4f0e-9d13-27b5b9a1c7d2");

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.Solver;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddMeshParameter("_meshes", "M",
                "Reflective surfaces. Every face is a mirror with the material " +
                "mapped by _face_materials; quads are split on the shorter diagonal " +
                "(same as Rhino's triangulation).",
                GH_ParamAccess.list);
            pManager.AddGeometryParameter("_occluders", "Oc",
                "Optional blocking geometry (Mesh, Brep, Surface or Extrusion). " +
                "A path is rejected when it touches an occluder, whether the blocker " +
                "sits between the detector and the mirror or between the mirror and " +
                "the sun. Occluders never reflect glare: their material is forced to " +
                "reflectance 0. Breps are meshed with Rhino's default meshing " +
                "parameters (prefer meshes for exact geometry).",
                GH_ParamAccess.list);
            pManager.AddTextParameter("_materials", "Ma",
                "Material library for the reflective faces; one definition per item, " +
                "0-based, referenced by _face_materials. Formats: 'model|value' " +
                "(auto-named material_<i>) or 'tag|model|value' (the tag is a label " +
                "that still changes the run_id). Empty = [fresnel_single|1.52]. " +
                "Models: constant|r (0<=r<=1) = fixed mirror reflectance, no angle " +
                "dependence (polished metal, aluminium panels); fresnel_single|n = " +
                "one air-to-glass surface, n=1.52 gives ~4.3% at normal incidence and " +
                "rises steeply at grazing angles (opaque smooth coatings); " +
                "fresnel_plate|n = both faces of a flat glass pane with the internal " +
                "bounce series summed, R = 2Rs/(1+Rs), n=1.52 gives ~8.2% at normal " +
                "incidence (real curtain-wall glass); fresnel_schlick|F0 = coated " +
                "glass with a nominal normal reflectance F0 in [0,1], R = F0 + " +
                "(1-F0)(1-cos)^5, e.g. low-e 0.12 rises to ~32% at 75 deg " +
                "(1.7.2).",
                GH_ParamAccess.list);
            pManager.AddIntegerParameter("_face_materials", "Fm",
                "Assigns a material index (0-based position in _materials) to every " +
                "reflective face: 0 = first material, 1 = second, and so on. Scoped to " +
                "_meshes only; _occluders always use the built-in reflectance-0 " +
                "material and never read this map. Empty = material 0 everywhere. " +
                "Four accepted shapes: (1) one value for all faces; (2) one value per " +
                "mesh (N meshes -> N indices, e.g. [0, 1] gives mesh 0 material 0 and " +
                "mesh 1 material 1); (3) one value per original face (length = sum of " +
                "all reflective faces, meshes concatenated in order); (4) a DataTree " +
                "with one branch per mesh whose branch holds 1 value or that mesh's " +
                "face count.",
                GH_ParamAccess.tree);
            pManager.AddPointParameter("_points", "P",
                "Detection points; at least one, order is the output order.",
                GH_ParamAccess.list);
            pManager.AddVectorParameter("_eye_directions", "E",
                "Gaze forward for glare classification (one shared or one per point).",
                GH_ParamAccess.list);
            pManager.AddVectorParameter("_directions", "D",
                "Sampling hemisphere axis (one shared value or one per point); default +Z.",
                GH_ParamAccess.list);
            pManager.AddTextParameter("_target_ids", "I",
                "Sensitive target id per detector (one shared value or one per " +
                "point); default detector_<i>. Detectors that share an id are merged " +
                "into one sensitive target by Flare Annual Basis and the S-battery " +
                "readers: their qualified minutes form one interval set, so " +
                "over30_counts, max_continuous_minutes, driver_prohibited (Flare " +
                "S1/S2 Road) and the segment tables are judged per window or per lane " +
                "instead of per point. Per-detector outputs (total/slight/strong " +
                "minutes, max_B) stay one row per point. Summary runs require one " +
                "unique target id per detector. Leave empty for one independent " +
                "target per detector (detector_<i>).",
                GH_ParamAccess.list);
            pManager.AddTextParameter("_target_types", "T",
                "window or driver (one shared or one per point); default window. " +
                "Flare S1/S2/S3 Window and S4 Window evaluate window rows; Flare " +
                "S1/S2 Road, S3 Road and S4 Road evaluate driver rows.",
                GH_ParamAccess.list);
            pManager.AddGenericParameter("_location", "L",
                "Flare Location (year/latitude/longitude/timezone).",
                GH_ParamAccess.item);
            pManager.AddGenericParameter("period_", "P",
                "Optional Flare Analysis Period; unconnected means the whole year.",
                GH_ParamAccess.item);
            pManager.AddNumberParameter("max_distance_", "Md",
                "Detector-to-mesh cutoff in model units; 0 disables it.",
                GH_ParamAccess.item, 0.0);
            pManager.AddGenericParameter("settings_", "S",
                "Optional Flare Solver Settings; unconnected uses the validated defaults.",
                GH_ParamAccess.item);
            pManager.AddBooleanParameter("enable_ggx_", "G",
                "Whether to run the 1.0.0 all-GPU GGX rough-reflection mode " +
                "(default False). False: only the 0.9.0 ideal-mirror pipeline (zero " +
                "extra cost); if _materials contains a ggx/ggx_aniso material the " +
                "Solver reports an error asking you to switch this on. True: mirror " +
                "faces still use the 1-3 bounce specular pipeline while rough faces " +
                "(sandblasted / brushed stainless) run the all-GPU 1-bounce static " +
                "visibility + 19-point solar-disk kernel BRDF pipeline and add " +
                "physically into Flare S4 Window / Flare S4 Road (Flare Annual Basis, " +
                "the S1-S3 batteries and HOY count the mirror track only).",
                GH_ParamAccess.item, false);
            pManager.AddBooleanParameter("_run", "R", "Run the solver.",
                GH_ParamAccess.item, false);
            pManager.AddVectorParameter("receiver_normals_", "Rn",
                "Optional receiver-plane normal per detection point for projected S4 " +
                "irradiance. Empty falls back to each point's _directions axis. " +
                "The original directional irradiance sum is preserved separately.",
                GH_ParamAccess.list);
            for (var index = 0; index < 16; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("run_id", "R",
                "ResultStore handle (FLR-<24 hex>) for the reader batteries.",
                GH_ParamAccess.item);
            pManager.AddIntegerParameter("detector_count", "D", "", GH_ParamAccess.item);
            pManager.AddIntegerParameter("event_count", "Ec", "Stored glare events.",
                GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            try
            {
                // ABI 2 or a clear error: never share structs with an old DLL.
                FlareNative.EnsureAbi();
            }
            catch (FlareAbiException error)
            {
                PublishEmpty(DA, error.Message);
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error, error.Message);
                return;
            }
            var run = false;
            DA.GetData(InRun, ref run);
            if (!run)
            {
                // Only reuse a stored result when the CURRENT inputs (including
                // the analysis period, settings, disk integration and points)
                // still hash to the same content/run id. Otherwise a changed
                // period or setting must not show a stale run_id.
                try
                {
                    var current = ReadInputs(DA);
                    var currentBaseKey = current.BaseKey();
                    var currentRunId = current.RunId(currentBaseKey);
                    var stored = FlareResultStore.Get(currentRunId);
                    if (stored != null)
                    {
                        LastRunByBase[currentBaseKey] = stored.RunId;
                        PublishResult(DA, stored);
                        return;
                    }
                }
                catch
                {
                    // Incomplete/unconnected inputs while _run is off: show the
                    // normal "set _run" message instead of a stale result.
                }
                PublishEmpty(DA, "Set _run to true. The C# solver commits the scene " +
                                 "and runs prepare_scene + solve_glare through flare_ffi.");
                return;
            }
            if (_inSolve)
            {
                PublishEmpty(DA, "A solve is already running; wait for it to finish.");
                return;
            }
            _inSolve = true;
            try
            {
                var inputs = ReadInputs(DA);
                if (inputs.AutoSummary)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Remark, string.Format(
                        CultureInfo.InvariantCulture,
                        "Auto city-scale streaming enabled (detectors = {0} > 5,000; " +
                        "catalog upper bound = {1} samples): switched to " +
                        "summary_only_ = True for O(D) memory. Flare Annual Basis, " +
                        "S1-S4 batteries (canonical S4 presets), S2 evidence, " +
                        "geometry metrics and stored face maps remain available " +
                        "(Summary runs require one unique target id per detector). " +
                        "Set FLARE_FORCE_FULL_EVENTS=1 to force full event retention.",
                        inputs.Points.Count, EstimateCatalogSamples(inputs)));
                }
                else if (inputs.AutoSummaryForced)
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                        "FLARE_FORCE_FULL_EVENTS=1 keeps the full event store for " +
                        "a city-scale run; memory is O(total events) and may exhaust " +
                        "the process. Turn summary_only_ on for a screening pass.");
                }
                var baseKey = inputs.BaseKey();
                var runId = inputs.RunId(baseKey);
                var existing = FlareResultStore.Get(runId);
                if (existing != null)
                {
                    // A store hit neither resets the drawn bar nor freezes the canvas.
                    LastRunByBase[baseKey] = existing.RunId;
                    PublishResult(DA, existing, "This pass reused the session store.");
                    Message = string.Format(CultureInfo.InvariantCulture,
                        "{0} events | cached", existing.EventCount);
                    return;
                }
                FlareResult previous = null;
                if (LastRunByBase.TryGetValue(baseKey, out var previousRunId))
                {
                    previous = FlareResultStore.Get(previousRunId);
                }
                Message = string.Empty;
                FlareResult result;
                var effectiveFineMode = EffectiveFineMode(inputs);
                if (effectiveFineMode == 0 && previous != null && previous.Retained
                    && Math.Abs(previous.SolarDiskDegrees - inputs.SolarDiskDegrees) > 0.0)
                {
                    Progress.Begin("reaccepting sun disk...");
                    result = Reaccept(previous, inputs, baseKey, runId);
                    Progress.Update(0.98, "finalizing...");
                    Progress.Finish(true, false);
                }
                else
                {
                    if (effectiveFineMode != 0 && previous != null && previous.Retained
                        && Math.Abs(previous.SolarDiskDegrees - inputs.SolarDiskDegrees) > 0.0)
                    {
                        AddRuntimeMessage(GH_RuntimeMessageLevel.Remark,
                            "Fine-facet fill and acceptance limits depend on the solar disk; " +
                            "using SolveFresh instead of Reaccept (T06).");
                    }
                    result = SolveFresh(inputs, baseKey, runId);
                }
                FlareResultStore.Put(result);
                LastRunByBase[baseKey] = result.RunId;
                PublishResult(DA, result);
                Message = string.Format(CultureInfo.InvariantCulture,
                    "{0} events | {1:F2} s", result.EventCount,
                    result.SceneSeconds + result.SolveSeconds);
            }
            catch (OperationCanceledException)
            {
                Progress.Finish(false, true);
                Message = "cancelled";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Warning, "Solve cancelled.");
                PublishEmpty(DA, "Cancelled.");
            }
            catch (Exception error)
            {
                Progress.Finish(false, false);
                Message = "error";
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
            finally
            {
                _inSolve = false;
            }
        }

        /// <summary>
        /// Called once per native detector chunk. It only records progress and
        /// answers the cancel flag; painting stays on the UI thread pump.
        /// </summary>
        private int CancelCheck(IntPtr user)
        {
            Progress.ReportChunk(Interlocked.Increment(ref _chunkCounter));
            return Progress.CancelRequested ? 1 : 0;
        }

        private SolverInputs ReadInputs(IGH_DataAccess DA)
        {
            var inputs = new SolverInputs();
            var meshes = new List<Mesh>();
            DA.GetDataList(InMeshes, meshes);
            inputs.Meshes = meshes;
            var occluderGoos = new List<IGH_GeometricGoo>();
            DA.GetDataList(InOccluders, occluderGoos);
            inputs.Occluders = ConvertOccluders(occluderGoos);
            var points = new List<Point3d>();
            if (!DA.GetDataList(InPoints, points) || points.Count == 0)
            {
                throw new InvalidOperationException("At least one detection point is required.");
            }
            var count = points.Count;
            var directions = new List<Vector3d>();
            DA.GetDataList(InDirections, directions);
            if (directions.Count == 0)
            {
                directions.Add(new Vector3d(0.0, 0.0, 1.0));
            }
            if (directions.Count != 1 && directions.Count != count)
            {
                throw new InvalidOperationException(
                    "Hemisphere axes need one value or one per point.");
            }
            var receiverNormals = new List<Vector3d>();
            DA.GetDataList(InReceiverNormals, receiverNormals);
            if (receiverNormals.Count != 0 && receiverNormals.Count != 1
                && receiverNormals.Count != count)
            {
                throw new InvalidOperationException(
                    "receiver_normals_ needs one value or one per point.");
            }
            var eyes = new List<Vector3d>();
            if (!DA.GetDataList(InEyes, eyes) || eyes.Count == 0)
            {
                throw new InvalidOperationException(
                    "Connect _eye_directions for glare classification.");
            }
            if (eyes.Count != 1 && eyes.Count != count)
            {
                throw new InvalidOperationException(
                    "Eye directions need one value or one per point.");
            }
            var targetIds = new List<string>();
            DA.GetDataList(InTargetIds, targetIds);
            if (targetIds.Count > 1 && targetIds.Count != count)
            {
                throw new InvalidOperationException(
                    "Target ids need one value or one per point.");
            }
            var targetTypes = new List<string>();
            DA.GetDataList(InTargetTypes, targetTypes);
            if (targetTypes.Count > 1 && targetTypes.Count != count)
            {
                throw new InvalidOperationException(
                    "Target types need one value or one per point.");
            }
            var materialDefinitions = new List<string>();
            DA.GetDataList(InMaterials, materialDefinitions);
            if (materialDefinitions.Count == 0)
            {
                materialDefinitions.Add("fresnel_single|1.52");
            }
            IList<int[]> faceMaterialBranches = null;
            if (DA.GetDataTree(InFaceMaterials, out GH_Structure<GH_Integer> tree)
                && tree != null && tree.Branches.Count > 0)
            {
                faceMaterialBranches = tree.Branches
                    .Select(branch => branch.Select(item => item.Value).ToArray())
                    .ToList();
            }
            FlareLocationGoo location = null;
            if (!DA.GetData(InLocation, ref location) || location?.Value == null)
            {
                throw new InvalidOperationException(
                    "Connect _location (Flare Location: year, latitude, longitude, " +
                    "timezone).");
            }
            inputs.Year = location.Value.Year;
            inputs.Latitude = location.Value.Latitude;
            inputs.Longitude = location.Value.Longitude;
            inputs.Timezone = location.Value.Timezone;
            FlarePeriodGoo period = null;
            if (DA.GetData(InPeriod, ref period) && period?.Value != null)
            {
                inputs.Months = period.Value.Months.ToList();
                inputs.Days = period.Value.Days.ToList();
                inputs.Hours = period.Value.Hours.ToList();
                inputs.PeriodPreset = period.Value.PresetKind;
            }
            FlareSettingsGoo settings = null;
            if (DA.GetData(InSettings, ref settings) && settings?.Value != null)
            {
                inputs.MaxBounces = settings.Value.MaxBounces;
                inputs.Samples = settings.Value.Samples;
                inputs.MinThroughput = settings.Value.MinThroughput;
                inputs.SolarDiskDegrees = settings.Value.SolarDiskDegrees;
                inputs.MinAltitude = settings.Value.MinAltitude;
                inputs.TimeStepMinutes = settings.Value.TimeStepMinutes;
                inputs.VramBudgetMb = settings.Value.VramBudgetMb;
                inputs.SummaryOnly = settings.Value.SummaryOnly;
                inputs.FaceMapBudgetMb = settings.Value.FaceMapBudgetMb;
                inputs.DiskIntegration = settings.Value.DiskIntegration;
                inputs.CurvedFineFacet = settings.Value.CurvedFineFacet;
                inputs.AdaptiveRounds = settings.Value.AdaptiveRounds;
                inputs.MixedCull = settings.Value.MixedCull;
            }
            // 1.7.1: the CN 2001 24-solar-term preset implies the national
            // 10 degree minimum unless the user set a non-zero altitude.
            if (inputs.PeriodPreset == FlarePeriod.PresetCn2001SolarTerms
                && inputs.MinAltitude == 0.0)
            {
                inputs.MinAltitude = 10.0;
                inputs.MinAltitudeAuto = true;
            }
            DA.GetData(InMaxDistance, ref inputs.MaxDistance);
            // No pins for these any more: fixed seed, environment overrides.
            inputs.Seed = 0;
            inputs.BatchRays = ReadEnvironmentInt("FLARE_NATIVE_BATCH_RAYS", 500000, 1);
            inputs.MaxTargets = ReadEnvironmentInt("FLARE_MAX_TARGETS", 0, 0);

            inputs.Points = points;
            var tolerance = Rhino.RhinoDoc.ActiveDoc?.ModelAbsoluteTolerance ?? 1.0e-3;
            inputs.Tolerance = tolerance;
            inputs.Materials = materialDefinitions
                .Select((definition, index) => MaterialDefinition.Parse(definition, index))
                .ToList();
            var faceCounts = meshes.Select(mesh => mesh.Faces.Count).ToArray();
            var totalFaces = faceCounts.Sum();
            inputs.FaceMaterials = ScenePacker.ExpandFaceMaterials(
                faceMaterialBranches, faceCounts, totalFaces, inputs.Materials.Count);
            inputs.Axes = new double[count][];
            inputs.Eyes = new double[count][];
            inputs.TargetIds = new string[count];
            inputs.TargetTypes = new byte[count];
            for (var index = 0; index < count; index++)
            {
                inputs.Axes[index] = Unit3(directions.Count == 1 ? directions[0] : directions[index]);
                var eye = eyes.Count == 1 ? eyes[0] : eyes[index];
                inputs.Eyes[index] = new[] { eye.X, eye.Y, eye.Z };
                inputs.TargetIds[index] = targetIds.Count == 0
                    ? string.Format(CultureInfo.InvariantCulture, "detector_{0}", index)
                    : (targetIds.Count == 1 ? targetIds[0] : targetIds[index]);
                var type = (targetTypes.Count == 0 ? "window" :
                    (targetTypes.Count == 1 ? targetTypes[0] : targetTypes[index]))
                    .Trim().ToLowerInvariant();
                if (type != "window" && type != "driver")
                {
                    throw new InvalidOperationException(
                        "_target_types must be window or driver, got: " + type);
                }
                inputs.TargetTypes[index] = (byte)(type == "driver" ? 1 : 0);
            }
            // 1.12.1 Scheme A: materialize the documented fallback in the
            // solver input so native projection is always available and the
            // content key's axis fallback matches what is actually solved.
            inputs.ReceiverNormals = receiverNormals.Count == 0
                ? inputs.Axes.Select(axis => (double[])axis.Clone()).ToArray()
                : Enumerable.Range(0, count)
                    .Select(index => Unit3(receiverNormals.Count == 1
                        ? receiverNormals[0] : receiverNormals[index]))
                    .ToArray();
            if (!(inputs.TimeStepMinutes > 0.0 && inputs.TimeStepMinutes <= 1.0))
            {
                throw new InvalidOperationException(
                    "Continuous glare analysis requires 0 < time_step_minutes_ <= 1");
            }
            if (!(inputs.SolarDiskDegrees > 0.0 && inputs.SolarDiskDegrees <= 1.0))
            {
                throw new InvalidOperationException(
                    "solar_disk_degrees_ must be within (0, 1]");
            }
            if (!(inputs.MaxDistance >= 0.0) || !double.IsFinite(inputs.MaxDistance))
            {
                throw new InvalidOperationException(
                    "max_distance_ must be a finite non-negative number");
            }
            if (inputs.Samples <= 0 || inputs.Seed < 0)
            {
                throw new InvalidOperationException(
                    "samples_ must be positive and seed_ non-negative");
            }
            if (inputs.Occluders.Count > 0)
            {
                if (!(inputs.MinThroughput > 0.0))
                {
                    throw new InvalidOperationException(
                        "min_throughput_ must be greater than 0 when _occluders is " +
                        "connected (occluders block paths through the reflectance " +
                        "cutoff).");
                }
                // One extra material with reflectance 0 for every occluder face.
                inputs.OccluderMaterialIndex = inputs.Materials.Count;
                inputs.Materials.Add(new MaterialDefinition
                {
                    Tag = "occluder",
                    Model = FlareMaterialModel.Constant,
                    Value = 0.0,
                });
            }
            if (inputs.MaxBounces < 0 || inputs.BatchRays <= 0)
            {
                throw new InvalidOperationException(
                    "max_bounces_ must be non-negative and batch rays positive");
            }
            var enableGgx = false;
            DA.GetData(InEnableGgx, ref enableGgx);
            inputs.EnableGgx = enableGgx;
            if (!enableGgx)
            {
                foreach (var material in inputs.Materials)
                {
                    if (material.IsRough)
                    {
                        throw new InvalidOperationException(string.Format(
                            "Material '{0}' uses rough GGX model which requires " +
                            "enable_ggx_ = True on Solver.", material.Tag));
                    }
                }
            }
            ApplyAutoSummary(inputs);
            inputs.RetainCandidates = ReadRetainMode(points.Count, out var autoStreaming);
            inputs.AutoStreaming = autoStreaming;
            inputs.ChunkDetectors = ReadEnvironmentInt("FLARE_CHUNK_DETECTORS", 128, 1);
            return inputs;
        }

        /// <summary>
        /// FLARE_RETAIN_CANDIDATES: auto/2, 0 off, 1 on (Python parity).
        /// Auto streams directly when the detector count exceeds 2,000.
        /// </summary>
        private static int ReadRetainMode(int detectors, out bool autoStreaming)
        {
            autoStreaming = false;
            var raw = (Environment.GetEnvironmentVariable("FLARE_RETAIN_CANDIDATES")
                ?? "auto").Trim().ToLowerInvariant();
            if (raw == "0" || raw == "off" || raw == "false" || raw == "no")
            {
                return 0;
            }
            if (raw == "1" || raw == "on" || raw == "true" || raw == "yes")
            {
                return 1;
            }
            if (detectors > 2000)
            {
                autoStreaming = true;
                return 0;
            }
            return 2;
        }

        /// <summary>
        /// 1.8.0: switch a city-scale run to the O(D) summary before the content
        /// key is built. The sample-count test is an upper bound; its only job
        /// is to keep a one-day / few-day smoke test on the full store.
        /// </summary>
        private static void ApplyAutoSummary(SolverInputs inputs)
        {
            var threshold = ReadEnvironmentInt(
                "FLARE_AUTO_SUMMARY_THRESHOLD",
                FlareAutoSummary.DefaultPointThreshold, 1);
            var force = (Environment.GetEnvironmentVariable("FLARE_FORCE_FULL_EVENTS")
                ?? string.Empty).Trim().ToLowerInvariant();
            var forceFull = force == "1" || force == "true"
                || force == "yes" || force == "on";
            var decision = FlareAutoSummary.Decide(
                inputs.SummaryOnly, inputs.Points.Count,
                EstimateCatalogSamples(inputs), threshold, forceFull);
            if (decision == AutoSummaryDecision.ForcedFull)
            {
                inputs.AutoSummaryForced = true;
                return;
            }
            if (decision == AutoSummaryDecision.SwitchToSummary)
            {
                inputs.SummaryOnly = true;
                inputs.AutoSummary = true;
            }
        }

        private static long EstimateCatalogSamples(SolverInputs inputs)
        {
            var hours = inputs.Hours.Count == 0 ? 24 : inputs.Hours.Count;
            var ticks = Math.Max(1, (int)Math.Ceiling(
                (60.0 - 1.0e-9) / Math.Max(inputs.TimeStepMinutes, 1.0e-9)));
            long days;
            if (inputs.PeriodPreset == FlarePeriod.PresetCn2001SolarTerms)
            {
                days = FlarePeriod.Cn2001SolarTermDays.Length;
            }
            else
            {
                var months = inputs.Months.Count == 0 ? 12 : inputs.Months.Count;
                if (inputs.Days.Count > 0)
                {
                    days = (long)months * inputs.Days.Count;
                }
                else
                {
                    // Upper bound: 31 days per selected month.
                    days = (long)months * 31L;
                }
            }
            return days * hours * ticks;
        }

        private static int ReadEnvironmentInt(string name, int fallback, int minimum)
        {
            var raw = Environment.GetEnvironmentVariable(name);
            if (int.TryParse(raw, NumberStyles.Integer, CultureInfo.InvariantCulture,
                    out var value) && value >= minimum)
            {
                return value;
            }
            return fallback;
        }

        /// <summary>Mesh/Brep/Surface/Extrusion to occluder meshes.</summary>
        private static List<Mesh> ConvertOccluders(
            IEnumerable<IGH_GeometricGoo> goos)
        {
            var result = new List<Mesh>();
            if (goos == null)
            {
                return result;
            }
            foreach (var goo in goos)
            {
                var geometry = goo?.ScriptVariable() as GeometryBase;
                if (geometry == null)
                {
                    continue;
                }
                Mesh mesh;
                switch (geometry)
                {
                    case Mesh direct:
                        mesh = direct;
                        break;
                    case Brep brep:
                        mesh = JoinMeshes(Mesh.CreateFromBrep(
                            brep, MeshingParameters.Default));
                        break;
                    case Extrusion extrusion:
                        mesh = JoinMeshes(Mesh.CreateFromBrep(
                            extrusion.ToBrep(), MeshingParameters.Default));
                        break;
                    case Surface surface:
                        mesh = JoinMeshes(Mesh.CreateFromBrep(
                            surface.ToBrep(), MeshingParameters.Default));
                        break;
                    default:
                        throw new InvalidOperationException(
                            "_occluders accepts Mesh, Brep, Surface or Extrusion; got " +
                            geometry.GetType().Name);
                }
                if (mesh == null || mesh.Faces.Count == 0)
                {
                    throw new InvalidOperationException(
                        "An occluder produced no faces after meshing.");
                }
                result.Add(mesh);
            }
            return result;
        }

        private static Mesh JoinMeshes(Mesh[] meshes)
        {
            if (meshes == null || meshes.Length == 0)
            {
                return null;
            }
            if (meshes.Length == 1)
            {
                return meshes[0];
            }
            var merged = new Mesh();
            foreach (var mesh in meshes)
            {
                merged.Append(mesh);
            }
            return merged;
        }

        private static double[] Unit3(Vector3d value)
        {
            var length = Math.Sqrt(value.X * value.X + value.Y * value.Y + value.Z * value.Z);
            if (!(length > 1.0e-15) || !double.IsFinite(length))
            {
                throw new InvalidOperationException(
                    "Hemisphere axes must be non-zero finite vectors.");
            }
            return new[] { value.X / length, value.Y / length, value.Z / length };
        }

        private static int EffectiveFineMode(SolverInputs inputs)
        {
            return Math.Clamp(
                ReadEnvironmentInt("FLARE_FINE_FACET_MODE",
                    inputs.CurvedFineFacet ? 1 : 0, 0), 0, 2);
        }

        private FlareResult SolveFresh(SolverInputs inputs, string baseKey, string runId)
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var frozen = FlareCanvasControl.Freeze();
            Progress.Begin("preparing geometry...");
            try
            {
                var packed = ScenePacker.Pack(inputs.Meshes, inputs.Materials,
                    inputs.FaceMaterials, inputs.Tolerance, inputs.Occluders,
                    inputs.OccluderMaterialIndex);
                if (packed.SkippedFaces.Count > 0)
                {
                    var samples = packed.SkippedFaces
                        .Take(5)
                        .Select(face => string.Format(CultureInfo.InvariantCulture,
                            "{0} ({1},{2})",
                            face.Occluder ? "_occluders" : "_meshes",
                            face.MeshIndex, face.FaceIndex));
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Warning, string.Format(
                        CultureInfo.InvariantCulture,
                        "{0} degenerate face(s) skipped (area below tolerance); " +
                        "first 5: {1}",
                        packed.SkippedFaces.Count, string.Join(", ", samples)));
                }
                Progress.Update(0.05, "preparing catalog...");
                var catalog = inputs.PeriodPreset == FlarePeriod.PresetCn2001SolarTerms
                    ? FlareCatalogHandle.CreateApparentWithDates(
                        inputs.Year, inputs.Latitude, inputs.Longitude, inputs.Timezone,
                        FlarePeriod.Cn2001SolarTermMonths,
                        FlarePeriod.Cn2001SolarTermDays,
                        inputs.Hours.Select(value => (uint)value).ToArray(),
                        inputs.MinAltitude, inputs.TimeStepMinutes)
                    : FlareCatalogHandle.Create(
                        inputs.Year, inputs.Latitude, inputs.Longitude, inputs.Timezone,
                        inputs.Months.Select(value => (uint)value).ToArray(),
                        inputs.Days.Select(value => (uint)value).ToArray(),
                        inputs.Hours.Select(value => (uint)value).ToArray(),
                        inputs.MinAltitude, inputs.TimeStepMinutes);
                FlareCatalogHandle catalogOwner = catalog;
                var sceneSeconds = 0.0;
                try
                {
                    using var scene = FlareSceneHandle.Create(packed);
                    sceneSeconds = clock.Elapsed.TotalSeconds;
                    var detectors = new FlareDetector[inputs.Points.Count];
                    for (var index = 0; index < detectors.Length; index++)
                    {
                        var point = inputs.Points[index];
                        detectors[index] = new FlareDetector
                        {
                            PositionX = point.X,
                            PositionY = point.Y,
                            PositionZ = point.Z,
                            AxisX = inputs.Axes[index][0],
                            AxisY = inputs.Axes[index][1],
                            AxisZ = inputs.Axes[index][2],
                            EyeX = inputs.Eyes[index][0],
                            EyeY = inputs.Eyes[index][1],
                            EyeZ = inputs.Eyes[index][2],
                            DetectorId = (uint)index,
                            TargetType = inputs.TargetTypes[index],
                        };
                    }
                    var callback = new FlareNative.CancelCallback(CancelCheck);
                    // 1.6.2: resolve the face-map budget before the native call
                    // (0 = auto tier by physical RAM; 1 MB == 1 M cells).
                    FlareNative.SetFaceMapBudgetMb(
                        (uint)EffectiveFaceMapBudgetMb(inputs.FaceMapBudgetMb));
                    // 1.7.0: solve-time solar-disk footprint painting (off by
                    // default). The run_id includes the flag, so results never
                    // mix point maps and integrated maps.
                    FlareNative.SetDiskIntegration(
                        inputs.DiskIntegration ? 1u : 0u);
                    // 1.9.0: fine-facet conservation (mode 1 = auto; the native
                    // side only widens unmerged triangles with Omega <= Omega_sun).
                    // FLARE_FINE_FACET_MODE=0/2 is a diagnostics override
                    // (0 = legacy, 2 = always unmerged) used by the gates.
                    var fineMode = EffectiveFineMode(inputs);
                    // 1.11.4: Summary and fine facets can coexist. The native
                    // O(D) path already carries the fine fill through the chunk
                    // aggregation, so only the retain-candidates limit still
                    // requires Full.
                    var summaryOnly = inputs.SummaryOnly;
                    if (summaryOnly && inputs.RetainCandidates == 1)
                    {
                        AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                            "summary_only_ cannot retain candidates for Reaccept; " +
                            "switching this solve to Full EventStore.");
                        summaryOnly = false;
                    }
                    if (summaryOnly && fineMode != 0)
                    {
                        AddRuntimeMessage(GH_RuntimeMessageLevel.Warning,
                            "Summary+fine is aggregate-only: per-event paths, " +
                            "continuous-segment lists, group-minute export, shared " +
                            "targets, custom S4 parameters (canonical presets only) " +
                            "and stride>1 are not available.");
                    }
                    FlareNative.SetFineFacetMode((uint)fineMode, 1.0);
                    var parameters = new FlareSolveParams
                    {
                        SolarDiskDegrees = inputs.SolarDiskDegrees,
                        TimeStepMinutes = inputs.TimeStepMinutes,
                        MaxDistance = inputs.MaxDistance,
                        RetainCandidates = (uint)inputs.RetainCandidates,
                        ChunkDetectors = (uint)inputs.ChunkDetectors,
                        MaxBounces = (uint)inputs.MaxBounces,
                        MinThroughput = (float)inputs.MinThroughput,
                        BatchRays = (uint)inputs.BatchRays,
                        EnableGgx = (byte)(inputs.EnableGgx ? 1 : 0),
                        CoarseSamples = (uint)inputs.Samples,
                        CoarseSeed = (ulong)Math.Max(inputs.Seed, 0),
                        Cancel = Marshal.GetFunctionPointerForDelegate(callback),
                        CancelUser = IntPtr.Zero,
                        VramBudgetMb = (uint)Math.Max(inputs.VramBudgetMb, 0),
                        SummaryOnly = (byte)(summaryOnly ? 1 : 0),
                    };
                    var adaptive = new FlareAdaptiveOptionsV1
                    {
                        StructSize = (uint)Marshal.SizeOf<FlareAdaptiveOptionsV1>(),
                        MaxRounds = (uint)inputs.AdaptiveRounds,
                        MaxSupplementalRays = 16_000_000,
                        MaxSequences = 100_000,
                        SmallFaceOmegaRatio = 4.0,
                    };
                    if (inputs.AdaptiveRounds > 0 && FlareNative.flare_adaptive_sampling_abi() != 1)
                    {
                        throw new FlareAbiException("flare_adaptive_sampling_abi must be 1");
                    }
                    var estimate = Math.Max(1,
                        (detectors.Length + inputs.ChunkDetectors - 1) / inputs.ChunkDetectors);
                    Progress.SetEstimate(estimate);
                    Progress.Update(0.08, string.Format(CultureInfo.InvariantCulture,
                        "solving chunk 0/{0}", estimate));
                    var solveStarted = clock.Elapsed.TotalSeconds;
                    var native = new NativeSolveOutcome();
                    var receiverFlat = inputs.ReceiverNormals
                        .SelectMany(normal => normal).ToArray();
                    var task = Task.Run(() =>
                    {
                        var localParameters = parameters;
                        var localAdaptive = adaptive;
                        unsafe
                        {
                            fixed (double* receiverPointer = receiverFlat)
                            fixed (FlareDetector* detectorPointer = detectors)
                            {
                                native.Status = FlareNative.flare_prepare_and_solve_v4(
                                    scene.DangerousGetHandle(),
                                    catalog.DangerousGetHandle(),
                                    detectorPointer, (nuint)detectors.Length,
                                    receiverPointer, (nuint)inputs.ReceiverNormals.Length,
                                    &localParameters, &localAdaptive,
                                    inputs.MixedCull ? 1u : 0u,
                                    out var candidates, out var events, out var stats);
                                native.Candidates = candidates;
                                native.Events = events;
                                native.Stats = stats;
                            }
                        }
                        // flare_last_error is thread-local: capture it here.
                        native.Error = FlareNative.ErrorText();
                    });
                    PumpUntilDone(task);
                    GC.KeepAlive(callback);
                    if (native.Status != 0)
                    {
                        if (native.Status == 1 && native.Error.Contains(
                                "cancelled", StringComparison.OrdinalIgnoreCase))
                        {
                            throw new OperationCanceledException("Solve cancelled.");
                        }
                        throw new FlareException(native.Status, native.Error);
                    }
                    Progress.Update(0.96, "finalizing...");
                    var solveSeconds = clock.Elapsed.TotalSeconds - solveStarted;
                    var candidatePointer = native.Candidates;
                    var eventPointer = native.Events;
                    var stats = native.Stats;
                    if (inputs.MaxTargets > 0 && stats.Candidates > (ulong)inputs.MaxTargets)
                    {
                        FlareNative.flare_candidate_release(candidatePointer);
                        FlareNative.flare_event_release(eventPointer);
                        throw new InvalidOperationException(string.Format(
                            CultureInfo.InvariantCulture,
                            "Target count exceeds max_targets_={0}; reduce detection " +
                            "points, plane groups or solar instants",
                            inputs.MaxTargets));
                    }
                    var candidates = candidatePointer == IntPtr.Zero
                        ? null
                        : new FlareCandidatesHandle(candidatePointer);
                    var candidatesRetained = candidates != null
                        && FlareNative.CandidatesRetained(candidates.DangerousGetHandle());
                    if (!candidatesRetained && candidates != null)
                    {
                        // retain_candidates_=0 streams chunks: the handle is empty
                        // and only kept by the ABI for a uniform return shape.
                        candidates.Dispose();
                        candidates = null;
                    }
                    var events = new FlareEventsHandle(eventPointer);
                    var timing = FlareNative.EventTiming(events.DangerousGetHandle());
                    catalogOwner = null;
                    var bundle = new HandleBundle(catalog, candidates);
                    FlareNative.EventInfo(events.DangerousGetHandle(),
                        out var detectorCount, out var catalogSamples, out var timeStep);
                    var isSummary = FlareNative.EventIsSummaryOnly(events.DangerousGetHandle());
                    var eventCount = isSummary
                        ? (long)stats.Accepted
                        : (long)FlareNative.EventCount(events.DangerousGetHandle());
                    var result = new FlareResult
                    {
                        RunId = runId,
                        BaseKey = baseKey,
                        SolarDiskDegrees = inputs.SolarDiskDegrees,
                        Bundle = bundle,
                        Events = events,
                        DetectorCount = detectorCount,
                        CatalogSamples = catalogSamples,
                        TimeStepMinutes = timeStep,
                        Year = inputs.Year,
                        Longitude = inputs.Longitude,
                        Latitude = inputs.Latitude,
                        Timezone = inputs.Timezone,
                        PeriodPreset = inputs.PeriodPreset,
                        PeriodMonths = inputs.Months.ToArray(),
                        PeriodDays = inputs.Days.ToArray(),
                        PeriodHours = inputs.Hours.ToArray(),
                        MinAltitudeAuto = inputs.MinAltitudeAuto,
                        MinAltitude = inputs.MinAltitude,
                        Points = inputs.Points.ToArray(),
                        TargetIds = inputs.TargetIds,
                        TargetTypes = inputs.TargetTypes,
                        EyeDirections = inputs.Eyes,
                        RayCount = inputs.Points.Count * inputs.Samples,
                        EventCount = eventCount,
                        Retained = candidates != null,
                        AutoStreaming = inputs.AutoStreaming,
                        Stats = stats,
                        TimingDetail = timing,
                        CullInfo = FlareNative.EventCullInfo(events.DangerousGetHandle()),
                        CullInfoV2 = FlareNative.EventCullInfoV2(events.DangerousGetHandle()),
                        StatsAvailability = FlareNative.EventStatsAvailability(
                            events.DangerousGetHandle()),
                        IsSummaryOnly = isSummary,
                        FaceMapMode = FlareNative.EventFaceMode(
                            events.DangerousGetHandle()),
                        DiskIntegration = inputs.DiskIntegration,
                        CurvedFineFacet = inputs.CurvedFineFacet && fineMode != 0,
                        MixedCull = inputs.MixedCull,
                        SummaryFine = isSummary && fineMode != 0,
                        PoolCaps = FlareNative.EventPoolCaps(
                            events.DangerousGetHandle()),
                        SceneSeconds = sceneSeconds,
                        SolveSeconds = solveSeconds,
                        SourceFaceCount = packed.SourceFaceCount,
                        TriangleCount = packed.TriangleCount,
                        MeshCount = packed.MeshRanges.Length / 2,
                        OccluderMeshCount = inputs.Occluders.Count,
                        Scene = packed,
                        SourceMeshes = inputs.Meshes
                            .Select(mesh => (Mesh)mesh.Duplicate())
                            .ToArray(),
                        EnableGgx = inputs.EnableGgx,
                        RoughFaceCount = (int)stats.RoughFaceCount,
                        RoughMomentCount = (long)stats.RoughMomentCount,
                        RoughVisSeconds = stats.RoughVisSeconds,
                        RoughShadowSeconds = stats.RoughShadowSeconds,
                        RoughReduceSeconds = stats.RoughReduceSeconds,
                    };
                    result.Adaptive = FlareReaders.ReadAdaptiveSampling(result);
                    result.RayCount = (long)result.Adaptive.TotalRays;
                    result.Diagnostics = FlareReaders.ReadNativeDiagnostics(result);
                    result.EventCount = result.Diagnostics.DiskAccepted.HasValue
                        ? (long)result.Diagnostics.DiskAccepted.Value
                        : eventCount;
                    result.SourceMeshBytes = EstimateSourceMeshBytes(result.SourceMeshes);
                    result.Bytes = (long)FlareNative.EventBytes(events.DangerousGetHandle())
                        + (long)FlareNative.CatalogBytes(bundle.Catalog.DangerousGetHandle())
                        + (candidates == null ? 0 : (long)FlareNative.CandidateBytes(
                            candidates.DangerousGetHandle()))
                        + packed.Bytes
                        + result.SourceMeshBytes;
                    result.Report = BuildReport(inputs, result);
                    Progress.Finish(true, false);
                    return result;
                }
                catch
                {
                    catalogOwner?.Dispose();
                    throw;
                }
            }
            finally
            {
                FlareCanvasControl.Thaw(frozen);
            }
        }

        /// <summary>
        /// 1.8.0: approximate resident bytes of the duplicated input meshes the
        /// C battery keeps alive with each result.
        /// </summary>
        private static long EstimateSourceMeshBytes(Mesh[] meshes)
        {
            var bytes = 0L;
            if (meshes == null)
            {
                return bytes;
            }
            foreach (var mesh in meshes)
            {
                if (mesh == null)
                {
                    continue;
                }
                bytes += mesh.Vertices.Count * 12L;
                bytes += mesh.Faces.Count * 16L;
                bytes += mesh.Normals.Count * 12L;
                bytes += mesh.TextureCoordinates.Count * 8L;
            }
            return bytes;
        }

        /// <summary>
        /// UI-thread wait loop: 150 ms cadence, foreground-only Esc, and the
        /// gated DoEvents pump. The task faults are rethrown unwrapped.
        /// </summary>
        private void PumpUntilDone(Task task)
        {
            while (!task.IsCompleted)
            {
                if (!Progress.CancelRequested && FlareCanvasControl.EscapeInForeground())
                {
                    Progress.CancelRequested = true;
                    Progress.Update(Progress.Progress, "cancelling...");
                }
                FlareCanvasControl.Pump();
                try
                {
                    task.Wait(150);
                }
                catch (AggregateException)
                {
                    break;
                }
            }
            task.GetAwaiter().GetResult();
        }

        private sealed class NativeSolveOutcome
        {
            internal int Status;
            internal string Error = string.Empty;
            internal FlareSolveStats Stats;
            internal IntPtr Candidates;
            internal IntPtr Events;
        }

        private FlareResult Reaccept(FlareResult previous, SolverInputs inputs,
            string baseKey, string runId)
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            var pointer = IntPtr.Zero;
            FlareNative.Check(FlareNative.flare_build_event_store(
                previous.Bundle.Candidates.DangerousGetHandle(),
                previous.Bundle.Catalog.DangerousGetHandle(),
                inputs.SolarDiskDegrees, out pointer));
            var acceptSeconds = clock.Elapsed.TotalSeconds;
            var result = new FlareResult
            {
                RunId = runId,
                BaseKey = baseKey,
                SolarDiskDegrees = inputs.SolarDiskDegrees,
                Bundle = previous.Bundle.AddReference(),
                Events = new FlareEventsHandle(pointer),
                DetectorCount = previous.DetectorCount,
                CatalogSamples = previous.CatalogSamples,
                TimeStepMinutes = previous.TimeStepMinutes,
                Year = previous.Year,
                Longitude = previous.Longitude,
                Latitude = previous.Latitude,
                Timezone = previous.Timezone,
                PeriodPreset = previous.PeriodPreset,
                PeriodMonths = (int[])previous.PeriodMonths.Clone(),
                PeriodDays = (int[])previous.PeriodDays.Clone(),
                PeriodHours = (int[])previous.PeriodHours.Clone(),
                MinAltitudeAuto = previous.MinAltitudeAuto,
                MinAltitude = previous.MinAltitude,
                Points = previous.Points,
                TargetIds = previous.TargetIds,
                TargetTypes = previous.TargetTypes,
                EyeDirections = previous.EyeDirections,
                RayCount = previous.RayCount,
                EventCount = (long)FlareNative.EventCount(pointer),
                DiskIntegration = inputs.DiskIntegration,
                CurvedFineFacet = previous.CurvedFineFacet,
                MixedCull = previous.MixedCull,
                EnableGgx = previous.EnableGgx,
                RoughFaceCount = previous.RoughFaceCount,
                RoughMomentCount = previous.RoughMomentCount,
                RoughVisSeconds = previous.RoughVisSeconds,
                RoughShadowSeconds = previous.RoughShadowSeconds,
                RoughReduceSeconds = previous.RoughReduceSeconds,
                Retained = true,
                Reaccepted = true,
                Stats = previous.Stats,
                CullInfo = previous.CullInfo,
                CullInfoV2 = previous.CullInfoV2,
                StatsAvailability = FlareNative.EventStatsAvailability(pointer),
                SceneSeconds = previous.SceneSeconds,
                SolveSeconds = previous.SolveSeconds,
                AcceptSeconds = acceptSeconds,
                SourceFaceCount = previous.SourceFaceCount,
                TriangleCount = previous.TriangleCount,
                MeshCount = previous.MeshCount,
                OccluderMeshCount = previous.OccluderMeshCount,
                Scene = previous.Scene,
                SourceMeshes = previous.SourceMeshes,
                SourceMeshBytes = previous.SourceMeshBytes,
                // A re-accept always rebuilds a full store without a face map.
                IsSummaryOnly = false,
                FaceMapMode = 0,
                PoolCaps = previous.PoolCaps,
            };
            result.Adaptive = FlareReaders.ReadAdaptiveSampling(result);
            result.Diagnostics = FlareReaders.ReadNativeDiagnostics(result);
            if (result.Diagnostics.DiskAccepted.HasValue)
            {
                result.EventCount = (long)result.Diagnostics.DiskAccepted.Value;
            }
            result.Bytes = (long)FlareNative.EventBytes(pointer)
                + (long)FlareNative.CatalogBytes(result.Bundle.Catalog.DangerousGetHandle())
                + (long)FlareNative.CandidateBytes(
                    result.Bundle.Candidates.DangerousGetHandle())
                + (result.Scene?.Bytes ?? 0L)
                + result.SourceMeshBytes;
            result.Report = BuildReport(inputs, result);
            return result;
        }

        /// <summary>
        /// 1.6.2 face-map budget: 0 asks for the RAM tier (< 16 GiB -> 1024 MB,
        /// 16-32 GiB -> 4096 MB, >= 32 GiB -> 8192 MB); a manual value is clamped
        /// to [256, 8192] MB.
        /// </summary>
        private static int EffectiveFaceMapBudgetMb(int requested)
        {
            if (requested > 0)
            {
                return Math.Clamp(requested, 256, 8192);
            }
            var total = (double)GC.GetGCMemoryInfo().TotalAvailableMemoryBytes;
            var gib = total / 1073741824.0;
            if (gib < 16.0)
            {
                return 1024;
            }
            return gib < 32.0 ? 4096 : 8192;
        }

        private static string BuildReport(SolverInputs inputs, FlareResult result)
        {
            var text = new StringBuilder();
            var stats = result.Stats;
            // Older/foreign result objects without the query keep the legacy
            // all-available assumption; new solves report the exact mask.
            var statsMask = result.StatsAvailability == 0
                ? (StatStatusCounts | StatSequenceRejected | StatMaxAngleError)
                : result.StatsAvailability;
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Flare Reverse Glare Solver 1.12.6 / {0}", FlareNative.Version()));
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Native library: {0}{1}",
                string.IsNullOrEmpty(FlareNativeLoader.Resolved)
                    ? "(system probing)" : FlareNativeLoader.Resolved,
                string.IsNullOrEmpty(FlareNativeLoader.ResolvedHash8)
                    ? string.Empty
                    : " (sha256 " + FlareNativeLoader.ResolvedHash8 + ")"));
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Detectors: {0}; reflected events: {1}; coarse topology rays: {2}; " +
                "unique paths: {3}",
                result.DetectorCount, result.EventCount, result.RayCount,
                result.EventCount));
            if ((statsMask & StatStatusCounts) != 0)
            {
                text.AppendLine("Status: " + result.StatusCounts());
            }
            else
            {
                text.AppendLine("Status: unavailable on GPU fused (not collected)");
            }
            if (result.Adaptive != null && result.Adaptive.Enabled)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Adaptive sampling: rounds {0}; baseline rays {1}; supplemental rays {2}; " +
                    "{3} (stability is heuristic, not a convergence proof)",
                    result.Adaptive.RoundCount,
                    result.Adaptive.BaselineRays,
                    result.Adaptive.SupplementalRays,
                    result.Adaptive.Incomplete
                        ? "Incomplete - budget exhausted while sequences still grew"
                        : result.Adaptive.Stable ? "stable" : "not stable"));
            }
            else
            {
                text.AppendLine("Adaptive sampling: off (1.10.0-compatible baseline)");
            }
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Plane groups: {0}; target sequences: {1}",
                stats.GroupCount, stats.SequenceCount));
            var diagnostics = result.Diagnostics;
            if (diagnostics != null && diagnostics.Generated.HasValue)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Candidates: generated {0}; valid fields {1}; unique {2}; " +
                    "disk-accepted {3}; stored {4}; summarized {5}; retained {6}",
                    diagnostics.Generated, diagnostics.ValidFields, diagnostics.Unique,
                    diagnostics.DiskAccepted, diagnostics.Stored, diagnostics.Summarized,
                    result.Retained));
            }
            else
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Candidates: {0} (legacy sequence-matched accepted {1}, {2:P3}; " +
                    "retained {3})",
                    stats.Candidates, stats.Accepted,
                    stats.Candidates == 0
                        ? 0.0
                        : (double)stats.Accepted / (double)stats.Candidates,
                    result.Retained));
            }
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Source faces: {0}; triangles: {1}; meshes: {2}; occluder meshes: {3} " +
                "(reflectance 0)", result.SourceFaceCount, result.TriangleCount,
                result.MeshCount - result.OccluderMeshCount,
                result.OccluderMeshCount));
            // 1.9.0 reports the effective fine-facet mode below; the cancelled
            // per-group diagnostic count line is intentionally not part of the API.
            if (result.SourceFaceCount > 0)
            {
                var cells = result.FaceMapMode == 1
                    ? (long)result.DetectorCount * result.SourceFaceCount
                    : result.FaceMapMode == 2 ? (long)result.SourceFaceCount : 0L;
                var label = result.FaceMapMode == 1
                    ? "per-detector"
                    : result.FaceMapMode == 2
                        ? "face aggregate (worst over all detectors)"
                        : "off";
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Face map: {0}; {1} cells (budget {2} MB)",
                    label, cells,
                    EffectiveFaceMapBudgetMb(inputs.FaceMapBudgetMb)));
            }
            if (result.RoughFaceCount > 0)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Rough track: {0} faces; {1} moment rows; vis {2:F3} s; " +
                    "shadow {3:F3} s; reduce {4:F3} s",
                    result.RoughFaceCount, result.RoughMomentCount,
                    result.RoughVisSeconds, result.RoughShadowSeconds,
                    result.RoughReduceSeconds));
            }
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                (statsMask & StatMaxAngleError) != 0
                    ? "Solar disk radius: {0:G9} deg; max accepted angle: {1:G9} deg"
                    : "Solar disk radius: {0:G9} deg; max accepted angle: unavailable",
                result.SolarDiskDegrees, stats.MaxAngleError));
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                (statsMask & StatSequenceRejected) != 0
                    ? "Rejected by sequence: {0}; detectors skipped by max_distance_: {1}"
                    : "Rejected by sequence: unavailable on GPU fused; " +
                      "detectors skipped by max_distance_: {1}",
                stats.SequenceRejected, stats.DetectorsSkipped));
            if (result.AutoStreaming)
            {
                text.AppendLine("Candidate streaming (auto, detectors > 2000; " +
                                "candidates not retained).");
            }
            if (inputs.AutoSummary)
            {
                text.AppendLine("Auto city-scale streaming: summary_only_ was " +
                                "switched on for O(D) memory; Annual Basis, S1-S4 " +
                                "batteries (canonical S4 presets), S2 evidence, " +
                                "geometry metrics and stored face maps are available.");
            }
            if (inputs.AutoSummaryForced)
            {
                text.AppendLine("FLARE_FORCE_FULL_EVENTS=1: full event retention " +
                                "requested; memory is O(total events).");
            }
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "Time step: {0:G6} min; max bounces: {1}; catalog samples: {2}",
                result.TimeStepMinutes, inputs.MaxBounces, result.CatalogSamples));
            if (inputs.PeriodPreset == FlarePeriod.PresetCn2001SolarTerms)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "CN 2001 24-Solar-Term preset: 24 typical days; effective " +
                    "min altitude {0:G4} deg{1}.",
                    inputs.MinAltitude,
                    inputs.MinAltitudeAuto ? " (auto national 10 deg)" : string.Empty));
                if (result.Year != 2001)
                {
                    text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                        "Warning: the national reference year is 2001, but " +
                        "_location._year is {0}; declination follows the requested " +
                        "year. Set _year = 2001 for strict GB/T 18091 dates.", result.Year));
                }
                if (!inputs.MinAltitudeAuto && inputs.MinAltitude > 0.0
                    && inputs.MinAltitude < 10.0)
                {
                    text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                        "Warning: min_altitude_ {0:G4} deg is below the national " +
                        "10 deg minimum; the explicit value wins.", inputs.MinAltitude));
                }
            }
            if (result.Reaccepted)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Solar disk change: re-accepted retained candidates in {0:F3} s " +
                    "(no trace)", result.AcceptSeconds));
            }
            else
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Catalog + scene pack/commit {0:F3} s; solve {1:F3} s (prepare {2:F3}, " +
                    "cull {3:F3}, build {4:F3}, ingest {5:F3}, trace {6:F3}, " +
                    "readback {7:F3}, assemble {8:F3}, accept {9:F3}, " +
                    "upload {10:F3}, accel {11:F3}); first pass total {12:F3} s",
                    result.SceneSeconds, result.SolveSeconds, stats.PrepareSeconds,
                    stats.CullSeconds, result.TimingDetail.TargetBuildSeconds,
                    result.TimingDetail.IngestSeconds, stats.TracingSeconds,
                    stats.ReadbackSeconds, stats.AssembleSeconds,
                    result.TimingDetail.AcceptSeconds, stats.UploadSeconds,
                    stats.AccelerationSeconds,
                    result.SceneSeconds + result.SolveSeconds));
            }
            if (result.CullInfo.Active != 0)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Cull path: GPU fused ({0}); chain {1:F3} s, readback {2:F3} s, " +
                    "f64 verify {3:F3} s, worklist {4} items / {5} instants, " +
                    "gpu_traced {6}, dedup {8}, overflow retries {7}",
                    result.CullInfo.ReasonText(), result.CullInfo.ChainSeconds,
                    result.CullInfo.ReadbackSeconds, result.CullInfo.VerifySeconds,
                    result.CullInfo.WorklistItems, result.CullInfo.WorklistTimes,
                    result.CullInfo.TracedEvents, result.CullInfo.OverflowRetries,
                    result.CullInfo.Duplicates));
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "Cull detail: algorithm {0}; item attempts {1} / time attempts {2}; " +
                    "trace candidates {3}; ray queries {4}; C2 blocks tested {5}; " +
                    "GPU stages Stage1 {6:F3} s / prep {7:F3} s / Stage2 {8:F3} s",
                    result.CullInfoV2.C2Active != 0 ? "C2 plane-group" : "legacy triangle",
                    result.CullInfoV2.WorklistItemAttempts,
                    result.CullInfoV2.WorklistTimeAttempts,
                    result.CullInfoV2.TraceCandidates,
                    result.CullInfoV2.RayQueries,
                    result.CullInfoV2.C2BlocksTested,
                    result.CullInfoV2.Stage1GpuSeconds,
                    result.CullInfoV2.PrepGpuSeconds,
                    result.CullInfoV2.Stage2GpuSeconds));
                if (result.MixedCull)
                {
                    text.AppendLine("Cull mixed: requested by Solver Settings " +
                        "(explicit FLARE_GPU_CULL_ALGO still overrides)");
                }
            }
            else
            {
                string reason = result.CullInfo.ReasonText();
                text.AppendLine(string.IsNullOrEmpty(reason)
                    ? "Cull path: CPU skygrid (1.4.3)"
                    : "Cull path: CPU skygrid (" + reason + ")");
            }
            text.AppendLine(result.IsSummaryOnly
                ? string.Format(CultureInfo.InvariantCulture,
                    "Storage mode: Summary-only streaming (O(D) RAM){0}; " +
                    "streamed specular events: {1}",
                    result.CurvedFineFacet ? " + fine facets" : "",
                    stats.Accepted)
                : "Storage mode: Full EventStore" +
                  (result.CurvedFineFacet ? " + fine facets" : ""));
            if (result.PoolCaps.BudgetMb > 0)
            {
                text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                    "VRAM budget: {0} MB (wl={1}, out={2})",
                    result.PoolCaps.BudgetMb, result.PoolCaps.WorklistCap,
                    result.PoolCaps.OutCap));
            }
            text.AppendLine(result.DiskIntegration
                ? "Disk integration: on (solar-disk footprints; face maps are not " +
                  "point samples, slower solve)"
                : "Disk integration: off (one face per sampled mirror path)");
            text.AppendLine(result.SummaryFine
                ? "Fine facets: on (2*beta window, conserved c*Omega/Omega_sun fill; " +
                  "Summary+fine aggregate only)"
                : result.CurvedFineFacet
                    ? "Fine facets: on (2*beta window, conserved c*Omega/Omega_sun fill)"
                    : result.IsSummaryOnly
                        ? "Fine facets: off (summary streaming keeps the O(D) city budget)"
                        : "Fine facets: off (1.8.0 centroid-only acceptance)");
            if (result.SummaryFine)
            {
                text.AppendLine(
                    "Summary+fine: aggregate evidence only (no per-event paths/segments)");
            }
            text.AppendLine(string.Format(CultureInfo.InvariantCulture,
                "run_id {0} (C# content id)", result.RunId));
            return text.ToString().TrimEnd();
        }

        private void PublishResult(IGH_DataAccess DA, FlareResult result,
            string note = null)
        {
            DA.SetData(OutRunId, result.RunId);
            DA.SetData(OutDetectorCount, result.DetectorCount);
            DA.SetData(OutEventCount, (int)result.EventCount);
            var report = result.Report ?? string.Empty;
            report = (note != null ? note + "\n" : string.Empty) + report
                + "\n" + FlareResultStore.Describe();
            DA.SetData(OutReport, report);
        }

        private static void PublishEmpty(IGH_DataAccess DA, string report)
        {
            DA.SetData(OutRunId, string.Empty);
            DA.SetData(OutDetectorCount, 0);
            DA.SetData(OutEventCount, 0);
            DA.SetData(OutReport, report);
        }
    }

    /// <summary>Inputs plus their content fingerprint (the store key).</summary>
    internal sealed class SolverInputs
    {
        internal const string RuleVersion = "1.11.0-r3";
        internal List<Mesh> Meshes = new List<Mesh>();
        internal List<Mesh> Occluders = new List<Mesh>();
        internal int OccluderMaterialIndex = -1;
        internal List<Point3d> Points = new List<Point3d>();
        internal double[][] Axes = Array.Empty<double[]>();
        internal double[][] Eyes = Array.Empty<double[]>();
        internal double[][] ReceiverNormals = Array.Empty<double[]>();
        internal string[] TargetIds = Array.Empty<string>();
        internal byte[] TargetTypes = Array.Empty<byte>();
        internal List<MaterialDefinition> Materials = new List<MaterialDefinition>();
        internal int[][] FaceMaterials = Array.Empty<int[]>();
        internal double Tolerance;
        internal int Year = 2026;
        internal double Latitude = 32.0;
        internal double Longitude = 113.0;
        internal double Timezone = 8.0;
        internal List<int> Months = new List<int>();
        internal List<int> Days = new List<int>();
        internal List<int> Hours = new List<int>();
        /// <summary>1.7.1: 0 = custom months/days, 1 = CN 2001 24 solar terms.</summary>
        internal int PeriodPreset;
        /// <summary>1.7.1: the 10 deg national minimum was applied automatically.</summary>
        internal bool MinAltitudeAuto;
        internal double MinAltitude;
        internal double SolarDiskDegrees = 0.266;
        internal double TimeStepMinutes = 1.0;
        internal double MaxDistance;
        internal int MaxTargets;
        internal int Samples = 64;
        internal int Seed;
        internal int MaxBounces = 3;
        internal double MinThroughput = 0.001;
        internal int BatchRays = 500000;
        internal bool EnableGgx;
        /// <summary>1.6.0: GPU fused-cull VRAM budget in MB (0 = auto).</summary>
        internal int VramBudgetMb;
        /// <summary>1.6.0: O(D) streaming summary mode.</summary>
        internal bool SummaryOnly;
        /// <summary>1.8.0: the component switched summary_only_ on automatically.</summary>
        internal bool AutoSummary;
        /// <summary>1.8.0: FLARE_FORCE_FULL_EVENTS kept the full store.</summary>
        internal bool AutoSummaryForced;
        /// <summary>1.6.2: face-map memory budget in MB (0 = auto by RAM).</summary>
        internal int FaceMapBudgetMb;
        /// <summary>1.7.0: solar-disk footprint painting for the face maps.</summary>
        internal bool DiskIntegration;
        /// <summary>1.9.0: fine-facet solid-angle conservation (on by default).</summary>
        internal bool CurvedFineFacet = true;
        internal int AdaptiveRounds;
        /// <summary>1.12.4 supplement six: per-solve GPU mixed-cull request (1.12.5 default on).</summary>
        internal bool MixedCull = true;
        internal int RetainCandidates = 2;
        internal bool AutoStreaming;
        internal int ChunkDetectors = 128;

        /// <summary>
        /// Content key without the solar disk: changing the disk re-accepts the
        /// retained candidates instead of tracing again (Python's
        /// target_candidates cache has the same key).
        /// </summary>
        internal string BaseKey()
        {
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            void AddInt(int value)
            {
                Span<byte> bytes = stackalloc byte[4];
                BinaryPrimitives.WriteInt32LittleEndian(bytes, value);
                hash.AppendData(bytes);
            }
            void AddDouble(double value)
            {
                Span<byte> bytes = stackalloc byte[8];
                BinaryPrimitives.WriteDoubleLittleEndian(bytes, value);
                hash.AppendData(bytes);
            }
            void AddString(string value)
            {
                var encoded = Encoding.UTF8.GetBytes(value ?? string.Empty);
                AddInt(encoded.Length);
                hash.AppendData(encoded);
            }
            void AddMesh(Mesh mesh)
            {
                AddInt(mesh.Vertices.Count);
                var vertices = new float[mesh.Vertices.Count * 3];
                for (var index = 0; index < mesh.Vertices.Count; index++)
                {
                    var vertex = mesh.Vertices[index];
                    vertices[index * 3] = vertex.X;
                    vertices[index * 3 + 1] = vertex.Y;
                    vertices[index * 3 + 2] = vertex.Z;
                }
                hash.AppendData(MemoryMarshal.AsBytes(vertices.AsSpan()));
                AddInt(mesh.Faces.Count);
                var faces = new int[mesh.Faces.Count * 4];
                for (var index = 0; index < mesh.Faces.Count; index++)
                {
                    var face = mesh.Faces[index];
                    faces[index * 4] = face.A;
                    faces[index * 4 + 1] = face.B;
                    faces[index * 4 + 2] = face.C;
                    faces[index * 4 + 3] = face.IsQuad ? face.D : -1;
                }
                hash.AppendData(MemoryMarshal.AsBytes(faces.AsSpan()));
            }
            AddInt(Meshes.Count);
            foreach (var mesh in Meshes)
            {
                AddMesh(mesh);
            }
            AddInt(Occluders.Count);
            foreach (var mesh in Occluders)
            {
                AddMesh(mesh);
            }
            AddDouble(Tolerance);
            foreach (var material in Materials)
            {
                AddString(material.Tag);
                AddInt((int)material.Model);
                AddDouble(material.Value);
                AddDouble(material.RoughnessX);
                AddDouble(material.RoughnessY);
                AddDouble(material.AnisoAngleDeg);
                AddDouble(material.DiffuseRho);
            }
            foreach (var branch in FaceMaterials)
            {
                AddInt(branch.Length);
                foreach (var value in branch)
                {
                    AddInt(value);
                }
            }
            AddInt(Points.Count);
            for (var index = 0; index < Points.Count; index++)
            {
                AddDouble(Points[index].X);
                AddDouble(Points[index].Y);
                AddDouble(Points[index].Z);
                AddDouble(Axes[index][0]);
                AddDouble(Axes[index][1]);
                AddDouble(Axes[index][2]);
                AddDouble(Eyes[index][0]);
                AddDouble(Eyes[index][1]);
                AddDouble(Eyes[index][2]);
                var receiver = ReceiverNormals.Length == 0
                    ? Axes[index]
                    : ReceiverNormals[index];
                AddDouble(receiver[0]);
                AddDouble(receiver[1]);
                AddDouble(receiver[2]);
                AddString(TargetIds[index]);
                AddInt(TargetTypes[index]);
            }
            AddInt(Year);
            AddDouble(Latitude);
            AddDouble(Longitude);
            AddDouble(Timezone);
            AddInt(PeriodPreset);
            if (PeriodPreset == FlarePeriod.PresetCn2001SolarTerms)
            {
                // The 24 dates are a fixed table; hash their length so a table
                // change can never reuse an old run.
                AddInt(FlarePeriod.Cn2001SolarTermMonths.Length);
                foreach (var value in FlarePeriod.Cn2001SolarTermMonths) AddInt(value);
                foreach (var value in FlarePeriod.Cn2001SolarTermDays) AddInt(value);
            }
            else
            {
                foreach (var value in Months) AddInt(value);
                AddInt(-1);
                foreach (var value in Days) AddInt(value);
                AddInt(-1);
            }
            foreach (var value in Hours) AddInt(value);
            AddInt(-1);
            AddDouble(MinAltitude);
            AddDouble(TimeStepMinutes);
            AddDouble(MaxDistance);
            AddInt(Samples);
            AddInt(Seed);
            AddInt(MaxBounces);
            AddDouble(MinThroughput);
            AddInt(BatchRays);
            // 1.12.4: enable_ggx_ selects the rough tracing path and changes
            // the events/S4/face results, so it must be part of the content
            // fingerprint (previously toggling it reused the old run_id).
            AddInt(EnableGgx ? 1 : 0);
            // 1.6.0: the storage mode and the VRAM budget are part of the
            // content id, so a summary run never reuses a full-store result.
            AddInt(VramBudgetMb);
            AddInt(SummaryOnly ? 1 : 0);
            AddInt(FaceMapBudgetMb);
            // 1.7.0: disk integration changes the face map, so it is part of
            // the content id (a point-map run must never answer an integrated
            // query).
            AddInt(DiskIntegration ? 1 : 0);
            // 1.9.0: fine-facet conservation changes the accepted candidates and
            // their fill, so it cannot share a content id with a 1.8.0 run.
            AddInt(CurvedFineFacet ? 1 : 0);
            if (AdaptiveRounds > 0)
            {
                AddString("adaptive-v1");
                AddInt(AdaptiveRounds);
            }
            if (MixedCull)
            {
                AddString("mixed-cull-v1");
            }
            // Cache identity includes the effective diagnostics override,
            // retention capability and rule version, not only requested booleans.
            AddString(Environment.GetEnvironmentVariable("FLARE_FINE_FACET_MODE")
                ?? string.Empty);
            AddInt(RetainCandidates);
            AddString(RuleVersion);
            return Convert.ToHexString(hash.GetHashAndReset()).ToLowerInvariant();
        }

        internal string RunId(string baseKey)
        {
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            hash.AppendData(Encoding.ASCII.GetBytes(baseKey));
            hash.AppendData(Encoding.ASCII.GetBytes("|disk="));
            var disk = BitConverter.GetBytes(SolarDiskDegrees);
            if (!BitConverter.IsLittleEndian)
            {
                Array.Reverse(disk);
            }
            hash.AppendData(disk);
            var hex = Convert.ToHexString(hash.GetHashAndReset()).ToLowerInvariant();
            return "FLR-" + hex.Substring(0, 24);
        }
    }
}
