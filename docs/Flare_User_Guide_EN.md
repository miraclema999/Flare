# Flare 1.12.7 User Guide (English)

**Applies to: Flare 1.12.7 (ABI 4, Rhino 8.20+ / Rhino 9.1+, Windows x64; Rhino 8 has 8.20 and 8.38 builds)**

Flare is a **reflected-glare analysis plugin for building facades**. It uses GPU reverse ray tracing to find specular and rough reflection paths "sun → reflective surface → observer", then organizes the results into annual, hour-of-year, per-minute, per-face and per-instant glare metrics, and provides reflected-sky disc/dome visualizations.

> This guide is written for the **1.12.7** components, pins and public API. There are **27 C# components** (installed with `FlareSolver.gha`; `Flare Examples` and `Flare Minute Plot` are prototypes) plus **3 material Value List user objects** (`.ghuser`, installed by the Yak package; only manual installation requires copying). Results are grouped into three ribbon sections: Compliance (`Flare Annual Basis` + 7 S batteries + `Flare S2 Evidence`), Time/detector queries, and Surface maps. **1.12.4** aligns the public `FlareReaders` API with current GH battery outputs (`ReadAnnualBasis`, `ReadS1Window`/`ReadS2Window`/`ReadS3Window`, `ReadS1S2Road`/`ReadS3Road`, `ReadS2Evidence`, `ReadS4Window`/`ReadS4Road`); the former low-level API is renamed `ReadAnnualDetails`/`ReadS4Details`/`ReadGeometryDetails`, and a Rhino 8.20+ compatible package (`rh8_20`) is added. Core ABI remains 4, rule version `1.11.0-r3`, and numerical conventions remain unchanged. The 1.12.4 supplement adds Flare Minute Standard, Minute Plot standard mode, the trailing optional target_segments_ input on the four S batteries with qualified-segment tooltips (27 C# components; +1 input on those S batteries and Minute Plot). **1.12.5** enables GPU mixed culling by default: `Flare Solver Settings` `mixed_cull_` defaults to **True**, and the Solver also uses mixed culling when no Settings battery is connected; set `mixed_cull_=False` or launch with `FLARE_GPU_CULL_ALGO=legacy|c2` for the old path. ABI 4, rule `1.11.0-r3`, 27 components and 7 templates are unchanged. **1.12.6** fixes a `disk_integration_` stall where grazing events with a huge projected footprint overflowed the grid-span guard in `DiskFootprint::mark` (i32 wrapping bypassed the 4096-cell safety check) and looped billions of cells; the package Examples templates folder adds the self-contained `TemplateOPPO.gh`, for **8 templates** in total. **1.12.7** is a Yak packaging metadata and version-sync update; functionality, ABI 4, rule version `1.11.0-r3`, 27 components and 8 templates are identical to 1.12.6.
>
> Reading note: `\|` in Markdown tables only prevents table column breaks; actual material strings use a single `|`, e.g. `lowe_16|constant|0.16`.

---

## Contents

1. [What Flare does](#1-what-flare-does)
2. [Installation and versions](#2-installation-and-versions)
3. [Five-minute quick start](#3-five-minute-quick-start)
4. [Component overview](#4-component-overview)
5. [Setup components](#5-setup-components)
6. [Run component: Flare Reverse Glare Solver](#6-run-component-flare-reverse-glare-solver)
7. [Results components](#7-results-components)
8. [Analyze and Examples components](#8-analyze-and-examples-components)
9. [Materials preset components](#9-materials-preset-components)
10. [Data flow and wiring rules](#10-data-flow-and-wiring-rules)
11. [Metrics, units and compliance conventions](#11-metrics-units-and-compliance-conventions)
12. [Typical recipes](#12-typical-recipes)
13. [Troubleshooting](#13-troubleshooting)
14. [Boundaries and limitations](#14-boundaries-and-limitations)
15. [Appendix: material strings and output quick reference](#15-appendix-material-strings-and-output-quick-reference)
16. [Data access and public C# API](#16-data-access-and-public-c-api)

---

## 1. What Flare Does

Flare's core is **solve once, read from many angles**:

```text
scene meshes + detector points + view directions + location/time
        ↓
Flare Reverse Glare Solver (GPU reverse ray tracing)
        ↓  run_id
Annual Basis / S1–S4 compliance batteries / HOY / Minute / Face / Nearest
```

### 1.1 Main capabilities

- **Annual reflected-glare analysis**: slight, strong, rule-qualified minutes, peak luminance B, continuous segments over 30 minutes, longest continuous duration per detector/sensitive target.
- **Hour-of-year (HOY) queries**: given Ladybug fractional hours, read representative event luminance, severity, θ and event count; optional single-detector details and ray previews.
- **Per-minute series**: output event minute timestamp, HOY, luminance, θ and severity; `indices` feeds the surface-map batteries directly.
- **Per-face luminance/glare maps**: map one instant's reflected luminance or the annual worst severity onto each source face and display false colors in the Rhino viewport.
- **CIE 146:2002 disability glare**: equivalent veil luminance `Lv`, threshold increment `TI`, reflected irradiance, exceedance minutes and percentage; supports age, pigmentation, background luminance and direct-sun exemption.
- **Rough GGX surfaces**: `ggx` / `ggx_aniso` materials for bead-blasted/brushed metal, frosted glass, etc. Rough paths are added only to S4 and face maps; Annual/HOY count specular paths only.
- **Occlusion analysis**: arbitrary Mesh/Brep/Surface/Extrusion as opaque occluders, applied on both detector→mirror and mirror→sun segments.
- **Reflected sky disc/dome**: single-point real-time (10–50 ms class) reflected-sky analysis; screen-locked HUD disc, 64×16 color matrix, 3D celestial dome; three color schemes A/B/C.
- **Target compliance**: `window` / `driver` sensitive targets; in a full event store, detectors sharing `_target_id` merge into one target in Annual Basis and S batteries (city streaming requires one target per detector). Since 1.12.0 the rules are split into separate S batteries with unified `status`/`pass` and complete row order.
- **Curved fine-facet conservation**: `curved_fine_facet_` defaults on since 1.9.0, improving solar-disk coverage for unmerged curved-surface triangles; planar coplanar-merged scenes keep the original path.
- **City-scale streaming summary**: `summary_only_` keeps only O(D) aggregates for Flare Annual Basis, S1–S4 batteries (S4 only seven canonical presets), S2 evidence and geometry summaries; large scenes may switch automatically.
- **Public data API**: `FlareSolver.FlareReaders` ships inside the GHA and returns Annual, S4/disability and geometry aggregates in the same Rhino process, with no separate Flare SDK.
- **Material presets**: three Value Lists (glazing, non-glazing, GGX rough) for `_materials`.
- **Guides inside the Yak package**: the package installs Chinese and English user guides and Agent manuals under `misc\manuals\`.

### 1.2 What it is not

- Not a full radiance renderer; output luminance uses **B = ρE/π** (cd/m²), not DGP, DGI or UGR.
- Annual/HOY count **specular paths only**; evaluate rough GGX faces with **Flare S4 Window / S4 Road** or face maps.
- `run_id` is valid only in the current Rhino process and is not persisted across restarts; the public C# API is not a cross-process service or standalone result-file reader.
- The high-level `FlareReaders` API does not offer a complete per-event / per-event-geometry bulk export; use the corresponding GH batteries for HOY/Minute display data.
- Windows x64 only; the native `flare_ffi.dll` does not support Rhino for Mac.

---

## 2. Installation and Versions

### 2.1 Rhino / package versions

| Package | Rhino version | References |
|---|---|---|
| `flare-1.12.7-rh8_20-win.yak` | **Rhino 8.20+** | RhinoCommon / Grasshopper 8.20 (covers 8.20–8.37) |
| `flare-1.12.7-rh8_38-win.yak` | **Rhino 8.38+** | RhinoCommon / Grasshopper 8.38 |
| `flare-1.12.7-rh9_1-win.yak` | **Rhino 9.1+** | RhinoCommon / Grasshopper 9.1 |

- Yak package name: `Flare`; version: `1.12.7`; platform: Windows x64.
- Both Rhino 8 packages install into the same package directory: 8.38+ prefers `rh8_38`; 8.20–8.37 (or Rhino 8 versions that cannot load `rh8_38`) installs `rh8_20`. Rhino 8.0–8.19 (.NET 7) and Rhino 7 packages are not built.
- Install only the package matching your Rhino. Local `.yak` installation is explicit and does not validate distribution tags; the wrong build may fail to load.
- `flare_ffi.dll` sits beside `FlareSolver.gha`; the Solver `report` prints the actual version, ABI and native library path.
- This guide verifies local signed-off artifacts only; actual PackageManager availability depends on the server and cannot be inferred from a local `.yak` file alone.
- **Installed documentation**: the Yak package places the Chinese and English user guides and Agent manuals in `misc\manuals\`:

```text
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\misc\manuals\User_Guide_CN.md
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\misc\manuals\User_Guide_EN.md
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\misc\manuals\Agent_Manual_CN.md
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\misc\manuals\Agent_Manual_EN.md
```

`misc\README.md`, `misc\INTERFACE.md`, `misc\THIRD_PARTY_NOTICES.md` and `misc\Foton-MIT.txt` are also installed.

**Local Yak installation**: close the corresponding Rhino, run one of the following in PowerShell, then restart Rhino/Grasshopper:

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "<dir>\flare-1.12.7-rh8_38-win.yak"
# Rhino 8.20-8.37:
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "<dir>\flare-1.12.7-rh8_20-win.yak"
& "C:\Program Files\Rhino 9\System\Yak.exe" install "<dir>\flare-1.12.7-rh9_1-win.yak"
```

**Do not mix the legacy generic GHA in the development folder**: the current `dist/FlareSolver.gha` is an old leftover. For manual installation use `dist/FlareSolverRH8.gha`, `dist/FlareSolverRH820.gha` or `dist/FlareSolverRH9.gha` with the matching 1.12.7 `flare_ffi.dll` in the same directory; prefer the complete Yak package to avoid GHA/DLL version-lock errors.

### 2.2 Three material batteries are `.ghuser` files (included in Yak)

`FlareSolver.gha` provides 27 C# components (including prototype `Flare Examples` / `Flare Minute Plot`, plus the 1.12.4-supplement `Flare Minute Standard`). These three are **Grasshopper Value List user objects**:

- `Flare Glazing Materials`
- `Flare Non-Glazing Materials`
- `Flare GGX Materials`

**Yak install (recommended)**: the three `.ghuser` files are placed at the top of the Yak package. Yak installs them to:

```text
%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\<version>\
```

Grasshopper's `Folders.UserObjectFolders` scans installed Yak package directories, so after installing via PackageManager / `yak install` and restarting Grasshopper the three batteries appear under **Flare / Materials**, with no manual copying.

**Manual install (without Yak)**: copy `dist/user_objects/*.ghuser` to:

```text
%APPDATA%\Grasshopper\UserObjects\Flare\
```

Grasshopper scans this folder recursively; restart Grasshopper/Rhino. If you previously copied files manually, delete the old copies under `UserObjects\Flare` after installing the Yak package to avoid duplicate loading.

### 2.3 Result store and persistence

- Each Solver run produces a `run_id` (`FLR-<24 hex>`).
- The current Rhino process keeps at most **8 results**, default total budget **4096 MB**, evicting by LRU. `FLARE_MAX_STORE_MB` adjusts the budget and takes effect at the next result-store write.
- Downstream batteries read automatically when connected to `run_id`; there is no `run_` switch.
- If a result is evicted, the `run_id` is invalid, or Rhino restarts, old `run_id` reads fail and the Solver must run again; handles cannot be shared across Rhino processes.
- Batch scripts can call `FlareResultStore.Release(runId)` after all reads, or `ReleaseAll()` to clear the current process store. **After release, GH batteries and API reads for that run fail; do not release early.**
- There is no public standalone persisted-result reader; export data you need to keep before releasing or restarting. See Chapter 16.

---

## 3. Five-Minute Quick Start

### 3.1 Minimal wiring

```text
[Flare Location] ── location ─────────────┐
                                           ▼
_meshes ───────────────┐        [Flare Reverse Glare Solver]
_points ───────────────┼──────►        │ run_id
_eye_directions ───────┘               ├──► [Flare Annual Basis] ─► row order/common metrics
                                       ├──► [Flare S1 Window]     (window: CN national)
                                       ├──► [Flare S1/S2 Road]    (driver prohibition)
                                       ├──► [Flare S2 Window] / [Flare S2 Evidence]
                                       ├──► [Flare S3 Window] / [Flare S3 Road]
                                       ├──► [Flare S4 Window] / [Flare S4 Road]
                                       ├──► [Flare HOY Glare]
                                       ├──► [Flare Minute Series]
                                       └──► [Flare Annual Face Glare Map]
```

Optional:

```text
[Flare Analysis Period] ── period ──► Solver.period_
[Flare Solver Settings] ── settings ─► Solver.settings_
_occluders ───────────────────────────► Solver._occluders
[Materials Value List] ── material string ──► Solver._materials
```

### 3.2 Minimal steps

1. **Flare Location**: set `_year`, `_latitude`, `_longitude`, `_timezone`. Required.
2. **Geometry**: connect reflective facade meshes to Solver `_meshes` (quads split along the shorter diagonal).
3. **Detectors**: at least one `_points` item; `_eye_directions` is each point's forward view direction and is required.
4. **Directions/hemisphere axis**: `_directions` defaults to `+Z` and may be left empty; for wall-mounted sensors use the wall normal.
5. **Other Solver inputs**: empty `_materials` uses `fresnel_single|1.52`; empty `_target_types` uses `window`.
6. **Run**: set `_run` to `True`. The Solver report should show `Flare Reverse Glare Solver 1.12.7`, `flare-ffi 1.12.7 ... ABI 4` and a `Native library: ...flare_ffi.dll` pointing into the 1.12.7 install directory.
7. **Read**: connect `Flare Annual Basis` first for the shared row order and common metrics, then the required S batteries (S1–S4), HOY/Minute/Face batteries; all S battery `target_ids`/`status` follow the Basis row order. Downstream batteries solve automatically.

### 3.3 Suggested minimal values

```text
Flare Location:  year=2023, lat=31.23, lon=121.47, tz=8
Solver Settings: max_bounces_=3, samples_=64, min_throughput_=0.001,
                 solar_disk_degrees_=0.266, min_altitude_=0, time_step_minutes_=1,
                 summary_only_=False, disk_integration_=False, curved_fine_facet_=True
```

---

## 4. Component Overview

| # | Component | Tab | In/Out | Purpose |
|---|---|---|---|---|
| 1 | Flare Location | Setup | 4/1 | Year, latitude, longitude, UTC offset |
| 2 | Flare Analysis Period | Setup | 4/1 | Month/day/hour filters or CN 2001 24-solar-term preset (optional) |
| 3 | Flare Solver Settings | Setup | 13/1 | Physics, budgets, fine facets, adaptive rounds, mixed culling (optional) |
| 4 | Flare Surface Sampler | Setup | 4/4 | Surface/Brep grid sampling: points, normals, face mesh |
| 5 | Flare Solar Time Index | Setup | 6/5 | Year/month/day/hour/minute → catalog `time_index` |
| 6 | Flare Reverse Glare Solver | Run | 16/4 | GPU solve, produces `run_id` |
| 7 | Flare Annual Basis | Results | 1/9 | Standard-independent basis; defines all S-battery row order |
| 8 | Flare S1 Window | Results | 3/13 | S1 national window glare (0–45° + continuous 30 min) |
| 9 | Flare S1/S2 Road | Results | 3/12 | Combined S1/S2 driver prohibition |
| 10 | Flare S2 Window | Results | 3/16 | S2 Shanghai window (duration OR luminance tiers) |
| 11 | Flare S2 Evidence | Results | 1/22 | S2 worst event/peak/face/time/segment details |
| 12 | Flare S3 Window | Results | 3/13 | S3 LAI fixed receptor (10° sun mask, 30 min/day + 30 h/year) |
| 13 | Flare S3 Road | Results | 1/9 | S3 FBA road screening (L_spec > 30,000) + no-exemption diagnostics |
| 14 | Flare S4 Window | Results | 8/14 | S4 CIE 146/Holladay window receptor measurements (no pass/status) |
| 15 | Flare S4 Road | Results | 8/14 | S4 CIE 146/Holladay driver receptor measurements (no pass/status) |
| 16 | Flare HOY Glare | Results | 5/15 | Luminance/severity/details for requested HOYs |
| 17 | Flare Minute Series | Results | 3/8 | Per-minute series; `indices` feeds face maps |
| 18 | Flare Face Luminance Map | Results | 8/4 | Single-instant per-face luminance map |
| 19 | Flare Annual Face Glare Map | Results | 4/4 | Per-face glare severity map |
| 20 | Flare Heatmap | Results | 6/2 | Generic scalar false-color mesh |
| 21 | Flare Nearest Detector | Results | 2/4 | Viewpoint → nearest detector index |
| 22 | Flare Reflected Sky Probe | Analyze | 9/4 | Single-point reflected-sky analysis, produces `visset` |
| 23 | Flare Sky Disc Viewer | Analyze | 14/1 | Screen-locked disc HUD |
| 24 | Flare Sky Dome Viewer | Analyze | 13/3 | 3D reflected-sky dome + optional tracking rays |
| 25 | Flare Examples | Examples | 0/1 | Right-click insert package templates (prototype) |
| 26 | Flare Minute Plot | Analyze | 9/6 | Annual per-minute/hour heatmap (prototype; S1-S4 standard mode) |
| 27 | Flare Minute Standard | Results | 10/7 | Per-detector S1-S4 Window minute compliance series (read-time; feeds Minute Plot) |

**Results ribbon grouping** (separated by dividers): ① **Compliance**: `Flare Annual Basis`, `Flare S1 Window`, `Flare S1/S2 Road`, `Flare S2 Window`, `Flare S2 Evidence`, `Flare S3 Window`, `Flare S3 Road`, `Flare S4 Window`, `Flare S4 Road`; ② **Time/detector queries**: `Flare HOY Glare`, `Flare Minute Series`, `Flare Minute Standard`, `Flare Nearest Detector`; ③ **Surface maps**: `Flare Annual Face Glare Map`, `Flare Face Luminance Map`, `Flare Heatmap`.

| # | Component | Tab | In/Out | Purpose |
|---|---|---|---|---|
| 28 | Flare Glazing Materials | Materials | 0/1 | 12 glazing/curtain-wall material presets |
| 29 | Flare Non-Glazing Materials | Materials | 0/1 | 10 non-glazing facade material presets |
| 30 | Flare GGX Materials | Materials | 0/1 | 12 GGX rough/brushed material presets |

> 28–30 are `.ghuser` Value List user objects installed with the Yak package; the other **27** come from `FlareSolver.gha` (including prototype `Flare Examples` and `Flare Minute Plot`). 1.12.0 removed old `Flare Annual Glare` and `Flare Disability Glare` with no legacy component compatibility.

---

## 5. Setup Components

### 5.1 Flare Location (Flare / Setup, 4 in / 1 out)

**Purpose**: bundle location and time base into one `location` for Solver and Sky Probe.

| Input | Type | Description |
|---|---|---|
| `_year` | Integer | Analysis year, 1–9999, required |
| `_latitude` | Number | Latitude, north positive, [-90, 90], required |
| `_longitude` | Number | Longitude, east positive, [-180, 180], required |
| `_timezone` | Number | UTC offset in hours, [-12, 14]; **no daylight saving** |

Output `location` (`FlareLocationGoo`). The component displays e.g. `2023 | 31.23,121.47 UTC+8`.

> The four pins are marked optional in GH only so missing inputs produce a warning instead of crashing; for Solver they remain required.

---

### 5.2 Flare Analysis Period (Flare / Setup, 4 in / 1 out, optional)

**Purpose**: analyze only selected months/days/hours; unconnected means all year, all day. `preset_` (1.7.1) can lock the Chinese national standard 2001 24-solar-term typical days.

| Input | Type/access | Default | Description |
|---|---|---|---|
| `months_` | Integer list | empty = all | Allowed months 1–12 |
| `days_` | Integer list | empty = all | Day-of-month 1–31; not day-of-year and not intervals |
| `hours_` | Integer list | empty = all | Local hours 0–23 |
| `preset_` | Integer item | 0 | `0` custom; `1` = CN 2001 24-solar-term typical days (24 exact dates, ignores `months_`/`days_`) |

Output `period`, wired to Solver `period_`.

**Notes**:

- The three list inputs are **allow-lists**, not ranges. E.g. `months_=[6,7,8]`, `hours_=[9,10,11]`, empty `days_` = 9–11 every day in June–August.
- `days_` applies to all selected months; invalid dates such as Feb 31 are skipped by the calendar.
- Empty list = no filtering on that dimension.
- With `preset_=1`: dates lock to 1/5, 1/20, 2/4, …, 12/22; if no nonzero `min_altitude_` is set, Solver applies the national-standard 10°. Set `_location._year` to **2001** (otherwise the report gives a gentle reminder and declination uses the given year).

---

### 5.3 Flare Solver Settings (Flare / Setup, 13 in / 1 out, optional)

**Purpose**: adjust physics, sampling, time step, VRAM/face-map budgets, streaming summary, disk integration, fine-facet conservation, adaptive rounds and GPU mixed culling; defaults apply when unconnected.

| # | Input | Default | Range/description |
|---|---|---|---|
| 1 | `max_bounces_` | 3 | Maximum specular bounces, ≥0 |
| 2 | `samples_` | 64 | Coarse topology samples per detector, >0 |
| 3 | `min_throughput_` | 0.001 | Cumulative throughput cutoff; **must be >0** (occlusion depends on it) |
| 4 | `solar_disk_degrees_` | 0.266 | Solar disk angular radius, `0 < value ≤ 1` |
| 5 | `min_altitude_` | 0 | Minimum solar altitude, `[0, 90)` |
| 6 | `time_step_minutes_` | 1 | Continuous-analysis step, `0 < value ≤ 1` |
| 7 | `vram_budget_mb_` | 0 | GPU fused-cull VRAM budget; 0 = automatic |
| 8 | `summary_only_` | False | O(D) city-scale streaming summary; may auto-switch when scale conditions trigger |
| 9 | `face_map_budget_mb_` | 0 | Per-face severity map memory budget; 0 = automatic from physical RAM |
| 10 | `disk_integration_` | False | **1.7.0**: face maps paint solar-disk footprints / per-vertex sun spots; does not change Annual/HOY/S4 statistics |
| 11 | `curved_fine_facet_` | **True** | **1.9.0**: fine-facet solid-angle conservation for unmerged curved triangles; **since 1.11.1 can run with Summary** (Summary+fine, aggregate evidence only; see below) |
| 12 | `adaptive_rounds_` | **0** | **1.11.0**: bounded directional-space adaptive rounds, `0–4`; 0 is bit-compatible with 1.10.0. When enabled, appends independent supplemental batches; stable/budget-exhausted state is written to the report, RunId, Annual coverage and group-minute manifest |
| 13 | `mixed_cull_` | **True** | **1.12.4 supplement six; default on since 1.12.5**: GPU mixed culling. On: eligible merged first groups use shared direction-page group culling, while single-triangle/zenith-risk sequences keep the per-triangle path; numerical rules are unchanged. Also True when Settings is unconnected; set False to restore the old automatic path. Explicit `FLARE_GPU_CULL_ALGO` still overrides (legacy/c2 off, mixed on); enabling changes the cache key |

Output `settings`, wired to Solver `settings_`.

#### VRAM and face-map budgets

- `vram_budget_mb_=0`: VRAM `<6 GB` → 512 MB; `6–<10 GB` → 1024 MB; `≥10 GB` → 4096 MB. Manual values clamp to `[256, min(4096, 60% device VRAM)]`; larger budgets reduce retries but do not guarantee no overflow in pathological scenes.
- `face_map_budget_mb_=0`: physical RAM `<16 GiB` → 1024 MB; `16–<32 GiB` → 4096 MB; `≥32 GiB` → 8192 MB; manual values clamp to `[256, 8192]`.
- Face maps store `(detector, source face)` cells. Exceeding budget degrades to "per-face worst across all detectors", so `detector_=-1` still works but per-detector colors are unavailable; the C battery emits a Warning.
- `disk_integration_` mainly improves face maps and visualization: `Flare Annual Face Glare Map` paints solar-disk footprints and `Flare Face Luminance Map` queries per-vertex sun spots; it is not a general physical-integration switch for Annual Basis / S1–S4.

#### Curved fine-facet conventions (1.9.0)

- GH defaults `curved_fine_facet_=True`, corresponding to Auto mode with cutoff ratio **1.0 Ω_sun**. For eligible **unmerged single-triangle groups**, it uses a conservative `2β` angular acceptance for facet angular radius `β` and computes `fill = min(1, c·Ω/Ω_sun)`.
- Planar coplanar-merged scenes keep the original path; turning the switch off restores **1.8.0** centroid rays and legacy fill behavior.
- The Auto cutoff does not promise strict conservation for arbitrary curved surfaces/refinements/facet sizes; 1.9.0 also adds no `q_occ` edge-occlusion compensation rays.
- **Since 1.11.1, Summary+fine actually runs and no longer forces Full.** With both `summary_only_=True` and `curved_fine_facet_=True`, the native O(D) path carries fine `fill`/coverage into chunk aggregation; the component shows a visible Warning but continues in Summary.
- Summary+fine provides **per-detector/per-target annual aggregate evidence only**: per-event paths, full continuous-segment tables, group-minute 365×1440 export, S2 evidence for shared `target_id`, custom S4 parameters (only seven canonical presets), and `time_stride>1` are unavailable; use Full+fine for these.
- The report shows `Storage mode: Summary-only streaming (O(D) RAM) + fine facets`, `Fine facets: on ...` and `Summary+fine: aggregate evidence only ...`; the old "fine disabled to keep Summary" line no longer appears.
- `retain_candidates_=1` still converts Summary to Full: this is a Summary limitation on retaining candidates, not a fine-facet limitation.
- In a full event store, fine facets increase rays, solve time and memory. Use Full+fine for per-event detail or local refinement; use Summary+fine for city-scale annual aggregates while controlling memory.
- Changing `curved_fine_facet_` or `summary_only_` changes the content fingerprint and triggers a full re-solve. Native direct calls do not default the same way as GH; see §16.8.

#### Continuous coverage fix (1.11.2)

- 1.10/1.11 hour coverage clipping created second-scale gaps at local clock hours in phase-shifted AT catalogs, which affected `max_continuous_minutes`, `s2_time_max_cont_min` and `over30_counts` and slightly underestimated catalog/exceedance minutes.
- 1.11.2 clips/restarts at hour/day boundaries only when no next selected sample truncates the nominal interval; AT continuous grids crossing local clock hours remain seamless, restoring true Annual/S2 continuous durations. Fractional-step catalogs such as 0.7 min still restart clipping per clock hour (60 min/hour, not 60.2 min).
- Old 1.10/1.11 Annual, S2, Disability and group-minute results affected by this must be re-solved on 1.11.2+; do not mix old durations. Core ABI 4, rule version `1.11.0-r3` and all pins are unchanged.

#### True strided Annual/S2/S3 reads (1.11.3)

- Since 1.12.4 the formal read is `ReadAnnualDetails` (old `ReadAnnualWithStandardStrided` remains an Obsolete alias), always using stride=1; passing `timeStride>1` throws `ArgumentException` (no longer silently computes on all samples).
- Exploratory strided reads use `ReadAnnualDetails(runId, standardCode, timeStride, includeSegments)` (old `ReadAnnualWithStandardExploratoryStrided` is an Obsolete alias): Full EventStore only, subsamples by `catalog_index % timeStride == 0` and recomputes Annual (`max_continuous_minutes`, `over30_counts`, `max_daily_minutes`, `annual_hours`, etc.), S2 (time/luminance channels, peaks and S2 evidence) and S3 fixed-receptor durations; `RequestedTimeStride == EffectiveTimeStride == timeStride`. Summary with `timeStride>1` throws `NotSupportedException`.
- S3 road geometry details use `ReadGeometryDetails(runId, timeStride)` (old `ReadDetectorGeometryMetrics` is an Obsolete alias), and raw S4 rows use `ReadS4Details(..., timeStride)` (old `ReadDisabilityStrided` is an Obsolete alias); both support true stride. Rule version and all pins are unchanged.

#### Streaming face-map performance and GPU correctness fix (1.11.4)

- Stage 3 and the CPU branch of streaming/chunked solves no longer allocate and scan a global `detector × face` atomic face map for every 64-detector chunk; they use a chunk-local map and merge only the current chunk's detector rows, while pending face events use inline fixed-size arrays and GPU events sort in place.
- Fixes GPU Stage 3 skipping all face-map painting when `curved_fine_facet_=False` (legacy `accept_limit_deg=-1` sentinel); it now resolves defaults the same way as `accept_candidates_range`.
- Face-map layout/content semantics, Annual/S2/S3/S4/group-minute results, ABI 4, rule version and all pins are unchanged.

#### Adaptive directional-space refinement (1.11.0)

- `adaptive_rounds_=0` (default) uses the 1.10.0 baseline sequences entirely: directions, seeds, events and RunId are bit-compatible; only when enabled are `adaptive-v1` and the round count written to the cache key.
- For 1–4 rounds the baseline sequence remains the prefix; supplemental batches use independent sample counts and derived seeds, appending only new sequences without reordering old sequence indices; new sequences are globally shared across detectors.
- Each round refines by 1×/2×/4×/8× baseline samples, prioritizing directional first-bounce probes on source faces with very small view solid angle. Two consecutive rounds without new sequences are only **stable (heuristic)**, not a convergence proof.
- If growth continues at the round cap, valid results are kept and `coverage_status` is marked **Incomplete**; annual assessment returns Unknown when "no exceedance found" but coverage is incomplete, never a complete pass. Hard ray/sequence budgets error before tracing, never silently truncate.
- The report lists baseline/supplemental rays per round and stable/incomplete state; `RayCount` is baseline + supplemental. Reaccept inherits the same coverage state.

#### Full event store vs city streaming

When detectors **>5000** and the estimated catalog sample upper bound (date × hour × time step) is **>10000**, Solver automatically enters summary even if `summary_only_=False`; check the component Remark and `report` storage mode. `FLARE_FORCE_FULL_EVENTS=1` prevents the automatic switch but can consume very high memory on large cases. `FLARE_AUTO_SUMMARY_THRESHOLD` adjusts the detector threshold.

"Candidate streaming (candidates not retained)" and "Summary-only streaming (only O(D) aggregates)" are different levels and must not be conflated.

| Data/feature | Full event store | `summary_only_` city streaming |
|---|---|---|
| Annual Basis + S1–S4 batteries | Supported; cross-detector target merging and optional segments | Supported; `stride=1` only, **one target per detector**, segment output empty; S4 only the seven canonical presets in §16.5 |
| Public geometry summary API | Supported, stridable | Supported, `stride=1` only |
| Flare Annual Face Glare Map | Supported, subject to face-map budget | Supported for stored face maps; over budget only all-detector worst map |
| HOY / HOY detail paths | Supported | **Unsupported**; turn off summary and re-solve |
| Minute Series / Minute Plot | Supported | **Unsupported**; turn off summary and re-solve |
| Flare Face Luminance Map | Supported | **Unsupported**; turn off summary and re-solve |
| Nearest Detector / Solar Time Index | Supported | Supported (depends only on detectors or catalog) |
| Complete per-event / per-event-geometry public export | No unified high-level export | Not provided |

> Changing `solar_disk_degrees_` triggers "hot re-acceptance" (creates a new `run_id`); the rebuilt event store has no face map, so **Face Glare requires a re-solve**. Changing meshes, detectors, period, occluders, disk integration or fine-facet settings triggers a full re-solve. `disk_integration_` and `curved_fine_facet_` are part of the content fingerprint and cannot mix face maps from old runs.

### 5.4 Flare Surface Sampler (Flare / Setup, 4 in / 4 out)

**Purpose**: sample one or more Surface/Brep geometries on a physical grid into test points, outward normals and a mesh; a Flare version of Ladybug `GenPts`, usable as Solver `_points`/`_directions` or a Heatmap mesh source.

| Input | Default | Description |
|---|---|---|
| `_geometry` | — | Surface or Brep; multiple objects allowed, each Brep face sampled separately |
| `grid_size_` | 1.0 | Target grid edge length (model units, >0); actual spacing may be slightly larger due to parameter-domain division |
| `max_points_` | 200000 | Total-point safety cap; 0 = unlimited. Coarsens/stops with a Warning when exceeded |
| `exclude_roof_bottom_` | true | Skip cells whose outward normal is near vertical: `\|n_z\| > 0.707` (within ~45° of vertical), **both roof tops and undersides/bottoms are skipped**; False keeps all orientations |

**Outputs**:

| Output | Description |
|---|---|
| `points` | One test point at each cell center |
| `vectors` | Outward normal at each point; respects Brep face orientation |
| `mesh` | Quad mesh with one face per point, ready for `Flare Heatmap` |
| `report` | Brep/face counts, grid size, point/face counts, skipped/clipped count, cap/coarsening state, elapsed time |

**Notes**:

- Grids divide each Brep face's U/V parameter domain; `grid_size_` is a target, not strict equal arc length.
- Clipping tests parameter points inside the face; boundary cells depend on whether their center lies inside, so boundaries may be stair-stepped.
- Points lie at cell centers on the surface; `vectors` is the normal there; reversed Brep faces flip automatically.
- `mesh` uses independent four vertices per face, so `mesh.Faces.Count == points.Count` and per-face coloring works; large grids are protected by `max_points_`.
- Measured (Rhino 9, quad-sphere Brep, grid 0.1): 37,446 points / 37,446 faces / 149,784 vertices, ~55 ms; grid 0.04 gives 199,974 points in ~240 ms.
- Use this when you need "face-center points + face mesh"; for a plain regular point grid, GH's native point-grid components suffice.

---

## 6. Run Component: Flare Reverse Glare Solver

(Flare / Run, **16 in / 4 out**)

### 6.1 Inputs

| # | Input | Access | Default | Description |
|---|---|---|---|---|
| 1 | `_meshes` | Mesh list | — | Reflective surface meshes; quads split along the shorter diagonal |
| 2 | `_occluders` | Geometry list | empty | Occluders: Mesh/Brep/Surface/Extrusion; non-reflective |
| 3 | `_materials` | Text list | `fresnel_single\|1.52` | Material definitions; empty = single-pane glass |
| 4 | `_face_materials` | Integer tree | all 0 | Map faces to `_materials` indices |
| 5 | `_points` | Point list | — | Detector points, at least 1 |
| 6 | `_eye_directions` | Vector list | — | Forward view direction; affects θ/severity classification |
| 7 | `_directions` | Vector list | `+Z` | Sampling hemisphere axis; wall-mounted sensors use wall normal |
| 8 | `_target_ids` | Text list | `detector_<i>` | Sensitive target names; same ID merges in Annual |
| 9 | `_target_types` | Text list | `window` | `window` or `driver` |
| 10 | `_location` | Generic item | — | Flare Location |
| 11 | `period_` | Generic item | full year | Flare Analysis Period |
| 12 | `max_distance_` | Number item | 0 | Maximum detector-to-triangle distance; 0 = unlimited |
| 13 | `settings_` | Generic item | defaults | Flare Solver Settings |
| 14 | `enable_ggx_` | Boolean item | false | Enable GGX rough paths |
| 15 | `_run` | Boolean item | false | Solve only when `True` |
| 16 | `receiver_normals_` | Vector list | empty = `_directions` | Optional receiving-surface normal per detector for S4 projected irradiance; unchanged directional contribution sum |

### 6.2 Outputs

| Output | Description |
|---|---|
| `run_id` | Session result handle `FLR-<24 hex>` for all Results batteries |
| `detector_count` | Number of detector points |
| `event_count` | Number of reflected-glare events (unique paths) |
| `report` | Version, native library path, event/coarse-ray/unique-path counts, termination state, face counts, occluder mesh count, solar disk, stage timings, result-store usage |

### 6.3 Key inputs

#### `_occluders` (occlusion)

- Any Mesh/Brep/Surface/Extrusion acts as an **opaque blocker**; occluders never generate glare events.
- Occlusion applies to both "detector → mirror" and "mirror → sun" segments.
- Breps are triangulated with Rhino default meshing; mesh them yourself first for exact boundaries.
- `min_throughput_` must be >0 (default 0.001), otherwise occlusion cannot terminate paths.
- Changing occluders changes the scene fingerprint → new `run_id`.

#### `_materials`

Each item is one line of text:

```text
model|value
tag|model|value
```

Supported models:

| Syntax | Meaning |
|---|---|
| `constant\|r` | Fixed specular reflectance 0–1 (no angular dependence) |
| `fresnel_single\|n` | Single air-glass interface (n=1.52 gives ~4.3% normal reflectance) |
| `fresnel_plate\|n` | Two-sided glass plate + internal reflection series (n=1.52 ~8.2%) |
| `fresnel_schlick\|F0` | **1.7.2** coated glass: normal reflectance F0 (0–1) + grazing rise (0.12 gives ~31.7% at 75°) |
| `ggx\|F0\|alpha[\|rho_d]` | Isotropic rough (bead-blasted) |
| `ggx_aniso\|F0\|ax\|ay\|angle_deg[\|rho_d]` | Anisotropic rough (brushed) |

- `F0` 0–1; `alpha`/`ax`/`ay` 0.005–1; `rho_d` 0–1; and `F0 + rho_d ≤ 1`.
- List index is the number referenced by `_face_materials`.
- `tag|...` is only a label but enters the `run_id` fingerprint.
- Empty list = one `fresnel_single|1.52`.

#### `_face_materials`

Four accepted forms:

1. **One value**: all reflective faces share one material.
2. **One value per mesh**: N meshes → N values.
3. **Per-face values**: length = total faces of all reflective meshes, concatenated in mesh order.
4. **DataTree**: one branch per mesh; each branch has one value or that mesh's per-face values.

Empty = all faces use material 0. Applies to reflective faces only; occluders use fixed reflectance 0.

#### `_target_ids` / `_target_types`

- `_target_ids`: one shared value or one per point; default `detector_<i>`.
- In a full event store, detectors with the same ID merge into one sensitive target in **Annual**: rule-qualified minute intervals are unioned first, then `over30_counts`, `max_continuous_minutes`, `driver_prohibited` and segment tables are judged; Summary does not support this merging.
- `values`, `slight_minutes`, `strong_minutes`, `max_B`, `rule_qualified_minutes` and `points` remain per-detector.
- `_target_types`: `window` or `driver`. Mixing types for the same ID is an error.
- Window and driver rules differ, affecting `rule_qualified_minutes` / `over30` / `driver_prohibited`, but do not reduce ray/event computation.

#### `enable_ggx_`

- `False` (default): specular pipeline only; any `ggx`/`ggx_aniso` in `_materials` errors directly instead of silently degrading.
- `True`: specular faces still use 1–3 bounces; rough faces use full-GPU visibility + 19-point solar-disk kernel BRDF.
- Rough results are added only to **Flare S4 Window / Flare S4 Road** and **face maps**; **Annual Basis / S1–S3 / HOY count specular paths only**, and the report prints a Plan A note.

## 7. Results Components

### 7.1 Flare Annual Basis and the Seven S Batteries (since 1.12.0; 1.12.4 conventions unchanged)

**Why split**: the old Annual used one `standard_ = 0…3` to select a rule while mixing all 54 outputs, drowning the key target verdicts; old Disability overlapped S4. 1.12.0 removes those two old batteries (plugin not yet published, so no legacy canvas compatibility) and replaces them with a common basis + 7 S batteries split by standard/window-road + S2 detail evidence.

**Row order**: `Flare Annual Basis.target_ids` defines the row order of every S battery. Full sorts by the ordinal of unique target IDs; Summary keeps detector order (each detector must have a unique target). Every S battery **keeps the full row order**: rows outside its window/driver domain are not removed but get `status = 2` (N/A; S4 out-of-domain values are NaN and `projection_status = -1`). This lets multiple S battery outputs be compared side by side.

**Unified status codes (S1–S3 verdict batteries)**:

| Value | Meaning |
|---|---|
| `0` | PASS |
| `1` | FAIL |
| `2` | NOT_APPLICABLE (target/detector outside this battery's domain) |
| `3` | UNKNOWN/INCOMPLETE (coverage incomplete, or native verdict unavailable) |

`pass` is True only when `status == 0`. **S4 does not output `status`/`pass`** (by user decision): S4 is a measurement metric whose compliance interpretation depends on project thresholds and observer/adaptation parameters.

**`include_segments_` (S1 Window / S1/S2 Road / S2 Window / S3 Window)**: default `False`. It only decides whether the continuous-segment table is published: `segment_targets`, `segment_types`, `segment_starts`/`segment_ends` (local standard time ISO), `segment_minutes`, `segment_start_true_solar`/`segment_end_true_solar` (apparent solar time AT, `HH:mm:ss`), listing only segments for targets inside the battery's domain. **All rows are QUALIFIED continuous segments, not only >30 min or failing segments** (short/<=30 min qualified segments are also listed; battery tooltips spell this out): S1 = elevation 0-45 deg; S2 = time-channel geometry 0-45 deg (luminance failures are not in the table: see luminance_fail/S2 Evidence); S3 = after the 10 deg direct-sun mask; S1/S2 Road = qualifying driver intervals (each listed interval is prohibited). **It does not change** `status`/`pass`/`over30_counts`/`max_continuous_minutes` or any other non-segment output; those always use full continuous-segment analysis. Set `True` when the segment table is needed; Summary-only keeps no segments, so even `True` gives empty tables—use Full for segment export. S4 has no segment-table input.

**`target_segments_` (same 4 S batteries, default `False`)**: only used when `include_segments_=True`. `False` keeps the old flat list in one branch; `True` publishes `segment_*` as a data tree with one branch per Annual Basis target row (branch i = `target_ids[i]`; `target_ids` are sorted unique target IDs, not detector indices). Detectors sharing a `target_id` merge into one target branch; use Annual Basis `detector_target_ids` to map a detector to its branch. In 04 there are 462 unique targets but branch order follows `target_ids`, not detector index. Out-of-domain/empty targets keep empty branches; Summary-only stays empty. S4 has no segment-table input or `target_segments_`.

#### 7.1.1 Flare Annual Basis (Flare / Results, 1 in / 9 out)

Input is only `_run_id`. Outputs:

| Output | Description |
|---|---|
| `target_ids` / `target_types` | Unique target id / type (window/driver), defining row order for all S batteries |
| `points` | Detector points (Solver `_points` order) |
| `total_minutes` / `slight_minutes` / `strong_minutes` / `max_B` | Per-detector, all-event convention (no S1–S4 rule selection) |
| `detector_target_ids` | Target id of each detector, for mapping per-detector metrics to target-level `status` |
| `report` | Run, target/detector counts, read time, result-store state |

#### 7.1.2 Flare S1 Window (2 in / 13 out)

**Rule**: GB 55016-2021 / GB/T 18091-2015 window: reflected elevation 0–45°, **no luminance gate**; a qualified continuous segment fails only when **strictly greater than 30 min** (exactly 30.0 min passes). Window targets only; driver rows get `status=2`.

Outputs: `status`, `pass`, `target_ids`, `over30_counts`, `max_continuous_minutes`, `segment_targets`, `segment_types`, `segment_starts`, `segment_ends`, `segment_minutes`, `segment_start_true_solar`, `segment_end_true_solar`, `report`. `segment_*` are populated only with `include_segments_=True`.

#### 7.1.3 Flare S1/S2 Road (2 in / 12 out)

**Rule**: S1 national and S2 Shanghai share the same driver prohibition rule: severity ≥ slight, driver's view box horizontal `|h| ≤ 30°`, vertical 0–20° upward (negative depression excluded), first-hit distance finite and ≥ minimum viewing distance (no 100 m upper limit since 1.10.0); driver qualified intervals merge continuously across days; any qualified interval prohibits. Driver targets only; window rows get `status=2`.

Outputs: `status`, `pass`, `target_ids`, `driver_prohibited`, `segment_targets`, `segment_types`, `segment_starts`, `segment_ends`, `segment_minutes`, `segment_start_true_solar`, `segment_end_true_solar`, `report`.

#### 7.1.4 Flare S2 Window (2 in / 16 out)

**Rule**: CN Shanghai 2024 window: failure = **duration channel OR luminance channel**. Duration: continuous >30 min (strictly greater; 30.0 min passes), reflected elevation 0–45°; luminance tiers use the **signed elevation from detector to first-hit face**: `[0,15°)` B ≥ 2000 cd/m², `[15,30°]` B ≥ 4000 cd/m² (equality violates), `>30°` duration only; view angle θ is not used in place of elevation; no direct-sun exemption. Window targets only; driver rows get `status=2`.

Outputs: `status`, `pass`, `target_ids`, `time_fail`, `luminance_fail`, `time_max_cont_min`, `peak_B_applicable`, `peak_B_violation`, `segment_targets`, `segment_types`, `segment_starts`, `segment_ends`, `segment_minutes`, `segment_start_true_solar`, `segment_end_true_solar`, `report`. Worst-event details are in `Flare S2 Evidence`.

#### 7.1.5 Flare S2 Evidence (1 in / 22 out)

Retains the old Annual tail S2 evidence, in the same target row order as `Flare S2 Window`; driver rows are N/A (`evidence_status=2`, numeric NaN, indices -1, strings empty).

Outputs: `target_ids`, `evidence_status` (native evidence code: 0 complete / 1 incomplete / 2 N/A / 3 unsupported), `peak_B_0_15`, `peak_B_15_30`, `worst_B`, `worst_limit`, `worst_excess_ratio`, `worst_elevation_deg`, `worst_tier`, `worst_detector`, `worst_sequence`, `worst_time_index`, `worst_time_LST`, `worst_time_AT`, `worst_first_face`, `worst_source_mesh`, `worst_source_mesh_face`, `worst_segment_start_LST`, `worst_segment_end_LST`, `worst_segment_start_AT`, `worst_segment_end_AT`, `report`.

#### 7.1.6 Flare S3 Window (2 in / 13 out)

**Rule**: German BImSchG / LAI fixed receptors: events are masked by 10° angle to the direct sun and have no CN 0–45° elevation gate; a target fails when **daily cumulative >30 min OR annual cumulative >30 h** (equality passes). Note: native Annual `standard=3` `EvaluationVerdict` intentionally stays Unknown; this battery derives `status` from native masked `max_daily_minutes`/`annual_hours` and coverage (UNKNOWN when coverage is incomplete and no failure was observed). Window targets only; driver rows get `status=2`.

Outputs: `status`, `pass`, `target_ids`, `max_daily_minutes`, `annual_hours`, `segment_targets`, `segment_types`, `segment_starts`, `segment_ends`, `segment_minutes`, `segment_start_true_solar`, `segment_end_true_solar`, `report`.

#### 7.1.7 Flare S3 Road (1 in / 9 out)

**Rule**: German FBA 2025 road screening: per detector, only driver targets fail when `L_spec = B·π/Ω_sun·fill > 30,000 cd/m²` (and `|horizontal| ≤ 30°`, native geometry metric, equality passes); window detectors get `status=2`. `noexempt_max_daily_minutes`/`noexempt_annual_hours`/`noexempt_pass` are native **all-detector** conservative no-exemption diagnostics (no 0–45° elevation gate, no 10° solar mask), **not part of road status**, and not mixed with S3 Window's LAI verdict.

Outputs: `status`, `pass`, `points`, `max_lspec_cdm2`, `s3_road_fail`, `noexempt_max_daily_minutes`, `noexempt_annual_hours`, `noexempt_pass`, `report`.

#### 7.1.8 Usage recommendations

- Connect `Flare Annual Basis` first, then the required S batteries; each S battery outputs only its domain verdict and key metrics. `status` is the main conclusion; `pass` is shorthand for `status==0`.
- Connect `Flare S2 Evidence` for S2 worst event/face/time/segment details instead of scanning dozens of outputs in the S2 main battery.
- Set `include_segments_ = True` only when segment tables are needed; it does not change `status`/`over30_counts`/`max_continuous_minutes`.
- Do not treat S3 Road `noexempt_*` as an S3 Window verdict, nor equate S3 Window LAI results with FBA road `L_spec` screening.

### 7.2 Flare HOY Glare (Flare / Results, 5 in / 15 out)

**Purpose**: query glare at one or more fractional HOYs, optionally with single-detector details and ray paths.

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` |
| `_hoys` | — | Ladybug fractional hours (0–8760 fractional form); order and duplicates preserved |
| `detail_` | false | Output single-detector details |
| `detector_` | 0 | **Read only when `detail_=True`** |
| `top_n_` | 20 | Detail row cap, also caps the number of `paths` polylines |

**Outputs**:

| Output | Description |
|---|---|
| `values` | Representative event luminance B per requested HOY per detector |
| `severity_codes` | 0 acceptable / 1 slight / 2 strong |
| `thetas` | View angle θ (degrees) of the same representative event |
| `event_counts` | Event count of the nearest catalog sample (within half a time step) for that HOY |
| `points` | Detector coordinates |
| `hoys` | Requested HOYs |
| `statuses` | `computed` / `night` / `not_computed` |
| `detail_times` / `detail_B` / `detail_theta` / `detail_severity` / `detail_distances` / `detail_faces` | Single-detector details (only with `detail_=True`) |
| `paths` | Preview polylines; first point is the detector; count ≤ previewable rows |
| `report` | Row counts, computed/night/not_computed statistics, read time |

**Usage**:

- For instants like "June 1, 12:00", use Ladybug's HOY output or compute the fractional hour manually.
- To inspect a viewpoint's ray paths, first map the viewpoint to `detector_` with **Flare Nearest Detector**, then set `detail_=True`.
- Do not set `top_n_` too large; polylines slow display.
- `statuses` replaces the old `sun_up`: `computed`/`night`/`not_computed`.
- **HOY sample matching (2026-12-20 fix)**: an arbitrary fractional `_hoys` value snaps to the nearest catalog sample within half a time step and reads that sample's event group (for a 1-minute catalog, +/-30 s: e.g. 9.70/9.85/9.77 map to 09:42/09:51/09:46). Previously only an exact +/-1e-9 h match worked, so intermediate values such as 9.77 returned no data. Duplicate samples with the same HOY are all kept; if no sample lies within half a step the status is `not_computed`. `matching_times`/details use the same nearest-sample rule.

---

### 7.3 Flare Minute Series (Flare / Results, 3 in / 8 out, Battery A)

**Purpose**: per-minute series; `indices` is the time index for surface-map batteries.

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` |
| `detector_` | 0 | Detector index |
| `dense_` | false | false = only minutes with events; true = every catalog minute |

**Outputs**:

| Output | Description |
|---|---|
| `times` | Local time ISO strings |
| `indices` | Catalog sample index; connect to Face Luminance `time_index_` |
| `hoys` | Fractional HOY |
| `values` | Maximum event B in that minute (cd/m²) |
| `thetas` | Representative event θ |
| `severities` | 0/1/2 |
| `event_counts` | Event count in that minute |
| `report` | Row count, catalog sample count, read time |

**Usage**:

- Start with `dense_=false` for event minutes; enable `dense_=true` for a complete series.
- To inspect a minute's face luminance, connect the corresponding `indices` value to Face Luminance `time_index_`.

> **Note**: Minute Series `values` is the representative event's reflected luminance B, `thetas` is the VIEW angle theta (between the view direction and the reflection ray), and `severities` is the generic theta/B 0-1-2 class; they are NOT the S1-S4 legal quantities or compliance verdicts (S1/S2/S3 use reflected elevation and S3 also the 10 deg sun mask; S4 uses Lv/TI/irradiance). Use **Flare Minute Standard** below for S1-S4 Window compliance in Minute Plot.

---

### 7.3.1 Flare Minute Standard (Flare / Results, 10 in / 7 out, read-time standard series)

**Purpose**: read one detector's per-minute S1-S4 Window compliance series. It only uses the stored EventStore / standard flags / S4 math at READ time and does not change Solver speed or results. A horizontal rule separates the base inputs (`_run_id`/`detector_`/`standard_`) from the S4 parameter block (`age_`..`model_`) on the component. Connect `series` to `Flare Minute Plot._standard_series_` to draw the standard compliance heatmap (no `_times/_values` needed).

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` (Full required; Summary-only warns and returns empty) |
| `detector_` | 0 | Detector index (per-detector view; driver target warns/empty for Window standards) |
| `standard_` | 1 | 1=S1 Window, 2=S2 Window, 3=S3 Window, 4=S4 Window |
| `age_` | 60 | S4 observer age (1-120; standard 4 only; matches S4 Window) |
| `lv_threshold_` | 500 | S4 Lv reporting threshold (cd/m2; standard 4 only) |
| `adaptation_mode_` | 0 | S4 background preset (0=1000, 1=5, 2=10 cd/m2) |
| `adaptation_Lb_` | 0 | S4 custom Lb override (>0 wins) |
| `exempt_direct_sun_` | false | S4 direct-sun dominance exemption (needs packed scene; standard 4 only) |
| `pigmentation_` | 0.5 | S4 CIE 146 pigmentation p (0-1.2) |
| `model_` | 0 | S4 0=CIE 146:2002 / 1=Holladay/Hassall |

**Outputs**: `series` (Goo for Minute Plot), `times`, `indices`, `codes`, `values` (S4 Lv; 0 for S1-S3), `flags` (bit 1 qualified, 2 time>30, 4 luminance fail, 8 day>30, 16 annual>30 h, 32 raw exceeded, 64 exempted), `report`.

**Standard codes**:

| Standard | code |
|---|---|
| S1 Window | 1 = qualified segment <=30 min; 2 = qualified segment >30 min (FAIL contributor) |
| S2 Window | 1 = time qualified <=30 min; 2 = time >30 min; 3 = luminance fail; 4 = time >30 min and luminance fail |
| S3 Window | 1 = qualified after 10 deg mask, day <=30 min; 2 = qualified, day >30 min (annual >30 h in flags bit 16) |
| S4 Window | 1 = Lv <= threshold; 2 = Lv > threshold (exceeded); 3 = direct-sun exempted |

**Target mapping**: this series is per DETECTOR. Annual S batteries merge detectors sharing one `target_id` and sort unique `target_ids`; `report` lists this detector's `target_id`, Annual target row and shared-detector count. 04 has 462 unique targets but ordering follows `target_ids`, so use Annual Basis `detector_target_ids` to map a detector to its branch/target row.

---

### 7.4 Flare Face Luminance Map (Flare / Results, 8 in / 4 out, Battery B; renamed from Flare Face Luminance in 1.6.1)

**Purpose**: single-detector, single-instant per-face reflected luminance, with a false-color copy in the Rhino viewport; since 1.7.0 supports disk integration and sun-ray tracing.

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` |
| `detector_` | 0 | Detector index |
| `time_index_` | 0 | Catalog sample index from Minute Series `indices` or **Flare Solar Time Index** |
| `colormap_` | 0 | 0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo |
| `use_log_` | true | log10 normalization |
| `min_value_` / `max_value_` | 0 / 0 | Fixed range when `max_value_ > 0` |
| `show_rays_` | false | **1.7.0**: draw detector → reflection point → that instant's sun-center rays (clipped at horizon) |

**Outputs**:

| Output | Description |
|---|---|
| `face_luminances` | Peak B (cd/m²) per source face; 0 = no specular path |
| `contributing_faces` | Number of faces with a path |
| `report` | Run, detector, instant, face count, query time, disk integration/ray segments |
| `mesh` | False-color copy (bakeable) |

**Display**:

- Colors use the selected ramp (default Inferno, log10); faces without paths are neutral grey.
- The mesh comes from the result's `SourceMeshes`; **do not connect `_meshes` again**.
- At one instant only faces whose mirror direction falls inside the solar disk are nonzero; sparse output with disk integration off is a **physical fact**.
- With Settings `disk_integration_` on and a re-solve, `mesh` keeps the scene as a neutral-grey base and adds a **tessellated circular/elliptical solar-disc patch** per reflected path (24 sectors × 4 rings, 97 vertices per path; uniform interior with an antialiased 18% rim and a tiny lift toward the detector to avoid z-fighting). It shows the true ~`d×0.0093 m` solar-disc image (diameter = 2·d·tan(0.266°)/cos i), not one small panel; the disc shape comes directly from the display mesh, so **you do not need to subdivide the solver mirror mesh further just to make the sun round**.
- With `enable_ggx_=True`, rough faces add continuous luminance bands so bead-blasted/brushed walls are no longer sparse.
- `disk_integration_` is a **solve-time** setting: turn it on in Settings and re-run with Solver `_run=True`; flipping only the switch does not change a cached `run_id` (when inputs change and `_run=False`, Solver now clears the stale `run_id` instead of showing old results). Reopening a GH file does not restore the previous session's `run_id`; templates hide input mesh previews, so no grey glass mesh appears without new results, and after re-solving the Face map colors by solar-disk footprint/sun spot.
- **Preview clipping fix (1.12.4 this round)**: Face Luminance has no geometry inputs and hides its `mesh` output, so the old `GH_Component.ClippingBox` returned an empty box; its false-color mesh entered the viewport depth range only when upstream P1 mesh preview was visible, and disappeared when upstream preview was off even with the battery preview on. Now `Flare Face Luminance Map` / `Flare Annual Face Glare Map` / `Flare Heatmap` override `ClippingBox` to union their own painted mesh (and rays) bbox into the preview depth range. Result: colored reflectors and neutral-grey occluders are **controlled only by the Face battery's own right-click Preview toggle**, not by upstream geometry previews; templates hide input mesh/point/vector previews by default to avoid duplicate grey meshes.
- **Preview toggle hint**: right-click `FlareFaceLumMap` → **Preview** toggles this battery's false-colour mesh in the Rhino viewport; right-click `FlareAnnualFaceGlareMap` → **Preview** toggles the annual per-face severity map (04 leaves it off by default; enable it and turn the `FlareFaceLumMap` preview off to compare). Both component tooltips and the note panels beside them in 04 state this explicitly.
- **P1 disk integration and the 04 template**: the original P1 glass faces are 40×100 m / 24×100 m quads; at 30 m the 0.266° sun image is only ~0.3 m in diameter. The old 3×3-per-source-triangle vertex field could only produce a blocky blob on coarse geometry (0–a few vertices coloured) and would require impractically dense solver geometry to become round. All 7 example templates subdivide the main tower south (40×100 m) and east (24×100 m) facades into **1.0×1.0 m panels (6,400 quads total)**, preserving plane and orientation, so Face Glare can paint the disc footprint by panel; Face Luminance now renders a 24×4 tessellated **round/elliptical disc patch** per path independent of triangle density. With `disk_integration_` on and re-solved, measured Face Luminance report is `1 reflected path(s), 97 vertices in tessellated solar-disc patches` (detector 0, Jan 1 12:00) and `FlareAnnualFaceGlareMap` (detector 0) contributing faces rise from 221 (disk off) to 283 (disk on). **All 7 example templates** use the same 1.0 m subdivided tower glass panels (6,400 quads) to avoid downstream display/calculation issues from the minimal 2-face glass mesh. `show_rays_` and `Flare Reflected Sky Probe`/Sky Disc Viewer remain available for rays and the reflected sky disc.

**Usage**:

- Find times via Minute Series `indices` or **Flare Solar Time Index** `time_index`.
- For continuous animation, drive frames with `dense_=true` Minute Series.

---

### 7.5 Flare Annual Face Glare Map (Flare / Results, 4 in / 4 out, Battery C; renamed from Flare Face Glare in 1.6.1)

**Purpose**: per-face glare severity (annual/single detector/selected mode), colored in the viewport with the selected ramp.

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` |
| `detector_` | -1 | -1 = worst over all detectors; ≥0 = specified detector |
| `mode_` | 1 | 0 = all reflections; 1 = slight+strong; 2 = strong only |
| `colormap_` | 0 | 0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo; clamped with Warning |

**Outputs**:

| Output | Description |
|---|---|
| `face_severities` | Per source face: 0 none / 1 acceptable / 2 slight / 3 strong |
| `contributing_faces` | Faces kept by `mode_` |
| `report` | Detector/mode/face counts/color statistics, disk integration and face-map mode |
| `mesh` | Vertex-colored copy of source faces, bakeable/renderable; faces without paths are neutral grey |

**Display**: codes 1–3 map to the selected ramp at `code / 3`, not fixed green/orange/red. The mesh comes from the result's `SourceMeshes`/`SourceFaces`; do not connect `_meshes` again. If budget degradation made the map an all-detector worst map, specifying `detector_≥0` emits a Warning and uses `detector_=-1` results. **Right-click this component → Preview** toggles its false-colour viewport display (independent of upstream mesh preview; 04 has a note panel and leaves this preview off by default). In 04, `detector_` comes from `Flare Nearest Detector` (shared with `FlareFaceLumMap` and `Flare Minute Series`).

**Disk integration (1.7.0)**: with Settings `disk_integration_ = True`, every event paints all source faces covered by the solar-disk image with its severity, greatly reducing grey holes (Template01 detector 1951: contributing faces 1,016 → 1,170, hole triangles 94 → 21, remaining at region-boundary notches); face-map memory is unchanged and the solve is about +0.5 s. Requires a **re-solve**; report shows `Disk integration: on/off`.

**Usage**:

- Whole-building worst faces: `detector_=-1`, `mode_=1`.
- Strict exceedance faces: `mode_=2`.
- The mesh also comes from `SourceMeshes`; no `_meshes` connection needed.

---

### 7.6 Flare S4 Window / Flare S4 Road (Flare / Results, 8 in / 14 out each)

**Purpose**: CIE 146:2002 / Holladay (1927) / Hassall (1991) disability-glare measurements: equivalent veil luminance `Lv`, threshold increment `TI`, reflected irradiance, exceedance minutes, daily raw/net/exempt, receiving-surface projection. 1.12.0 splits old `Flare Disability Glare` into **Window** and **Road** batteries sharing one implementation, filtering detectors only by `_target_types`:

- **S4 Window**: valid values for window detectors only; driver rows output NaN (`projection_status = -1`). Default `age_=60`, `adaptation_mode_=0` (urban daytime Lb=1000), `exempt_direct_sun_=False`, matching Summary preset #7.
- **S4 Road**: valid values for driver detectors only; window rows output NaN (`projection_status = -1`). Default `age_=40`, `adaptation_mode_=1` (road Lb=5), `exempt_direct_sun_=True`, matching the Summary driver preset.
- **No pass/status output**: S4 compliance interpretation depends on project thresholds and observer/adaptation parameters, so only measurements are reported; compare `max_Lv`/`exceeded_minutes`, etc. against project limits yourself.

Inputs (8, same as old Disability): `_run_id`, `age_`, `lv_threshold_`(500), `adaptation_mode_`(0/1/2 = 1000/5/10 cd/m²), `adaptation_Lb_`(0=preset, >0 overrides), `exempt_direct_sun_`, `pigmentation_`(0.5), `model_` (0 = CIE 146:2002; 1 = Holladay/Hassall).

Outputs: `max_Lv`, `max_TI`, `peak_irradiance`, `exceeded_minutes`, `exceeded_pct`, `points` (full detector order), `exempted_minutes`, `report`, `max_daily_exceeded_minutes` (net), `raw_exceeded_minutes`, `max_daily_raw_exceeded_minutes`, `max_daily_exempted_minutes`, `peak_projected_irradiance`, `projection_status` (0 complete / 1 unavailable / -1 out of domain).

**Conventions**: `model_=0` is the general CIE 146:2002 formula (age/pigmentation apply); `model_=1` is Holladay/Hassall `Lv = 10·E_glare/θ²` (θ clamped `[1.5°,60°]`, age/pigmentation ignored and noted in the report); `TI` uses CIE 31 / EN 13201 piecewise form; multiple paths at the same `(detector, instant)` contribute their own θ then add `Lv`; all parameters are read-time parameters, dragging updates without re-tracing; direct-sun exemption batch-traces on demand and uses the same simplified comparison in Holladay mode. Summary-only supports the seven canonical presets only (`stride=1`).

**Usage**:

- International glazing disability glare: S4 Window, `lv_threshold_=500`, `age_=60`, `adaptation_mode_=0`.
- Australian/Sydney DCP comparison: `model_=1` (Holladay/Hassall).
- Driving/road scenes: S4 Road (default Lb=5, age=40, exemption on; adjust per project).
- Comparing with CN 30-min continuous or LAI 30 min/day: inspect `max_daily_exceeded_minutes` and `Flare S3 Window` `max_daily_minutes`/`annual_hours`.

### 7.7 Flare Nearest Detector (Flare / Results, 2 in / 4 out)

**Purpose**: given a viewpoint/camera position, find the nearest detector index for HOY details or face-map batteries.

| Input | Description |
|---|---|
| `_run_id` | Solver `run_id` |
| `_point` | Query point (usually viewpoint/camera) |

**Outputs**:

| Output | Description |
|---|---|
| `detector_` | 0-based index of nearest detector; unknown/empty → -1 |
| `distance` | Distance to that detector (model units) |
| `point` | Detector coordinates |
| `report` | Run, point index, target name, distance, coordinates, result-store usage |

**Usage**:

```text
Solver.run_id ─┐
               ├─► Flare Nearest Detector ── detector_ ──► HOY.detector_
Viewpoint ─────┘                                      └──► Face*.detector_
```

- Detector order is Solver `_points` input order.
- Unknown `run_id` or empty point does not silently output detector 0; it returns `-1` plus an error message.

### 7.8 Flare Heatmap (Flare / Results, 6 in / 2 out)

**Purpose**: generic scalar false-color mapping of arbitrary `values` onto an input `mesh`, producing a vertex-colored mesh ready to bake/render. Independent of Solver/`run_id`; palette lookup and mesh copy are all in C#.

| Input | Default | Description |
|---|---|---|
| `_values` | — | Scalar list; length = vertex count → per-vertex, = face count → per-face, = 1 → uniform |
| `_mesh` | — | Base mesh; topology/geometry preserved |
| `colormap_` | 0 | 0 Inferno, 1 Viridis, 2 Cividis, 3 Turbo; out-of-range clamps |
| `use_log_` | false | log10 for luminance/Lv and wide-range data; else linear |
| `min_value_` | 0 | Fixed lower bound; only used when `max_value_ > 0` |
| `max_value_` | 0 | Fixed upper bound; 0 = auto range from finite values |

**Outputs**:

| Output | Description |
|---|---|
| `mesh` | False-color copy; per-face mode duplicates vertices so each face color is independent |
| `report` | Value count, mapping, palette, normalization, range, invalid/negative counts, mesh size, elapsed time |

**Rules**:

- `NaN` / `Infinity` are excluded from the range and painted neutral light grey `#E2E5E8`.
- Log normalization uses `log10` with a default floor of `1.0` (`1e-3` when the whole dataset is <1); negative values clamp to the floor.
- Per-face mode fits `Flare Surface Sampler`'s "one face per point" mesh; per-vertex fits ordinary Mesh vertex data.
- Preview uses unlit `DrawMeshFalseColors`; the output pin itself hides preview to avoid double painting; Bake still returns the complete vertex-colored mesh.
- All four LUTs are 256-level sRGB; default Inferno suits luminance/glare intensity, Viridis suits durations/ratios, Cividis suits publication/color-vision review, Turbo replaces traditional Jet.

```text
Flare Surface Sampler.mesh ───────────────► Flare Heatmap._mesh
Flare Surface Sampler.points ─► List Length ─► Series.Count
Series ───────────────────────────────────► Flare Heatmap._values
```

---

### 7.9 Flare Solar Time Index (Flare / Setup, 6 in / 5 out, 1.7.0)

**Purpose**: convert "year/month/day/hour/minute" into the run's catalog sample index, directly feeding Battery B (Face Luminance Map) `time_index_`. Minute Series `indices` is the other path, **it has no input pin accepting `time_index`**.

| Input | Default | Description |
|---|---|---|
| `_run_id` | — | Solver `run_id` (determines catalog) |
| `_year` | 0 | Local year; 0 = run year |
| `_month` | 1 | 1–12 |
| `_day` | 1 | Day of month |
| `_hour` | 12 | 0–23 |
| `_minute` | 0 | 0–59 |

**Outputs**: `time_index`, `timestamp` (ISO local time), `hoy`, `found`, `report`.

- `found=False` means that minute is not in the catalog (night, below `min_altitude_`, or between samples); it still returns the **nearest sample** with Δ minutes in the report for inspection.
- Tolerance = half the median step + 1 s (default 1 min step → 31 s), so integer-minute inputs do not falsely report false when samples fall at :30 seconds.
- Measured Template01: 2001-12-09 12:45 → `time_index = 249,925`, `found=True`, Δ 0.0 min.

---

## 8. Analyze and Examples Components

8.1–8.3 are **completely independent** of Solver/`run_id`; they do single-point reflected-sky analysis without the native library. 8.4 is the template-insertion prototype.

### 8.1 Flare Reflected Sky Probe (Flare / Analyze, 9 in / 4 out)

**Purpose**: single-sample-point reflected-sky analysis: adaptive facade subdivision, two-segment occlusion, solar-band clipping, Oklch time/season coloring. Independent of Solver, `run_id` or `flare_ffi.dll`; re-solves immediately on input changes, typically 10–50 ms.

| Input | Default | Description |
|---|---|---|
| `_meshes` | — | Reflective facade meshes (glass/metal curtain wall) |
| `_point` | — | Single sample point (viewpoint); one point per analysis |
| `_location` | — | Flare Location output, or text `"lat,lon,tz"`, or `"year,lat,lon,tz"` |
| `_occluders` | empty | Optional occluders (neighboring buildings, overhangs, louvers); do not reflect |
| `projection_` | 0 | 0 = azimuthal equidistant; 1 = stereographic; passed as viewer default only, does not change analysis geometry |
| `check_sky_occ_` | true | Check "facade → sky" second-segment occlusion; off shows theoretical maximum |
| `subdiv_deg_` | 3.0 | **Maximum angular size** (degrees) of reflection-leaf triangles, clamped 0.5–10; smaller = finer color/occlusion, more fragments, slower. 3.0 is interactive default, 0.5–1.0 high accuracy; the 45° boundary is exact and independent of this value |
| `color_scheme_` | 0 | 0 = A; 1 = B; 2 = C; clamped 0–2 |
| `deg45` | false | CN national window-glare filter: keep colored risk classes only when the **hit point → detector** incoming elevation is 0–45° (not reflected-sky direction elevation) and inside the solar declination band, correct for tilted facades; the rest becomes neutral grey; **no continuous-duration requirement**. Dome Viewer `show_grey_` controls grey fragments and grey rays; Disc HUD draws only the filtered band |

**Outputs**:

| Output | Description |
|---|---|
| `facade_mesh` | Subdivided facade with the same vertex colors as the viewers; out-of-band/below-horizon are neutral grey, occluded parts removed. With `deg45=True`, >45° parts also become grey, but the mesh keeps full geometry |
| `has_glare_risk` | Whether any in-band fragment (risk face) exists; with `deg45=True`, counts only the CN 0–45° band |
| `report` | Projection, point, location, triangles before/after subdivision, in-band/out-of-band/below-horizon fragments, risk faces, risk window, elapsed time |
| `visset` | Result reference: sample point, location, fragments, risk faces; consumed by both viewers |

**Color schemes** (selected by `color_scheme_`; facade/HUD/dome share the same colors):

- **A (0, default)**: Oklab nine-anchor bilinear; winter deep blue/purple, spring/autumn teal/magenta, summer bright yellow/orange-red.
- **B (1)**: Oklch cool/warm hue × lightness diagonal; winter blue → spring/autumn green → summer orange-red, bright morning, deep evening.
- **C (2)**: Oklab opponent orthogonal plane; `a*` green→red encodes time, `b*` blue→yellow encodes season.

**Geometry conventions**:

- Quads split along the shorter diagonal, consistent with Solver `ScenePacker`.
- Single-layer open facade normals auto-flip toward the sample point; grazing (`|N·d| < 1e-5`) skipped.
- Adaptive quadtree: split a leaf triangle when its reflection angular span > `subdiv_deg_`; default 3° keeps historical depth cap 5, `subdiv_deg_ < 3°` raises cap to 7 (0.5–2.9° high-precision mode).
- Two-segment occlusion: `point → face centroid` and `centroid → reflection direction`.
- Solar band clipped exactly at equivalent declination `±23.705°`.
- With `deg45=True`, clipping uses the hit point's incoming elevation relative to the detector: `z-hit ≥ 0` and `z-hit ≤ horizontal distance` keeps risk colors; everything else (inside or outside the solar band) becomes neutral grey; this boundary is independent of `subdiv_deg_` and of facade tilt because it uses the true incoming direction.
- `facade_mesh` and viewport preview keep complete geometry (including grey context); `deg45` does not delete any area that can reflect sky.

**Usage**:

- Connect `visset` to Sky Disc Viewer / Sky Dome Viewer; `facade_mesh` can also be previewed/baked directly.
- To answer "does this viewpoint have risk over the year?", inspect `has_glare_risk` and the risk window in `report`.
- Changing `color_scheme_` rebuilds facade, HUD and dome colors together.

---

### 8.2 Flare Sky Disc Viewer (Flare / Analyze, 14 in / 1 out)

**Purpose**: draw a **screen-locked** reflected-sky disc HUD in the Rhino viewport: disc + 64×16 color matrix + reference lines + title + text. The HUD does not rotate/scale with the model.

| Input | Default | Description |
|---|---|---|
| `_visset` | — | `visset` from Flare Reflected Sky Probe |
| `disc_size_` | 0.26 | Disc diameter as fraction of viewport short side, clamped 0.05–0.90 |
| `anchor_x_` | 0.82 | Normalized screen anchor; 0 = left, 1 = right |
| `anchor_y_` | 0.18 | 0 = top, 1 = bottom |
| `projection_` | -1 | -1 = use analysis projection; 0 = equidistant; 1 = stereographic |
| `text_scale_` | 1.0 | Text height multiplier, 0.5–3.0 |
| `legend_width_` | 0.9 | Color matrix width / disc diameter, 0.3–1.5 |
| `legend_height_` | 0.28 | Color matrix height / disc diameter, 0.08–0.50 |
| `show_title_` | true | Show location/projection/risk title |
| `show_hours_` | true | Show hour labels |
| `show_seasons_` | true | Show solstice/equinox arcs |
| `show_rings_` | true | Show elevation rings and labels |
| `show_legend_` | true | Show continuous color matrix and scale |
| `background_` | true | Show translucent white card |

Output `report`: result revision, fragment count, in-band/risk faces, display settings, HUD bitmap size.

**Usage and notes**:

- The HUD is drawn in the **Rhino viewport**, not the Grasshopper canvas; GH panels covering the viewport may hide it.
- Default anchor is upper right. On narrow Rhino windows lower `anchor_x_` to 0.55–0.65 or maximize the viewport.
- Connect `visset` first, then adjust `disc_size_`/`anchor_*`; change `color_scheme_`/`deg45` on Sky Probe. With `deg45=True` the HUD draws only CN 0–45° in-band fragments; grey does not enter the disc.
- In Rhino 9's D3D pipeline the old `DrawSprite` does not show; the 1.9.0 Rhino 9 build uses `DrawBitmap`; if HUD is missing, verify the `rh9_1` package is installed and check viewport/anchor.
- `misc\manuals\` in the package contains the full guides; see §2.1.

---

### 8.3 Flare Sky Dome Viewer (Flare / Analyze, 13 in / 3 out)

**Purpose**: place the same reflected-sky fragments on a 3D celestial dome, drawing horizon/elevation rings, meridians, season arcs, hour analemmas, solar-band boundary and labels.

| Input | Default | Description |
|---|---|---|
| `_visset` | — | Sky Probe `visset` |
| `dome_radius_` | 0 | 0 = 1.2 × scene bounding-box diagonal; can be set manually |
| `dome_center_` | unconnected | Unconnected = analysis sample point |
| `opacity_` | 1.0 | 1.0 = exact per-vertex false color; 0.05–0.999 = old translucent shell (blends background) |
| `text_scale_` | 1.0 | Label multiplier, 0.5–3.0 |
| `show_shell_` | true | Horizon/elevation rings, meridians |
| `show_seasons_` | true | Solstice/equinox arcs |
| `show_analemmas_` | true | Hour analemmas |
| `show_band_` | true | `±23.705°` solar-band boundary |
| `show_labels_` | true | Azimuth/hour/season/elevation labels |
| `show_grey_` | false | Also draw grey fragments and grey rays; with `deg45=True`, grey includes >45°, out-of-range incoming elevation and out-of-band areas; the set grows with filtering |
| `show_rays_` | false | Sample tracking paths **per connected colored/grey filled region**: detector → region sample → dome; small colored patches are no longer diluted by large faces; independent of `subdiv_deg_`; below-horizon parts clip at the horizon |
| `ray_density_` | 0 | Samples per connected filled region (0–16): 0 = simplified contour corners; 1 = area centroid; n ≥ 2 = n approximately uniform region samples; grey regions sampled only when `show_grey_=True` |

**Outputs**:

| Output | Description |
|---|---|
| `dome_mesh` | Vertex-colored dome fragment mesh, bakeable/renderable |
| `dome_curves` | Horizon/elevation rings/meridians/season arcs/analemmas/band boundary curves |
| `report` | Result revision, radius, center, fragment count, color-group count |

**Usage**:

- The dome is fixed with world Z up; you can enter the dome and look up.
- Default `opacity_=1` uses per-vertex false color, sharing the facade/disc palette, unlit, seamless, same color on both sides.
- Lower `opacity_` to 0.05–0.999 only when a see-through dome is needed; colors blend with background and show quantization seams.
- With `show_rays_=True`, paths are drawn per **connected colored/grey filled region**, not per source face:
  1. Detector (Sky Probe `_point`) → region sample point;
  2. Sample point → along the local reflection direction to the dome.
- `ray_density_` controls samples per region: 0 = contour corners; 1 = area centroid; n ≥ 2 = approximately uniform region samples. Even if a large face contains only a small colored/grey patch, that patch gets its own rays independently.
- With `show_grey_=False` only colored risk-region rays are drawn; `show_grey_=True` also draws grey-region rays. When `deg45=True` enlarges grey regions, the grey ray set grows accordingly.
- Paths clip at the **horizon plane**: if any segment enters below the horizon, it is drawn only to the intersection, never extended downward. In-band paths use accent colors; out-of-band above-horizon paths use grey; below-horizon source fragments with paths crossing the horizon show the visible part in light grey. Off by default; these lines are viewport diagnostics only and do not enter `dome_mesh`; `report`'s `source triangles, segments` count visible path source triangles and clipped visible segments.
- Even with zero in-band fragments, shell/curves/labels are still drawn.
- `dome_mesh` can be baked to a Rhino mesh; `dome_curves` to curves.

---

### 8.4 Flare Examples (Flare / Examples, 0 in / 1 out, prototype)

**Purpose**: right-click menu lists all `.ghx` / `.gh` templates in the installed package's `templates/`; selecting one **merges** its wired components into the current GH canvas.

**Inputs/outputs**: no inputs; output `template_path` is the path of the last inserted template.

**Package templates in 1.12.7 (8: the first 7 match the 1.12.4 scenarios, plus TemplateOPPO)**:

| Menu/file | Scenario | Contents |
|---|---|---|
| `01 Window Compliance` (`01_Window_Compliance.ghx`) | 12.1 annual facade compliance | All 462 P1Solid green window points + Solver (window, `summary_only_=False` Full, full year) + Annual Basis, S1/S2/S3 Window, S2 Evidence, S4 Window; adds the S1-S4 Window minute-compliance chain: Viewpoint (default 4th window point, detector 3) -> `Flare Nearest Detector` -> `Flare Minute Standard` (`standard_` slider 1=S1 / 2=S2 / 3=S3 / 4=S4 Window) -> `Flare Minute Plot._standard_series_`; optional `include_segments_` |
| `02 Driver Glare` (`02_Driver_Glare.ghx`) | 12.2 driver glare | All 445 red driver points + Solver (driver, `summary_only_=False` Full, full year) + S1/S2 Road, S3 Road, S4 Road; **pass visualization**: driver points -> `Dispatch` (pattern = S1/S2 Road.pass) -> two `Dot Display` batteries, green = PASS, red = FAIL; glass and occluder meshes stay visible (`Hidden=False`) so the urban context is shown |
| `03 Single Instant` (`03_Single_Instant.ghx`) | 12.3 single-instant study | **Period fixed to 1 January (months=[1], days=[1])**; three residential facades built as Breps from P1_solid mesh faces, offset **0.01 m** outward along their normals so sampled points / Heatmap preview never coincide with the wall meshes -> `Flare Surface Sampler`; glass and 28 occluders stay visible and the HOY Glare component Preview is hidden (outputs unchanged) -> (`grid_size_` slider, **default 2 -> 900 points**; `max_points_=2000`) -> Solver points/eye/axes/normals; Viewpoint -> Nearest Detector -> HOY (`detail_=True`; **HOY slider 0-24 h**, default 10.85 = Jan 1 ~10:51; any arbitrary HOY snaps to the nearest 1-minute catalog sample within half a time step, e.g. 9.77 -> 09:46); **HOY `values` directly to `Flare Heatmap._values`, `Surface Sampler.mesh` to `_mesh`** |
| `04 Face Maps` (`04_Face_Maps.ghx`) | 12.4 per-face luminance/glare maps | All 462 green window points; main tower south/east glass facades subdivided into **1.0 m panels (6,400 quads)**; `Viewpoint -> Flare Nearest Detector.detector_` drives `FlareAnnualFaceGlareMap`, `FlareFaceLumMap` and `Flare Minute Series`; `Flare Minute Series` (`dense_=True`) `indices` feed a **List Item** whose Index is the `time_index_` slider (default 248 = Jan 1 ~12:00); `Minute Series.times/values` feed `Flare Minute Plot`; `FlareAnnualFaceGlareMap` (`mode_=0`, Preview off) and `FlareFaceLumMap` (Preview on) each have a Preview note panel; `disk_integration_` Toggle in Location & Settings **defaults to True**; Face Luminance `show_rays_` default True |
| `05 Sky Disc Dome` (`05_Sky_Disc_Dome.ghx`) | 12.5 reflected sky disc/dome | No Solver; preview batteries use **one green detector** (`P1_residential_1A_north_0001`) + P1 glass/occluders; glass, occluders and Sample point (1) stay visible (`Hidden=False`), and a panel next to the point notes that it can be dragged in the Rhino viewport to preview reflections at different positions; Sky Probe (`deg45=True`) -> Sky Disc Viewer + Sky Dome Viewer with `show_grey_=True`, `show_rays_=True`, `ray_density_=16` |
| `06 City Summary` (`06_City_Summary.gh`) | 12.6 city-scale annual summary | Uses the paper's City of London 4B faceted sealed scene: 54 glass meshes + 820 occluder meshes (89,316 triangles) + the paper sampling points `exp4_receptors.csv` (57,046 receptors: 54,594 window + 2,452 driver; target id = receptor id); year 2001, 51.5113 N / -0.0836 W, UTC+0, `min_altitude=0`, material `lowe_16|fresnel_schlick|0.16`, `summary_only_=True`, full year (Period unconnected); Annual Basis, S1/S2/S3 Window, S1/S2 Road, S3 Road, S4 Window/Road, Face Glare Map (`mode_=0`); glass and occluders visible for urban context |
| `Template SolverAll` (`Template_SolverAll.gh`) | Full solver showcase (formerly Template01, subsumes old 05/07/08/10/minimal) | All 907 P1Solid detectors (window+driver, Full); **Period input unconnected = full year** (the Jan 1 Flare Period was removed); main tower glass facades subdivided into **1.0 m panels (6,400 quads)**; complete S1-S4 Window/Road batteries + S2 Evidence + Solar Time Index -> HOY detail / Face Luminance + Minute Series + Face Glare; adds Point (Viewpoint) -> Nearest Detector -> `Flare Minute Standard` (`standard_` 1-4) -> `Flare Minute Plot` standard-compliance chain; `disk_integration_` Toggle default False; "Folded variants" panel |
| `TemplateOPPO` (`TemplateOPPO.gh`) | OPPO case (self-contained) | Four facade Breps (all geometry/curves internalized; no external 3dm) -> `Flare Surface Sampler` (grid 5, 1,520 points) -> Solver (full year); includes Annual Basis, S2 Window, Minute Series/Minute Plot, Face Luminance, Nearest Detector, Solar Time Index and Sky Disc; `Flare S2 Window.status` is reordered to detector order through Annual Basis `detector_target_ids` + `Member Index` + `List Item` before feeding `Flare Heatmap`, with `Surface Sampler.mesh` as the display mesh |

01/02/03/04/05 geometry and detectors are read from `P1_solid.3dm` / `P1_scene.json` (green layer `Receptors` = 462 window, red layer `Roads` = 445 driver); 06 reads the London 4B faceted scene JSON and `exp4_receptors.csv` (read-only); `TemplateOPPO.gh` internalizes all geometry, curves and input data in the .gh file and needs no external file; all P1 templates use the main tower south/east glass subdivided into 1.0 m panels (6,400 quads). Input mesh/point/vector previews are hidden by default (`Hidden=True`) **except: 02 Driver Glare, 03 Single Instant and 05 Sky Disc Dome keep glass/occluders (plus 05 Sample point) visible, and 06 City Summary keeps London glass/occluders visible for urban context**; result face maps are drawn by each Face battery's own Preview toggle, 04/Template_SolverAll enable only Face Luminance Preview by default and leave `FlareAnnualFaceGlareMap` Preview off. 01/04 P1 detector points already use the P1_solid/P1_scene `facade_offset_m=0.01` outward offset (e.g. 1A north wall y=-29.99 vs plane y=-30, 1B west x=49.99 vs x=50, 1C north y=-119.99 vs y=-120); all 907 points were verified to be 0.01 m outside the walls. Templates use automatic bounds-based layout verified to **0 object overlaps, 0 group overlaps**; default `_run=False` (05 has no Solver); inspect Settings/location/geometry before enabling `_run`.

**Usage**:

1. Place the **Flare Examples** component;
2. Right-click → **Examples** → choose a template;
3. Template objects and wires appear on the current canvas; selecting the same template again inserts another copy;
4. Check Settings, location and detectors, then set Solver `_run` to True.

**Prototype limitations**:

- **No Undo**: save the current document before inserting; the template uses a fixed `+40,+40` offset and may overlap existing objects.
- Only scans the installed package's `templates/`; no remote downloads. Components are referenced by GUID, so a compatible Flare must be installed.
- Template menu resolves the installed Yak package directory first (`proxy.Location`/package path), independent of Rhino's current working directory; on machines with only old components templates may show unrecognized objects; install 1.12.7+ package.

---

### 8.5 Flare Minute Plot (Flare / Analyze, 9 in / 6 out, prototype; standard compliance mode)

**Purpose**: draw `Flare Minute Series` per-minute results as an **annual heatmap mesh**. Layout follows Ladybug HourlyPlot (365 days × 24 hours), extended on Y to 1440 minutes, and **only generates cells that have catalog data**:

```text
X = day of year (365 or 366 columns)
Y = minute of day (1440 rows) or hour (24 rows in hourly mode)
Each cell = 1 minute / 1 hour
Night, not_computed and non-catalog minutes have no data rows → no cell generated
```

The mesh **is not rectangular**: summer daytime has many cells, winter fewer; night is deleted entirely, no large grey area.

**Inputs**:

| Input | Default | Description |
|---|---|---|
| `_times` | — | `Flare Minute Series.times` (may be left empty when `_standard_series_` is connected) |
| `_values` | — | **Accepts** `values` / `thetas` / `severities` / `event_counts`; type auto-detected from the connected output name (ignored in standard mode) |
| `_standard_series_` | — | **1.12.4 supplement**: connect `Flare Minute Standard.series` for S1-S4 Window compliance mode (standard title, palette/legend, code counts and target-mapping report; mutually exclusive with legacy series inputs) |
| `hourly_` | false | Aggregate hourly (each cell takes that hour's max B/θ/severity/event_count); overall image size unchanged, 60 minute cells merge into 1 hour cell |
| `x_size_` | 1825 | Overall mesh width (model units); default 365 days × 5 units |
| `y_size_` | 0 | Overall height; 0 = automatic minute scale (~1440), **hourly mode keeps the same height** |
| `reverse_y_` | false | true = 00:00 at top, 23:59 at bottom |
| `max_value_` | 0 | Fixed upper bound for continuous B/θ maps; 0 = automatic. Ignored for discrete maps |
| `origin_` | world origin | Heatmap lower-left corner |

**Outputs**:

| Output | Description |
|---|---|
| `mesh` | False-color mesh containing only data cells; bake/render/export directly |
| `labels` | Title, hour labels (every 3 hours), month labels |
| `legend_mesh` | Continuous color ramp or discrete swatches |
| `legend_labels` | Legend title and value/level labels |
| `grid` | 13 month divider lines (vertical) + 25 hour divider lines (horizontal) |
| `report` | Year, day count, row count, valid cells, omitted cells, dimensions, series type, elapsed time |

**Automatic `_values` type detection**:

| Connected output | Colors | Legend |
|---|---|---|
| `values` | B continuous ramp `sqrt(B/Bmax)` | `B (cd/m²)` continuous |
| `thetas` | θ continuous ramp | `θ (deg)` continuous |
| `severities` | 0/1/2 blue/green/orange | `Severity` 3-level discrete |
| `event_counts` | Discrete count colors | `Event count` discrete (up to 0–7+) |

Type is determined by the `Name/NickName` of the output connected to `_values`; connect directly from `Flare Minute Series`, not through Relay/Panel, otherwise it falls back to B.

**Standard compliance mode (`_standard_series_`)**: with `Flare Minute Standard.series`, cells use the standard code palette with a fixed discrete legend/title:
- S1: 1 blue = qualified <=30 min; 2 red = qualified segment >30 min;
- S2: 1 blue = time <=30 min; 2 orange = time >30 min; 3 red = luminance fail; 4 purple = time >30 min + luminance fail;
  - S2 failure is the OR of the time channel (>30 min) and the luminance channel. The minute plot shows the actual violating class: a luminance-failing minute that already lies inside a >30 min time-channel run is purple code 4 (it does not extend the occupied time interval); a luminance failure outside a >30 min run appears as red code 3. Measured on 01 template detector 3: 23,059 S2 rows = code 1 463, code 2 22,399, code 4 197, code 3 0, while the S2 Window battery reports luminance_fail=True and peak_B_violation=4486.75 cd/m2; all 197 luminance-violating minutes lie inside the >30 min intervals, so the interval outline matches S1 but the classes differ.
- S3: 1 blue = qualified (day <=30 min); 2 red = qualified day >30 min (annual >30 h in report/flags);
- S4: 1 light blue = below threshold; 2 red = exceeded; 3 green = direct-sun exempted.
`max_value_` is ignored in standard mode; `hourly_` merges codes (S4 priority: exceeded > below > exempted); `report` adds the target-mapping rule, code counts and the full Minute Standard report. Standard mode does not use `_times/_values`.

**Default scale and hourly mode**:

- `x_size_=1825`, `y_size_=0`:
  - Minute mode: 365 × 1440, cells **5 × 1**;
  - Hourly mode: still 365 × 24 data rows, cells **5 × 60**, overall **width and height identical to minute mode**; visually 60 minute cells merge into one hour cell.
- Leap years automatically use 366 columns; cell width is slightly less than 5 when x is unchanged.
- Change `x_size_` / `y_size_` to control overall image size directly.

**Usage**:

```text
Flare Minute Series (dense_ = True)
  ├─ times ─────► Flare Minute Plot._times
  ├─ values ────► Flare Minute Plot._values    → B plot
  ├─ thetas ────► Flare Minute Plot._values    → θ plot
  ├─ severities ► Flare Minute Plot._values    → discrete severity plot
  └─ event_counts ► Flare Minute Plot._values  → discrete event-count plot
```

- Must use `dense_=True`; otherwise only event minutes exist and the mesh is very sparse.
- Standard compliance plot: `Flare Minute Standard.series` → `Flare Minute Plot._standard_series_`; only rule-relevant/event minutes returned by Flare Minute Standard are drawn (night/no-row cells omitted). In 04 you can add a second Plot with this connection for the same detector without touching the existing B-series wiring.
- Night/no-data cells are deleted; 2023 minute-mode bounding box Y is about 294–1138.
- Grid lines: month vertical lines + hourly horizontal lines (38 total) for time orientation.
- `hourly_=True` takes each hour's maximum (B/θ/severity/event_count are all max); if event_counts sum or B mean is needed, add another aggregation mode.
- Measured (Rhino 9, hourly mode):
  - B: 4,745 data faces, 18,980 vertices, 0.103 s;
  - θ / severity / event_counts auto-detection and discrete legends verified.
- Minute mode is about 263,523 data faces, 1,054,092 vertices, 0.35 s.
- `mesh` is a flat heatmap, **no 3D height**.

---

## 9. Materials Preset Components

These three are **Grasshopper Value List user objects** with no inputs and one text output; connect output directly to Solver `_materials`.

### 9.1 Installation

**Yak install (recommended)**: the 1.12.7 `.yak` includes the three `.ghuser` files at package top level; Grasshopper scans them via `Folders.UserObjectFolders`. After restarting Grasshopper they appear under **Flare / Materials** with 24×24 icons, no manual copying needed.

Verify:

```powershell
yak list
```

Should show `Flare (1.12.7)`; the package directory `%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\1.12.7\` should contain the three `.ghuser` files.

**Manual install (without Yak)**: copy the three files to:

```text
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_glazing.ghuser
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_nonglazing.ghuser
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_ggx.ghuser
```

If previously copied manually, delete those old copies after installing the Yak package to avoid duplicate loading.

### 9.2 Usage

- Default `DropDown`: choose one material, output one string.
- Right-click → `CheckList`: check multiple materials, output a list; fits multi-material facades.
- Output items are quoted GH string literals (e.g. `"lowe_16|constant|0.16"`) so `|` is not parsed as an expression operator.
- List index is the number referenced by `_face_materials`.
- Presets containing `ggx`/`ggx_aniso` require Solver `enable_ggx_ = True`.

### 9.3 Flare Glazing Materials (12 items)

| Display name | Material string |
|---|---|
| Clear Float Glass (Single Plate, IOR 1.52) | `clear_plate\|fresnel_plate\|1.52` |
| Spandrel / Fritted Opaque Glass (Single Surface) | `spandrel_glass\|fresnel_single\|1.52` |
| Low-E Double Glazing (Low Reflectance 12%) | `lowe_12\|constant\|0.12` |
| Low-E Double Glazing (Standard 16%) | `lowe_16\|constant\|0.16` |
| Solar-Control Coated Glass (25%, GB Limit) | `solar_ctrl_25\|constant\|0.25` |
| High-Reflective Coated Glass (30%) | `reflective_30\|constant\|0.30` |
| PV / BIPV Module (Anti-Reflective Coating) | `pv_ar\|fresnel_single\|1.35` |
| PV / BIPV Module (Smooth Glass, No AR) | `pv_smooth\|fresnel_single\|1.52` |
| Low-E Coated Glass 12% (Fresnel-Schlick) | `lowe_12_schlick\|fresnel_schlick\|0.12` |
| Low-E Coated Glass 16% (Fresnel-Schlick) | `lowe_16_schlick\|fresnel_schlick\|0.16` |
| Solar-Control Coated Glass 25% (Fresnel-Schlick) | `solar_ctrl_25_schlick\|fresnel_schlick\|0.25` |
| Acid-Etched / Frosted Glass (GGX, enable_ggx_=True) | `frosted_glass\|ggx\|0.04\|0.20\|0.15` |

> The last item is GGX: requires `enable_ggx_=True`; all others use `False`.

### 9.4 Flare Non-Glazing Materials (10 items)

| Display name | Material string |
|---|---|
| 8K Mirror Stainless Steel (Specular) | `mirror_ss\|constant\|0.65` |
| Polished Mirror Aluminum (Specular) | `mirror_alu\|constant\|0.85` |
| Polished Granite / Marble (GGX) | `polished_stone\|ggx\|0.05\|0.08\|0.25` |
| Glazed Terracotta / Ceramic Tile (GGX) | `glazed_ceramic\|ggx\|0.05\|0.12\|0.40` |
| Pre-Weathered Titanium-Zinc (GGX) | `titanium_zinc\|ggx\|0.45\|0.28\|0.10` |
| Matte / Slightly Oxidized Copper (GGX) | `matte_copper\|ggx\|0.55\|0.25\|0.08` |
| Patinated Copper / Verdigris (GGX) | `patina_copper\|ggx\|0.05\|0.55\|0.25` |
| Weathering Steel / Corten (GGX) | `corten_steel\|ggx\|0.04\|0.65\|0.18` |
| Exposed Concrete / Matte Plaster (GGX) | `concrete_matte\|ggx\|0.04\|0.75\|0.35` |
| Matte Light Stone / Terracotta (GGX) | `matte_stone\|ggx\|0.04\|0.55\|0.45` |

> The first two are specular constant, usable with `enable_ggx_=False`; other GGX items require `True`.

### 9.5 Flare GGX Materials (12 items)

| Display name | Material string |
|---|---|
| Fine Bead-Blasted Stainless Steel | `ss_fine_blast\|ggx\|0.60\|0.18\|0.08` |
| Coarse Bead-Blasted Stainless Steel | `ss_coarse_blast\|ggx\|0.60\|0.30\|0.10` |
| Horizontal Brushed Stainless Steel (0 deg) | `ss_brushed_h\|ggx_aniso\|0.60\|0.06\|0.25\|0\|0.05` |
| Vertical Brushed Stainless Steel (90 deg) | `ss_brushed_v\|ggx_aniso\|0.60\|0.06\|0.25\|90\|0.05` |
| Anodized Silver Aluminum | `alu_anodized\|ggx\|0.72\|0.22\|0.08` |
| Horizontal Brushed Anodized Aluminum (0 deg) | `alu_brushed_h\|ggx_aniso\|0.72\|0.08\|0.28\|0\|0.06` |
| Vertical Brushed Anodized Aluminum (90 deg) | `alu_brushed_v\|ggx_aniso\|0.72\|0.08\|0.28\|90\|0.06` |
| Semi-Gloss PVDF Coated Aluminum (Light) | `pvdf_semigloss\|ggx\|0.05\|0.15\|0.45` |
| Matte PVDF Coated Aluminum | `pvdf_matte\|ggx\|0.04\|0.35\|0.40` |
| Acid-Etched / Frosted Glass | `frosted_glass\|ggx\|0.04\|0.20\|0.15` |
| Polished Granite / Marble | `polished_stone\|ggx\|0.05\|0.08\|0.25` |
| Matte Light Stone / Terracotta | `matte_stone\|ggx\|0.04\|0.55\|0.45` |

> All GGX presets require `enable_ggx_=True`. Brushed `angle_deg` is the brushing direction; horizontal/vertical are examples relative to world coordinates.

---

## 10. Data Flow and Wiring Rules

### 10.1 run_id and result store

```text
Solver ── run_id ──► Annual Basis / S1–S4 / HOY / Minute / FaceLum / FaceGlare / Nearest
```

- `run_id` is valid only in the **current Rhino process**; it becomes invalid after Rhino restarts and cannot be passed to another Rhino/external process.
- At most 8 results, default 4096 MB; LRU eviction. Call `FlareResultStore.Release` after all reads.
- Downstream batteries have no `run_` input; connecting `run_id` reads automatically and reuses cache when inputs are unchanged.
- Public `FlareReaders` and GH batteries share the **same C# result store**, so they can share runs in one process; the old Python frontend's store is **not connected** and string handles cannot cross frontends.

### 10.2 Typical wiring

```text
Flare Location ─ location ─┐
Flare Analysis Period ─────┤ (optional)
Flare Solver Settings ─────┤ (optional)
_meshes ───────────────────┤
_occluders ────────────────┤ (optional)
_points ───────────────────┤
_eye_directions ───────────┤
_directions ───────────────┤ (default +Z)
_materials ────────────────┤ (optional; material presets)
_face_materials ───────────┤ (optional)
_target_ids / _target_types┤ (optional)
                           ▼
                Flare Reverse Glare Solver
                           │ run_id
        ┌──────────────────┼───────────────────┬──────────────────┐
        ▼                  ▼                   ▼                  ▼
   Annual Basis          HOY             Minute Series      Face Luminance
        │                  │                   │ indices ────────┘
        ├─► S1/S2/S3/S4 batteries               └──► Face Glare
        └──────────────────┴──► S4 Window / S4 Road
```

### 10.3 Meshes for surface-map batteries

- Face Luminance / Face Glare meshes come from the Solver result's `SourceMeshes`; **do not connect `_meshes` again**.
- Changing `_meshes` creates a new `run_id`; old face maps do not apply.

### 10.4 A → B time index

```text
Flare Minute Series.indices ──► Flare Face Luminance.time_index_
```

`indices` is a catalog sample index, not an HOY. Do not pass HOY directly as `time_index_`.

### 10.5 Behavior after parameter changes

| Change | Behavior |
|---|---|
| `solar_disk_degrees_` | Hot re-acceptance, new `run_id`; rebuilt event store has **no face map**, Face Glare needs a re-solve |
| Meshes/detectors/period/occluders | Full re-solve |
| `enable_ggx_` | Included in the content fingerprint since 1.12.4 (previously omitted, so toggling it could reuse the old `run_id`); changes create a new `run_id` and re-solve |
| `disk_integration_` / `curved_fine_facet_` / `summary_only_` | Content fingerprint changes, full re-solve; **since 1.11.1 fine and Summary can run together** (Summary+fine, aggregate evidence) |
| S4 Window / S4 Road age/pigmentation/threshold/Lb/model/exemption | Read-time parameters in a full event store; dragging refreshes; Summary only supports seven precomputed presets |
| Public API `timeStride` | Read-time subsampling only; full event store supports it, Summary allows only 1 |
| Viewer disc size/anchor/legend/text | Rebuilds HUD bitmap only; no analysis re-solve |

### 10.6 Target merging

- Same Solver `_target_ids` → Annual Basis and S batteries merge by target.
- Merging affects target-level outputs only (S1–S3 `status`/continuous duration/segment table; `Flare Annual Basis` `target_ids` rows).
- Per-detector outputs remain per detector.
- Mixing `window` / `driver` for the same ID is an error.
- **`summary_only_` does not support merging multiple detectors into one target**: every detector must have a unique target ID; otherwise S batteries / Annual Basis / public Annual readers report an explicit error. Turn off automatic/manual summary and re-solve when target merging is needed.

---

## 11. Metrics, Units and Compliance Conventions

### 11.1 Luminance and angles

- `B`: reflected luminance, **cd/m²**; computed as `B = ρE/π`.
- `θ`: view angle, degrees.
- Time: local time ISO string (no timezone suffix).
- HOY: fractional hour, 0–8760.

### 11.2 Severity

| Code | Meaning |
|---|---|
| 0 | acceptable |
| 1 | slight |
| 2 | strong |

Face Glare has one extra face level `3`:

| Code | Meaning |
|---|---|
| 0 | none |
| 1 | acceptable |
| 2 | slight |
| 3 | strong |

### 11.3 Annual Basis and S-battery metrics

`Flare Annual Basis` provides standard-independent per-detector all-event metrics: `total_minutes` (union of slight+strong minutes; nickname V), `slight_minutes`/`strong_minutes`, `max_B`; plus `target_ids`/`target_types`/`points`/`detector_target_ids` for fixed row order. To apply S1–S4 rules, connect the corresponding S battery:

| Battery | Key metrics | Rule convention |
|---|---|---|
| S1 Window | `status`/`pass`, `over30_counts`, `max_continuous_minutes` | window 0–45°, no luminance gate; continuous >30 min fails (30.0 passes) |
| S1/S2 Road | `status`/`pass`, `driver_prohibited` | driver: severity≥slight, |h|≤30°, vertical 0–20° upward, finite distance; no 100 m upper limit |
| S2 Window | `status`/`pass`, `time_fail`, `luminance_fail`, `time_max_cont_min`, `peak_B_applicable/violation` | time >30 min OR luminance tiers (0–15°: 2000; 15–30°: 4000; equality violates); >30° duration only |
| S3 Window | `status`/`pass`, `max_daily_minutes`, `annual_hours` | after 10° sun mask, daily cumulative >30 min OR annual >30 h fails (equality passes) |
| S3 Road | `status`/`pass`, `max_lspec_cdm2`, `s3_road_fail`, `noexempt_*` | driver `L_spec>30,000` (|h|≤30°) fails; `noexempt_*` is all-detector conservative diagnostics, not part of status |
| S2 Evidence | peak/worst B·limit·ratio·elevation·detector/seq/time·face id·LST/AT·worst segment | evidence details only |

Unified status codes: 0 PASS, 1 FAIL, 2 NOT_APPLICABLE (out-of-domain rows retained), 3 UNKNOWN/INCOMPLETE; `pass = (status==0)`. S4 Window/Road give measurements only (no pass/status). Segment tables are published only when the battery has `include_segments_=True`, listing only its domain targets; the switch does not change verdicts or continuous durations.

### 11.4 Inputs and evidence fields added in 1.10.0

- Solver trailing optional `receiver_normals_`: per-detector receiving-surface normals; empty materializes per-point `_directions`/axis fallback at solve entry since 1.12.1, so projection works in both Full and Summary and matches the cache key; directional contribution sum remains `peak_irradiance`, while `peak_projected_irradiance` lists the projected value. NaN + `projection_status=1` appear only when externally constructed old event stores lack projection data.
- Old Annual tail six S2 outputs are now split into `Flare S2 Window` (`time_fail`/`luminance_fail`/`time_max_cont_min`/`peak_B_applicable`/`peak_B_violation`) and `Flare S2 Evidence`; Summary still requires one target per detector and cannot fabricate cross-window continuous segments from shared targets.
- `Flare S4 Window` / `Flare S4 Road` retain `raw_exceeded_minutes`, `max_daily_raw_exceeded_minutes`, `max_daily_exempted_minutes`, `peak_projected_irradiance`, `projection_status`; `max_daily_exceeded_minutes` is net.
- The formal CN 2001 24-solar-term catalog samples by AT independently; old local catalogs remain reusable; only exploratory export rebins local→AT, preserving complete date carry.
- For group-minute v2 see `docs/Flare_GroupMinutes_API_CN.md` Chapter 9: per-instant peaks/weighted means, S2 dual channels, raw/net/exempt and coverage status. v1's 50 columns remain available; v2 unsampled minutes must be read as `coverage_status=1` and NaN, never as compliant zero events.

### 11.5 S4 disability glare metrics

| Metric | Description |
|---|---|
| `max_Lv` | Equivalent veil luminance, cd/m² |
| `max_TI` | Threshold increment, % |
| `peak_irradiance` | Peak reflected irradiance, W/m² |
| `exceeded_minutes` | Union of effective minutes with `Lv > lv_threshold_` |
| `exceeded_pct` | Exceedance minutes / annual daylight catalog minutes |
| `exempted_minutes` | Minutes exempted by direct sun |

### 11.6 Rough-surface (GGX) conventions

- With `enable_ggx_=True`, rough faces use an independent path; results are added only to **S4 Window / S4 Road** and **face-map batteries**.
- Annual/HOY still count specular paths only; the report's first line prints a Plan A note.
- Therefore do not judge "all-brushed facade" annual minutes from Annual/HOY alone; use S4 Lv/TI or Face batteries.

---

## 12. Typical Recipes

### 12.1 Annual facade compliance (window)

```text
Location
Meshes / Points / Eye directions
Solver (_target_types = window)
  ├─ run_id ─► Flare Annual Basis (shared row order and all-event minutes/max_B)
  ├─ run_id ─► Flare S1 Window (CN 30-min continuous rule)
  ├─ run_id ─► Flare S2 Window (Shanghai duration OR luminance) / S2 Evidence
  ├─ run_id ─► Flare S3 Window (LAI daily/yearly cumulative)
  └─ run_id ─► Flare S4 Window (CIE 146/Holladay measurements)
```

Inspect `status` / `pass` and key metrics (S1: `over30_counts`, `max_continuous_minutes`; S2: `time_fail`/`luminance_fail`; S3: `max_daily_minutes`/`annual_hours`); set `include_segments_=True` on the relevant battery for segment tables.

### 12.2 Driver glare (driver)

```text
Solver (_target_types = driver)
  ├─ run_id ─► Flare S1/S2 Road (driver prohibition, merged S1/S2)
  ├─ run_id ─► Flare S3 Road (FBA L_spec screening + no-exemption diagnostics)
  └─ run_id ─► Flare S4 Road (CIE 146/Holladay driving measurements)
```

Inspect `status`, `pass`, `driver_prohibited` (S1/S2), `s3_road_fail`/`max_lspec_cdm2` (S3 Road); S4 Road gives measurements only.

### 12.3 Single-instant investigation

```text
Solver ─ run_id ─┐
                 ├─► Nearest Detector ─ detector_ ─┐
Viewpoint ───────┘                                  ├─► HOY (detail_=True)
HOY list ───────────────────────────────────────────┘
```

Inspect `detail_times`, `detail_B`, `detail_theta`, `detail_faces`, `paths`. `top_n_` controls detail and polyline counts.

### 12.4 Per-face luminance/glare maps

```text
Solver ─ run_id ─► Minute Series ─ indices ─► Face Luminance
       └────────► Face Glare
```

- Face Luminance shows single-instant luminance; `contributing_faces` tells how many faces have paths.
- Face Glare shows annual worst level; `detector_=-1` takes the worst over all detectors.
- Viewport false colors come from `SourceMeshes`; no mesh connection needed.

### 12.5 Disability glare assessment

```text
Solver ─ run_id ─► Flare S4 Window (window receptors) / Flare S4 Road (driving receptors)
```

Recommended S4 Window baseline: `age_=60`, `lv_threshold_=500`, `adaptation_mode_=0`, `pigmentation_=0.5`, `exempt_direct_sun_=False`; S4 Road defaults `age_=40`, `adaptation_mode_=1`, `exempt_direct_sun_=True`. Neither outputs pass/status; judge against project thresholds yourself; out-of-domain detectors output NaN (`projection_status=-1`).

### 12.6 Reflected sky disc/dome

```text
Location ─┐
Meshes ───┼─► Sky Probe ─ visset ─► Sky Disc Viewer
Point ────┤                     └─► Sky Dome Viewer
Occluders ┘
```

- `Sky Probe` needs no Solver/`run_id`; single point, 10–50 ms.
- Inspect `has_glare_risk` and the risk window in `report` first.
- The disc HUD is screen-locked; if hidden, lower `anchor_x_` or maximize the viewport.
- The dome can be viewed from inside; `dome_mesh`/`dome_curves` are bakeable.

### 12.7 Rough/brushed curtain walls

```text
GGX Materials ─ ─► Solver._materials
Solver (enable_ggx_ = True)
  ├─ run_id ─► Flare S4 Window / S4 Road (primary evaluation)
  ├─ run_id ─► Face Luminance / Face Glare (per-face)
  └─ run_id ─► Annual/S batteries/HOY (specular paths only; note Plan A warning)
```

### 12.8 Occlusion study

```text
Occluders (Mesh/Brep/Surface/Extrusion) ─► Solver._occluders
```

- Ensure `min_throughput_ > 0` first.
- Occluders do not reflect and never generate events.
- Re-solve after changing occluders; `report` shows `occluder meshes` and new `Source faces`.
- Mesh Breps yourself first for exact boundaries.

### 12.9 City-scale annual summary

```text
Surface Sampler / city detectors (unique target_id per point)
  └─► Solver (summary_only_=True, or let large cases auto-switch)
       ├─► Flare Annual Basis + S1–S3 batteries
       ├─► Flare S4 Window / S4 Road (seven presets only)
       ├─► Face Glare Map (subject to face-map budget)
       └─► C# FlareReaders (geometry / Annual / S4 arrays)
```

- First verify the report is indeed `Summary-only streaming (O(D) RAM)`; auto-switch uses catalog sample upper-bound estimates and may trigger conservatively.
- Do not treat extrapolated timing for 5,500 points as a full-run guarantee; performance depends on event density, GPU budget and scene.
- For HOY, per-minute, ray paths or B face luminance, run a separate full-event-store solve with `summary_only_=False` for the target buildings.
- **Since 1.11.1 fine and Summary can run together**: Summary+fine gives annual aggregate evidence only, no per-event paths/continuous segments; use Full+fine for those details. Local curved-surface refinement still prefers full event store.

### 12.10 Programmatic data access without manual pin arrangement

```text
Solver.run_id ─► GH C# Script / in-process custom component
                  └─► FlareReaders → managed DTO / array → CSV or downstream computation
```

Export long-term data before releasing; call `Release(runId)` last. Do not release a run while other GH batteries still read it. See §16.3 for a complete example.

---

## 13. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| Solver report `Set _run to true` | `_run` false | Connect a Boolean Toggle and set True |
| `At least one detection point is required` | `_points` empty | Connect at least one point |
| `Connect _eye_directions` | View directions missing | Connect forward view vector per point |
| `Connect _location` | Location missing | Connect Flare Location |
| `Unknown run_id ... rerun the Solver` | LRU eviction / Rhino restart / cross-frontend | Re-solve; do not share `run_id` across C#/Python |
| `Material ... requires enable_ggx_ = True` | GGX material with `enable_ggx_` false | Enable `enable_ggx_` or use a specular material |
| S battery empty/all zero or many N/A | No events, domain mismatch (`status=2`), wrong run_id | Check Solver `event_count`/`report`; verify `_target_types` vs `Flare Annual Basis.target_types` |
| Face Luminance mostly 0 | Only faces whose mirror direction falls in the solar disk are nonzero at one instant | Physically sparse; change time, inspect Annual/HOY, or enable GGX |
| HUD not visible | GH panel covers viewport / anchor outside / visset missing | Maximize viewport, lower `anchor_x_`, check `visset`; use `rh9_1` package on Rhino 9 |
| Material preset batteries missing | Old package without `.ghuser`, or manual install missed them | Install 1.12.7 Yak (includes `.ghuser`); manual install copy to `%APPDATA%\Grasshopper\UserObjects\Flare`; delete duplicate old copies |
| Package won't load | Wrong Rhino version package | Rhino 8 uses `rh8_38`/`rh8_20`; Rhino 9 uses `rh9_1` |
| `flare_ffi.dll` load fails | DLL not beside `.gha` / overwritten | Install Yak package; check Solver `report` `Native library` line |
| Report shows old version or ABI mismatch | Legacy generic `FlareSolver.gha` from dev folder or mixed DLL | Install matching 1.12.7 Yak; manual install uses `FlareSolverRH8.gha` / `FlareSolverRH820.gha` / `FlareSolverRH9.gha` |
| Large scene lacks HOY / Minute / Face Luminance | Automatic or manual Summary | Turn off summary for target buildings and re-solve; do not only switch downstream batteries |
| S battery/Annual Basis reports target grouping error in Summary | Multiple detectors share `_target_id` | Use unique ID per detector, or turn off Summary and use target merging |
| S4 Window / S4 Road reports fixed presets in Summary | Age/threshold/Lb/model/exemption combination not in seven presets | Use default or §16.5 presets, or turn off Summary for custom parameters |
| `timeStride > 1` errors in Summary | Streaming stores stride-1 aggregates only | Use 1; turn off Summary and re-solve for strided reads |
| API `Unknown run_id` | Cross-process, restart, Release/LRU eviction, or old Python frontend | Re-run C# Solver in the same Rhino process and read immediately |
| C# script cannot find `FlareSolver` | Flare not installed/loaded, or GHA not referenced | Run 1.12.7 Solver first; add installed `FlareSolver.gha` to script assembly references |
| Curved fine facets seem inactive | Coplanar-merged scene, or Summary+fine mistaken for Full+fine | Check `Storage mode` / `Fine facets` report lines; Summary+fine is aggregate only, Full+fine for per-event detail |

---

## 14. Boundaries and Limitations

- **Specular paths**: default at most 3 bounces; multiple reflections on warped surfaces rely on coarse sampling hitting the right triangles and are not guaranteed complete.
- **Rough paths**: GGX enters only S4 Window / S4 Road and face maps; Annual/HOY do not count rough-surface annual minutes.
- **Luminance convention**: B = ρE/π, cd/m²; not DGP/DGI/UGR and not annual energy.
- **Persistence**: results live only in the current Rhino process; `run_id` invalid after restart. At most 8 results / 4096 MB.
- **Platform**: Windows x64; `flare_ffi.dll` is a Windows native library.
- **HUD**: Sky Disc Viewer is a screen-locked HUD in the Rhino viewport, not a GH canvas preview; window layout/anchor affects visibility.
- **Material batteries**: three `.ghuser` files install with Yak; manual install (without Yak) requires copying to `UserObjects\Flare`.
- **Face Luminance sparsity**: only faces whose mirror direction falls inside the solar disk are nonzero at one instant; this is physical.
- **Fine-facet boundary**: Auto handles only eligible unmerged single-triangle groups with cutoff 1.0 Ω_sun and adds no q_occ; since 1.11.1 Summary+fine runs, but gives aggregate evidence only and does not justify claiming strict conservation for all surfaces or per-event detail.
- **Streaming boundary**: summary keeps no raw minute/HOY/paths, does not support cross-detector target merging, continuous segments or custom S4 parameters; read stride must be 1; segment tables are empty even with `include_segments_=True`.
- **API boundary**: public C# readers cover geometry, Annual, S4 (disability) aggregates only; not a complete per-event export, standalone result file, or cross-process service; 1.12.0 S batteries are GH frontends over those read conventions.
- **Time step**: continuous analysis requires `0 < time_step_minutes_ ≤ 1`.

---

## 15. Appendix: Material Strings and Output Quick Reference

### 15.1 Material string syntax

```text
model|value
tag|model|value
```

| Model | Parameters | Description |
|---|---|---|
| `constant` | `r` 0–1 | Fixed specular reflectance |
| `fresnel_single` | `n` | Single air-glass interface |
| `fresnel_plate` | `n` | Two-sided glass plate + internal reflection |
| `fresnel_schlick` | `F0` 0–1 | Normal reflectance + Schlick grazing approximation (1.7.2) |
| `ggx` | `F0\|alpha[\|rho_d]` | Isotropic rough (bead-blasted) |
| `ggx_aniso` | `F0\|ax\|ay\|angle_deg[\|rho_d]` | Anisotropic rough (brushed) |

Constraints: `F0` 0–1; `alpha`/`ax`/`ay` 0.005–1; `rho_d` 0–1; `F0 + rho_d ≤ 1`.

### 15.2 Output units

| Quantity | Unit |
|---|---|
| B | cd/m² |
| θ | degrees |
| Lv | cd/m² |
| TI | % |
| Reflected irradiance | W/m² |
| Distance | model units |
| Time | local ISO time |
| HOY | fractional hour |

### 15.3 Common defaults

| Component | Defaults |
|---|---|
| Solver `_materials` | `fresnel_single\|1.52` |
| Solver `_directions` | `+Z` |
| Solver `_target_types` | `window` |
| Solver `max_distance_` | 0 (unlimited) |
| Solver `enable_ggx_` | false |
| Solver `_run` | false |
| Settings `summary_only_` / `disk_integration_` / `curved_fine_facet_` | false / false / **true** |
| HOY `detail_` / `detector_` / `top_n_` | false / 0 / 20 |
| Minute `detector_` / `dense_` | 0 / false |
| Face Luminance `detector_` / `time_index_` | 0 / 0 |
| Face Glare `detector_` / `mode_` / `colormap_` | -1 / 1 / 0 |
| S4 Window `age_` / `lv_threshold_` / `adaptation_mode_` | 60 / 500 / 0 |
| S4 Window `adaptation_Lb_` / `exempt_direct_sun_` / `pigmentation_` | 0 / false / 0.5 |
| Sky Probe `projection_` / `check_sky_occ_` / `subdiv_deg_` / `color_scheme_` | 0 / true / 3.0 / 0 |
| Sky Disc `disc_size_` / `anchor_x_` / `anchor_y_` | 0.26 / 0.82 / 0.18 |
| Sky Disc `projection_` / `text_scale_` | -1 / 1.0 |
| Sky Dome `dome_radius_` / `opacity_` / `show_grey_` | 0 / 1.0 / false |

---

## 16. Data Access and Public C# API

### 16.1 Ways to read data

| Method | What it returns | Programming required | Main limitations |
|---|---|---|---|
| GH Results batteries | Annual Basis, S1–S4, S2 Evidence, HOY, Minute, Face, etc. outputs | No | Requires live `run_id`; some batteries unavailable in Summary |
| **`FlareSolver.FlareReaders` aligned layer** | Strongly typed results aligned with current GH outputs: `ReadAnnualBasis`, `ReadS1Window`, `ReadS1S2Road`, `ReadS2Window`, `ReadS2Evidence`, `ReadS3Window`, `ReadS3Road`, `ReadS4Window`, `ReadS4Road` | C# | Reads only live C# runs in the same Rhino process; formal conventions fixed to `stride=1` |
| **`FlareSolver.FlareReaders` detailed layer** | Original low-level data: `ReadAnnualDetails`, `ReadS4Details`, `ReadGeometryDetails`, including raw indices/accounting/per-detector rows and target metadata | C# | Requires understanding native status codes and array lengths; `stride>1` Full only |
| Native `flare_ffi.dll` C ABI | Low-level scene, catalog, solve, read integration | C/C++/C#/other FFI | Must manage 88 B ABI 4 parameters, handles and lifetimes yourself; not a plug-and-play SDK |
| Standalone result file / REST / cross-process API | **Not provided** | — | Old `run_id` cannot restore results after restart |
| Complete per-event / per-event-geometry public export | **No unified high-level interface** | — | Internal SoA columns are not a stable external serialization format |

Therefore ordinary developers **do not need a separate Flare SDK**: the high-level read API is already compiled into the installed `FlareSolver.gha`. Both layers read C# Solver `run_id` handles in the same process result store; the aligned layer reuses GH battery read, grouping, status code, domain filtering, segment table and S2 evidence formatting logic.

### 16.2 Where the assembly is and how to obtain `run_id`

After installing 1.12.7, the assembly is usually at:

```text
Rhino 8: %APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\FlareSolver.gha
Rhino 9: %APPDATA%\McNeel\Rhinoceros\packages\9.0\Flare\1.12.7\FlareSolver.gha
```

- Assembly and namespace are both `FlareSolver`; target is **.NET 8 / Windows x64**.
- Rhino 8 `rh8_20` (Rhino 8.20+) and `rh8_38` (Rhino 8.38+) install to the same package directory (`packages\8.0\Flare\1.12.7\`); choose the Yak matching your Rhino version.
- When called from a Rhino GH C# Script, no extra Flare SDK is needed. If the script editor does not resolve the namespace automatically, add the **installed** GHA to its assembly references; do not copy only the GHA to an isolated directory without the sibling `flare_ffi.dll`.
- When developing your own GH component/Rhino plugin, reference the same GHA; normal Rhino/.NET 8 development setup still applies.
- First run the C# **Flare Reverse Glare Solver** and pass its `run_id` string to the script/custom component. API and GH batteries share the same in-process result store.
- `run_id` cannot cross Rhino processes, restarts, or C#/old-Python frontends; it also becomes invalid after LRU eviction or explicit Release.

### 16.3 Examples ready for GH C# Script

#### 16.3.1 GH-aligned layer (recommended)

```csharp
// Inputs:  runId (string)
// Outputs: annualRows (object), s2Status, s2Pass, s2EvidenceReport

var basis = FlareSolver.FlareReaders.ReadAnnualBasis(runId);
var s1 = FlareSolver.FlareReaders.ReadS1Window(runId, includeSegments: true);
var road = FlareSolver.FlareReaders.ReadS1S2Road(runId, includeSegments: true);
var s2 = FlareSolver.FlareReaders.ReadS2Window(runId, includeSegments: true);
var s2ev = FlareSolver.FlareReaders.ReadS2Evidence(runId);
var s3 = FlareSolver.FlareReaders.ReadS3Window(runId, includeSegments: true);
var s3road = FlareSolver.FlareReaders.ReadS3Road(runId);
var s4w = FlareSolver.FlareReaders.ReadS4Window(runId); // age 60 / Lb 1000 / no exempt
var s4r = FlareSolver.FlareReaders.ReadS4Road(runId);   // age 40 / Lb 5 / exempt on

// Unified status codes matching GH batteries: 0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN
s2Status = s2.Status;
s2Pass = s2.Pass;
s2EvidenceReport = s2ev.Report;

// basis.TargetIds / TargetTypes are target-group row order; basis.Points /
// basis.TotalMinutes / basis.MaxB / basis.DetectorTargetIds are detector order.
annualRows = new object[] { basis.TargetIds, basis.TotalMinutes, basis.MaxB };
```

#### 16.3.2 Detailed layer (new names for original low-level data)

```csharp
// Inputs:  runId (string), standard (int, 0..3)
// Outputs: totalMinutes, maxB, ruleVersion, geometryEvents

var detail = FlareSolver.FlareReaders.ReadAnnualDetails(
    runId, standardCode: standard, timeStride: 1, includeSegments: false);

// Exploratory time-step subsampling (Full EventStore only; Summary throws NotSupportedException)
// var strided = FlareSolver.FlareReaders.ReadAnnualDetails(
//     runId, standardCode: standard, timeStride: 5, includeSegments: false);

var s4detail = FlareSolver.FlareReaders.ReadS4Details(
    runId,
    model: 0,                 // 0 = CIE 146; 1 = Holladay
    age: 60.0,
    pigmentation: 0.5,
    lvThreshold: 500.0,
    adaptationLb: 5.0,        // detailed layer keeps old default 5.0; GH layer uses S4Window/S4Road
    exemptDirectSun: false,
    timeStride: 1);

var geometry = FlareSolver.FlareReaders.ReadGeometryDetails(
    runId, timeStride: 1);

totalMinutes = detail.TotalMinutes;     // double[detector]
maxB = detail.MaxB;                     // float[detector], cd/m²
ruleVersion = detail.RuleVersion;       // "1.11.0-r3"

geometryEvents = new ulong[geometry.Length];
for (var i = 0; i < geometry.Length; i++)
{
    geometryEvents[i] = geometry[i].EventCount;
}
```

`detail.TargetIds` and `detail.TargetTypes` are target-group order; `detail.DetectorTargetIds` and `detail.Points` are detector order. `detail.S2TimeFail` and other S2 channel fields as well as `S2PeakB0To15` and other evidence fields return complete native data under all `standardCode` values (standard-2 auxiliary assessment information), with no mixed empty-channel / non-empty-evidence state.

### 16.4 Public methods, parameters and defaults

#### 16.4.1 GH-aligned layer (strongly typed fields named like GH outputs)

```csharp
public static AnnualBasisResult ReadAnnualBasis(string runId)
public static S1WindowResult ReadS1Window(
    string runId, bool includeSegments = false)
public static S1S2RoadResult ReadS1S2Road(
    string runId, bool includeSegments = false)
public static S2WindowResult ReadS2Window(
    string runId, bool includeSegments = false)
public static S2EvidenceResult ReadS2Evidence(string runId)
public static S3WindowResult ReadS3Window(
    string runId, bool includeSegments = false)
public static S3RoadResult ReadS3Road(string runId)

public static S4Result ReadS4Window(
    string runId, double age = 60.0, double lvThreshold = 500.0,
    int adaptationMode = 0, double adaptationLb = 0.0,
    bool exemptDirectSun = false, double pigmentation = 0.5, int model = 0)
public static S4Result ReadS4Road(
    string runId, double age = 40.0, double lvThreshold = 500.0,
    int adaptationMode = 1, double adaptationLb = 0.0,
    bool exemptDirectSun = true, double pigmentation = 0.5, int model = 0)
```

- With `includeSegments=false` (default), `Segment*` arrays are empty; the parameter only controls segment tables, not `Status`/`Pass` or continuous-duration calculations. Summary never produces segment tables; even True yields empty arrays.
- The aligned layer always uses formal `stride=1`. `ReadS4Window` computes window targets and outputs `NaN` with `ProjectionStatus=-1` for driver rows; `ReadS4Road` does the reverse.
- `Report` matches the corresponding GH battery report format (rule, counts, read seconds, storage state). S4 produces no `Status`/`Pass`.
- Target row order is always `ReadAnnualBasis` `TargetIds`: Full sorts unique target IDs lexicographically; Summary uses detector order (unique target IDs required).

#### 16.4.2 Detailed layer (new names for original low-level API)

```csharp
public static AnnualDetailResult ReadAnnualDetails(
    string runId, int standardCode, int timeStride = 1,
    bool includeSegments = false)

public static S4DetailResult ReadS4Details(
    string runId, int model, double age, double pigmentation,
    double lvThreshold, double adaptationLb = 5.0,
    bool exemptDirectSun = false, int timeStride = 1)

public static GeometryDetailRow[] ReadGeometryDetails(
    string runId, int timeStride = 1)
```

- `ReadAnnualDetails` `standardCode`: `0` legacy / `1` CN_National / `2` CN_Shanghai_2024 / `3` DE_LAI. `timeStride=1` is the formal read; `timeStride>1` is supported only for a Full EventStore (exploratory subsampling; Annual/S2/S3 and evidence all come from the subsampled set, `RequestedTimeStride == EffectiveTimeStride == timeStride`). Summary with `timeStride>1` throws `NotSupportedException`.
- `ReadS4Details` returns raw S4 rows for all detectors, without window/driver domain filtering; default `adaptationLb=5.0`, `exemptDirectSun=false` preserves the original low-level API defaults. Use `ReadS4Window` / `ReadS4Road` for GH conventions.
- `ReadGeometryDetails` returns per-detector 16-column geometry aggregates; for GH-aligned S3 road output use `ReadS3Road`.

#### 16.4.3 Legacy method names

`ReadAnnualWithStandardStrided`, `ReadAnnualWithStandardExploratoryStrided`, `ReadDisabilityStrided`, `ReadDetectorGeometryMetrics` and their return types `AnnualResult`, `DisabilityResult`, `DetectorGeomMetricsRow` remain as `[Obsolete]` compatibility aliases forwarding to the new methods above. New scripts should use the names in 16.4.1/16.4.2; `ReadAnnualWithStandardStrided` still rejects `timeStride>1`, while `ReadAnnualWithStandardExploratoryStrided` maps to `ReadAnnualDetails` strided reads.

#### 16.4.4 Parameters and errors

| Parameter/case | Meaning and notes |
|---|---|
| `runId` | C# Solver handle in the current process result store; invalid handle throws `InvalidOperationException` |
| `standardCode` | Only `0`–`3`; out of range throws `ArgumentOutOfRangeException` |
| `timeStride` | Catalog sample index stride, must be ≥1; not a fixed number of minutes. Durations scale by `catalog step × stride`; exposed only by the detailed layer |
| `includeSegments` | Whether to generate segment tables; default False (same as GH) |
| `model` | `0` CIE 146:2002; `1` Holladay/Hassall (age/pigmentation ignored) |
| `age` / `pigmentation` | Aligned layer validates `age∈[1,120]`, `pigmentation∈[0,1.2]`; detailed layer returns native errors |
| `lvThreshold` | `Lv` exceedance threshold, cd/m²; aligned layer requires >0 |
| `adaptationMode` / `adaptationLb` | Mode 0 = urban daytime 1000, 1 = road 5, 2 = dusk 10; `adaptationLb>0` overrides preset |
| `exemptDirectSun` | Direct-sun dominance exemption; Full requires retained packed scene; Summary supports only the seven canonical presets in §16.5 |
| Shared `target_id` + Summary | Throws `InvalidOperationException` (Summary requires one target per detector) |
| Mixed window/driver same ID | Throws `InvalidOperationException` |

### 16.5 Seven S4 presets supported by summary_only_

Under Summary, `ReadS4Window`/`ReadS4Road` and `ReadS4Details` support only these seven canonical presets (fixed `pigmentation=0.5`, `lvThreshold=500 cd/m²`, `timeStride=1`; `adaptationMode` maps to the corresponding Lb):

| # | `model` | `age` | `adaptationLb` | `exemptDirectSun` | Purpose/notes |
|---|---|---:|---:|---|---|
| 1 | 0 CIE 146 | 20 | 1000 | True | Urban daytime, exempt |
| 2 | 0 CIE 146 | 40 | 1000 | True | Urban daytime, exempt |
| 3 | 0 CIE 146 | 60 | 1000 | True | Urban daytime, exempt |
| 4 | 0 CIE 146 | 40 | 1000 | False | Urban daytime, no exemption |
| 5 | 1 Holladay | 40 | 1000 | True | Holladay; still pass age=40, pigmentation=0.5 when matching |
| 6 | 0 CIE 146 | 40 | 5 | True | Road/driver TI convention (equivalent S4 Road defaults) |
| 7 | 0 CIE 146 | 60 | 1000 | False | Common window default (equivalent S4 Window defaults) |

Other age, pigmentation, threshold, Lb or exemption combinations require turning off summary and re-solving. Summary also requires:

- Each detector maps to a unique target; multiple detectors cannot share one `_target_id`;
- Annual Basis/S1–S4 aligned and detailed reads with `standardCode` 0–3 and stride=1 work, but `Segment*` are empty;
- `timeStride > 1` throws `NotSupportedException`;
- `S2 Evidence` / worst events, S3 road geometry diagnostics and S4 canonical presets are available from O(D) aggregates.

### 16.6 Return object fields, array lengths and units

#### `AnnualBasisResult` (aligned with `Flare Annual Basis`)

| Field | Length/type | Meaning |
|---|---|---|
| `TargetIds` | `string[GroupCount]` | Target row order (shared by all S batteries) |
| `TargetTypes` | `string[GroupCount]` | `"window"` / `"driver"` |
| `Points` | `Point3d[DetectorCount]` | Detector positions (Solver `_points` order) |
| `TotalMinutes` | `double[DetectorCount]` | Per-detector slight+strong minute union (all events) |
| `SlightMinutes` / `StrongMinutes` | `double[DetectorCount]` | Per-severity minutes |
| `MaxB` | `double[DetectorCount]` | Peak event luminance, cd/m² |
| `DetectorTargetIds` | `string[DetectorCount]` | Target ID of each detector |
| `Report` | `string` | Report text in GH format |

#### S1/S2/S3 aligned results

Common segment fields (populated only with `includeSegments=true`):

- `SegmentTargets` `string[]`, `SegmentTypes` `string[]`, `SegmentStarts`/`SegmentEnds` `string[]` (local standard time ISO), `SegmentMinutes` `double[]`, `SegmentStartTrueSolar`/`SegmentEndTrueSolar` `string[]` (apparent solar time HH:mm:ss).

| Result type | Fields (besides common segment fields and `Report`) |
|---|---|
| `S1WindowResult` | `Status int[G]`, `Pass bool[G]`, `TargetIds string[G]`, `Over30Counts int[G]`, `MaxContinuousMinutes double[G]` |
| `S1S2RoadResult` | `Status int[G]`, `Pass bool[G]`, `TargetIds string[G]`, `DriverProhibited bool[G]` |
| `S2WindowResult` | `Status int[G]`, `Pass bool[G]`, `TargetIds string[G]`, `TimeFail bool[G]`, `LuminanceFail bool[G]`, `TimeMaxContMin double[G]`, `PeakBApplicable double[G]`, `PeakBViolation double[G]` |
| `S3WindowResult` | `Status int[G]`, `Pass bool[G]`, `TargetIds string[G]`, `MaxDailyMinutes double[G]`, `AnnualHours double[G]` |
| `S3RoadResult` | `Status int[N]`, `Pass bool[N]`, `Points Point3d[N]`, `MaxLspecCdm2 double[N]`, `S3RoadFail bool[N]`, `NoexemptMaxDailyMinutes double[N]`, `NoexemptAnnualHours double[N]`, `NoexemptPass bool[N]` |

`G = GroupCount` (target rows), `N = DetectorCount` (detector rows). Unified status codes: `0 PASS` / `1 FAIL` / `2 NOT_APPLICABLE` (out-of-domain target/detector, row retained) / `3 UNKNOWN/INCOMPLETE`; `Pass` is true only when `Status == 0`. S3 Window FAIL is derived from `MaxDailyMinutes > 30` or `AnnualHours > 30` plus coverage.

#### `S2EvidenceResult` (aligned with `Flare S2 Evidence`, `G` rows)

`TargetIds string[G]`, `EvidenceStatus int[G]` (0 complete / 1 incomplete / 2 N/A / 3 unsupported, **not** the unified verdict code), `PeakB0To15`/`PeakB15To30`/`WorstB`/`WorstLimit`/`WorstExcessRatio`/`WorstElevationDeg` each `double[G]`, `WorstTier`/`WorstDetector`/`WorstSequence`/`WorstTimeIndex`/`WorstFirstFace`/`WorstSourceMesh`/`WorstSourceMeshFace` each `int[G]`, `WorstTimeLST`/`WorstTimeAT`/`WorstSegmentStartLST`/`WorstSegmentEndLST`/`WorstSegmentStartAT`/`WorstSegmentEndAT` each `string[G]`, `Report string`. Out-of-domain/driver rows have `EvidenceStatus=2`, numeric `NaN`, indices `-1`, strings empty; the worst event is chosen by maximum B/limit ratio (0–15° limit 2000, 15–30° limit 4000).

#### `S4Result` (aligned with `Flare S4 Window` / `Flare S4 Road`, `N` rows)

| Field | Type | Unit/meaning |
|---|---|---|
| `MaxLv` / `MaxTI` | `double[N]` | Maximum equivalent veil luminance (cd/m²) / maximum threshold increment (%) |
| `PeakIrradiance` | `double[N]` | Peak reflected irradiance, W/m² |
| `ExceededMinutes` / `ExceededPct` | `double[N]` | Exceedance effective-minute union / percentage of catalog daylight minutes |
| `Points` | `Point3d[N]` | Detector positions (full detector order) |
| `ExemptedMinutes` | `double[N]` | Direct-sun exemption minutes |
| `MaxDailyExceededMinutes` | `double[N]` | Maximum daily exceedance minutes after exemption |
| `RawExceededMinutes` | `double[N]` | Annual exceedance minutes before exemption (raw=net+exempt) |
| `MaxDailyRawExceededMinutes` | `double[N]` | Maximum daily exceedance minutes before exemption |
| `MaxDailyExemptedMinutes` | `double[N]` | Maximum daily exemption minutes |
| `PeakProjectedIrradiance` | `double[N]` | Peak irradiance projected onto receiving-surface normal, W/m²; NaN if unavailable |
| `ProjectionStatus` | `int[N]` | `0` complete, `1` unavailable, `-1` out of domain (driver rows in window battery or vice versa) |
| `Report` | `string` | Report text in GH format |

Out-of-domain rows have NaN in all numeric fields and `ProjectionStatus=-1`. S4 outputs no pass/status.

#### `AnnualDetailResult` (`ReadAnnualDetails`)

- Detector length (`DetectorCount`): `TotalMinutes`, `SlightMinutes`, `StrongMinutes`, `RuleQualifiedMinutes`, `MaxB` (`float[]`, cd/m²), `DetectorTargetIds`, `Points`.
- Target-group length (`GroupCount`): `TargetIds`, `TargetTypes` (`uint[]` 0 window/1 driver), `Over30Counts`, `MaxContinuousMinutes`, `Prohibited` (`byte[]`), `MaxDailyMinutes`, `AnnualHours`, `S2TimeFail`/`S2LuminanceFail`/`S2Pass` (`byte[]`), `S2TimeMaxContMin`, `S2PeakBApplicable`/`S2PeakBViolation` (`float[]`), `RuleVersionCode`, `Applicability`, `CoverageStatus`, `EvaluationVerdict`, `EvidenceStatus`, `AcceptedTotal`, `RetainedRows`, `SummarizedTotal`, `S2PeakB0To15`, `S2PeakB15To30`, `S2WorstB`, `S2WorstLimit`, `S2WorstExcessRatio`, `S2WorstElevationDeg`, `S2WorstDetector`, `S2WorstSequence`, `S2WorstTimeIndex`, `S2WorstFirstFace`, `S2WorstTier`, `S2WorstSourceMesh`, `S2WorstSourceMeshFace`, `S2WorstSegmentStartMicroseconds`, `S2WorstSegmentEndMicroseconds`.
- Scalars: `DetectorCount`, `GroupCount`, `RequestedTimeStride`, `EffectiveTimeStride`, `RuleVersion` (string, e.g. `1.11.0-r3`).
- `SegmentTargets` (`uint[]` group indices, not target names), `SegmentStarts`/`SegmentEnds` (`long[]`, microseconds since Jan 1 00:00 of that year), `SegmentMinutes` (`double[]`). Use aligned layer or GH batteries for ISO/AT strings.
- Under all `standardCode` values, `S2TimeFail` channels and `S2*` evidence arrays are complete native data.

#### `S4DetailResult` (`ReadS4Details`)

`Count` (`int`), `TargetIds` (`string[Count]`), `TargetTypes` (`byte[Count]`), `Points` (`Point3d[Count]`), plus raw rows for all detectors: `MaxLv`, `MaxTi`, `PeakIrradiance`, `ExceededMinutes`, `ExceededPct`, `ExemptedMinutes`, `MaxDailyExceededMinutes`, `RawExceededMinutes`, `MaxDailyRawExceededMinutes`, `MaxDailyExemptedMinutes`, `PeakProjectedIrradiance` (`double[Count]`) and `ProjectionStatus` (`byte[Count]`). The detailed layer does not filter domains; use `ReadS4Window`/`ReadS4Road` for domain filtering and NaN masks.

#### `GeometryDetailRow[]` (`ReadGeometryDetails`)

Array in detector order; each row has: `EventCount`, `TwoBounceEventCount`, `NegElevEventCount` (`ulong`), `MinDistM`, `MeanFFill`, `MeanLog10OmegaRatio`, `MinThetaViewDeg`, `MeanThetaElevDeg`, `MinThetaElevDeg`, `MinThetaSunDeg` (`double`), `MaxNPanels` (`uint`), `S3MaxLspecCdm2`, `S3NoexemptMaxDailyMin`, `S3NoexemptAnnualHr` (`double`), `S3RoadFail`, `S3NoexemptPass` (`bool`). Detectors without events have zero counts and `NaN` floating geometry fields; `MaxNPanels` is the deduplicated panel-group count at the selected instant, not a solve cap or truncation count.

### 16.7 Export, saving and release

1. Complete GH/API reads and CSV/group-minute exports while the run is alive; there is no public persisted-result reader across restarts.
2. Aligned-layer results already include target IDs, target types, detector coordinates, formatted LST/AT strings and S2 source mesh/face; detailed layer provides raw group/detector indices and microsecond times. For complete face maps or HOY/Minute series use the corresponding GH batteries.
3. group-minute v2 export: `FlareReaders.ExportGroupMinutesV2(runId, groupMapCsv, groupInfoCsv, options, outputPath)` and `FlareReaders.ExportCalendarDaylightMask(runId, path, timeBasis)`; `summary_only_` has no per-event rows and cannot export. Old `ExportGroupMinutes` remains (v1 schema).
4. Release only after all downstream batteries and scripts no longer need the run:

```csharp
bool released = FlareSolver.FlareResultStore.Release(runId);
int releasedCount = FlareSolver.FlareResultStore.ReleaseAll();
```

`Release` returns False for nonexistent/evicted IDs; `ReleaseAll` returns the number actually released. Release affects all GH batteries in the same process, not only the current script.

### 16.8 Low-level FFI and capabilities you should not assume

The low-level `flare_ffi.dll` is a **C ABI 4** native library, theoretically callable from C/C++/C#, but it is designed for solver integration, not as an ordinary user result-query service:

- You must create scene and catalog, set solve parameters, solve, read handles and release in order yourself; C# `run_id` and native pointer handles are not interchangeable persistent identifiers.
- `engine/crates/flare-ffi/include/flare_ffi.h` in the development tree cannot be used by allocating `FlareSolveParams` with an old layout; Rust and C# ABI 4 layout is **88 B**. The Yak package does not include a complete C/C++ SDK or standalone high-level examples.
- Internal Event/Candidate data uses SoA column layouts and is not a stable external serialization ABI; do not treat memory blocks as a public event file format.
- Under Summary, native `flare_event_count` is not the streaming total event count; use solve statistics such as `FlareSolveStats.accepted` when a total is needed.
- Native fine-facet API is `flare_set_fine_facet_mode(mode, omega_ratio)`: GH uses `mode=1, omega_ratio=1.0`, while native default is off; Summary+fine runs directly, switching to Full only with `retain_candidates_=1` or when per-event detail is needed. `mode=2` and diagnostic environment variables are not ordinary user workflows.

**Recommendation**: to output aggregates programmatically, install the Flare 1.12.7 package for your Rhino, reference `FlareSolver.gha` in the same Rhino/GH process, get `run_id` from the Solver and call `FlareReaders`: use the aligned layer (§16.4.1) for results consistent with GH batteries, or the detailed layer (§16.4.2) for raw low-level fields. Use the corresponding GH batteries for display series such as HOY/Minute; if you need complete per-event data or an independent external solve SDK, evaluate low-level FFI integration separately rather than assuming an arbitrary file API exists.

---

*Flare 1.12.7 English User Guide. If component pins differ from this document, the pins and `report` of the actual 1.12.7 `FlareSolver.gha` take precedence.*
