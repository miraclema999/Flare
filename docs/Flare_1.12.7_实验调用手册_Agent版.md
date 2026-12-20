# Flare 1.12.7 实验调用手册（Agent 版）

> 目标读者：负责批量实验/自动仿真的 Agent 或脚本作者。  
> 目标：**一次配对、一次求解、可重复地读出 1.12.7 的正确结果。**  
> 配套文档：`Flare_User_Guide_CN.md`、`Flare_GroupMinutes_API_CN.md`、`Flare_1.12.7_Delivery_20261221.md`。Yak 安装后，包内 `misc/manuals/` 提供中英文用户手册与 Agent 手册：`User_Guide_CN.md`、`User_Guide_EN.md`、`Agent_Manual_CN.md`、`Agent_Manual_EN.md`。

---

## 0. 环境变量设置方法与可复现启动脚本

**这些变量必须在启动 Rhino 之前设置。** Flare 的 C# 与原生 Rust 代码通过进程环境读取它们；Rhino 启动后再改系统环境或脚本变量，不能可靠影响已经运行的 Rhino 进程。变量不是 Grasshopper 输入，也没有界面控件。

### 0.1 用户手动启动（单次实验，推荐）

关闭所有 Rhino，然后在 PowerShell 中设置变量并启动：

```powershell
$env:FLARE_FORCE_FULL_EVENTS = "1"
$env:FLARE_GPU_CULL = "gpu"
$env:FLARE_AUTO_SUMMARY_THRESHOLD = "5000"
& "C:\Program Files\Rhino 8\System\Rhino.exe"
```

CMD：

```cmd
set FLARE_FORCE_FULL_EVENTS=1
set FLARE_GPU_CULL=gpu
"C:\Program Files\Rhino 8\System\Rhino.exe"
```

如果只需要当前用户长期生效，可用 Windows“系统属性 → 高级 → 环境变量 → 用户变量”，或：

```powershell
setx FLARE_FORCE_FULL_EVENTS 1
```

然后**完全退出并重新启动 Rhino**。删除变量时在环境变量界面删除，或：

```powershell
reg delete HKCU\Environment /v FLARE_FORCE_FULL_EVENTS /f
```

### 0.2 Agent 可复现启动脚本（每次实验一个 wrapper）

Agent 必须在启动 Rhino 的父进程中设置环境变量。示例：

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

- 对需要诊断采样的实验，可在同一脚本里再设置下面的诊断变量。
- 实验记录 JSON 必须保存实际使用的环境变量（见第 10.1 节示例）。
- 如果 Rhino 已由 Rhino MCP/RhinoAI 或其他常驻进程启动，需要先带环境变量重启该 Rhino；不能只在下游 GH 电池里改。

### 0.3 变量速查

| 变量 | 默认 | 作用 | 读取位置 |
|---|---|---|---|
| `FLARE_FORCE_FULL_EVENTS` | 未设置（允许自动 Summary） | `1/true/yes/on` 阻止大规模自动切换 Summary；**不覆盖显式 `summary_only_=True`** | C# `ApplyAutoSummary` |
| `FLARE_AUTO_SUMMARY_THRESHOLD` | `5000` | 自动 Summary 的检测点阈值；检测点 > 阈值且目录样本上界 > 10000 时自动切 Summary | C# `ApplyAutoSummary` |
| `FLARE_GPU_CULL` | 自动（优先 GPU 融合，含 1–63 点诊断切片） | `cpu`/`gpu`（或 `0`/`1`）强制 cull 轨道；仅显式 `cpu`、`max_bounces > 4` 或 GPU 准备失败时走 CPU skygrid | Rust `select_cull_backend` |
| `FLARE_GPU_CULL_MIN_DETECTORS` | `0`（不设小场景阈值） | 设为 `N` 时恢复旧行为：活跃检测点 `< N` 自动回退 CPU（如 `64`） | Rust `select_cull_backend` |
| `FLARE_C2_BOUNDS_MB` | 自动：有效 GPU 预算的 10%，夹在 `[32, 512] MB` | C2 方向包围表上限（MB）；显式覆盖夹在 `[1, min(1024, 显存/4, 有效预算/2)] MB` | Rust `compute_c2_bounds_cap_entries` |
| `FLARE_TRACE_SAMPLE` | 未设置 | `=1` 时逐事件采集诊断样本（等价 modulus=1） | Rust `DiagnosticSink::from_env` |
| `FLARE_TRACE_SAMPLE_MODULUS` | `0` | 每 N 个事件采样一次（优先于 `FLARE_TRACE_SAMPLE`） | 同上 |
| `FLARE_TRACE_SAMPLE_CAP` | `4096` | 诊断样本上限，最大 `100000` | 同上 |

其他常用进程环境变量（同样必须在启动 Rhino 前设置）：`FLARE_MAX_STORE_MB`（结果库内存预算）、`FLARE_RETAIN_CANDIDATES`、`FLARE_CHUNK_DETECTORS`、`FLARE_NATIVE_BATCH_RAYS`、`FLARE_MAX_TARGETS`、`FLARE_FINE_FACET_MODE`、`FLARE_SOLVE_PROFILE`、`FLARE_SOLVE_PROFILE_PATH`、`FLARE_CHUNK_TIMING`、`FLARE_STAGE3_THREADS`、`FLARE_ACCEPT_THREADS`、`FLARE_FACE_MAP_LIMIT`、`FLARE_FFI_DLL`。

> 只做普通 Full 求解时，优先使用 `summary_only_=False` 且控制检测点 ≤5000 或目录样本估计 ≤10000；`FLARE_FORCE_FULL_EVENTS=1` 主要用于大场景强制保留完整事件库，代价是内存显著增加。

---

## 1. 当前版本、安装与预检

当前版本 **1.12.7**：核心 ABI **4**，规则版本 **`1.11.0-r3`**，27 个 C# 组件（1.12.4 补充新增 Flare Minute Standard 与 Minute Plot 标准模式；4 个 S 电池尾部新增 target_segments_；1.12.5 将 GPU 混合裁剪设为默认启用，Settings `mixed_cull_` 默认 True，不连接 Settings 时也走混合裁剪；1.12.6 修复 disk_integration_ 大椭圆足迹网格跨度溢出导致的求解停滞；1.12.7 为 Yak 打包元数据与版本同步更新，功能不变）。Results 功能区按三段显示：

- **合规判定**：`Flare Annual Basis`、`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S2 Evidence`、`Flare S3 Window`、`Flare S3 Road`、`Flare S4 Window`、`Flare S4 Road`；
- **时间/测点读取**：`Flare HOY Glare`、`Flare Minute Series`、`Flare Nearest Detector`；
- **表面图**：`Flare Annual Face Glare Map`、`Flare Face Luminance Map`、`Flare Heatmap`。

### 1.1 安装位置

```text
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\FlareSolver.gha
%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\flare_ffi.dll
%APPDATA%\McNeel\Rhinoceros\packages\9.0\Flare\1.12.7\...
```

Rhino 8 与 Rhino 9 各装各的包。

### 1.2 预检清单

| 检查 | 期望 |
|---|---|
| `Flare Solver Settings` 输入数 | **13** |
| `Flare Annual Basis` 输入/输出数 | **1 / 9** |
| S 电池数量/形态 | S1 Window 3/13、S1/S2 Road 3/12、S2 Window 3/16、S2 Evidence 1/22、S3 Window 3/13、S3 Road 1/9、S4 Window 8/14、S4 Road 8/14 |
| 总 C# 组件数 | **27** |
| Solver 输入/输出数 | **16 / 4** |
| Solver `report` 第一行 | 含 `Flare Reverse Glare Solver 1.12.7 / flare-ffi 1.12.7` |
| `AnnualResult` / assessment 规则版本 | `1.11.0-r3` |
| 原生版本串 | 含 `annual-assessment, adaptive-sampling, catalog-coverage` |
| 运行结果存储 | 同进程最多 8 个 run；读完及时 `FlareResultStore.Release(runId)` |

---

## 2. 三种调用方式

### 2.1 方式 A：GH 组件（人工/画布 Agent）

1. 放 `Flare Location`、`Flare Solver Settings`（可选）、`Flare Reverse Glare Solver`；按需接 `Flare Analysis Period`。
2. 设置几何、检测点、视线、材料、目标类型与检测点。
3. `_run=True`，等 `report` 出现版本串。
4. 把 `run_id` 接到 `Flare Annual Basis` 定义统一行序，再接所需的 S 电池。
5. 判定看对应 S 电池的 `status`（0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN）与 `pass`；S4 不输出 pass/status。`include_segments_` 默认 False，只控制段表输出，不改变判定/连续时长；段表全部是“合格连续段”（不是只列 >30 min 或不合规段），详见各电池 tooltip。`target_segments_` 默认 False；与 include_segments_ 同时为 True 时 segment_* 改为按 Annual Basis target 行分叉的树（分支 i = target_ids[i]；目标 ID 排序，用 detector_target_ids 映射点；共享 target_id 合并）。 `Flare Examples` 右键 **Examples** 菜单提供 8 个当前模板（01 Window Compliance、02 Driver Glare、03 Single Instant、04 Face Maps、05 Sky Disc Dome、06 City Summary（伦敦金融城 4B，57,046 采样点）、Template_SolverAll、TemplateOPPO（自包含 OPPO 案例，1,520 点，S2 Window 状态经 Annual Basis detector_target_ids 映射到 Surface Sampler/Heatmap））。01/02 默认 Full（`summary_only_=False`），01 与 Template_SolverAll 含 Point→Nearest Detector→Minute Standard→Minute Plot 的 S1–S4 Window 合规链；02/05/06 保留玻璃与遮挡可见；04 `disk_integration_=True`；Template_SolverAll 不接 Period（全年）；HOY 查询对任意 HOY 按半个时间步匹配最近 1 分钟目录样本。

### 2.2 方式 B：GH C# Script + `FlareReaders`（推荐给批量实验 Agent）

`FlareReaders` 是**进程内 API**，只能读取当前 Rhino 进程 `FlareResultStore` 里存活的 `run_id`。公开 API 分两层：

- **GH 对齐层（推荐）**：`ReadAnnualBasis`、`ReadS1Window`、`ReadS1S2Road`、`ReadS2Window`、`ReadS2Evidence`、`ReadS3Window`、`ReadS3Road`、`ReadS4Window`、`ReadS4Road`。字段名/类型/域语义/统一状态码/格式化时间与 GH 电池输出对齐。
- **详细层（保留原低层数据）**：`ReadAnnualDetails`、`ReadS4Details`、`ReadGeometryDetails`，返回比 GH 输出更细的原始列/会计/诊断信息。

在脚本中引用已安装的 `FlareSolver.gha`，命名空间 `FlareSolver`。

### 2.3 方式 C：group-minute v2 + Python（离线表处理）

`FlareReaders.ExportGroupMinutesV2(runId, groupMapCsv, groupInfoCsv, options, outputPath)` 写出稀疏表；
`FlareReaders.ExportCalendarDaylightMask(runId, path, timeBasis)` 写出日历掩膜；
离线用 `python -m flare_export materialize`（需要 `numpy/pandas/pyarrow`）。详见 `docs/Flare_GroupMinutes_API_CN.md`。`summary_only_` 不保留逐事件行，不能导出。

---

## 3. 一次标准实验的 8 步

1. 启动 Rhino 前设置实验环境变量（见第 0 节），记录到实验元数据。
2. `FlareResultStore.ReleaseAll()`（仅新批次开始时）。
3. 用显式输入构造场景、太阳目录、13 项 Settings 与目标类型/ID。
4. 运行 `Flare Reverse Glare Solver`，读取 `report` 检查版本与 `Storage mode` / `Cull path`。
5. 读 `ReadAnnualBasis` 以及所需的 S1–S4 方法（或 GH S 电池）。
6. 需要 S2 最不利事件证据时读 `ReadS2Evidence`（或 `Flare S2 Evidence`）。
7. 需要离线表时 `ExportGroupMinutesV2` + `ExportCalendarDaylightMask`；需要诊断时读 `ReadSolveDiagnostics` / `ReadAdaptiveSampling`。
8. 记录 `run_id`、配置、report、coverage、环境变量；不再使用时 `FlareResultStore.Release(runId)`。

---

## 4. Solver 的 16 个输入（顺序固定）

| # | 输入 | 默认 | 说明 |
|---|---|---|---|
| 1 | `_meshes` | — | 反射面 Mesh；四边形按短对角线拆三角形 |
| 2 | `_occluders` | 空 | 可选遮挡体（Mesh/Brep/Surface/Extrusion），自身不产生眩光 |
| 3 | `_materials` | `fresnel_single\|1.52` | 材料库，`model\|value` 或 `tag\|model\|value` |
| 4 | `_face_materials` | 全 0 | 面→材质索引，支持单值 / 每 mesh / 逐面 / DataTree |
| 5 | `_points` | — | 检测点列表（必选） |
| 6 | `_eye_directions` | — | 视线方向（共享或逐点） |
| 7 | `_directions` | +Z | 采样半球轴；空接收面法向时也是投影回退轴 |
| 8 | `_target_ids` | `detector_<i>` | 目标 ID；Full 中相同 ID 合并为目标，Summary 要求唯一 |
| 9 | `_target_types` | window | `window` 或 `driver` |
| 10 | `_location` | — | Flare Location（year/lat/lon/tz） |
| 11 | `period_` | 全年 | Flare Analysis Period（可选） |
| 12 | `max_distance_` | 0 | 检测点到面的距离上限；0 不限 |
| 13 | `settings_` | 默认 | Flare Solver Settings（可选） |
| 14 | `enable_ggx_` | False | 启用 GGX 粗糙轨道；粗糙结果进入 S4 与逐面电池 |
| 15 | `_run` | False | True 才求解 |
| 16 | `receiver_normals_` | 空 = `_directions`/轴回退 | 每检测点接收面法向，用于 S4 投影辐照度 |

输出：`run_id`、`detector_count`、`event_count`、`report`。

**关键口径**：

- `_target_ids` 相同的一组检测点在 `Flare Annual Basis` / S 电池中合并为一个敏感目标；`_target_types` 同 ID 混用 window/driver 会报错。
- Summary 模式要求每个检测点唯一 target id；需要共享目标时使用 Full。
- 粗糙 GGX 只叠加进 `Flare S4 Window` / `Flare S4 Road` 与逐面电池；Annual Basis、S1–S3、HOY 只统计镜面轨道。
- `_materials` 支持 `constant|r`、`fresnel_single|n`、`fresnel_plate|n`、`fresnel_schlick|F0`、`ggx|F0|alpha[|rho_d]`、`ggx_aniso|F0|ax|ay|angle_deg[|rho_d]`。

---

## 5. Settings 的 13 个输入与关键默认项

| # | 输入 | 默认 | 说明 |
|---|---|---|---|
| 1 | `max_bounces_` | 3 | 最大镜面反射次数，≥0 |
| 2 | `samples_` | 64 | 每检测点粗拓扑采样数，>0 |
| 3 | `min_throughput_` | 0.001 | 累计反射率截止，必须 >0（遮挡依赖它） |
| 4 | `solar_disk_degrees_` | 0.266 | 太阳圆盘角半径，`0 < 值 ≤ 1` |
| 5 | `min_altitude_` | 0 | 最低太阳高度角，`[0, 90)`；CN/上海合规通常显式设 10 |
| 6 | `time_step_minutes_` | 1 | 连续分析步长，`0 < 值 ≤ 1` |
| 7 | `vram_budget_mb_` | 0 | GPU 融合 cull 显存预算；0 = 按显存自动 |
| 8 | `summary_only_` | False | O(D) 城市流式汇总；规模条件满足时即使 False 也会自动切换 |
| 9 | `face_map_budget_mb_` | 0 | 逐面严重度图内存预算；0 = 按物理内存自动 |
| 10 | `disk_integration_` | False | 面图用太阳圆盘足迹/逐顶点光斑积分 |
| 11 | `curved_fine_facet_` | True | 曲面细面片立体角守恒（Auto 1.0 Ω_sun）；可与 Summary 同开 |
| 12 | `adaptive_rounds_` | 0 | 有界方向空间加密轮数，0–4；预算耗尽时 coverage 标为不完整 |
| 13 | `mixed_cull_` | True | GPU 混合裁剪（1.12.4 补充六；1.12.5 起默认开启）；不连接 Settings 也默认 True；设 False 回到旧路径；`FLARE_GPU_CULL_ALGO` 环境变量仍优先（legacy/c2 关，mixed 开） |

### 5.1 实验必须显式设置的关键项

| 项目 | 默认 | 建议 |
|---|---|---|
| `min_altitude_` | 0 | 按规则显式设置（CN/上海通常 10；25 节气 preset 会自动采用 10） |
| `summary_only_` | False | 显式设 0/1，并记录 report 的 `Storage mode`；大场景需要 Full 时在启动 Rhino 前设 `FLARE_FORCE_FULL_EVENTS=1` |
| `enable_ggx_` | False | 有 GGX 材料必须 True |
| `adaptive_rounds_` | 0 | 需要补充采样才设 1–4 |
| `mixed_cull_` | True | 1.12.5 默认开启（不接 Settings 也开启）；结果回归/排障可设 False 或启动前设 `FLARE_GPU_CULL_ALGO=legacy|c2` |
| `target_ids` | `detector_<i>` | 共享受体实验显式同一 ID；Summary 必须唯一 |
| `target_types` | 全部 window | driver 实验必须显式设置 |
| `receiver_normals_` | 回退 axis | 投影 S4 实验建议显式 |
| `materials` / `_face_materials` | 默认单材质 | 按实验显式设置 |
| `max_distance_` | 0 | 按实验显式设置 |
| `FLARE_GPU_CULL` / `FLARE_AUTO_SUMMARY_THRESHOLD` / `FLARE_FORCE_FULL_EVENTS` | 见第 0 节 | 在启动 Rhino 前设置并记录 |

---

## 6. 规则标准怎么选

GH 端用独立 S 电池选择规则；公开 API 的 `standardCode`（0–3）是**读取时**参数，一次求解可分别读取。`0` 为 legacy 口径，只用于复现旧研究；新实验显式使用 1/2/3。

| 代码 / GH 电池 | 规则 | 适用 |
|---|---|---|
| 0（公开 API legacy） | legacy（1.7.0 口径） | 只做历史复现 |
| 1 / `Flare S1 Window` + `Flare S1/S2 Road` | CN_National（GB 55016 / GB/T 18091） | 国标窗眩光 0–45° + 连续 >30 min；驾驶员禁止 |
| 2 / `Flare S2 Window` + `Flare S2 Evidence` | CN_Shanghai_2024 | 上海敏感建筑 S2（时间 OR 亮度） |
| 3 / `Flare S3 Window` + `Flare S3 Road` + `Flare S4 Window` / `S4 Road` | DE_LAI / FBA / CIE 146 | 德国 LAI 固定受体、道路 FBA、国际失能眩光 |

---

## 7. 材料字符串

| 写法 | 含义 |
|---|---|
| `constant\|0.5` | 固定反射率镜面 |
| `fresnel_single\|1.52` | 单面空气-玻璃，约 4.3% 法向 |
| `fresnel_plate\|1.52` | 双面玻璃板，约 8.2% 法向 |
| `fresnel_schlick\|0.12` | 镀膜 low-e，法向 F0=0.12，掠射上升 |
| `ggx\|0.6\|0.2` | GGX，F0=0.6、alpha=0.2 |
| `ggx\|0.6\|0.2\|0.05` | GGX + 漫反射 rho_d=0.05 |
| `ggx_aniso\|0.6\|0.3\|0.1\|45` | 各向异性 GGX（ax/ay/角度） |

`tag|model|value` 会改变 `run_id`；实验建议统一命名便于日志。

---

## 8. 输出口径与公开 API

所有 Annual/S1–S4 输出保持 `Flare Annual Basis.target_ids` 的完整行序；域外行保留并标记 N/A（S4 域外数值为 NaN、`projection_status=-1`）。统一状态码（S1–S3）：

| 值 | 含义 |
|---|---|
| 0 | PASS |
| 1 | FAIL |
| 2 | NOT_APPLICABLE（目标/检测点不在本电池域内） |
| 3 | UNKNOWN/INCOMPLETE（覆盖不完整或 verdict 不可用） |

`pass` 仅在 `status == 0` 时为 True。S4 不输出 status/pass。

### 8.1 GH 输出

- **`Flare Annual Basis`**：`target_ids`、`target_types`、`points`、`total_minutes`、`slight_minutes`、`strong_minutes`、`max_B`、`detector_target_ids`、`report`。Full 按唯一 target id 排序；Summary 保持检测点顺序（要求唯一 target）。
- **`Flare S1 Window`**：`status`、`pass`、`target_ids`、`over30_counts`、`max_continuous_minutes`、`segment_targets`、`segment_types`、`segment_starts`、`segment_ends`、`segment_minutes`、`segment_start_true_solar`、`segment_end_true_solar`、`report`。
- **`Flare S1/S2 Road`**：`status`、`pass`、`target_ids`、`driver_prohibited`、同样的 `segment_*` 7 列、`report`。
- **`Flare S2 Window`**：`status`、`pass`、`target_ids`、`time_fail`、`luminance_fail`、`time_max_cont_min`、`peak_B_applicable`、`peak_B_violation`、同样的 `segment_*` 7 列、`report`。
- **`Flare S2 Evidence`**：`target_ids`、`evidence_status`、`peak_B_0_15`、`peak_B_15_30`、`worst_B`、`worst_limit`、`worst_excess_ratio`、`worst_elevation_deg`、`worst_tier`、`worst_detector`、`worst_sequence`、`worst_time_index`、`worst_time_LST`、`worst_time_AT`、`worst_first_face`、`worst_source_mesh`、`worst_source_mesh_face`、`worst_segment_start_LST`、`worst_segment_end_LST`、`worst_segment_start_AT`、`worst_segment_end_AT`、`report`。
- **`Flare S3 Window`**：`status`、`pass`、`target_ids`、`max_daily_minutes`、`annual_hours`、`segment_*` 7 列、`report`。
- **`Flare S3 Road`**：`status`、`pass`、`points`、`max_lspec_cdm2`、`s3_road_fail`、`noexempt_max_daily_minutes`、`noexempt_annual_hours`、`noexempt_pass`、`report`。
- **`Flare S4 Window` / `Flare S4 Road`**：`max_Lv`、`max_TI`、`peak_irradiance`、`exceeded_minutes`、`exceeded_pct`、`points`、`exempted_minutes`、`max_daily_exceeded_minutes`、`raw_exceeded_minutes`、`max_daily_raw_exceeded_minutes`、`max_daily_exempted_minutes`、`peak_projected_irradiance`、`projection_status`、`report`。

`include_segments_` 只控制是否发布段表，不改变 `status`/`pass` 或连续时长；段表列出的是**合格连续段**（不是只列失败段），具体规则见各电池 tooltip；Summary 不保留段表。`target_segments_=True` 时 `segment_*` 为按 Annual Basis target 行分叉的树（分支 i = target_ids[i]；target_ids 排序唯一；共享 target_id 合并；04 的 462 个 target 分支需用 detector_target_ids 映射 detector，分支顺序不保证等于 detector 序号）。

- **`Flare Minute Standard`**（10/7，读时）：输入 `_run_id`、`detector_`、`standard_`（1=S1,2=S2,3=S3,4=S4 Window；组件面板在 `standard_` 与 `age_` 间有横线分隔）及 S4 参数 `age_`/`lv_threshold_`/`adaptation_mode_`/`adaptation_Lb_`/`exempt_direct_sun_`/`pigmentation_`/`model_`；输出 `series`（Goo）、`times`、`indices`、`codes`、`values`（S4 Lv）、`flags`、`report`。只读取现有结果，不改变 Solver 计算速度/结果。
- **`Flare Minute Plot`**（9/6）：新增 `_standard_series_` 输入；接 `Flare Minute Standard.series` 后按 S1–S4 Window 合规 code 着色（S1: 1/2；S2: 1/2/3/4；S3: 1/2；S4: 1 低于阈值/2 超标/3 豁免），离散图例/标题/report 自动生成；原 B/θ/severity/count 模式保持。

### 8.2 公开 API：GH 对齐层

使用前确保 `run_id` 仍在结果库中；这些方法返回与 GH 输出对齐的强类型对象（均包含 `Report`；数组按 GH 行长）：

| 方法 | 返回类型 | 对应 GH 电池 |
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

GH 对齐层固定使用正式 stride=1 口径（与 GH 电池一致）；需要时间步长抽稀时使用详细层。

### 8.3 公开 API：详细层（原低层数据的新名字）

| 方法 | 返回类型 | 用途 |
|---|---|---|
| `FlareReaders.ReadAnnualDetails(runId, standardCode, timeStride = 1, includeSegments = false)` | `AnnualDetailResult` | 原始 Annual 列 + S2 通道/证据（所有标准均可返回）+ assessment 状态/会计 + 原始 segment 索引 + `TargetIds`/`DetectorTargetIds`/`Points`；stride>1 仅 Full（探索性），Summary 抛 `NotSupportedException` |
| `FlareReaders.ReadS4Details(runId, model, age, pigmentation, lvThreshold, adaptationLb = 5.0, exemptDirectSun = false, timeStride = 1)` | `S4DetailResult` | 原始全检测点 S4 行（不做域过滤）+ `TargetIds`/`TargetTypes`/`Points` |
| `FlareReaders.ReadGeometryDetails(runId, timeStride = 1)` | `GeometryDetailRow[]` | 完整 16 列几何聚合（原 `ReadDetectorGeometryMetrics` 的详细数据） |

旧名称 `ReadAnnualWithStandardStrided`、`ReadAnnualWithStandardExploratoryStrided`、`ReadDisabilityStrided`、`ReadDetectorGeometryMetrics` 及其返回类型保留为 `[Obsolete]` 兼容别名；新实验请使用上表新名字。

### 8.4 结论怎么判

GH 端直接看 S 电池的 `status` / `pass`；公开 API 的 `ReadS1Window` / `ReadS2Window` / `ReadS3Window` 同样返回 `Status`/`Pass`（与 GH 一致）。详细层 `AnnualDetailResult` 保留原生 `EvaluationVerdict`/`CoverageStatus`/`Applicability`，若自行派生判定请遵循：

```csharp
bool applicable = detail.Applicability[g] == 1;
bool complete = detail.CoverageStatus[g] == 0;
bool failed = detail.EvaluationVerdict[g] == 1;
bool passed = detail.EvaluationVerdict[g] == 0 && complete && applicable;
```

`failed` 在 coverage 不完整时仍成立；`!failed && !passed` 必须写为 Unknown/不完整，不能写成合规或零风险。S3 Window 的 FAIL/UNKNOWN 由 `max_daily_minutes > 30` 或 `annual_hours > 30` 与 coverage 派生（见 `ReadS3Window`）。

### 8.5 S2 通道与证据

- GH：S2 六通道/时长与判定在 `Flare S2 Window`；最不利事件/峰值/面号/时间/段明细在 `Flare S2 Evidence`。
- 公开 API：`ReadS2Window` 返回通道与统一判定；`ReadS2Evidence` 返回全部证据字段（含 LST/AT 字符串与源 mesh/face）。
- 详细层 `ReadAnnualDetails` 在所有 `standardCode` 下都返回完整的原生 S2 通道与 S2 证据字段（辅助标准2评估结果），不再出现空通道与有证据混用。
- 最不利事件按 **B/限值比最大** 选择；0–15° 限值 2000，15–30° 限值 4000；无违规时相关字段为 NaN/空/-1 哨兵。

### 8.6 S4 参数与阈值

`model=0` 为 CIE 146:2002；`model=1` 为 Holladay/Hassall。`adaptation_mode`: 0=城市白昼 Lb 1000、1=道路 Lb 5、2=黄昏/阴天 Lb 10；`adaptation_Lb>0` 覆盖预设。`exempt_direct_sun` 需要保留 packed scene（Full 或已预计算的 Summary 预设）；Summary 只支持七组规范预设。

---

## 9. 诊断、自适应与几何详细数据

### 9.1 诊断

诊断默认关闭。**在启动 Rhino 之前**设置环境变量（见第 0 节）：

```
FLARE_TRACE_SAMPLE=1
# 或
FLARE_TRACE_SAMPLE_MODULUS=100
FLARE_TRACE_SAMPLE_CAP=20000
```

求解后：

```csharp
var diag = FlareReaders.ReadSolveDiagnostics(runId);
var export = FlareReaders.ExportDiagnosticSamples(runId, @"D:\exp\trace.jsonl");
```

`SampleCount=0` 表示求解时未开启诊断。`ReadAdaptiveSampling(runId)` 返回 `Enabled/Stable/Incomplete/RoundCount/BaselineRays/SupplementalRays/TotalRays`；`Incomplete=true` 时 Annual 的 `coverage_status=1`。

### 9.2 几何详细数据

`FlareReaders.ReadGeometryDetails(runId, timeStride: 1)` 返回逐检测点 16 列几何聚合（事件数、二跳/负仰角计数、首跳距离、fill、Ω 比、视角/仰角/太阳角、最大 panel 数、S3 `L_spec`/无豁免时长与判定）；`ReadS3Road` 已把其中与 GH `Flare S3 Road` 对齐的子集整理为状态/输出。

---

## 10. 导出 group-minute v2（跨进程实验）

### 10.1 C# 导出

```csharp
var options = new GroupMinuteOptions
{
    TimeBasis = 2,                 // 2 = local standard; 1 = AT; 0 = native (归一为 2)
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

`summary_only_` 的 run 不能导出 group-minute；需要逐事件行时用 Full。输出 `Path`、`CoveragePath`、`RunManifestPath`、`GroupsPath`、`RuleVersion`；`CompressSparse=true` 时传 `.csv` 实际写 `.csv.gz`。

### 10.2 Python 物化

```bash
python -m flare_export materialize \
  --sparse  D:/exp/run/group_minutes.csv.gz \
  --calendar-mask D:/exp/run/mask.csv \
  --out D:/exp/run/month_hour.csv \
  --mode month_hour
```

CLI 自动查找 `<sparse>.coverage.csv` 与 `<sparse>.run.json`；SHA-256 不符会报错；`--mode dense`/`month_hour` 需要 `--calendar-mask`；`--mode sparse` 不需要。

### 10.3 覆盖状态

| `coverage_status` | 含义 | 处理 |
|---|---|---|
| 0 | 完整计算 | 可用 |
| 1 | 缺测/不完整 | NaN，不能当 0 |
| 2 | 不适用（如白天但不在分析窗口） | 不参与统计 |
| 3 | 不支持（如仅粗糙事件） | 镜面指标 NaN，保留 `covered_minutes` |

`rough_coverage=2` 表示只有粗糙贡献、逐事件镜面导出不支持，不是没有眩光。

---

## 11. 批量实验协议与记录字段

1. 启动 Rhino 前设置环境变量并记录（第 0 节）。
2. 新批次开始才 `FlareResultStore.ReleaseAll()`。
3. 构建/复用场景与 catalog，显式设置 13 项 Settings 和目标 ID/类型。
4. `Solver _run=True`，检查 `report` 版本、`Storage mode`、`Cull path`、coverage。
5. 读取：`ReadAnnualBasis`、按需 S1/S2/S3/S4 对齐方法、`ReadS2Evidence`、详细层（仅在需要原始字段时）。
6. 需要时导出 group-minute v2 / 日历掩膜。
7. 保存 `run_id`、配置 JSON、`report`、coverage、S2 证据与环境变量。
8. `FlareResultStore.Release(runId)`。

### 11.1 建议保存的字段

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

## 12. 最小 C# 读取示例

```csharp
using System;
using FlareSolver;

var runId = runIdInput; // 来自 Solver 的 run_id 输出

// GH 对齐层（正式 stride=1；一次读取与 GH 电池同口径）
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
    if (s2.Status[g] == 0 && s2.Pass[g]) { /* 合规 */ }
}

// 详细层（原始字段；stride=1 formal；stride>1 仅 Full）
var detail = FlareReaders.ReadAnnualDetails(
    runId, standardCode: 2, timeStride: 1, includeSegments: true);
var s4detail = FlareReaders.ReadS4Details(
    runId, model: 0, age: 60.0, pigmentation: 0.5,
    lvThreshold: 500.0, adaptationLb: 1000.0,
    exemptDirectSun: false, timeStride: 1);
var geom = FlareReaders.ReadGeometryDetails(runId, timeStride: 1);

if (detail.RuleVersion != "1.11.0-r3")
    throw new Exception("wrong rule version: " + detail.RuleVersion);

// 读完释放
FlareResultStore.Release(runId);
```

---

## 13. Full vs Summary、GPU/CPU 与规模

- `summary_only_=False`：完整 EventStore，能读 HOY/Minute/Face/Path 与全部详细层。
- `summary_only_=True`：只保留 O(D) 汇总；Annual Basis、S1–S4 电池、S2 通道/证据（要求唯一 target id）、S3 几何诊断、S4 规范预设、预算内面图可用；HOY、Minute Series、Face Luminance、group-minute 导出不可用；Summary 仅 stride=1。
- 自动切换条件：检测点 > 5000 且按目录样本数上界估计 > 10000；启动前设 `FLARE_FORCE_FULL_EVENTS=1` 可阻止自动切换（内存会很高）。
- 默认 cull：自动模式优先 GPU 融合，**包括 1–63 个活跃检测点的诊断/切片**；CPU skygrid 仅在 `FLARE_GPU_CULL=cpu`、`max_bounces > 4` 或 GPU 静态准备失败时使用。需要恢复旧的“少于 N 点走 CPU”行为时设 `FLARE_GPU_CULL_MIN_DETECTORS=64`。
- C2 方向包围表预算自适应：默认取有效 GPU 预算的 10%（夹在 32–512 MB），可用 `FLARE_C2_BOUNDS_MB` 覆盖；实际只按 `bounds_entries` 分配所需大小。
- 性能参考（5000 点×5 太阳、8192 三角面合成镜面场景）：CPU 约 2.9 s，GPU 融合约 6.8 s，Summary 约 4.7 s（具体取决于场景与驱动）。

---

## 14. 常见错误

| 错误 | 后果 | 正确做法 |
|---|---|---|
| 在 Rhino 已启动后才设置 `FLARE_*` 环境变量 | 当前 Rhino 不生效 | 关闭 Rhino，在启动前设置或用第 0 节 wrapper |
| `ReadAnnualWithStandardStrided` 传 `timeStride>1` | 抛 `ArgumentException` | 改用 `ReadAnnualDetails(..., timeStride)`（仅 Full；Summary 抛 `NotSupportedException`） |
| 新实验用 `standardCode=0` | 读的是 legacy 结论 | 显式 1/2/3，或使用 GH S 电池 |
| `target_ids` 留空但以为同一受体 | 每个检测点独立目标 | 显式同一 ID（Summary 必须唯一） |
| 多检测点共享 `target_id` 又用 Summary | S2/Annual 报不支持 | 用 Full 或唯一 ID |
| `coverage_status=1` 却写“通过” | 结论错误 | 写 Unknown/不完整 |
| 把 `total_minutes` 当“安全分钟” | 语义错误 | 它是 slight+strong 并集分钟 |
| 把 `max_B` 当违规峰值 | 可能把未超限事件当违规 | 用 `S2PeakBViolation`/`S2WorstB`（GH：`peak_B_violation`/`s2_worst_*`） |
| 用 `peak_B_applicable` 代替最不利事件 | 不知道面/时刻/档位 | 用 `ReadS2Evidence` / `Flare S2 Evidence` |
| Summary 里导出 group-minute | 无逐事件行，报错 | 用 Full |
| 改太阳半径后手工复用旧结果 | fill/投影不匹配 | 重新求解；GH 会自动 Fresh |
| 旧画布组件实例引脚异常 | 旧实例不会自动升级 | 删除重放组件（升级包后） |

---

## 15. 实验前检查表

- [ ] Rhino 启动前已设置并记录需要的 `FLARE_*` 环境变量（见第 0 节）。
- [ ] Solver `report` 含 `Flare Reverse Glare Solver 1.12.7` 与 `flare-ffi 1.12.7`。
- [ ] 13 项 Settings、目标 ID/类型、材料、接收面法向均已显式记录。
- [ ] `Storage mode`（Full/Summary）与 `Cull path` 已记录，而非仅凭输入假设。
- [ ] 使用的 S 电池/公开 API 与标准（1/2/3）一致；`include_segments_` 按需设置。
- [ ] `coverage_status` / Incomplete 状态已检查，不完整时未写成 PASS。
- [ ] S2 证据读取 `ReadS2Evidence` 或 `Flare S2 Evidence`（需要时）。
- [ ] group-minute v2 导出配套掩膜/覆盖侧车，SHA-256 校验通过。
- [ ] 不再使用的 `run_id` 已 `FlareResultStore.Release(runId)`。

---

## 16. 一句话流程

**设置环境变量并启动 Rhino → 显式 13 项 Settings + 目标 → 求解并检查 report → 用 GH S 电池或 `ReadAnnualBasis`/`ReadS1Window`…`ReadS4Road` 读取 → 需要时读 `ReadS2Evidence`/详细层/导出 group-minute v2 → 保存并释放。**
