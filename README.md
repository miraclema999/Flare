# Flare

Flare is a **GPU-accelerated reflected-glare analysis plugin for Rhino 8 / Rhino 9 and Grasshopper**. It performs reverse ray tracing from observer points through specular/rough reflective facades to the sun and reports annual, hour-of-year, per-minute, per-face and per-instant glare metrics.

**Current release:** 1.12.6 · **Core ABI:** 4 · **Rule version:** `1.11.0-r3`  
**Components:** 27 C# Grasshopper components + 3 material Value List `.ghuser` user objects  
**Example templates:** 8 (`Flare Examples` component right-click → Examples)

> Flare is a research/engineering tool for reflected solar glare. It is not a DGP/DGI/UGR implementation. See the user guide for the exact metric definitions and limitations.

## Features

- Reverse analytic target paths + explicit GPU ray verification; Vulkan compute backend with CPU reference path.
- Specular, Fresnel and GGX rough materials; up to 4 bounces (default 3).
- Annual solar catalog with 1-minute continuous analysis; HOY and per-minute queries.
- CN National, CN Shanghai 2024, German LAI / FBA screening and S4 CIE 146 / Holladay compliance batteries.
- S1–S4 Window/Road batteries + `Flare Annual Basis` + `Flare S2 Evidence`; unified `status` codes.
- Face luminance, annual face glare maps, heatmap and per-instant path previews.
- `Flare Surface Sampler`, `Flare Nearest Detector`, `Flare Solar Time Index`, `Flare Minute Standard` / `Flare Minute Plot`.
- GPU culling with mixed group/per-triangle scheduling, fine-facet conservation and solar-disk footprint painting.
- 8 pre-wired examples in `templates/`, including `TemplateOPPO.gh`.

## Installation

Download the Yak package matching your Rhino from the repository's **Releases** page:

| Rhino | Package |
|---|---|
| Rhino 8.20–8.37 | `flare-1.12.6-rh8_20-win.yak` |
| Rhino 8.38+ | `flare-1.12.6-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.6-rh9_1-win.yak` |

Close Rhino, then install with Yak (or use Rhino's PackageManager):

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "path\to\flare-1.12.6-rh8_38-win.yak"
# Rhino 8.20-8.37: use flare-1.12.6-rh8_20-win.yak
# Rhino 9: use flare-1.12.6-rh9_1-win.yak
```

The package installs `FlareSolver.gha`, `flare_ffi.dll`, the three material `.ghuser` user objects, the 8 example templates and the manuals under `misc/manuals/`.

## Quick start

1. Open Rhino 8/9 and Grasshopper.
2. Place **Flare Examples** (Flare / Examples), right-click → **Examples**, and pick a template — for example `01 Window Compliance`, `04 Face Maps`, or `TemplateOPPO`.
3. Inspect the Location, Analysis Period, geometry and Solver Settings, then set the Solver `_run` input to `True`.
4. Read the Solver `run_id` with `Flare Annual Basis`, the S1–S4 batteries, HOY/Minute Series, or the face map batteries.

See [docs/Flare_User_Guide_CN.md](docs/Flare_User_Guide_CN.md) / [docs/Flare_User_Guide_EN.md](docs/Flare_User_Guide_EN.md) for the full pin-by-pin guide and public C# API examples.

## Repository layout

```text
csharp/                 C# Grasshopper components, interop and verification tools
engine/                 Rust workspace: flare-core, flare-vulkan, flare-pipeline, flare-ffi, flare-python
flare/                  Legacy Python reference implementation and tests
python/                 flare-export offline table materialisation package
templates/              8 Grasshopper example templates shipped in the Yak package
tools/                  Native/Yak build helpers and timing utilities
yak/                    Yak manifest and package icon
docs/                   User guides, Agent manuals, public API and component IO docs
dist/                   Build inputs and public notices (binaries are in Releases, not in git)
licenses/               Third-party licence texts
```

## Documentation

- [Chinese user guide](docs/Flare_User_Guide_CN.md)
- [English user guide](docs/Flare_User_Guide_EN.md)
- [Agent invocation manual (CN)](docs/Flare_1.12.6_实验调用手册_Agent版.md)
- [Agent invocation manual (EN)](docs/Flare_1.12.6_Experiment_Invocation_Manual_Agent_EN.md)
- [Group-Minute export API](docs/Flare_GroupMinutes_API_CN.md)
- [Component I/O and connections](docs/component_io_and_connections.md)
- [Interface reference](INTERFACE.md)
- [1.12.6 release record](docs/Flare_1.12.6_Delivery_20261221.md)

## Building from source

The project targets Windows x64. The build scripts currently use the example root path `D:\Flare`; adjust those paths in `tools/*.ps1` if you clone elsewhere.

### Native engine (Rust / Vulkan)

Requirements: Rust stable (the project scripts use the GNU Windows toolchain), a Vulkan-capable GPU/driver, and Khronos `glslang` for shader compilation. See `engine/README.md` and `tools/build-native.ps1`.

```powershell
# Build flare_ffi.dll (release)
cargo build --manifest-path engine\Cargo.toml -p flare-ffi --release
Copy-Item engine\target\release\flare_ffi.dll dist\flare_ffi.dll
```

### C# Grasshopper components

Requirements: .NET 8 SDK and Rhino 8/9 assemblies (`RhinoCommon.dll`, `Grasshopper.dll`, `GH_IO.dll`).

```powershell
dotnet build csharp\FlareSolver\FlareSolver.csproj -c Release -p:RhinoVersion=8
Copy-Item csharp\FlareSolver\bin\Release\FlareSolver.gha dist\FlareSolverRH8.gha
# RhinoVersion=8.20 uses .toolchain\rh8_20_sdk; RhinoVersion=9 targets Rhino 9
```

### Yak package

```powershell
powershell -File tools\build-yak.ps1 -Gha dist\FlareSolverRH8.gha -Out dist
```

The material `.ghuser` user objects can be regenerated inside Rhino 8 Grasshopper with `dist/user_objects/build_material_value_lists.py`.

## Licence and third-party notices

Flare source code is released under the MIT License; see [LICENSE](LICENSE). Third-party notices, including the MIT-licensed Foton project whose Vulkan runtime patterns are adapted in `engine/crates/flare-vulkan/src/runtime.rs`, are retained in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [licenses/Foton-MIT.txt](licenses/Foton-MIT.txt). Do not remove these notices from source or binary distributions.

## Limitations

- Results are in-process only (no cross-restart persistence).
- HOY/Minute/Face Luminance paths require a Full event store (`summary_only_ = False`); Summary-only provides aggregate evidence only.
- Numerical conventions and rule thresholds are versioned; see the user guide for applicability and coverage caveats.
