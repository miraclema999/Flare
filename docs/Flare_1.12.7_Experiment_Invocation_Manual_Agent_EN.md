# Flare 1.12.7 Experiment Invocation Manual (Agent Edition)

> Audience: agents or script authors running batch experiments / automated simulations.
> Goal: **pair inputs once, solve once, and read reproducible Flare 1.12.7 results.**
> Companion documents: `Flare_User_Guide_CN.md` / `Flare_User_Guide_EN.md`, `Flare_GroupMinutes_API_CN.md`, `Flare_1.12.7_Delivery_20261221.md`. After Yak installation, the package's `misc/manuals/` contains both language versions: `User_Guide_CN.md`, `User_Guide_EN.md`, `Agent_Manual_CN.md`, `Agent_Manual_EN.md`.

---

## 0. Environment Variables and Reproducible Launch Scripts

**These variables must be set before starting Rhino.** Flare's C# and native Rust code read them from the process environment. Changing the system environment or script variables after Rhino has started does not reliably affect the already-running Rhino process. They are not Grasshopper inputs and have no UI controls.

### 0.1 Manual launch (single experiment, recommended)

Close all Rhino instances, set the variables in PowerShell, then start Rhino:

```powershell
$env:FLARE_FORCE_FULL_EVENTS = "1"
$env:FLARE_GPU_CULL = "gpu"
$env:FLARE_AUTO_SUMMARY_THRESHOLD = "5000"
& "C:\Program Files\Rhino 8\System\Rhino.exe"
```

CMD:

```cmd
set FLARE_FORCE_FULL_EVENTS=1
set FLARE_GPU_CULL=gpu
"C:\Program Files\Rhino 8\System\Rhino.exe"
```

For a persistent per-user variable, use Windows "System Properties → Advanced → Environment Variables → User variables", or:

```powershell
setx FLARE_FORCE_FULL_EVENTS 1
```

Then **fully exit and restart Rhino**. To remove a variable, delete it in the environment-variable dialog or run:

```powershell
reg delete HKCU\Environment /v FLARE_FORCE_FULL_EVENTS /f
```

### 0.2 Reproducible agent launch wrapper (one wrapper per experiment)

The agent must set the environment variables in the parent process that launches Rhino. Example:

```powershell
# start_rhino_flare.ps1
param(
    [string]$Rhino = "C:\Program Files\Rhino 8\System\Rhino.exe",
    [string]$ForceFull = "0",
    [string]$GpuCull = "gpu",
    [string]$AutoSummaryThreshold = "5000"
)
$env:FLARE_FORCE_FULL_EVENTS = $ForceFull
$env:FLARE_GPU_CULL = $GpuCull
$env:FLARE_AUTO_SUMMARY_THRESHOLD = $AutoSummaryThreshold
& $Rhino
```

- For experiments requiring diagnostic sampling, set the diagnostic variables below in the same wrapper.
- The experiment metadata JSON must record the environment variables actually used (see §11.1).
- If Rhino is already running via Rhino MCP / RhinoAI or another resident process, restart it with the environment variables set; changing a downstream GH battery is not enough.

### 0.3 Variable quick reference

| Variable | Default | Effect | Read by |
|---|---|---|---|
| `FLARE_FORCE_FULL_EVENTS` | unset (auto Summary allowed) | `1/true/yes/on` prevents automatic switch to Summary at large scale; **does not override explicit `summary_only_=True`** | C# `ApplyAutoSummary` |
| `FLARE_AUTO_SUMMARY_THRESHOLD` | `5000` | Detector-count threshold for automatic Summary; switches when detectors > threshold and catalog sample upper bound > 10000 | C# `ApplyAutoSummary` |
| `FLARE_GPU_CULL` | auto (prefers GPU fused, including 1–63-detector diagnostic slices) | `cpu`/`gpu` (or `0`/`1`) forces the cull path; CPU skygrid is used only for explicit `cpu`, `max_bounces > 4`, or a GPU prepare failure | Rust `select_cull_backend` |
| `FLARE_GPU_CULL_MIN_DETECTORS` | `0` (no small-scene cutoff) | Set to `N` to restore the old automatic cutoff: active detectors `< N` fall back to CPU (e.g. `64`) | Rust `select_cull_backend` |
| `FLARE_C2_BOUNDS_MB` | auto: 10% of the effective GPU budget, clamped to `[32, 512] MB` | C2 direction-bound table cap in MB; explicit override clamped to `[1, min(1024, VRAM/4, effective budget/2)] MB` | Rust `compute_c2_bounds_cap_entries` |
| `FLARE_TRACE_SAMPLE` | unset | `=1` enables per-event diagnostic sampling (equivalent to modulus=1) | Rust `DiagnosticSink::from_env` |
| `FLARE_TRACE_SAMPLE_MODULUS` | `0` | Sample every N-th event (takes precedence over `FLARE_TRACE_SAMPLE`) | same |
| `FLARE_TRACE_SAMPLE_CAP` | `4096` | Maximum diagnostic samples, capped at `100000` | same |

Other common process environment variables (also required before Rhino launch): `FLARE_MAX_STORE_MB` (result-store memory budget), `FLARE_RETAIN_CANDIDATES`, `FLARE_CHUNK_DETECTORS`, `FLARE_NATIVE_BATCH_RAYS`, `FLARE_MAX_TARGETS`, `FLARE_FINE_FACET_MODE`, `FLARE_SOLVE_PROFILE`, `FLARE_SOLVE_PROFILE_PATH`, `FLARE_CHUNK_TIMING`, `FLARE_STAGE3_THREADS`, `FLARE_ACCEPT_THREADS`, `FLARE_FACE_MAP_LIMIT`, `FLARE_FFI_DLL`.

> For ordinary Full solves, prefer `summary_only_=False` with ≤5000 detectors or an estimated catalog size ≤10000. `FLARE_FORCE_FULL_EVENTS=1` is primarily for forcing a complete event store on large scenes, at a significant memory cost.

---

## 1. Current Version, Installation and Preflight

Current version **1.12.7**: core ABI **4**, rule version **`1.11.0-r3`**, 27 C# components (the 1.12.4 supplement added Flare Minute Standard, Minute Plot standard mode and a trailing target_segments_ input on four S batteries; 1.12.5 enables GPU mixed culling by default, with Settings `mixed_cull_` defaulting to True and also applying when no Settings battery is connected; 1.12.6 fixes a disk_integration_ huge-ellipse footprint grid-span overflow that stalled solves; 1.12.7 is a Yak packaging metadata and version-sync update with no functional change). The Results ribbon is split into three sections:

- **Compliance**: `Flare Annual Basis`, `Flare S1 Window`, `Flare S1/S2 Road`, `Flare S2 Window`, `Flare S2 Evidence`, `Flare S3 Window`, `Flare S3 Road`, `Flare S4 Window`, `Flare S4 Road`;
- **Time / detector queries**: `Flare HOY Glare`, `Flare Minute Series`, `Flare Minute Standard`, `Flare Nearest Detector`;
- **Surface maps**: `Flare Annual Face Glare Map`, `Flare Face Luminance Map`, `Flare Heatmap`.

### 1.1 Installation locations

```text
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\FlareSolver.gha
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\flare_ffi.dll
%APPDATA%\McNeel\Rhinoceros\packages\9.0\Flare\1.12.7\...
```

Rhino 8 and Rhino 9 install their own packages. Manuals are installed under `misc\manuals\` in the same package folder (Chinese and English user guides and Agent manuals).

### 1.2 Preflight checklist

| Check | Expected |
|---|---|
| `Flare Solver Settings` input count | **13** |
| `Flare Annual Basis` inputs / outputs | **1 / 9** |
| S battery shapes | S1 Window 3/13, S1/S2 Road 3/12, S2 Window 3/16, S2 Evidence 1/22, S3 Window 3/13, S3 Road 1/9, S4 Window 8/14, S4 Road 8/14 |
| Total C# components | **27** |
| Solver inputs / outputs | **16 / 4** |
| Solver `report` first line | contains `Flare Reverse Glare Solver 1.12.7 / flare-ffi 1.12.7` |
| `AnnualResult` / assessment rule version | `1.11.0-r3` |
| Native version string | includes `annual-assessment, adaptive-sampling, catalog-coverage` |
| Result store | at most 8 runs in the process; call `FlareResultStore.Release(runId)` when done |

---

## 2. Three Invocation Modes

### 2.1 Mode A: GH components (human / canvas agent)

1. Place `Flare Location`, `Flare Solver Settings` (optional) and `Flare Reverse Glare Solver`; connect `Flare Analysis Period` if needed.
2. Set geometry, detectors, view directions, materials, target types and target IDs.
3. Set `_run=True` and wait for `report` to show the version string.
4. Connect `run_id` to `Flare Annual Basis` to define the shared row order; then connect the required S batteries.
5. Read `status` (0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN) and `pass` from each S battery. S4 does not output pass/status. `include_segments_` defaults to False and only controls segment-table outputs; all listed segments are QUALIFIED continuous segments (not failure-only; battery tooltips detail each rule) and it does not change verdicts or continuous durations. `target_segments_` defaults False; with both True, `segment_*` becomes a tree with one branch per Annual Basis target row (branch i = target_ids[i], sorted unique IDs; shared target_id merges detectors; use detector_target_ids to map a detector). The `Flare Examples` right-click **Examples** menu provides eight current templates (01 Window Compliance, 02 Driver Glare, 03 Single Instant, 04 Face Maps, 05 Sky Disc Dome, 06 City Summary (London 4B, 57,046 receptors), Template_SolverAll, TemplateOPPO (self-contained OPPO case, 1,520 points, S2 Window status mapped to Surface Sampler/Heatmap through Annual Basis detector_target_ids)). 01/02 default to Full (`summary_only_=False`); 01 and Template_SolverAll include the Point -> Nearest Detector -> Minute Standard -> Minute Plot S1-S4 Window compliance chain; 02/05/06 keep glass and occluders visible; 04 has `disk_integration_=True`; Template_SolverAll leaves Period unconnected (full year); HOY queries snap any HOY to the nearest 1-minute catalog sample within half a time step.

### 2.2 Mode B: GH C# Script + `FlareReaders` (recommended for batch agents)

`FlareReaders` is an **in-process API**; it can only read a live `run_id` in the current Rhino process's `FlareResultStore`. The public API has two layers:

- **GH-aligned layer (recommended)**: `ReadAnnualBasis`, `ReadS1Window`, `ReadS1S2Road`, `ReadS2Window`, `ReadS2Evidence`, `ReadS3Window`, `ReadS3Road`, `ReadS4Window`, `ReadS4Road`. Field names/types, domain semantics, unified status codes and formatted times match the GH battery outputs.
- **Detailed layer (original low-level data)**: `ReadAnnualDetails`, `ReadS4Details`, `ReadGeometryDetails`, returning finer raw columns/accounting/diagnostics than the GH outputs.

Reference the installed `FlareSolver.gha` in scripts; the namespace is `FlareSolver`.

### 2.3 Mode C: group-minute v2 + Python (offline tables)

`FlareReaders.ExportGroupMinutesV2(runId, groupMapCsv, groupInfoCsv, options, outputPath)` writes the sparse table;
`FlareReaders.ExportCalendarDaylightMask(runId, path, timeBasis)` writes the calendar mask;
materialize offline with `python -m flare_export materialize` (requires `numpy/pandas/pyarrow`). See `docs/Flare_GroupMinutes_API_CN.md`. `summary_only_` does not keep per-event rows and cannot export.

---

## 3. The 8 Steps of a Standard Experiment

1. Set the experiment's environment variables before starting Rhino (see §0) and record them in metadata.
2. `FlareResultStore.ReleaseAll()` (only when starting a new batch).
3. Construct the scene, solar catalog, 13 Settings and target types/IDs explicitly.
4. Run `Flare Reverse Glare Solver`; check `report` for version, `Storage mode` and `Cull path`.
5. Read `ReadAnnualBasis` and the required S1–S4 methods (or GH S batteries).
6. Read `ReadS2Evidence` (or `Flare S2 Evidence`) when worst-event S2 evidence is needed.
7. For offline tables, run `ExportGroupMinutesV2` + `ExportCalendarDaylightMask`; for diagnostics, read `ReadSolveDiagnostics` / `ReadAdaptiveSampling`.
8. Record `run_id`, configuration, `report`, coverage and environment variables; call `FlareResultStore.Release(runId)` when no longer needed.

---

## 4. Solver: 16 Inputs (fixed order)

| # | Input | Default | Description |
|---|---|---|---|
| 1 | `_meshes` | — | Reflective surface meshes; quads split along the shorter diagonal |
| 2 | `_occluders` | empty | Optional opaque occluders (Mesh/Brep/Surface/Extrusion); they never emit glare |
| 3 | `_materials` | `fresnel_single\|1.52` | Material library, `model\|value` or `tag\|model\|value` |
| 4 | `_face_materials` | all 0 | Face-to-material index: single value / per mesh / per face / DataTree |
| 5 | `_points` | — | Detector positions (required) |
| 6 | `_eye_directions` | — | View direction (shared or per point) |
| 7 | `_directions` | +Z | Sampling hemisphere axis; also projection fallback axis when receiver normals are empty |
| 8 | `_target_ids` | `detector_<i>` | Target IDs; identical IDs merge into targets in Full; Summary requires unique IDs |
| 9 | `_target_types` | window | `window` or `driver` |
| 10 | `_location` | — | Flare Location (year/lat/lon/tz) |
| 11 | `period_` | full year | Flare Analysis Period (optional) |
| 12 | `max_distance_` | 0 | Maximum detector-to-face distance; 0 = unlimited |
| 13 | `settings_` | defaults | Flare Solver Settings (optional) |
| 14 | `enable_ggx_` | False | Enable GGX rough paths; rough results enter S4 and face maps only |
| 15 | `_run` | False | Solve only when True |
| 16 | `receiver_normals_` | empty = `_directions` / axis fallback | Per-detector receiving-surface normal for S4 projected irradiance |

Outputs: `run_id`, `detector_count`, `event_count`, `report`.

**Key conventions**:

- Detectors sharing a `_target_id` merge into one sensitive target in `Flare Annual Basis` / S batteries; mixing window/driver for the same ID is an error.
- Summary mode requires a unique target ID per detector; use Full when sharing targets.
- Rough GGX is only added to `Flare S4 Window` / `Flare S4 Road` and surface maps; Annual Basis, S1–S3 and HOY count specular paths only.
- `_materials` supports `constant|r`, `fresnel_single|n`, `fresnel_plate|n`, `fresnel_schlick|F0`, `ggx|F0|alpha[|rho_d]`, `ggx_aniso|F0|ax|ay|angle_deg[|rho_d]`.

---

## 5. Settings: 13 Inputs and Key Defaults

| # | Input | Default | Description |
|---|---|---|---|
| 1 | `max_bounces_` | 3 | Maximum specular bounces, ≥0 |
| 2 | `samples_` | 64 | Coarse topology samples per detector, >0 |
| 3 | `min_throughput_` | 0.001 | Cumulative throughput cutoff, must be >0 (occlusion depends on it) |
| 4 | `solar_disk_degrees_` | 0.266 | Solar disk angular radius, `0 < value ≤ 1` |
| 5 | `min_altitude_` | 0 | Minimum solar altitude, `[0, 90)`; CN/Shanghai compliance typically sets 10 explicitly |
| 6 | `time_step_minutes_` | 1 | Continuous-analysis step, `0 < value ≤ 1` |
| 7 | `vram_budget_mb_` | 0 | GPU fused-cull VRAM budget; 0 = automatic |
| 8 | `summary_only_` | False | O(D) city-scale streaming summary; may auto-switch even when False if scale conditions trigger |
| 9 | `face_map_budget_mb_` | 0 | Per-face severity map memory budget; 0 = automatic from physical RAM |
| 10 | `disk_integration_` | False | Paint solar-disk footprints / per-vertex sun spots on face maps |
| 11 | `curved_fine_facet_` | True | Curved fine-facet solid-angle conservation (Auto 1.0 Ω_sun); can run with Summary |
| 12 | `adaptive_rounds_` | 0 | Bounded directional-space adaptive rounds, 0–4; exhausted budget marks coverage incomplete |
| 13 | `mixed_cull_` | True | GPU mixed culling (1.12.4 supplement six; default on since 1.12.5); also True when Settings is unconnected; set False for the old path; `FLARE_GPU_CULL_ALGO` still overrides (legacy/c2 off, mixed on) |

### 5.1 Items experiments must set explicitly

| Item | Default | Recommendation |
|---|---|---|
| `min_altitude_` | 0 | Set per rule explicitly (CN/Shanghai usually 10; the 24-solar-term preset automatically applies 10) |
| `summary_only_` | False | Set 0/1 explicitly and record the report's `Storage mode`; for large scenes needing Full, set `FLARE_FORCE_FULL_EVENTS=1` before Rhino launch |
| `enable_ggx_` | False | Must be True when using GGX materials |
| `adaptive_rounds_` | 0 | Set 1–4 only when supplemental sampling is needed |
| `mixed_cull_` | True | Default on since 1.12.5 (also without Settings); set False or launch with `FLARE_GPU_CULL_ALGO=legacy|c2` for regression work |
| `target_ids` | `detector_<i>` | Use the same ID explicitly for shared receptors; Summary requires unique IDs |
| `target_types` | all window | Driver experiments must set this explicitly |
| `receiver_normals_` | axis fallback | Set explicitly for projected S4 experiments |
| `materials` / `_face_materials` | single default material | Set explicitly per experiment |
| `max_distance_` | 0 | Set explicitly per experiment |
| `FLARE_GPU_CULL` / `FLARE_AUTO_SUMMARY_THRESHOLD` / `FLARE_FORCE_FULL_EVENTS` | see §0 | Set before Rhino launch and record |

---

## 6. Choosing a Rule Standard

GH uses separate S batteries to choose the rule; the public API's `standardCode` (0–3) is a **read-time** parameter, so one solve can be read with each standard. `0` is the legacy convention, used only for reproducing old studies; new experiments should use 1/2/3 explicitly.

| Code / GH battery | Rule | Applicability |
|---|---|---|
| 0 (public API legacy) | legacy (1.7.0 convention) | Historical reproduction only |
| 1 / `Flare S1 Window` + `Flare S1/S2 Road` | CN_National (GB 55016 / GB/T 18091) | National window glare 0–45° + continuous >30 min; driver prohibition |
| 2 / `Flare S2 Window` + `Flare S2 Evidence` | CN_Shanghai_2024 | Shanghai sensitive-building S2 (time OR luminance) |
| 3 / `Flare S3 Window` + `Flare S3 Road` + `Flare S4 Window` / `S4 Road` | DE_LAI / FBA / CIE 146 | German LAI fixed receptors, road FBA, international disability glare |

---

## 7. Material Strings

| Syntax | Meaning |
|---|---|
| `constant\|0.5` | Constant-reflectance mirror |
| `fresnel_single\|1.52` | Single air-glass interface, ~4.3% at normal incidence |
| `fresnel_plate\|1.52` | Two-sided glass plate, ~8.2% at normal incidence |
| `fresnel_schlick\|0.12` | Coated low-e glass: normal F0=0.12 with grazing rise |
| `ggx\|0.6\|0.2` | GGX, F0=0.6, alpha=0.2 |
| `ggx\|0.6\|0.2\|0.05` | GGX + diffuse rho_d=0.05 |
| `ggx_aniso\|0.6\|0.3\|0.1\|45` | Anisotropic GGX (ax/ay/angle) |

`tag|model|value` changes `run_id`; use consistent tags in experiments for readable logs.

---

## 8. Output Conventions and Public API

All Annual/S1–S4 outputs keep the complete row order of `Flare Annual Basis.target_ids`; out-of-domain rows are retained and marked N/A (S4 out-of-domain values are NaN and `projection_status=-1`). Unified status codes (S1–S3):

| Value | Meaning |
|---|---|
| 0 | PASS |
| 1 | FAIL |
| 2 | NOT_APPLICABLE (target/detector outside this battery's domain) |
| 3 | UNKNOWN/INCOMPLETE (incomplete coverage or unavailable verdict) |

`pass` is True only when `status == 0`. S4 does not output status/pass.

### 8.1 GH outputs

- **`Flare Annual Basis`**: `target_ids`, `target_types`, `points`, `total_minutes`, `slight_minutes`, `strong_minutes`, `max_B`, `detector_target_ids`, `report`. Full sorts by unique target id; Summary keeps detector order (unique targets required).
- **`Flare S1 Window`**: `status`, `pass`, `target_ids`, `over30_counts`, `max_continuous_minutes`, `segment_targets`, `segment_types`, `segment_starts`, `segment_ends`, `segment_minutes`, `segment_start_true_solar`, `segment_end_true_solar`, `report`.
- **`Flare S1/S2 Road`**: `status`, `pass`, `target_ids`, `driver_prohibited`, the same 7 `segment_*` columns, `report`.
- **`Flare S2 Window`**: `status`, `pass`, `target_ids`, `time_fail`, `luminance_fail`, `time_max_cont_min`, `peak_B_applicable`, `peak_B_violation`, the same 7 `segment_*` columns, `report`.
- **`Flare S2 Evidence`**: `target_ids`, `evidence_status`, `peak_B_0_15`, `peak_B_15_30`, `worst_B`, `worst_limit`, `worst_excess_ratio`, `worst_elevation_deg`, `worst_tier`, `worst_detector`, `worst_sequence`, `worst_time_index`, `worst_time_LST`, `worst_time_AT`, `worst_first_face`, `worst_source_mesh`, `worst_source_mesh_face`, `worst_segment_start_LST`, `worst_segment_end_LST`, `worst_segment_start_AT`, `worst_segment_end_AT`, `report`.
- **`Flare S3 Window`**: `status`, `pass`, `target_ids`, `max_daily_minutes`, `annual_hours`, 7 `segment_*` columns, `report`.
- **`Flare S3 Road`**: `status`, `pass`, `points`, `max_lspec_cdm2`, `s3_road_fail`, `noexempt_max_daily_minutes`, `noexempt_annual_hours`, `noexempt_pass`, `report`.
- **`Flare S4 Window` / `Flare S4 Road`**: `max_Lv`, `max_TI`, `peak_irradiance`, `exceeded_minutes`, `exceeded_pct`, `points`, `exempted_minutes`, `max_daily_exceeded_minutes`, `raw_exceeded_minutes`, `max_daily_raw_exceeded_minutes`, `max_daily_exempted_minutes`, `peak_projected_irradiance`, `projection_status`, `report`.

`include_segments_` only controls whether the segment table is published; all listed segments are QUALIFIED continuous segments (not only failures) and it does not change `status`/`pass` or continuous durations. Summary does not keep segments. `target_segments_=True` publishes one tree branch per Annual Basis target row (branch i = target_ids[i], sorted unique IDs; shared target_id merges; use detector_target_ids for detector mapping; 04 branch order is not detector index).

- **`Flare Minute Standard`** (10/7, read-time): inputs `_run_id`, `detector_`, `standard_` (1=S1, 2=S2, 3=S3, 4=S4 Window; a horizontal rule separates `standard_` from `age_` in the component UI) plus S4 parameters `age_`/`lv_threshold_`/`adaptation_mode_`/`adaptation_Lb_`/`exempt_direct_sun_`/`pigmentation_`/`model_`; outputs `series` (Goo), `times`, `indices`, `codes`, `values` (S4 Lv), `flags`, `report`. Read-only: no Solver speed/result change.
- **`Flare Minute Plot`** (9/6): new `_standard_series_` input; connect `Flare Minute Standard.series` to render S1-S4 Window compliance codes (S1 1/2; S2 1/2/3/4; S3 1/2; S4 1 below / 2 exceeded / 3 exempted) with fixed legend/title/report; legacy B/theta/severity/count mode unchanged.

### 8.2 Public API: GH-aligned layer

Ensure `run_id` is still live in the result store. These methods return strongly typed objects aligned with GH outputs (all include `Report`; arrays follow GH row lengths):

| Method | Return type | Corresponding GH battery |
|---|---|---|
| `FlareReaders.ReadAnnualBasis(runId)` | `AnnualBasisResult` | `Flare Annual Basis` |
| `FlareReaders.ReadS1Window(runId, includeSegments = false)` | `S1WindowResult` | `Flare S1 Window` |
| `FlareReaders.ReadS1S2Road(runId, includeSegments = false)` | `S1S2RoadResult` | `Flare S1/S2 Road` |
| `FlareReaders.ReadS2Window(runId, includeSegments = false)` | `S2WindowResult` | `Flare S2 Window` |
| `FlareReaders.ReadS2Evidence(runId)` | `S2EvidenceResult` | `Flare S2 Evidence` |
| `FlareReaders.ReadS3Window(runId, includeSegments = false)` | `S3WindowResult` | `Flare S3 Window` |
| `FlareReaders.ReadS3Road(runId)` | `S3RoadResult` | `Flare S3 Road` |
| `FlareReaders.ReadS4Window(runId, age=60, lvThreshold=500, adaptationMode=0, adaptationLb=0, exemptDirectSun=false, pigmentation=0.5, model=0)` | `S4Result` | `Flare S4 Window` |
| `FlareReaders.ReadS4Road(runId, age=40, lvThreshold=500, adaptationMode=1, adaptationLb=0, exemptDirectSun=true, pigmentation=0.5, model=0)` | `S4Result` | `Flare S4 Road` |

The GH-aligned layer always uses the formal stride=1 convention (same as GH batteries); for strided exploratory reads use the detailed layer.

### 8.3 Public API: detailed layer (new names for original low-level data)

| Method | Return type | Purpose |
|---|---|---|
| `FlareReaders.ReadAnnualDetails(runId, standardCode, timeStride = 1, includeSegments = false)` | `AnnualDetailResult` | Raw Annual columns + S2 channels/evidence (available for all standards) + assessment state/accounting + raw segment indices + `TargetIds`/`DetectorTargetIds`/`Points`; stride>1 Full only (exploratory), Summary throws `NotSupportedException` |
| `FlareReaders.ReadS4Details(runId, model, age, pigmentation, lvThreshold, adaptationLb = 5.0, exemptDirectSun = false, timeStride = 1)` | `S4DetailResult` | Raw S4 rows for all detectors (no domain filtering) + `TargetIds`/`TargetTypes`/`Points` |
| `FlareReaders.ReadGeometryDetails(runId, timeStride = 1)` | `GeometryDetailRow[]` | Full 16-column geometry aggregate (detailed data formerly named `ReadDetectorGeometryMetrics`) |

The old names `ReadAnnualWithStandardStrided`, `ReadAnnualWithStandardExploratoryStrided`, `ReadDisabilityStrided`, `ReadDetectorGeometryMetrics` and their return types remain `[Obsolete]` compatibility aliases; use the new names above for new experiments.

### 8.4 How to interpret verdicts

In GH, inspect each S battery's `status` / `pass`; the public API's `ReadS1Window` / `ReadS2Window` / `ReadS3Window` return the same `Status`/`Pass`. The detailed `AnnualDetailResult` keeps native `EvaluationVerdict`/`CoverageStatus`/`Applicability`; if deriving a verdict yourself, follow:

```csharp
bool applicable = detail.Applicability[g] == 1;
bool complete = detail.CoverageStatus[g] == 0;
bool failed = detail.EvaluationVerdict[g] == 1;
bool passed = detail.EvaluationVerdict[g] == 0 && complete && applicable;
```

`failed` still holds when coverage is incomplete; `!failed && !passed` must be reported as Unknown/incomplete, never as compliant or zero risk. S3 Window FAIL/UNKNOWN is derived from `max_daily_minutes > 30` or `annual_hours > 30` plus coverage (see `ReadS3Window`).

### 8.5 S2 channels and evidence

- GH: the six S2 channels/durations and verdict are in `Flare S2 Window`; worst events/peaks/face ids/times/segments are in `Flare S2 Evidence`.
- Public API: `ReadS2Window` returns channels and unified verdict; `ReadS2Evidence` returns all evidence fields (including LST/AT strings and source mesh/face).
- The detailed `ReadAnnualDetails` returns complete native S2 channels and S2 evidence fields under all `standardCode` values (auxiliary standard-2 assessment results), with no mixed empty-channel / non-empty-evidence state.
- The worst event is chosen by maximum **B/limit ratio**; 0–15° limit is 2000, 15–30° limit is 4000; when there is no violation, relevant fields are NaN/empty/-1 sentinels.

### 8.6 S4 parameters and thresholds

`model=0` is CIE 146:2002; `model=1` is Holladay/Hassall. `adaptation_mode`: 0 = urban daytime Lb 1000, 1 = road Lb 5, 2 = dusk/overcast Lb 10; `adaptation_Lb>0` overrides the preset. `exempt_direct_sun` requires a retained packed scene (Full or a precomputed Summary preset); Summary supports only the seven canonical presets.

---

## 9. Diagnostics, Adaptive Sampling and Geometry Details

### 9.1 Diagnostics

Diagnostics are off by default. **Set environment variables before starting Rhino** (see §0):

```text
FLARE_TRACE_SAMPLE=1
# or
FLARE_TRACE_SAMPLE_MODULUS=100
FLARE_TRACE_SAMPLE_CAP=20000
```

After solving:

```csharp
var diag = FlareReaders.ReadSolveDiagnostics(runId);
var export = FlareReaders.ExportDiagnosticSamples(runId, @"D:\exp\trace.jsonl");
```

`SampleCount=0` means diagnostics were not enabled at solve time. `ReadAdaptiveSampling(runId)` returns `Enabled/Stable/Incomplete/RoundCount/BaselineRays/SupplementalRays/TotalRays`; when `Incomplete=true`, Annual `coverage_status=1`.

### 9.2 Geometry details

`FlareReaders.ReadGeometryDetails(runId, timeStride: 1)` returns per-detector 16-column geometry aggregates (event counts, two-bounce/negative-elevation counts, first-hit distance, fill, Ω ratio, view/elevation/sun angle, maximum panel count, S3 `L_spec`/no-exemption durations and flags); `ReadS3Road` packages the subset aligned with GH `Flare S3 Road` into status/outputs.

---

## 10. Exporting group-minute v2 (cross-process experiments)

### 10.1 C# export

```csharp
var options = new GroupMinuteOptions
{
    TimeBasis = 2,                 // 2 = local standard; 1 = AT; 0 = native (normalized to 2)
    DomainMask = -1,               // all domains
    IncludeInactive = false,
    StartDayIndex = -1,
    EndDayIndex = -1,
    MinAltitudeDegrees = 10.0,
    ApplyDirectSunExemption = true,
    ScenarioId = "EXP-001",
    Prototype = "P1",
    Material = "lowe_16",
    Latitude = 31.23,
    RhoNormal = 0.16,
    CompressSparse = true,
};
var export = FlareReaders.ExportGroupMinutesV2(
    runId, groupMapCsv, groupInfoCsv, options, outputPath);
var mask = FlareReaders.ExportCalendarDaylightMask(
    runId, maskPath, options.TimeBasis);
```

A `summary_only_` run cannot export group-minutes; use Full when per-event rows are needed. Outputs: `Path`, `CoveragePath`, `RunManifestPath`, `GroupsPath`, `RuleVersion`; with `CompressSparse=true`, passing `.csv` actually writes `.csv.gz`.

### 10.2 Python materialization

```bash
python -m flare_export materialize \
  --sparse  D:/exp/run/group_minutes.csv.gz \
  --calendar-mask D:/exp/run/mask.csv \
  --out D:/exp/run/month_hour.csv \
  --mode month_hour
```

The CLI automatically finds `<sparse>.coverage.csv` and `<sparse>.run.json`; SHA-256 mismatches fail. `--mode dense`/`month_hour` require `--calendar-mask`; `--mode sparse` does not.

### 10.3 Coverage status

| `coverage_status` | Meaning | Handling |
|---|---|---|
| 0 | Fully computed | Usable |
| 1 | Missing/incomplete | NaN; never treat as 0 |
| 2 | Not applicable (e.g., daytime outside analysis window) | Excluded from statistics |
| 3 | Unsupported (e.g., rough-only events) | Specular metrics NaN; `covered_minutes` retained |

`rough_coverage=2` means only rough contributions exist and per-event specular export is unsupported; it does not mean no glare.

---

## 11. Batch Experiment Protocol and Record Fields

1. Set environment variables before starting Rhino and record them (§0).
2. Call `FlareResultStore.ReleaseAll()` only when starting a new batch.
3. Build/reuse the scene and catalog; set all 13 Settings and target IDs/types explicitly.
4. Set Solver `_run=True`; check `report` version, `Storage mode`, `Cull path` and coverage.
5. Read `ReadAnnualBasis`, required S1/S2/S3/S4 aligned methods, `ReadS2Evidence`, and detailed methods only when raw fields are needed.
6. Export group-minute v2 / calendar mask if needed.
7. Save `run_id`, config JSON, `report`, coverage, S2 evidence and environment variables.
8. `FlareResultStore.Release(runId)`.

### 11.1 Suggested metadata fields

```json
{
  "flare_version": "1.12.7",
  "rule_version": "1.11.0-r3",
  "dll_sha256": "...",
  "run_id": "FLR-...",
  "scene_id": "case_A",
  "catalog_sha256": "...",
  "settings": {
    "max_bounces": 3,
    "samples": 64,
    "min_throughput": 0.001,
    "solar_disk_degrees": 0.266,
    "min_altitude": 10.0,
    "time_step_minutes": 1.0,
    "summary_only": 0,
    "fine_facet": 1,
    "adaptive_rounds": 0,
    "mixed_cull": 1
  },
  "env": {
    "FLARE_GPU_CULL": "gpu",
    "FLARE_AUTO_SUMMARY_THRESHOLD": "5000",
    "FLARE_FORCE_FULL_EVENTS": "0"
  },
  "actual": {
    "storage_mode": "Full EventStore",
    "cull_path": "GPU fused",
    "detector_count": 5000,
    "event_count": 24268
  },
  "coverage": [0, 0, 1]
}
```

---

## 12. Minimal C# Reading Example

```csharp
using System;
using FlareSolver;

var runId = runIdInput; // from the Solver's run_id output

// GH-aligned layer (formal stride=1; same convention as GH batteries)
var basis = FlareReaders.ReadAnnualBasis(runId);
var s1 = FlareReaders.ReadS1Window(runId, includeSegments: true);
var road = FlareReaders.ReadS1S2Road(runId, includeSegments: true);
var s2 = FlareReaders.ReadS2Window(runId, includeSegments: true);
var s2ev = FlareReaders.ReadS2Evidence(runId);
var s3 = FlareReaders.ReadS3Window(runId, includeSegments: true);
var s3road = FlareReaders.ReadS3Road(runId);
var s4w = FlareReaders.ReadS4Window(runId);
var s4r = FlareReaders.ReadS4Road(runId);

for (int g = 0; g < s2.Status.Length; g++)
{
    // 0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN
    if (s2.Status[g] == 0 && s2.Pass[g]) { /* compliant */ }
}

// Detailed layer (raw fields; stride=1 formal; stride>1 Full only)
var detail = FlareReaders.ReadAnnualDetails(
    runId, standardCode: 2, timeStride: 1, includeSegments: true);
var s4detail = FlareReaders.ReadS4Details(
    runId, model: 0, age: 60.0, pigmentation: 0.5,
    lvThreshold: 500.0, adaptationLb: 1000.0,
    exemptDirectSun: false, timeStride: 1);
var geom = FlareReaders.ReadGeometryDetails(runId, timeStride: 1);

if (detail.RuleVersion != "1.11.0-r3")
    throw new Exception("wrong rule version: " + detail.RuleVersion);

// Release after reading
FlareResultStore.Release(runId);
```

---

## 13. Full vs Summary, GPU/CPU and Scale

- `summary_only_=False`: complete EventStore; supports HOY/Minute/Face/Path and all detailed-layer reads.
- `summary_only_=True`: O(D) aggregates only; Annual Basis, S1–S4 batteries, S2 channels/evidence (unique target id required), S3 geometry diagnostics, S4 canonical presets and within-budget face maps work; HOY, Minute Series, Face Luminance and group-minute export do not; Summary is stride=1 only.
- Automatic switch condition: detectors > 5000 and catalog sample upper-bound estimate > 10000; setting `FLARE_FORCE_FULL_EVENTS=1` before launch prevents the automatic switch (at high memory cost).
- Default cull: auto prefers the GPU fused path, **including 1–63-active-detector diagnostic/slice runs**; CPU skygrid is used only with `FLARE_GPU_CULL=cpu`, `max_bounces > 4`, or a GPU static prepare failure. Set `FLARE_GPU_CULL_MIN_DETECTORS=64` to restore the old `<N` CPU cutoff.
- C2 direction-bound memory is adaptive: default 10% of the effective GPU budget (clamped to 32–512 MB), overridable with `FLARE_C2_BOUNDS_MB`; only the actual `bounds_entries` are allocated.
- Performance reference (5000 points × 5 suns, synthetic mirror scene with 8192 triangles): CPU ~2.9 s, GPU fused ~6.8 s, Summary ~4.7 s (depends on scene and driver).

---

## 14. Common Errors

| Error | Consequence | Correct approach |
|---|---|---|
| Setting `FLARE_*` after Rhino has started | No effect on the current Rhino | Close Rhino and set variables before launch, or use the §0 wrapper |
| Passing `timeStride>1` to `ReadAnnualWithStandardStrided` | Throws `ArgumentException` | Use `ReadAnnualDetails(..., timeStride)` (Full only; Summary throws `NotSupportedException`) |
| Using `standardCode=0` for a new experiment | Reads legacy verdicts | Use 1/2/3 explicitly, or use GH S batteries |
| Leaving `target_ids` empty but expecting one receptor | Each detector is an independent target | Set the same ID explicitly (Summary requires unique IDs) |
| Sharing `target_id` across detectors with Summary | S2/Annual report unsupported | Use Full or unique IDs |
| Writing "pass" when `coverage_status=1` | Wrong conclusion | Report Unknown/incomplete |
| Treating `total_minutes` as "safe minutes" | Semantic error | It is the union of slight+strong minutes |
| Treating `max_B` as the violation peak | May count non-violating events | Use `S2PeakBViolation`/`S2WorstB` (GH: `peak_B_violation`/`s2_worst_*`) |
| Using `peak_B_applicable` instead of worst event | No face/time/tier details | Use `ReadS2Evidence` / `Flare S2 Evidence` |
| Exporting group-minute from Summary | No per-event rows; error | Use Full |
| Reusing old results after changing solar radius | Fill/projection mismatch | Re-solve; GH creates a fresh run automatically |
| Old canvas component pins behave oddly | Old instances do not upgrade automatically | Delete and re-place components after upgrading |

---

## 15. Pre-Experiment Checklist

- [ ] Required `FLARE_*` environment variables were set and recorded before Rhino launch (see §0).
- [ ] Solver `report` contains `Flare Reverse Glare Solver 1.12.7` and `flare-ffi 1.12.7`.
- [ ] All 13 Settings, target IDs/types, materials and receiver normals were explicitly recorded.
- [ ] `Storage mode` (Full/Summary) and `Cull path` were recorded rather than assumed from inputs.
- [ ] S battery / public API matches the standard (1/2/3); `include_segments_` set as needed.
- [ ] `coverage_status` / Incomplete state was checked; no incomplete case was reported as PASS.
- [ ] S2 evidence read via `ReadS2Evidence` or `Flare S2 Evidence` where needed.
- [ ] group-minute v2 export includes matching mask/coverage sidecars and passes SHA-256 verification.
- [ ] Unused `run_id` was released with `FlareResultStore.Release(runId)`.

---

## 16. One-Line Flow

**Set environment variables and start Rhino → explicit 13 Settings + targets → solve and check report → read with GH S batteries or `ReadAnnualBasis`/`ReadS1Window`…`ReadS4Road` → read `ReadS2Evidence`/detailed layer/export group-minute v2 if needed → save and release.**
