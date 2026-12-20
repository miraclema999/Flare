# Flare 1.12.7 中文用户手册

**适用版本：Flare 1.12.7（ABI 4，Rhino 8.20+ / Rhino 9.1+，Windows x64；Rhino 8 提供 8.20 与 8.38 两种构建）**

Flare 是一个面向建筑幕墙的**反射眩光分析插件**：用 GPU 反向光线追踪求“太阳 → 反射面 → 观察点”的镜面/粗糙反射路径，再把结果整理成全年、逐时、逐分钟、逐面和逐时刻的眩光指标，并提供反射天空圆盘/天球的可视化。

> 本文档按 **1.12.7** 组件、引脚与公开接口编写。共 **27 个 C# 组件**（随 `FlareSolver.gha` 安装；其中 `Flare Examples` 与 `Flare Minute Plot` 为原型）+ **3 个材质 Value List 用户对象**（`.ghuser`，已随 Yak 包安装；只有手动安装时才需复制）。Results 按功能分三段：合规判定（`Flare Annual Basis` + 7 个 S 电池 + `Flare S2 Evidence`）、时间/测点读取、表面图。**1.12.4** 将公开 `FlareReaders` API 与当前 GH 电池输出对齐（`ReadAnnualBasis`、`ReadS1Window`/`ReadS2Window`/`ReadS3Window`、`ReadS1S2Road`/`ReadS3Road`、`ReadS2Evidence`、`ReadS4Window`/`ReadS4Road`），原低层接口改名为 `ReadAnnualDetails`/`ReadS4Details`/`ReadGeometryDetails`；并新增 Rhino 8.20+ 兼容 Yak 包（`rh8_20`）。核心 ABI 仍为 4，规则版本 `1.11.0-r3`，数值口径不变。1.12.4 补充新增 `Flare Minute Standard`、`Flare Minute Plot` 标准模式、S 电池尾部可选 `target_segments_` 输入与段表 tooltip；组件数 26→27、S 电池输入数 +1、Minute Plot 输入数 +1。**1.12.5** 将 GPU 混合裁剪设为默认启用：`Flare Solver Settings` 的 `mixed_cull_` 默认 **True**，不连接 Settings 时 Solver 也默认走混合裁剪；需要旧路径可设 `mixed_cull_=False` 或启动前设 `FLARE_GPU_CULL_ALGO=legacy|c2`。ABI 4、规则 `1.11.0-r3`、27 组件与 7 模板不变。**1.12.6** 修复 `disk_integration_` 开启时掠射事件的大椭圆足迹在 `DiskFootprint::mark` 中导致网格跨度整数溢出、绕过 4096 格保护而长时间停滞的 bug；包内 Examples 模板后续加入自包含 `TemplateOPPO.gh`，共 **8 个模板**。**1.12.7** 为 Yak 打包元数据与版本同步更新，功能、ABI 4、规则 `1.11.0-r3`、27 个组件与 8 个模板均与 1.12.6 相同。
>
> 阅读提示：表格中的 `\|` 只是为了 Markdown 表格不断列；实际材质字符串用单个 `|` 分隔，例如 `lowe_16|constant|0.16`。

---

## 目录

1. [Flare 能做什么](#1-flare-能做什么)
2. [安装与版本](#2-安装与版本)
3. [五分钟上手](#3-五分钟上手)
4. [电池总览](#4-电池总览)
5. [Setup 电池](#5-setup-电池)
6. [Run 电池：Flare Reverse Glare Solver](#6-run-电池flare-reverse-glare-solver)
7. [Results 电池](#7-results-电池)
8. [Analyze 与 Examples 电池](#8-analyze-与-examples-电池)
9. [Materials 材质预设电池](#9-materials-材质预设电池)
10. [数据流与连接规则](#10-数据流与连接规则)
11. [指标、单位与验收口径](#11-指标单位与验收口径)
12. [典型场景配方](#12-典型场景配方)
13. [排错](#13-排错)
14. [边界与限制](#14-边界与限制)
15. [附录：材质字符串与输出速查](#15-附录材质字符串与输出速查)
16. [数据获取与公开 C# API](#16-数据获取与公开-c-api)

---

## 1. Flare 能做什么

Flare 的核心是一次求解、多角度读取：

```text
场景网格 + 检测点 + 视线 + 地点/时间
        ↓
Flare Reverse Glare Solver（GPU 反向光线追踪）
        ↓  run_id
Annual Basis / S1–S4 合规电池 / HOY / Minute / Face / Nearest
```

### 1.1 主要功能

- **全年反射眩光分析**：统计每个检测点/敏感目标的 slight、strong、规则命中分钟数、峰值亮度 B、超过 30 分钟的连续段、最长连续时间。
- **逐时（HOY）查询**：给定 Ladybug 分数小时，读取该时刻的代表事件亮度、严重度、θ、事件数；可展开单检测点明细与光路预览。
- **逐分钟序列**：输出事件分钟的时间、HOY、亮度、θ、严重度；`indices` 可直接喂给逐面电池。
- **逐面亮度/眩光图**：把某一时刻的反射亮度或全年最坏严重度映射到每个原始面，在 Rhino 视口用伪色显示。
- **CIE 146:2002 失能眩光**：等效 veil luminance `Lv`、阈值增量 `TI`、反射辐照度、超限分钟与占比；支持年龄、色素、背景亮度、直射太阳豁免。
- **粗糙面 GGX**：喷砂/拉丝金属、磨砂玻璃等 `ggx` / `ggx_aniso` 材质；粗糙轨道只叠加进 S4 与逐面电池，Annual/HOY 仍只统计镜面轨道。
- **遮挡分析**：任意 Mesh/Brep/Surface/Extrusion 作为不透明遮挡体，检测器→镜面、镜面→太阳两段都生效。
- **反射天空圆盘/天球**：单点、实时（10–50 ms 级）的反射天空分析；屏幕锁定 HUD 圆盘、64×16 色矩阵、三维天球；三套配色方案 A/B/C。
- **目标验收**：`window` / `driver` 两类敏感目标；完整事件库中，同一 `_target_id` 的多个检测点可在 Annual Basis 与 S 电池中合并为一个目标（城市流式模式要求一检测点一目标）。1.12.0 起按 S1–S4 拆分为独立 S 电池，统一 `status`/`pass` 与完整行序。
- **曲面细面片守恒**：1.9.0 默认开启 `curved_fine_facet_`，改善未归并曲面三角面元的太阳盘覆盖计算；平面共面归并场景保持原路径。
- **城市级流式汇总**：`summary_only_` 只保留 O(D) 汇总，支持 Flare Annual Basis、S1–S4 电池（S4 仅七组规范预设）、S2 证据与几何汇总；大场景可按阈值自动切换。
- **公开数据 API**：随 GHA 提供 `FlareSolver.FlareReaders`，可在同一 Rhino 进程内直接返回 Annual、S4/Disability 和几何汇总对象，无需另装 Flare SDK。
- **材质预设**：玻璃/幕墙、非玻璃立面、GGX 粗糙材质三组 Value List，一键接到 `_materials`。

### 1.2 它不是什么

- 不是完整的辐射度渲染器；输出亮度按 **B = ρE/π**（cd/m²）计算，不等同于 DGP、DGI 或 UGR。
- Annual/HOY 只统计**镜面轨道**；粗糙 GGX 面请用 **Flare S4 Window / S4 Road** 或逐面电池评估。
- `run_id` 只在当前 Rhino 进程内有效，不跨重启持久化；公开 C# API 也不是跨进程服务或独立结果文件读取器。
- 高层 `FlareReaders` 不提供完整逐事件/逐事件几何的批量导出；HOY、Minute 等展示数据仍可经对应 GH 电池获取。
- 仅 Windows x64；原生核心 `flare_ffi.dll` 不支持 Rhino for Mac。

---

## 2. 安装与版本

### 2.1 Rhino / 包版本

| 发行包 | 适用 Rhino | 引用 |
|---|---|---|
| `flare-1.12.7-rh8_20-win.yak` | **Rhino 8.20+** | RhinoCommon / Grasshopper 8.20（覆盖 8.20–8.37） |
| `flare-1.12.7-rh8_38-win.yak` | **Rhino 8.38+** | RhinoCommon / Grasshopper 8.38 |
| `flare-1.12.7-rh9_1-win.yak` | **Rhino 9.1+** | RhinoCommon / Grasshopper 9.1 |

- Yak 包名：`Flare`；版本：`1.12.7`；平台：Windows x64。
- Rhino 8 的两个包都安装到同一包目录：8.38+ 优先 `rh8_38`，8.20–8.37（或其他无法加载 `rh8_38` 的 Rhino 8）安装 `rh8_20`。本轮未构建 Rhino 8.0–8.19（.NET 7）与 Rhino 7 兼容包。
- 只安装与当前 Rhino 匹配的包。本地 `.yak` 安装是显式安装，不校验分发标签，装错版本可能无法加载。
- 原生库 `flare_ffi.dll` 与 `FlareSolver.gha` 同目录；Solver 的 `report` 会打印实际版本、ABI 与原生库路径。
- 本文只核对本地签核产物；公共 PackageManager 的实际可见性以服务器为准，不能仅凭本地 `.yak` 文件推断。
- Yak 包在 `misc\manuals\` 中随附中英文用户手册与 Agent 调用手册：`User_Guide_CN.md`、`User_Guide_EN.md`、`Agent_Manual_CN.md`、`Agent_Manual_EN.md`；安装后位于 `%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\1.12.7\misc\manuals\`。包内还包含 `misc\README.md`、`misc\INTERFACE.md`、`misc\THIRD_PARTY_NOTICES.md` 与 `misc\Foton-MIT.txt`。

**本地 Yak 安装**：先关闭对应 Rhino，再在 PowerShell 中执行其一，随后重启 Rhino/Grasshopper：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "<目录>\flare-1.12.7-rh8_38-win.yak"
# Rhino 8.20-8.37 改用：
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "<目录>\flare-1.12.7-rh8_20-win.yak"
& "C:\Program Files\Rhino 9\System\Yak.exe" install "<目录>\flare-1.12.7-rh9_1-win.yak"
```

**不要混用开发目录中的通用 GHA**：当前 `dist/FlareSolver.gha` 是旧版遗留文件。若必须手动安装，应使用与 Rhino 对应的构建文件 `dist/FlareSolverRH8.gha`、`dist/FlareSolverRH820.gha` 或 `dist/FlareSolverRH9.gha`，并保持其与 1.12.7 `flare_ffi.dll` 同目录；优先使用完整 Yak，避免 GHA/DLL 版本锁报错。

### 2.2 三个材质电池是 `.ghuser`（Yak 包内含）

`FlareSolver.gha` 提供 27 个 C# 组件（含原型 `Flare Examples` / `Flare Minute Plot` 与 1.12.4 补充的 `Flare Minute Standard`）。以下 3 个是 **Grasshopper Value List 用户对象**：

- `Flare Glazing Materials`
- `Flare Non-Glazing Materials`
- `Flare GGX Materials`

**Yak 安装（推荐）**：这三个 `.ghuser` 已放在 Yak 包目录顶层。Yak 把它们安装到：

```text
%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\<version>\
```

Grasshopper 的 `Folders.UserObjectFolders` 会扫描已安装 Yak 包目录（例如 `...\packages\9.0\Flare\1.12.5`），所以通过 PackageManager / `yak install` 安装 1.12.7 后，重启 Grasshopper 即可在 **Flare / Materials** 看到三个电池，**无需手动复制**。

**手动安装（不使用 Yak）**：把 `dist/user_objects/*.ghuser` 复制到：

```text
%APPDATA%\Grasshopper\UserObjects\Flare\
```

Grasshopper 会递归扫描该目录；重启 Grasshopper/Rhino 后出现。如果之前手动复制过同名 `.ghuser`，安装 Yak 包后建议删除 `UserObjects\Flare` 下的旧副本，避免重复加载。

### 2.3 结果库与持久化

- Solver 每次求解生成一个 `run_id`（`FLR-<24 hex>`）。
- 当前 Rhino 进程最多保留 **8 条结果**，默认总预算 **4096 MB**；超出按 LRU 淘汰。`FLARE_MAX_STORE_MB` 可调整预算，并在下一次写入结果库时生效。
- 下游电池只接 `run_id` 即自动读取；没有 `run_` 开关。
- 结果被淘汰、`run_id` 无效或 Rhino 重启后，旧 `run_id` 会报错，需要重新求解；不同 Rhino 进程之间也不能共享该句柄。
- 批量脚本可在所有读取完成后调用 `FlareResultStore.Release(runId)` 主动释放一条结果，或 `ReleaseAll()` 清空当前进程的结果库。**释放后同一 run 的 GH 电池和 API 都会失效，不要提前调用。**
- 1.9.0 没有独立的持久化结果文件公开读取 API；需要长期保存的数据请在释放或重启前导出。详见第 16 章。

---

## 3. 五分钟上手

### 3.1 最小连线

```text
[Flare Location] ── location ─────────────┐
                                           ▼
_meshes ───────────────┐        [Flare Reverse Glare Solver]
_points ───────────────┼──────►        │ run_id
_eye_directions ───────┘               ├──► [Flare Annual Basis] ─► 行序/公共指标
                                       ├──► [Flare S1 Window]     （窗：国标）
                                       ├──► [Flare S1/S2 Road]    （驾驶员禁止）
                                       ├──► [Flare S2 Window] / [Flare S2 Evidence]
                                       ├──► [Flare S3 Window] / [Flare S3 Road]
                                       ├──► [Flare S4 Window] / [Flare S4 Road]
                                       ├──► [Flare HOY Glare]
                                       ├──► [Flare Minute Series]
                                       └──► [Flare Annual Face Glare Map]
```

可选：

```text
[Flare Analysis Period] ── period ──► Solver.period_
[Flare Solver Settings] ── settings ─► Solver.settings_
_occluders ───────────────────────────► Solver._occluders
[Materials Value List] ── 材质字符串 ──► Solver._materials
```

### 3.2 最小步骤

1. **Flare Location**：填 `_year`、`_latitude`、`_longitude`、`_timezone`。必选。
2. **几何**：把反射幕墙作为 Mesh 接到 Solver 的 `_meshes`（四边形会按短对角线拆成三角形）。
3. **检测点**：`_points` 至少一个；`_eye_directions` 是每个点的视线前向，必选。
4. **视线/半球轴**：`_directions` 默认 `+Z`，可留空；墙挂传感器建议改成墙面法线方向。
5. **其他 Solver 输入**：`_materials` 留空则用 `fresnel_single|1.52`；`_target_types` 留空为 `window`。
6. **运行**：把 `_run` 设为 `True`。Solver 报告应出现 `Flare Reverse Glare Solver 1.12.7`、`flare-ffi 1.12.7 ... ABI 4` 和指向 1.12.7 安装目录的 `Native library: ...flare_ffi.dll`。
7. **读取**：先接 `Flare Annual Basis` 获取统一行序与公共指标，再接所需的 S 电池（S1–S4）、HOY/Minute/Face 电池；所有 S 电池的 `target_ids`/`status` 与 Basis 行序一致。下游会自动出数。

### 3.3 最小场景建议值

```text
Flare Location:  year=2023, lat=31.23, lon=121.47, tz=8
Solver Settings:  max_bounces_=3, samples_=64, min_throughput_=0.001,
                  solar_disk_degrees_=0.266, min_altitude_=0, time_step_minutes_=1,
                  summary_only_=False, disk_integration_=False, curved_fine_facet_=True
```

---

## 4. 电池总览

| # | 电池 | 分组 | 入/出 | 作用 |
|---|---|---|---|---|
| 1 | Flare Location | Setup | 4/1 | 年份、纬度、经度、UTC 偏移 |
| 2 | Flare Analysis Period | Setup | 4/1 | 月份/日号/小时过滤，或 CN 2001 24 节气预设（可选） |
| 3 | Flare Solver Settings | Setup | 13/1 | 物理设置、预算、细面片、自适应轮数、混合裁剪（可选） |
| 4 | Flare Surface Sampler | Setup | 4/4 | Surface/Brep 网格采样：测点、法向、面网格 |
| 5 | Flare Solar Time Index | Setup | 6/5 | 年月日时分 → catalog 的 `time_index` |
| 6 | Flare Reverse Glare Solver | Run | 16/4 | GPU 求解，产生 `run_id` |
| 7 | Flare Annual Basis | Results | 1/9 | 标准无关公共基准；定义所有 S 电池行序 |
| 8 | Flare S1 Window | Results | 3/13 | S1 国标窗眩光（0–45° + 连续 30 min） |
| 9 | Flare S1/S2 Road | Results | 3/12 | S1/S2 合并驾驶员禁止规则 |
| 10 | Flare S2 Window | Results | 3/16 | S2 上海窗（时长 OR 亮度分档） |
| 11 | Flare S2 Evidence | Results | 1/22 | S2 最不利事件/峰值/面号/时间/段明细 |
| 12 | Flare S3 Window | Results | 3/13 | S3 LAI 固定受体（10° 太阳掩膜，30 min/日 + 30 h/年） |
| 13 | Flare S3 Road | Results | 1/9 | S3 FBA 道路筛查（L_spec > 30,000）+ 无豁免诊断 |
| 14 | Flare S4 Window | Results | 8/14 | S4 CIE 146/Holladay 窗受体测量（无 pass/status） |
| 15 | Flare S4 Road | Results | 8/14 | S4 CIE 146/Holladay 驾驶受体测量（无 pass/status） |
| 16 | Flare HOY Glare | Results | 5/15 | 指定 HOY 的亮度/严重度/明细 |
| 17 | Flare Minute Series | Results | 3/8 | 逐分钟序列；`indices` 给逐面电池 |
| 18 | Flare Face Luminance Map | Results | 8/4 | 单时刻逐面亮度表面图 |
| 19 | Flare Annual Face Glare Map | Results | 4/4 | 逐面眩光等级表面图 |
| 20 | Flare Heatmap | Results | 6/2 | 通用标量伪色网格 |
| 21 | Flare Nearest Detector | Results | 2/4 | 视点 → 最近检测点索引 |
| 22 | Flare Reflected Sky Probe | Analyze | 9/4 | 单点反射天空分析，产生 `visset` |
| 23 | Flare Sky Disc Viewer | Analyze | 14/1 | 屏幕锁定圆盘 HUD |
| 24 | Flare Sky Dome Viewer | Analyze | 13/3 | 三维反射天空天球 + 可选追踪射线 |
| 25 | Flare Examples | Examples | 0/1 | 右键插入包内模板（原型） |
| 26 | Flare Minute Plot | Analyze | 9/6 | 全年逐分钟/小时热图（原型；支持 S1–S4 标准模式） |
| 27 | Flare Minute Standard | Results | 10/7 | 单检测点 S1–S4 Window 逐分钟合规序列（读时计算；接 Minute Plot） |
**Results 功能分组**（Grasshopper 功能区用分割线分段）：① **合规判定**：`Flare Annual Basis`、`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S2 Evidence`、`Flare S3 Window`、`Flare S3 Road`、`Flare S4 Window`、`Flare S4 Road`；② **时间/测点读取**：`Flare HOY Glare`、`Flare Minute Series`、`Flare Minute Standard`、`Flare Nearest Detector`；③ **表面图**：`Flare Annual Face Glare Map`、`Flare Face Luminance Map`、`Flare Heatmap`。

| 28 | Flare Glazing Materials | Materials | 0/1 | 12 个玻璃/幕墙材质预设 |
| 29 | Flare Non-Glazing Materials | Materials | 0/1 | 10 个非玻璃立面材质预设 |
| 30 | Flare GGX Materials | Materials | 0/1 | 12 个 GGX 粗糙/拉丝材质预设 |

> 28–30 是 `.ghuser` Value List 用户对象，随 Yak 包安装；其余 **27 个**来自 `FlareSolver.gha`（含 `Flare Examples`、`Flare Minute Plot` 原型与 `Flare Minute Standard`）。1.12.0 删除了旧 `Flare Annual Glare` 与旧 `Flare Disability Glare`，不再保留旧组件兼容。

---

## 5. Setup 电池

### 5.1 Flare Location（Flare / Setup，4 入 / 1 出）

**用途**：把地点和时间基准打包成一个 `location`，供 Solver 和 Sky Probe 使用。

| 输入 | 类型 | 说明 |
|---|---|---|
| `_year` | Integer | 分析年份，1–9999，必选 |
| `_latitude` | Number | 纬度，北正，[-90, 90]，必选 |
| `_longitude` | Number | 经度，东正，[-180, 180]，必选 |
| `_timezone` | Number | UTC 偏移小时，[-12, 14]；**不做夏令时** |

输出 `location`（`FlareLocationGoo`）。组件下方显示类似 `2023 | 31.23,121.47 UTC+8`。

> 四个引脚在 GH 里标记为 optional，是为了让未接时显示警告而不是崩掉；对 Solver 来说它们仍是必选。

---

### 5.2 Flare Analysis Period（Flare / Setup，4 入 / 1 出，可选）

**用途**：只分析指定月份/日号/小时；不接则全年全天。1.7.1 增加 `preset_`，可直接锁定中国国标的 2001 年二十四节气典型日。

| 输入 | 类型/访问 | 默认 | 说明 |
|---|---|---|---|
| `months_` | Integer list | 空 = 全部 | 允许的月份 1–12 |
| `days_` | Integer list | 空 = 全部 | 每月**日号** 1–31；不是“年内第几天”，也不是区间 |
| `hours_` | Integer list | 空 = 全部 | 本地小时 0–23 |
| `preset_` | Integer item | 0 | `0` 自定义；`1` = CN 2001 二十四节气典型日（24 个精确日期，忽略 `months_`/`days_`） |

输出 `period`，接 Solver 的 `period_`。

**注意**：

- 这三个输入是**允许值列表**，不是范围。例如 `months_=[6,7,8]`、`hours_=[9,10,11]`，`days_` 留空 = 6–8 月每天 9–11 点。
- `days_` 对所有选中月份生效；2 月 31 日这类日期会被日历自然跳过。
- 空列表 = 该维度不筛选。
- `preset_=1` 时：日期锁定 1/5、1/20、2/4、…、12/22；若未显式设置非零 `min_altitude_`，Solver 自动采用国标 10°。`_location._year` 建议设为 **2001**（否则报告温和提醒，赤纬按所给年份计算）。

---

### 5.3 Flare Solver Settings（Flare / Setup，13 入 / 1 出，可选）

**用途**：调整物理、采样、时间步长、显存/面图预算、流式汇总、圆盘积分、细面片守恒、自适应轮数与 GPU 混合裁剪；不接则用默认值。

| # | 输入 | 默认 | 范围/说明 |
|---|---|---|---|
| 1 | `max_bounces_` | 3 | 最大镜面反射次数，≥0 |
| 2 | `samples_` | 64 | 每个检测点的粗拓扑采样数，>0 |
| 3 | `min_throughput_` | 0.001 | 累计反射率截止；**必须 >0**（遮挡依赖它） |
| 4 | `solar_disk_degrees_` | 0.266 | 太阳圆盘角半径，`0 < 值 ≤ 1` |
| 5 | `min_altitude_` | 0 | 最低太阳高度角，`[0, 90)` |
| 6 | `time_step_minutes_` | 1 | 连续分析步长，`0 < 值 ≤ 1` |
| 7 | `vram_budget_mb_` | 0 | GPU 融合 cull 显存预算；0 = 按显存自动 |
| 8 | `summary_only_` | False | O(D) 城市流式汇总；满足规模条件时即使为 False 也可能自动切换 |
| 9 | `face_map_budget_mb_` | 0 | 逐面严重度图内存预算；0 = 按物理内存自动 |
| 10 | `disk_integration_` | False | **1.7.0**：面图用太阳圆盘足迹/逐顶点光斑积分；不改变 Annual/HOY/S4 的统计口径 |
| 11 | `curved_fine_facet_` | **True** | **1.9.0**：未归并曲面三角面元的细面片立体角守恒；**1.11.1 起可与 Summary 同时运行**（Summary+fine，仅聚合证据，详见下文） |
| 12 | `adaptive_rounds_` | **0** | **1.11.0**：有界方向空间加密轮数，`0–4`；0 与 1.10.0 基线逐位兼容。启用后追加独立补充批次，稳定/预算耗尽状态写入报告、RunId、Annual 覆盖状态和 group-minute 清单 |
| 13 | `mixed_cull_` | **True** | **1.12.4 补充六；1.12.5 起默认开启**：GPU 混合裁剪开关。开启后适合的密集首组走共享太阳方向页的组级路径，单三角形/天顶风险等序列走逐三角形路径；不改变数值规则。不连接 Settings 时也默认 True；设 False 可回到旧自动路径。显式环境变量 `FLARE_GPU_CULL_ALGO` 仍可覆盖（legacy/c2 关，mixed 开）；开启会改变缓存键 |

输出 `settings`，接 Solver 的 `settings_`。

#### 显存与面图预算

- `vram_budget_mb_=0`：显存 `<6 GB` 使用 512 MB，`6–<10 GB` 使用 1024 MB，`≥10 GB` 使用 4096 MB。手动值会夹紧到 `[256, min(4096, 60% 设备显存)]`；较大预算可减少重试，但不保证所有病态场景都不溢出。
- `face_map_budget_mb_=0`：物理内存 `<16 GiB` 使用 1024 MB，`16–<32 GiB` 使用 4096 MB，`≥32 GiB` 使用 8192 MB；手动值夹紧到 `[256, 8192]`。
- 面图按 `(detector, source face)` 单元存储。超出预算时会退化为“每面、跨全部检测点取最坏”，因此 `detector_=-1` 的全检测点图仍可显示，但单检测点颜色不可用；C 电池会给出 Warning。
- `disk_integration_` 主要改善面图与可视化：`Flare Annual Face Glare Map` 涂布太阳盘足迹，`Flare Face Luminance Map` 查询逐顶点光斑；它不是给 Annual Basis / S1–S4 另加的一套通用物理积分开关。

#### 1.9.0 曲面细面片的正式口径

- GH 默认 `curved_fine_facet_=True`，对应 Auto 模式、截止比 **1.0 Ω_sun**。对满足条件的**未归并单三角组**，使用面元角半径 `β` 的保守 `2β` 宽进，并计算 `fill = min(1, c·Ω/Ω_sun)`。
- 平面共面归并场景保持原有路径；关闭开关则恢复 **1.8.0** 的质心射线和 legacy fill 行为。
- Auto 截止意味着它不是“任意曲面、任意细分、任意面元大小都严格守恒”的承诺；1.9.0 也没有追加 `q_occ` 边缘遮挡补差射线。
- **1.11.1 起 Summary+fine 真正运行，不再强制转 Full。** 同时把 `summary_only_=True` 与 `curved_fine_facet_=True` 时，原生 O(D) 路径会把 fine 的 `fill`/覆盖带入 chunk 聚合；组件给出可见 Warning，但继续以 Summary 运行。
- Summary+fine 只提供**逐检测点/逐目标的年度聚合证据**：逐事件路径、完整连续段表、group-minute 365×1440 导出、共享 `target_id` 的 S2 证据、自定义 S4 参数（仅七组规范预设）和 `time_stride>1` 不可用；需要这些能力时请用 Full+fine。
- 报告会写 `Storage mode: Summary-only streaming (O(D) RAM) + fine facets`、`Fine facets: on ...` 和 `Summary+fine: aggregate evidence only ...`；不再出现“fine 被关闭以保 Summary”的旧行。
- `retain_candidates_=1` 仍会把 Summary 转 Full：这是 Summary 不能保留候选的限制，不是 fine 的限制。
- 完整事件库下，细面片会增加射线、求解时间和内存。需要逐事件明细或局部精修时，使用 Full+fine；只做城市级年度聚合时可用 Summary+fine 控制内存。
- 改 `curved_fine_facet_` 或 `summary_only_` 都会改变内容指纹并完整重解。原生直接调用时默认并不等同于 GH：详见第 16.8 节。

#### 1.11.2 连续覆盖修正

- 1.10/1.11 的小时覆盖裁剪会把相位偏移的 AT 目录在每个本地整点切出秒级空隙，导致 `max_continuous_minutes`、`s2_time_max_cont_min` 和 `over30_counts` 被错误影响，并略微低估目录/超限分钟。
- 1.11.2 仅在没有下一个选中采样截断标称区间时按小时/日重启裁剪；AT 连续网格跨本地整点时保持无缝衔接，Annual/S2 连续段恢复真实时长。0.7 min 等分数步长目录仍按小时重启裁剪（60 min/小时，而不是 60.2 min）。
- 受影响的旧 1.10/1.11 Annual、S2、Disability 与 group-minute 结果需在 1.11.2 及以后版本重新求解；不能与旧时长混用。核心 ABI 4、规则版本 `1.11.0-r3` 与全部引脚不变。

#### 1.11.3 真正的 strided Annual/S2/S3 读取

- 1.12.4 起正式读取名为 `ReadAnnualDetails`（旧 `ReadAnnualWithStandardStrided` 保留为 Obsolete 别名），始终使用 stride=1；传 `timeStride>1` 会抛 `ArgumentException`（不再静默按全样本计算）。
- 探索性 strided 读取名为 `ReadAnnualDetails(runId, standardCode, timeStride, includeSegments)`（旧 `ReadAnnualWithStandardExploratoryStrided` 为 Obsolete 别名）：仅 Full EventStore，按 `catalog_index % timeStride == 0` 抽稀并重算 Annual（`max_continuous_minutes`、`over30_counts`、`max_daily_minutes`、`annual_hours` 等）、S2（时间/亮度通道、峰值及 S2 证据）和 S3 固定受体时长；`RequestedTimeStride == EffectiveTimeStride == timeStride`。Summary 请求 `timeStride>1` 抛 `NotSupportedException`。
- 道路 S3 几何细节用 `ReadGeometryDetails(runId, timeStride)`（旧名称 `ReadDetectorGeometryMetrics` 为 Obsolete 别名），S4 原始行用 `ReadS4Details(..., timeStride)`（旧 `ReadDisabilityStrided` 为 Obsolete 别名）；两者已支持真实 stride。规则版本与全部引脚不变。

#### 1.11.4 流式 face map 性能与 GPU 正确性修复

- 流式/分块求解的 Stage 3 与 CPU 分支不再为每个 64-detector chunk 分配并扫描全局 `detector × face` 原子 face map，而是使用 chunk 级本地 map 后仅合并当前 chunk 的检测点行；同时将待绘制 face 事件改为内联定长数组、GPU 事件原地排序。
- 修复 GPU Stage 3 在 `curved_fine_facet_=False`（legacy `accept_limit_deg=-1` 哨兵）时跳过所有 face map 绘制的问题；现在与 `accept_candidates_range` 使用相同的默认限值解析。
- face map 布局/内容语义、Annual/S2/S3/S4/group-minute 结果、ABI 4、规则版本与全部引脚不变。

#### 1.11.0 自适应方向空间加密

- `adaptive_rounds_=0`（默认）完全走 1.10.0 的基线序列：方向、seed、事件和 RunId 逐位兼容；只有启用时才把 `adaptive-v1` 与轮数写入缓存键。
- 1–4 轮时，基线序列保持为前缀，补充批次使用独立样本数和派生 seed，只追加新序列，不重排旧 sequence index；新序列在所有检测点间全局共享。
- 每轮按 1×/2×/4×/8× 基线样本加密，并优先对视角立体角很小的原始源面做定向首跳探测。连续两轮无新序列只称 **stable（启发式）**，不构成收敛证明。
- 达到轮数上限仍在增长时保留有效结果，并把 `coverage_status` 标为 **Incomplete**；年评估在“未发现超限”时给出 Unknown，而不是完整 pass。硬性射线/序列预算在追踪前报错，不静默截断。
- 报告会列出每轮基线/补充射线、稳定/不完整状态；`RayCount` 为基线+补充总数。Reaccept 继承同一覆盖状态。

#### 完整事件库与城市流式对照

当检测点数 **>5000** 且按日期、小时和时间步估算的目录样本上限 **>10000** 时，Solver 会自动进入 summary，即使 `summary_only_=False`；请查看组件 Remark 和 `report` 的实际存储模式。`FLARE_FORCE_FULL_EVENTS=1` 可阻止自动切换，但大算例可能产生极高内存开销。`FLARE_AUTO_SUMMARY_THRESHOLD` 可调整检测点阈值。

“Candidate streaming（候选不保留）”与“Summary-only streaming（只保留 O(D) 汇总）”不是同一层级，不能混为一谈。

| 数据/功能 | 完整事件库 | `summary_only_` 城市流式 |
|---|---|---|
| Annual Basis + S1–S4 电池 | 支持；可跨检测点合并目标、可选连续段 | 支持；仅 `stride=1`，**一检测点一目标**，连续段输出为空；S4 仅第 16.5 节七组规范预设 |
| 公开几何汇总 API | 支持，可 strided | 支持，仅 `stride=1` |
| Flare Annual Face Glare Map | 支持，受面图预算限制 | 支持已保存的面图；超预算时仅全检测点最坏图 |
| HOY / HOY detail paths | 支持 | **不支持**，需关闭 summary 重解 |
| Minute Series / Minute Plot | 支持 | **不支持**，需关闭 summary 重解 |
| Flare Face Luminance Map | 支持 | **不支持**，需关闭 summary 重解 |
| Nearest Detector / Solar Time Index | 支持 | 支持（只依赖检测点或目录） |
| 完整逐事件/逐事件几何公开导出 | 没有统一的高级公开导出 | 不提供 |

> 改 `solar_disk_degrees_` 会触发“热重验收”（生成新 `run_id`）；重建的事件库没有逐面图，**Face Glare 需要重新求解**。改网格、检测点、时间窗口、遮挡、圆盘积分或细面片设置会完整重解。`disk_integration_` 与 `curved_fine_facet_` 都属于内容指纹，不能混用旧 run 的面图。

### 5.4 Flare Surface Sampler（Flare / Setup，4 入 / 4 出）

**用途**：把一个或多个 Surface / Brep 按给定物理尺寸采样成检测点、外法向和网格；相当于 Ladybug `GenPts` 的 Flare 版本，可作为 Solver 的 `_points`/`_directions` 或 Heatmap 的网格来源。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_geometry` | — | Surface 或 Brep；可接多个对象，Brep 的每个面单独采样 |
| `grid_size_` | 1.0 | 目标网格边长（模型单位，>0）；实际值按曲面参数域均分，可能略大于目标 |
| `max_points_` | 200000 | 总测点安全上限；0 = 不限制。超限时网格变粗/停止并给出 Warning |
| `exclude_roof_bottom_` | true | 排除外法线接近竖直的单元：`\|n_z\| > 0.707`（约与竖直方向夹角 <45°），**屋顶顶面和其下侧/底面都会跳过**；False 保留全部朝向 |

**输出**：

| 输出 | 说明 |
|---|---|
| `points` | 每个网格单元中心一个测点 |
| `vectors` | 对应测点的外法向；尊重 Brep 面朝向 |
| `mesh` | 与测点一一对应的四边形网格（每点一个面），可直接接 `Flare Heatmap` |
| `report` | Brep/面数、网格尺寸、测点/网格数、裁剪跳过数、上限/变粗状态、耗时 |

**用法与口径**：

- 网格按每个 Brep 面的 U/V 参数域均分；`grid_size_` 是目标值，不是严格等距弧长。
- 裁剪面用面内参数点测试，边界单元按中心点是否在面内决定，因此边界可能呈阶梯状。
- 测点在单元中心且落在曲面上；`vectors` 为该点法向，Brep 的反向面会自动翻转。
- `mesh` 每个面使用独立四顶点，因此 `mesh.Faces.Count == points.Count`，适合逐面着色；大网格默认受 `max_points_` 保护。
- 实测（Rhino 9，四边球 Brep，grid 0.1）：37,446 点 / 37,446 面 / 149,784 顶点，约 55 ms；`grid 0.04` 时 199,974 点约 240 ms。
- 只在需要“面中心测点 + 面网格”时使用；如果只要规则点阵，可直接用 GH 原生点阵电池。

---

## 6. Run 电池：Flare Reverse Glare Solver

（Flare / Run，**16 入 / 4 出**）

### 6.1 输入

| # | 输入 | 访问 | 默认 | 说明 |
|---|---|---|---|---|
| 1 | `_meshes` | Mesh list | — | 反射面网格；四边形按短对角线拆三角 |
| 2 | `_occluders` | Geometry list | 空 | 遮挡体：Mesh/Brep/Surface/Extrusion；不反射 |
| 3 | `_materials` | Text list | `fresnel_single\|1.52` | 材质定义；空 = 单层玻璃 |
| 4 | `_face_materials` | Integer tree | 全 0 | 把面映射到 `_materials` 下标 |
| 5 | `_points` | Point list | — | 检测点，至少 1 个 |
| 6 | `_eye_directions` | Vector list | — | 视线前向；影响 θ/严重度分类 |
| 7 | `_directions` | Vector list | `+Z` | 采样半球轴；墙挂传感器改成墙面法线 |
| 8 | `_target_ids` | Text list | `detector_<i>` | 敏感目标名；同 ID 在 Annual 合并 |
| 9 | `_target_types` | Text list | `window` | `window` 或 `driver` |
| 10 | `_location` | Generic item | — | 接 Flare Location |
| 11 | `period_` | Generic item | 全年 | 接 Flare Analysis Period |
| 12 | `max_distance_` | Number item | 0 | 检测点到三角面的距离上限；0 = 不限 |
| 13 | `settings_` | Generic item | 默认 | 接 Flare Solver Settings |
| 14 | `enable_ggx_` | Boolean item | false | 是否启用 GGX 粗糙轨道 |
| 15 | `_run` | Boolean item | false | `True` 才求解 |
| 16 | `receiver_normals_` | Vector list | 空 = 回退 `_directions` | 可选接收面法向，用于 S4 投影辐照度；旧方向贡献和不变 |

### 6.2 输出

| 输出 | 说明 |
|---|---|
| `run_id` | 会话结果句柄 `FLR-<24 hex>`，供所有 Results 电池读取 |
| `detector_count` | 检测点数量 |
| `event_count` | 反射眩光事件数（唯一路径数） |
| `report` | 版本、原生库路径、事件/粗射线/唯一路径、终止状态、面数、遮挡网格数、太阳圆盘、分阶段耗时、结果库占用 |

### 6.3 关键输入说明

#### `_occluders`（遮挡）

- 任一 Mesh/Brep/Surface/Extrusion 都当作**不透明挡板**；遮挡体自身永远不产生眩光事件。
- 遮挡在“检测器 → 镜面”和“镜面 → 太阳”两段都生效。
- Brep 用 Rhino 默认网格参数三角化；需要精确边界时请先自己 Mesh。
- `min_throughput_` 必须 >0（默认 0.001），否则遮挡无法截断路径。
- 改遮挡会改变场景指纹 → 新 `run_id`。

#### `_materials`（材质）

每一项是一行文本：

```text
model|value
tag|model|value
```

支持的模型：

| 写法 | 含义 |
|---|---|
| `constant\|r` | 固定镜面反射率 0–1（无角度依赖） |
| `fresnel_single\|n` | 单面空气-玻璃界面（n=1.52 约 4.3% 法向反射） |
| `fresnel_plate\|n` | 平板玻璃双面 + 内反射级数（n=1.52 约 8.2%） |
| `fresnel_schlick\|F0` | **1.7.2** 镀膜玻璃：法向反射率 F0（0–1）+ 掠射激增（0.12 在 75° 约 31.7%） |
| `ggx\|F0\|alpha[\|rho_d]` | 各向同性粗糙（喷砂） |
| `ggx_aniso\|F0\|ax\|ay\|angle_deg[\|rho_d]` | 各向异性粗糙（拉丝） |

- `F0` 0–1；`alpha`/`ax`/`ay` 0.005–1；`rho_d` 0–1；且 `F0 + rho_d ≤ 1`。
- 列表下标就是 `_face_materials` 要引用的编号。
- `tag|...` 的 tag 只是标签，但会进入 `run_id` 指纹。
- 空列表 = 单个 `fresnel_single|1.52`。

#### `_face_materials`（面 → 材质）

接受四种写法：

1. **1 个值**：所有反射面同材质。
2. **每 mesh 一个值**：N 个 mesh → N 个值。
3. **逐面值**：长度 = 所有反射面的总面数，按 mesh 顺序拼接。
4. **DataTree**：每个 mesh 一个 branch，branch 内 1 个值或该 mesh 的逐面值。

空 = 全部使用 0 号材质。只作用于反射面；遮挡体固定 reflectance 0。

#### `_target_ids` / `_target_types`

- `_target_ids`：一个共享值或每点一个；默认 `detector_<i>`。
- 完整事件库中，同一 ID 的多个检测点在 **Annual** 中合并为一个敏感目标：规则命中分钟区间先并集，再判 `over30_counts`、`max_continuous_minutes`、`driver_prohibited` 和段表；summary 不支持这种合并。
- `values`、`slight_minutes`、`strong_minutes`、`max_B`、`rule_qualified_minutes`、`points` 仍逐检测点。
- `_target_types`：`window` 或 `driver`。同 ID 混用两种类型会报错。
- `window` 与 `driver` 的验收规则不同，会影响 `rule_qualified_minutes` / `over30` / `driver_prohibited`，但不会减少射线或事件计算量。

#### `enable_ggx_`

- `False`（默认）：只跑镜面管线；`_materials` 中出现 `ggx`/`ggx_aniso` 会直接报错，不会静默降级。
- `True`：镜面面仍走 1–3 次反射；粗糙面走全 GPU 的可见性 + 19 点太阳盘核 BRDF。
- 粗糙结果只叠加进 **Flare S4 Window / Flare S4 Road** 与 **逐面电池**；**Annual Basis / S1–S3 / HOY 仍只统计镜面轨道**，报告会给出方案 A 提示。

---

## 7. Results 电池

### 7.1 Flare Annual Basis 与七个 S 电池（1.12.0 起；1.12.4 口径不变）

**为什么拆分**：旧 Annual 用一个 `standard_ = 0…3` 选择规范，却把 54 个输出全部混在一起，最关键的目标判定被淹没；旧 Disability 与 S4 职责又重叠。1.12.0 删除两个旧电池（插件尚未发布，不做旧画布兼容），改为“公共基座 + 按标准/窗路拆分的 7 个 S 电池 + S2 明细证据”。

**行序**：`Flare Annual Basis.target_ids` 定义全部 S 电池的行顺序。Full 运行按唯一 target id 的 ordinal 排序；Summary 运行保持检测点顺序（要求每个检测点唯一 target）。每个 S 电池都**保留完整行序**：不属于其 window/driver 域的行不删除，而是 `status = 2`（N/A；S4 域外数值为 NaN、`projection_status = -1`）。这样多个 S 电池的输出可并排比较。

**统一状态码（S1–S3 判定电池）**：

| 值 | 含义 |
|---|---|
| `0` | PASS |
| `1` | FAIL |
| `2` | NOT_APPLICABLE（目标/检测点不在本电池域内） |
| `3` | UNKNOWN/INCOMPLETE（覆盖不完整，或原生 verdict 不可用） |

`pass` 布尔仅在 `status == 0` 时为 True。**S4 不输出 `status`/`pass`**（按用户决定）：S4 是测量型指标，合规解释取决于项目阈值与观察者/适应参数。

**`include_segments_`（S1 Window / S1/S2 Road / S2 Window / S3 Window）**：默认 `False`。它只决定是否发布连续段表：`segment_targets`、`segment_types`、`segment_starts`/`segment_ends`（本地标准时 ISO）、`segment_minutes`、`segment_start_true_solar`/`segment_end_true_solar`（真太阳时 AT，`HH:mm:ss`），并且只列本电池域内目标的段。**段表全部是“合格连续段”（QUALIFIED continuous segments），不是只列 >30 min 或不合规段**：短于/等于 30 min 的合格段也会列出；电池 tooltip 已逐项说明。各电池细口径：
- S1 Window：仰角 0–45° 的合格段；段严格 >30 min 是 S1 FAIL 贡献，短段也列出；
- S2 Window：时间通道（仰角 0–45°）的合格连续段；亮度通道违规不在段表内（看 `luminance_fail` / S2 Evidence）；时间段 >30 min 才使 `time_fail=True`；
- S3 Window：扣除 10° 直射太阳掩膜后的合格连续段；FAIL 由 `max_daily_minutes>30 min/日` 或 `annual_hours>30 h/年` 派生，短段也列出；
- S1/S2 Road：合格驾驶员连续区间（跨午夜合并）；每个列出的区间都是禁止区间，存在任一即 `driver_prohibited=True`。
**它不改变** `status`/`pass`/`over30_counts`/`max_continuous_minutes` 或任何其他非段输出；这些始终按完整连续段分析计算。需要段表时设 `True`；Summary-only 不保留段，即使设 `True` 也输出空表，导出段表请使用 Full。

**`target_segments_`（同 4 个 S 电池，默认 `False`）**：仅当 `include_segments_=True` 时生效。`False` 时 `segment_*` 仍保持旧的单一分支扁平列表；`True` 时 `segment_*` 改为数据树，每个 **Annual Basis target 行** 一个分支（分支 i 对应 `target_ids[i]`；`target_ids` 是排序后的唯一目标 ID，不是 detector 序号）。多个 detector 共享同一 `target_id` 时合并为一个 target 分支；用 Annual Basis 的 `detector_target_ids` 把 detector 映射到 target/分支。04 有 462 个唯一 target，但分支顺序按 `target_ids`，不一定等于 detector 序号。域外或无段目标保留空分支；Summary-only 仍全空。S4 没有段表输入和 `target_segments_`。

#### 7.1.1 Flare Annual Basis（Flare / Results，1 入 / 9 出）

输入仅 `_run_id`。输出：

| 输出 | 说明 |
|---|---|
| `target_ids` / `target_types` | 唯一目标 id / 类型（window/driver），定义所有 S 电池的行序 |
| `points` | 检测点（Solver `_points` 顺序） |
| `total_minutes` / `slight_minutes` / `strong_minutes` / `max_B` | 逐检测点、全事件口径（不选择 S1–S4 规则） |
| `detector_target_ids` | 逐检测点所属 target id，用于把逐点指标映射到目标级 `status` |
| `report` | 运行、目标/检测点计数、读取时间与结果库状态 |

#### 7.1.2 Flare S1 Window（3 入 / 13 出）

**规则**：GB 55016-2021 / GB/T 18091-2015 窗：反射仰角 0–45°，**无亮度门**；合格连续段**严格大于 30 min** 才失败（恰好 30.0 min 通过）。仅 window 目标；driver 行 `status=2`。

输出：`status`、`pass`、`target_ids`、`over30_counts`、`max_continuous_minutes`、`segment_targets`、`segment_types`、`segment_starts`、`segment_ends`、`segment_minutes`、`segment_start_true_solar`、`segment_end_true_solar`、`report`。`segment_*` 仅 `include_segments_=True` 时有内容。

#### 7.1.3 Flare S1/S2 Road（3 入 / 12 出）

**规则**：S1 国标与 S2 上海共用同一驾驶员禁止规则：severity ≥ slight、驾驶人视框水平 `|h| ≤ 30°`、垂直 `0–20°` 上仰（负俯角不算）、首跳距离有限且 ≥ 最小视距（1.10.0 起无 100 m 上限）；driver 合格区间跨日连续合并；任一合格区间即禁止。仅 driver 目标；window 行 `status=2`。

输出：`status`、`pass`、`target_ids`、`driver_prohibited`、`segment_targets`、`segment_types`、`segment_starts`、`segment_ends`、`segment_minutes`、`segment_start_true_solar`、`segment_end_true_solar`、`report`。

#### 7.1.4 Flare S2 Window（3 入 / 16 出）

**规则**：CN Shanghai 2024 窗：失败 = **时长通道 OR 亮度通道**。时长：连续 >30 min（严格大于；30.0 min 通过），反射仰角 0–45°；亮度按检测点→首命中面的**有符号仰角**分档：`[0,15°)` B ≥ 2000 cd/m²、`[15,30°]` B ≥ 4000 cd/m²（等号即违规），`>30°` 只做时长判定；不使用视角 θ 代替仰角；无直射太阳豁免。仅 window 目标；driver 行 `status=2`。

输出：`status`、`pass`、`target_ids`、`time_fail`、`luminance_fail`、`time_max_cont_min`、`peak_B_applicable`、`peak_B_violation`、`segment_targets`、`segment_types`、`segment_starts`、`segment_ends`、`segment_minutes`、`segment_start_true_solar`、`segment_end_true_solar`、`report`。最不利事件明细在 `Flare S2 Evidence`。

#### 7.1.5 Flare S2 Evidence（1 入 / 22 出）

保留原 Annual 尾部 S2 证据，按与 `Flare S2 Window` 相同的 target 行序；driver 行 N/A（`evidence_status=2`，数值 NaN，索引 -1，字符串空）。

输出：`target_ids`、`evidence_status`（原生证据码：0 完整 / 1 不完整 / 2 N/A / 3 不支持）、`peak_B_0_15`、`peak_B_15_30`、`worst_B`、`worst_limit`、`worst_excess_ratio`、`worst_elevation_deg`、`worst_tier`、`worst_detector`、`worst_sequence`、`worst_time_index`、`worst_time_LST`、`worst_time_AT`、`worst_first_face`、`worst_source_mesh`、`worst_source_mesh_face`、`worst_segment_start_LST`、`worst_segment_end_LST`、`worst_segment_start_AT`、`worst_segment_end_AT`、`report`。

#### 7.1.6 Flare S3 Window（3 入 / 13 出）

**规则**：德国 BImSchG / LAI 固定受体：事件按与直射太阳夹角 10° 掩膜剔除，且不加 CN 0–45° 仰角门；目标按**单日累计 >30 min 或全年累计 >30 h** 失败（等号通过）。注意：原生 Annual `standard=3` 的 `EvaluationVerdict` 按设计保持 Unknown；本电池据原生 masked `max_daily_minutes`/`annual_hours` 与覆盖状态派生 `status`（覆盖不完整且未观察到失败时为 UNKNOWN）。仅 window 目标；driver 行 `status=2`。

输出：`status`、`pass`、`target_ids`、`max_daily_minutes`、`annual_hours`、`segment_targets`、`segment_types`、`segment_starts`、`segment_ends`、`segment_minutes`、`segment_start_true_solar`、`segment_end_true_solar`、`report`。

#### 7.1.7 Flare S3 Road（1 入 / 9 出）

**规则**：德国 FBA 2025 道路筛查：逐检测点，仅 driver 目标据 `L_spec = B·π/Ω_sun·fill > 30,000 cd/m²`（且 `|horizontal| ≤ 30°`，原生几何指标，等号通过）判 FAIL；window 检测点 `status=2`。`noexempt_max_daily_minutes`/`noexempt_annual_hours`/`noexempt_pass` 是原生**全检测点**保守无豁免诊断（无 0–45° 仰角门、无 10° 太阳掩膜），**不参与道路 status**，也不与 S3 Window 的 LAI 判定混用。

输出：`status`、`pass`、`points`、`max_lspec_cdm2`、`s3_road_fail`、`noexempt_max_daily_minutes`、`noexempt_annual_hours`、`noexempt_pass`、`report`。

#### 7.1.8 使用建议

- 先接 `Flare Annual Basis`，再按需接对应 S 电池；每个 S 电池只输出本域判定和关键指标。`status` 是主结论，`pass` 是 `status==0` 的布尔简写。
- 需要 S2 最不利事件/面号/时刻/段明细时接 `Flare S2 Evidence`，不必在 S2 主电池里翻几十个输出。
- 需要连续段表时才设 `include_segments_ = True`；它不会改变 `status`/`over30_counts`/`max_continuous_minutes`。
- 不要把 S3 Road 的 `noexempt_*` 当成 S3 Window 结论，也不要把 S3 Window 的 LAI 结果等同于 FBA 道路 `L_spec` 筛查。

### 7.2 Flare HOY Glare（Flare / Results，5 入 / 15 出）

**用途**：查询一个或多个分数 HOY 的眩光，可展开单检测点明细与光路。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id` |
| `_hoys` | — | Ladybug 分数小时（0–8760 的分数形式）；顺序和重复保留 |
| `detail_` | false | 是否输出单检测点明细 |
| `detector_` | 0 | **仅 `detail_=True` 时读取** |
| `top_n_` | 20 | 明细行数上限，同时限制 `paths` 折线数量 |

**输出**：

| 输出 | 说明 |
|---|---|
| `values` | 每个请求 HOY、每个检测点的代表事件亮度 B |
| `severity_codes` | 0 acceptable / 1 slight / 2 strong |
| `thetas` | 同一代表事件的视角 θ（度） |
| `event_counts` | 该 HOY 最近目录样本（半时间步内）的事件数 |
| `points` | 检测点坐标 |
| `hoys` | 请求的 HOY |
| `statuses` | `computed` / `night` / `not_computed` |
| `detail_times` / `detail_B` / `detail_theta` / `detail_severity` / `detail_distances` / `detail_faces` | 单检测点明细（仅 detail_=True） |
| `paths` | 预览折线；首点是检测点；数量 ≤ 有预览的行数 |
| `report` | 行数、computed/night/not_computed 统计、读取耗时 |

**用法**：

- 快速查“6 月 1 日 12:00”这类时刻：用 Ladybug 的 HOY 输出或手动算分数小时。
- 想看某视点的光路：先用 **Flare Nearest Detector** 把视点映射成 `detector_`，再设 `detail_=True`。
- `top_n_` 不要设太大，折线会拖慢显示。
- `statuses` 可替代旧的 `sun_up`：`computed`/`night`/`not_computed`。
- **HOY 采样匹配（2026-12-20 修复）**：`_hoys` 的任意分数小时按目录半个时间步就近匹配最近样本并读取该样本的整组事件（1 分钟目录为 ±30 s，例如 9.70/9.85/9.77 分别匹配 09:42/09:51/09:46 的样本；此前仅严格 ±1e-9 h 精确匹配，导致 9.77 等中间值无输出）。同一 HOY 的重复样本全部保留；超出半个时间步仍无样本时为 `not_computed`。`matching_times`/明细同样使用最近样本。

---

### 7.3 Flare Minute Series（Flare / Results，3 入 / 8 出，A 电池）

**用途**：逐分钟序列；`indices` 是逐面电池的时间索引。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id` |
| `detector_` | 0 | 检测点索引 |
| `dense_` | false | false = 只保留有事件的分钟；true = 每个目录分钟都保留 |

**输出**：

| 输出 | 说明 |
|---|---|
| `times` | 本地时间 ISO 字符串 |
| `indices` | 目录样本索引；接到 Face Luminance 的 `time_index_` |
| `hoys` | 分数 HOY |
| `values` | 该分钟最大事件 B（cd/m²） |
| `thetas` | 代表事件 θ |
| `severities` | 0/1/2 |
| `event_counts` | 该分钟事件数 |
| `report` | 行数、目录样本数、读取耗时 |

**用法**：

- 先看 `dense_=false` 的事件分钟；需要完整时间序列时再开 `dense_=true`。
- 想查某一分钟的面亮度：把对应 `indices` 值接到 Face Luminance 的 `time_index_`。

> **注意**：Minute Series 的 `values` 是代表事件的反射亮度 B，`thetas` 是**视角 θ**（观察方向与反射光线的夹角），`severities` 是通用 θ/B 0-1-2 分级；它们**不是 S1–S4 的规范物理量或合规判定**（S1/S2/S3 用反射仰角、S3 还有 10° 太阳掩膜，S4 使用 Lv/TI/辐照度）。若要在 Minute Plot 中查看 S1–S4 Window 合规，请使用下一节的 **Flare Minute Standard**。

---

### 7.3.1 Flare Minute Standard（Flare / Results，10 入 / 7 出，读时标准序列）

**用途**：读取单个 detector 的逐分钟 S1–S4 Window 合规序列；**只在读取时使用 EventStore 与既有标准标志/S4 数学，不改变 Solver 计算速度或结果**。组件面板在 `standard_` 与第一个 S4 参数 `age_` 之间画有横向分隔线，区分基础输入（run_id/detector/standard）与 S4 参数块。把 `series` 接到 `Flare Minute Plot._standard_series_` 即可绘制标准合规热图（无需 `_times/_values`）。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id`（必须 Full；Summary-only 无逐分钟行，Warning 空输出） |
| `detector_` | 0 | 检测点索引（per-detector 视图；driver target 在 Window 规范下 Warning 空输出） |
| `standard_` | 1 | 1=S1 Window，2=S2 Window，3=S3 Window，4=S4 Window |
| `age_` | 60 | S4 观察者年龄（1–120；仅 standard_=4，默认与 S4 Window 一致） |
| `lv_threshold_` | 500 | S4 Lv 报告阈值 cd/m²（仅 standard_=4） |
| `adaptation_mode_` | 0 | S4 适应亮度预设（0=1000, 1=5, 2=10 cd/m²） |
| `adaptation_Lb_` | 0 | S4 自定义 Lb（>0 覆盖 mode） |
| `exempt_direct_sun_` | false | S4 直射太阳优势豁免（需要打包 scene；仅 standard_=4） |
| `pigmentation_` | 0.5 | S4 CIE 146 眼睛色素因子 p（0–1.2） |
| `model_` | 0 | S4 0=CIE 146:2002 / 1=Holladay/Hassall |

**输出**：`series`（Goo，接 Minute Plot）、`times`、`indices`、`codes`、`values`（S4 Lv；S1–S3 为 0）、`flags`（bit 1 qualified、2 time>30、4 luminance fail、8 day>30、16 annual>30 h、32 raw exceeded、64 exempted）、`report`。

**标准 code**：

| 标准 | code |
|---|---|
| S1 Window | 1=合格段 ≤30 min；2=合格段 >30 min（FAIL 贡献） |
| S2 Window | 1=时间合格 ≤30 min；2=时间 >30 min；3=亮度通道违规；4=时间 >30 min 且亮度违规 |
| S3 Window | 1=扣除 10° 太阳掩膜后合格且当日 ≤30 min；2=合格且当日 >30 min（年 >30 h 见 flags bit 16） |
| S4 Window | 1=Lv ≤ 阈值；2=Lv > 阈值（超标）；3=被直射太阳豁免 |

**目标映射**：Minute Standard 是**按 detector**读取；Annual S 电池按 `target_id` 合并多个 detector，且 target 行按唯一 `target_ids` 排序。`report` 明确列出该 detector 的 `target_id`、对应的 Annual target 行号及共享 detector 数；04 中 462 个唯一 target 与 detector 一一对应但分支/行序按 target_ids 排序，应结合 Annual Basis `detector_target_ids` 映射。

---

### 7.4 Flare Face Luminance Map（Flare / Results，8 入 / 4 出，B 电池；1.6.1 由 Flare Face Luminance 改名）

**用途**：单检测点、单时刻的逐面反射亮度，并在 Rhino 视口生成伪色副本；1.7.0 起可做圆盘积分和太阳射线追踪。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id` |
| `detector_` | 0 | 检测点索引 |
| `time_index_` | 0 | 目录样本索引，来自 Minute Series 的 `indices` 或 **Flare Solar Time Index** |
| `colormap_` | 0 | 0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo |
| `use_log_` | true | log10 归一化 |
| `min_value_` / `max_value_` | 0 / 0 | `max_value_ > 0` 时用固定区间 |
| `show_rays_` | false | **1.7.0**：画检测点 → 反射点 → 该时刻太阳中心的射线（地平线截断） |

**输出**：

| 输出 | 说明 |
|---|---|
| `face_luminances` | 每个原始面的峰值 B（cd/m²）；0 = 无镜面路径 |
| `contributing_faces` | 有路径的面数 |
| `report` | 运行、检测点、时刻、面数、查询耗时、圆盘积分/射线段数 |
| `mesh` | 伪色副本（可烘焙） |

**显示**：

- 颜色为所选色带（默认 Inferno，log10）；无路径面为中性灰。
- 网格来自结果里的 `SourceMeshes`，**不需要再连 `_meshes`**。
- 某一时刻只有镜面方向落在太阳圆盘内的面非零；关闭圆盘积分时画面稀疏是**物理事实**。
- 开启 Settings 的 `disk_integration_` 并重解后：`mesh` 在场景中性灰底图之上为每条反射路径叠加**参数化细分的圆形/椭圆太阳圆盘片**（24 扇区 × 4 环，每路径 97 个顶点；内部均匀色、边缘 18% 环带抗锯齿渐隐，并沿检测点方向微抬升避免 z-fighting），显示真实的 ~`d×0.0093 m` 太阳盘像（直径 = 2·d·tan(0.266°)/cos i），而不是一个面板；圆盘形状由显示网格直接给出，**无需为了“变圆”继续细分求解器镜面网格**。
- `enable_ggx_=True` 时，粗糙面会叠加连续亮度带，喷砂/拉丝墙不再稀疏。
- `disk_integration_` 是**求解时**设置：在 Settings 中打开后必须把 Solver `_run=True` 重新求解；只切换开关不会改变已缓存的 `run_id`（输入变化而 `_run=False` 时求解器现在会清空旧 `run_id`，不再显示过期结果）。重新打开 GH 文件不会恢复上一会话的 run_id；模板隐藏了输入网格预览，因此没有新结果时不会出现灰色玻璃网格，重新运行 Solver 后 Face 图按太阳圆盘足迹/光斑着色。
- **预览裁剪修复（1.12.4 本轮）**：Face Luminance 没有几何输入且隐藏了 `mesh` 输出，旧版 `GH_Component.ClippingBox` 返回空盒，导致只有上游 P1 网格预览可见时其伪色网格才进入视口深度范围；上游网格预览关闭后，即使电池预览开启也看不到着色。现在 `Flare Face Luminance Map` / `Flare Annual Face Glare Map` / `Flare Heatmap` 都重写了 `ClippingBox`，把自身绘制网格（及射线）的包围盒并入预览深度范围。结果：反射体（着色）与遮挡体（中性灰）的着色显示**只由 Face 电池自己的右键 Preview 开关控制**，不再依赖上游几何预览；模板默认隐藏输入网格/点/向量预览，避免灰色重复网格。
- **预览开关提示**：右键 `FlareFaceLumMap` → **Preview** 切换本电池伪色 mesh 的视口显示；右键 `FlareAnnualFaceGlareMap` 同样通过自身的 **Preview** 开关切换年度逐面严重度图（04 默认关闭其 Preview；开启它并关闭 `FlareFaceLumMap` 的 Preview 即可对照）。两个电池的 tooltip 与 04 模板中的说明面板也写明了这一点。
- **P1 圆盘积分与 04 模板**：P1 原始玻璃面是 40×100 m / 24×100 m 的大四边形，30 m 处 0.266° 太阳盘像直径仅约 0.3 m；Face Luminance 旧版对每个原始三角形做 3×3 逐顶点场，在粗网格上只能得到块状光斑（report 曾显示 `0 vertices coloured` 或少量模糊顶点），要靠继续细分求解网格才能变圆，代价过高。全部 7 个示例模板将主塔南立面（40×100 m）与东立面（24×100 m）细分为 **1.0×1.0 m 面板（共 6,400 个四边形，表面与朝向不变）**，使 Face Glare 能按面板涂布圆盘足迹；Face Luminance 的圆盘积分改为每条路径渲染 24×4 的**圆形/椭圆圆盘片**（不再依赖原三角形顶点密度），开启 `disk_integration_` 并重解后实测 report 为 `1 reflected path(s), 97 vertices in tessellated solar-disc patches`（detector 0，1 月 1 日 12:00），04 中 `FlareAnnualFaceGlareMap`（detector 0）贡献面由 221（disk off）增至 283（disk on）。**全部 7 个示例模板**均使用同一套 1.0 m 细分面板（6,400 四边形），避免最简 2 面网格在后期显示/计算中产生的问题。仍可用 `show_rays_` 看检测点→反射点→太阳中心射线，或用 `Flare Reflected Sky Probe`/Sky Disc Viewer 看反射天空圆盘。

**用法**：

- 用 Minute Series 的 `indices` 或 **Flare Solar Time Index** 的 `time_index` 找时刻。
- 需要连续动画时，用 `dense_=true` 的 Minute Series 逐帧驱动。

---

### 7.5 Flare Annual Face Glare Map（Flare / Results，4 入 / 4 出，C 电池；1.6.1 由 Flare Face Glare 改名）

**用途**：逐面眩光等级（全年/单检测点/指定模式），视口按所选色带着色。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id` |
| `detector_` | -1 | -1 = 全部检测点取最坏；≥0 = 指定检测点 |
| `mode_` | 1 | 0 = 全部反射；1 = slight+strong；2 = 仅 strong |
| `colormap_` | 0 | 0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo；越界夹紧并 Warning |

**输出**：

| 输出 | 说明 |
|---|---|
| `face_severities` | 每个原始面的等级：0 无 / 1 acceptable / 2 slight / 3 strong |
| `contributing_faces` | 被 `mode_` 保留的面数 |
| `report` | 检测点/模式/面数/着色统计、圆盘积分和面图模式 |
| `mesh` | 带顶点色的原始面副本，可 Bake/渲染；无路径面为中性灰 |

**显示**：等级 1–3 按 `code / 3` 映射到所选色带；不是固定绿/橙/红。网格来自结果中的 `SourceMeshes`/`SourceFaces`，不需要再连 `_meshes`。若面图因预算退化为跨检测点最坏值，指定 `detector_≥0` 会 Warning 并改用 `detector_=-1` 的结果。**右键电池 → Preview** 可切换本电池在 Rhino 视口里的伪色显示（与上游网格预览无关；04 模板默认关闭本电池 Preview，并附说明面板）。04 模板中 `detector_` 来自 `Flare Nearest Detector`（与 `FlareFaceLumMap`、`Flare Minute Series` 共用）。

**1.7.0 圆盘积分**：Settings 的 `disk_integration_ = True` 时，求解阶段每个事件把太阳圆盘像覆盖到的所有面涂上该等级，灰色空洞大幅减少（Template01 detector 1951：贡献面 1,016 → 1,170，洞 94 → 21，剩余为区域边界凹口）；面图内存不变，求解约 +0.5 s。需要**重新求解**后生效；report 会显示 `Disk integration: on/off`。

**用法**：

- 想看“整栋楼最坏面”：`detector_=-1`、`mode_=1`。
- 想看严格超标面：`mode_=2`。
- 网格同样来自 `SourceMeshes`，无需连 `_meshes`。

---

### 7.6 Flare S4 Window / Flare S4 Road（Flare / Results，各 8 入 / 14 出）

**用途**：CIE 146:2002 / Holladay (1927) / Hassall (1991) 失能眩光测量：等效 veil luminance `Lv`、阈值增量 `TI`、反射辐照度、超限分钟、单日 raw/net/exempt、接收面投影。1.12.0 将旧 `Flare Disability Glare` 拆为 **Window** 与 **Road** 两个电池，共用同一实现，只按 `_target_types` 过滤检测点：

- **S4 Window**：只对 window 检测点给有效值；driver 行输出 NaN（`projection_status = -1`）。默认 `age_=60`、`adaptation_mode_=0`（城市白昼 Lb=1000）、`exempt_direct_sun_=False`，匹配 Summary 的第 7 组预设。
- **S4 Road**：只对 driver 检测点给有效值；window 行输出 NaN（`projection_status = -1`）。默认 `age_=40`、`adaptation_mode_=1`（道路 Lb=5）、`exempt_direct_sun_=True`，匹配 Summary 的 driver 预设。
- **不输出 pass/status**：S4 的合规解释取决于项目阈值和观察者/适应参数，因此只给测量值；需要判定请按项目限值自行比较 `max_Lv`/`exceeded_minutes` 等。

输入（与旧 Disability 相同，共 8 个）：`_run_id`、`age_`、`lv_threshold_`(500)、`adaptation_mode_`(0/1/2 = 1000/5/10 cd/m²)、`adaptation_Lb_`(0=用预设，>0 覆盖)、`exempt_direct_sun_`、`pigmentation_`(0.5)、`model_`（0 = CIE 146:2002；1 = Holladay/Hassall）。

输出：`max_Lv`、`max_TI`、`peak_irradiance`、`exceeded_minutes`、`exceeded_pct`、`points`（完整检测点顺序）、`exempted_minutes`、`report`、`max_daily_exceeded_minutes`（net）、`raw_exceeded_minutes`、`max_daily_raw_exceeded_minutes`、`max_daily_exempted_minutes`、`peak_projected_irradiance`、`projection_status`（0 完整 / 1 不可用 / -1 域外）。

**口径**：`model_=0` 为 CIE 146:2002 通用公式（年龄/色素参与）；`model_=1` 为 Holladay/Hassall `Lv = 10·E_glare/θ²`（θ 夹紧 `[1.5°,60°]`，忽略年龄/色素并在报告注明）；`TI` 用 CIE 31 / EN 13201 分段式；同一 `(检测点, 时刻)` 多路径按各自 θ 算 `Lv` 后相加；参数均为读取期参数，拖动不重追；直射太阳豁免按需批量追踪，Holladay 模式下太阳与反射比较使用同一简化式。Summary-only 仅支持七组规范预设（`stride=1`）。

**用法**：

- 玻璃幕墙国际失能眩光：S4 Window，`lv_threshold_=500`、`age_=60`、`adaptation_mode_=0`。
- 澳大利亚/Sydney DCP 对比：`model_=1`（Holladay/Hassall）。
- 驾驶/道路场景：S4 Road（默认 Lb=5、age=40、豁免开；可按项目改参数）。
- 与国标 30 min 连续、LAI 30 min/日对表：看 `max_daily_exceeded_minutes` 与 `Flare S3 Window` 的 `max_daily_minutes`/`annual_hours`。

### 7.7 Flare Nearest Detector（Flare / Results，2 入 / 4 出）

**用途**：给一个视点/相机位置，找最近的检测点索引，供 HOY 明细或逐面电池使用。

| 输入 | 说明 |
|---|---|
| `_run_id` | Solver 的 `run_id` |
| `_point` | 查询点（通常是视点/相机位置） |

**输出**：

| 输出 | 说明 |
|---|---|
| `detector_` | 最近检测点的 0 基索引；未知/空 → -1 |
| `distance` | 到该检测点的距离（模型单位） |
| `point` | 该检测点坐标 |
| `report` | Run、点序号、目标名、距离、坐标、结果库占用 |

**用法**：

```text
Solver.run_id ─┐
               ├─► Flare Nearest Detector ── detector_ ──► HOY.detector_
Viewpoint ─────┘                                      └──► Face*.detector_
```

- 检测点顺序就是 Solver `_points` 的输入顺序。
- 未知 `run_id` 或空点不会静默输出 0 号点，而是 `-1` + 错误文本。

### 7.8 Flare Heatmap（Flare / Results，6 入 / 2 出）

**用途**：通用标量场伪色：把任意 `values` 映射到输入 `mesh` 上，输出可直接烘焙/渲染的顶点色网格。它不依赖 Solver / `run_id`，也不使用 Python；色带查表与网格复制全在 C# 内完成。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_values` | — | 标量列表；长度等于网格顶点数 → 逐顶点，等于面数 → 逐面，等于 1 → 全场统一 |
| `_mesh` | — | 基础网格；拓扑/几何保持不变 |
| `colormap_` | 0 | 0 Inferno、1 Viridis、2 Cividis、3 Turbo；越界自动夹紧 |
| `use_log_` | false | 对亮度/Lv 等跨数量级数据用 log10；否则线性 |
| `min_value_` | 0 | 固定下限；仅当 `max_value_ > 0` 时生效 |
| `max_value_` | 0 | 固定上限；0 = 从有限值自动求范围 |

**输出**：

| 输出 | 说明 |
|---|---|
| `mesh` | 伪色副本；逐面模式会复制顶点，保证每面颜色独立 |
| `report` | 值数量、映射方式、色带、归一化、范围、无效/负值数、网格规模、耗时 |

**规则**：

- `NaN` / `Infinity` 不参与范围计算，统一画成中性浅灰 `#E2E5E8`。
- 对数归一化使用 `log10`，下限默认 `1.0`（整套数据 <1 时用 `1e-3`）；负值会被压到下限。
- 逐面模式适合 `Flare Surface Sampler` 的“每点一面”网格；逐顶点模式适合普通 `Mesh` 顶点数据。
- 预览由组件用 `DrawMeshFalseColors` 无光照绘制，输出引脚本身隐藏预览，避免双重着色；Bake 输出仍得到完整顶点色网格。
- 四套 LUT 均为 256 级 sRGB，默认 Inferno 适合亮度/眩光强度，Viridis 适合时长/比率，Cividis 适合论文与色盲审查，Turbo 用于替代传统 Jet。

```text
Flare Surface Sampler.mesh ───────────────► Flare Heatmap._mesh
Flare Surface Sampler.points ─► List Length ─► Series.Count
Series ───────────────────────────────────► Flare Heatmap._values
```

---

### 7.9 Flare Solar Time Index（Flare / Setup，6 入 / 5 出，1.7.0）

**用途**：把“某年某月某日某时某分”换成该 run 的 catalog 采样下标，直接接 B 电池（Face Luminance Map）的 `time_index_`。Minute Series 是输出 `indices` 的另一条获取路径，**没有接收 `time_index` 的输入引脚**。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_run_id` | — | Solver 的 `run_id`（决定 catalog） |
| `_year` | 0 | 本地年；0 = 用 run 的年份 |
| `_month` | 1 | 1–12 |
| `_day` | 1 | 日号 |
| `_hour` | 12 | 0–23 |
| `_minute` | 0 | 0–59 |

**输出**：`time_index`、`timestamp`（ISO 本地时间）、`hoy`、`found`、`report`。

- `found=False` 表示该分钟不在 catalog 里（夜间、低于 `min_altitude_`、或落在两个样本之间），此时仍返回**最近样本**并在 report 里给出 Δ 分钟，方便检查。
- 容差 = 中位步长的一半 + 1 s（默认 1 min 步长 → 31 s），整分钟输入不会因为样本落在 :30 秒而误报 false。
- 实测 Template01：2001-12-09 12:45 → `time_index = 249,925`、`found=True`、Δ 0.0 min。

---

## 8. Analyze 与 Examples 电池

8.1–8.3 与 Solver/`run_id` **完全独立**；它们只做单点反射天空分析，不调用原生库。8.4 是模板插入原型。

### 8.1 Flare Reflected Sky Probe（Flare / Analyze，9 入 / 4 出）

**用途**：单采样点的反射天空分析：自适应细分幕墙、两段遮挡、太阳带裁剪、Oklch 时/季颜色。它不依赖 Solver、`run_id` 或 `flare_ffi.dll`，改输入立即重算，通常 10–50 ms。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_meshes` | — | 反射幕墙网格（玻璃/金属幕墙） |
| `_point` | — | 单采样点（视点）；一个点一次分析 |
| `_location` | — | Flare Location 输出，或文本 `"lat,lon,tz"`，或 `"year,lat,lon,tz"` |
| `_occluders` | 空 | 可选遮挡体（邻楼、挑檐、百叶）；不参与反射 |
| `projection_` | 0 | 0 = 等距极坐标；1 = 球极；仅作为 viewer 默认投影下传，不改分析几何 |
| `check_sky_occ_` | true | 是否检查“幕墙 → 天空”第二段遮挡；关掉显示理论最大值 |
| `subdiv_deg_` | 3.0 | 反射叶三角的**最大角尺寸**（度），夹紧 0.5–10；越小颜色/遮挡越细、片元越多越慢。3.0 为交互默认，0.5–1.0 为高精度；45° 边界由精确裁剪保证，不依赖该值 |
| `color_scheme_` | 0 | 0 = A；1 = B；2 = C；自动夹紧 0–2 |
| `deg45` | false | 中国国家标准窗眩光筛选：按**命中点 → 检测点**的入射仰角 0–45°（不是反射天空方向的仰角）且落在太阳赤纬带内才保留彩色风险类，倾斜幕墙同样正确；其余变为中性灰；**不施加连续暴露时长要求**。Dome Viewer 的 `show_grey_` 控制灰色片元与灰色射线，Disc HUD 只画筛选后的带 |

**输出**：

| 输出 | 说明 |
|---|---|
| `facade_mesh` | 与 viewer 同顶点色的细分幕墙；带外/地平线下为中性灰，遮挡剔除。`deg45=True` 时 45° 以上也降为灰色，但网格保留完整几何 |
| `has_glare_risk` | 是否有带内片元（风险面）；`deg45=True` 时仅统计 CN 0–45° 带内 |
| `report` | 投影、点、地点、细分前后三角数、带内/带外/地平线下面片、风险面、风险窗口、耗时 |
| `visset` | 结果引用：采样点、地点、片元、风险面；供两个 viewer 消费 |

**颜色方案**（由 `color_scheme_` 选择，幕墙/HUD/天球共用同一组颜色）：

- **A（0，默认）**：Oklab 九锚点双线性；冬深蓝/紫、春秋青绿/洋红、夏明黄/橙红。
- **B（1）**：Oklch 冷暖色相 × 明度斜切；冬蓝 → 春秋绿 → 夏橙红，晨亮晚深。
- **C（2）**：Oklab 对立色正交平面；`a*` 绿→红编码时刻，`b*` 蓝→黄编码季节。

**几何口径**：

- 四边形按短对角线拆三角，与 Solver 的 ScenePacker 一致。
- 单层开放幕墙法线自动翻向采样点；掠射（`|N·d| < 1e-5`）跳过。
- 自适应四分：叶三角反射张角 > `subdiv_deg_` 时四分；默认 3° 保持历史深度上限 5，`subdiv_deg_ < 3°` 时上限提高到 7（0.5–2.9° 高精度模式）。
- 两段遮挡：`点 → 面质心` 与 `质心 → 反射方向`。
- 太阳带按等效赤纬 `±23.705°` 精确切分。
- `deg45=True` 时按命中点相对检测点的入射仰角切分：`z-hit ≥ 0` 且 `z-hit ≤ 水平距离` 的部分保留风险色，其余（包括太阳带内与带外）降为中性灰；该边界与 `subdiv_deg_` 无关，也与幕墙倾角无关地按真实入射方向计算。
- `facade_mesh` 和视口预览都保留完整几何（含灰色上下文）；`deg45` 不删除任何能反射到天空的区域。

**用法**：

- 把 `visset` 接到 Sky Disc Viewer / Sky Dome Viewer；`facade_mesh` 也可以直接预览/烘焙。
- 想看“这个视点全年有没有风险”：先看 `has_glare_risk` 和 `report` 的风险窗口。
- 切换 `color_scheme_` 会同时重建幕墙、HUD、天球颜色。

---

### 8.2 Flare Sky Disc Viewer（Flare / Analyze，14 入 / 1 出）

**用途**：在 Rhino 视口贴一张**屏幕锁定**的反射天空圆盘 HUD：圆盘 + 64×16 色彩矩阵 + 参考线 + 标题 + 文字。HUD 不随模型旋转/缩放。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_visset` | — | Flare Reflected Sky Probe 的 `visset` |
| `disc_size_` | 0.26 | 盘径 = 视口短边比例，夹紧 0.05–0.90 |
| `anchor_x_` | 0.82 | 归一化屏幕锚点，0 = 左，1 = 右 |
| `anchor_y_` | 0.18 | 0 = 上，1 = 下 |
| `projection_` | -1 | -1 = 用分析投影；0 = 等距；1 = 球极 |
| `text_scale_` | 1.0 | 文字高度倍率，0.5–3.0 |
| `legend_width_` | 0.9 | 色矩阵宽度 / 盘径，0.3–1.5 |
| `legend_height_` | 0.28 | 色矩阵高度 / 盘径，0.08–0.50 |
| `show_title_` | true | 显示地点/投影/风险标题 |
| `show_hours_` | true | 显示整点标签 |
| `show_seasons_` | true | 显示至日/分日弧 |
| `show_rings_` | true | 显示仰角圈与标签 |
| `show_legend_` | true | 显示连续色矩阵与刻度 |
| `background_` | true | 显示半透明白色卡片 |

输出 `report`：结果 revision、片元数、带内/风险面、显示设置、HUD 位图尺寸。

**用法与注意**：

- HUD 画在 **Rhino 视口**里，不在 Grasshopper 画布上；GH 面板挡住视口时可能看不到。
- 默认锚点在右上角。Rhino 窗口较窄时，把 `anchor_x_` 降到 0.55–0.65，或最大化视口。
- 先连 `visset`，再调 `disc_size_`/`anchor_*`；改 `color_scheme_` 或 `deg45` 要在 Sky Probe 上改。`deg45=True` 时 HUD 只画 CN 0–45° 带内片元，灰色不进入圆盘。
- Rhino 9 的 D3D 管线里旧的 `DrawSprite` 不显示，1.9.0 的 Rhino 9 构建已改用 `DrawBitmap`；如果看不到 HUD，先确认装的是 `rh9_1` 包，并检查视口/锚点。

---

### 8.3 Flare Sky Dome Viewer（Flare / Analyze，13 入 / 3 出）

**用途**：把同一批反射天空片元放到三维天球上，画地平圈、仰角圈、经线、节气弧、整点 8 字、太阳带边界和标签。

| 输入 | 默认 | 说明 |
|---|---|---|
| `_visset` | — | Sky Probe 的 `visset` |
| `dome_radius_` | 0 | 0 = 1.2 × 场景包围盒对角线；可手动指定 |
| `dome_center_` | 未接 | 未接 = 分析采样点 |
| `opacity_` | 1.0 | 1.0 = 逐顶点精确 false color；0.05–0.999 = 旧半透明壳（会混背景） |
| `text_scale_` | 1.0 | 标签倍率，0.5–3.0 |
| `show_shell_` | true | 地平圈、仰角圈、经线 |
| `show_seasons_` | true | 至日/分日弧 |
| `show_analemmas_` | true | 整点 8 字 |
| `show_band_` | true | `±23.705°` 太阳带边界 |
| `show_labels_` | true | 方位/整点/季节/仰角标签 |
| `show_grey_` | false | 是否也画灰色片元与灰色射线；`deg45=True` 时灰色集合包括 45° 以上、入射仰角越界及带外区域，集合随筛选扩大 |
| `show_rays_` | false | 按**每个连通的彩色/灰色填充区**采样追踪路径：检测点 → 区域采样点 → 天球；小范围色块不再被大面稀释；不再随 `subdiv_deg_` 变化；低于地平线的部分在地平线处截断 |
| `ray_density_` | 0 | 每个连续填充区的采样数（0–16）：0 = 该区域简化后轮廓的角点；1 = 区域面积重心 1 点；n ≥ 2 = 该区域内 n 个近似均匀采样点；灰色区域只在 `show_grey_=True` 时采样 |

**输出**：

| 输出 | 说明 |
|---|---|
| `dome_mesh` | 带顶点色的天球片元网格，可烘焙/渲染 |
| `dome_curves` | 地平圈/仰角圈/经线/节气弧/8 字/带边界曲线 |
| `report` | 结果 revision、半径、中心、片元数、色组数 |

**用法**：

- 天球固定世界 Z 向上；可以进入天球内部向天空看。
- 默认 `opacity_=1` 使用逐顶点 false color，与幕墙/圆盘同一调色板，无光照、无接缝、正反面颜色一致。
- 需要透视天球时才把 `opacity_` 降到 0.05–0.999；颜色会与背景混合并出现量化接缝。
- `show_rays_=True` 时，按每个**连通的彩色/灰色填充区**绘制追踪路径，而不是按整个源面：
  1. 检测点（Sky Probe 的 `_point`）→ 该区域采样点；
  2. 采样点 → 沿该处的反射方向落到天球。
- `ray_density_` 控制每个区域的采样数：0 = 轮廓角点；1 = 面积重心；n ≥ 2 = 区域内近似均匀采样。即使一个很大的面只有一小块彩色/灰色区域，该区域也会独立获得射线。
- `show_grey_=False` 时只画彩色风险区域射线；`show_grey_=True` 时才把灰色区域射线画出。`deg45=True` 扩大灰色区域时，灰色射线集合同步扩大。

  路径在**地平线平面**处截断：任一段进入地平线以下时，只画到该段与地平线的交点，不继续向下延伸。带内路径用 accent 色，带外 above-horizon 用灰色；地平线以下的源片元若其反射路径跨过地平线，可见部分用浅灰。默认关闭；这些线只用于视口诊断，不进入 `dome_mesh`；`report` 中的 `source triangles, segments` 分别表示有可见路径的源三角面数和截断后的可见线段数。
- 即使带内片元为 0，壳线/轨迹/标签照常绘制。
- `dome_mesh` 可以直接 Bake 成 Rhino 网格；`dome_curves` 可 Bake 成曲线。

---

### 8.4 Flare Examples（Flare / Examples，0 入 / 1 出，原型）

**用途**：右键菜单列出安装包内 `templates/` 下的全部 `.ghx` / `.gh` 模板，选中后把模板中已经连好线的电池**合并到当前 GH 画布**。

**输入/输出**：无输入；输出 `template_path` 为最后一次插入的模板路径。

**1.12.7 包内模板（8 个；前 7 个与 1.12.4 场景一致，另含 TemplateOPPO）**：

| 菜单/文件 | 对应场景 | 内容 |
|---|---|---|
| `01 Window Compliance`（`01_Window_Compliance.ghx`） | 12.1 全年幕墙合规 | 全部 462 个 P1Solid 绿色 window 测点 + Solver（window，`summary_only_=False` Full，全年）；Annual Basis、S1/S2/S3 Window、S2 Evidence、S4 Window；新增 S1–S4 Window 逐分钟合规可视化链：Viewpoint（默认第 4 个窗口点，detector 3）→ `Flare Nearest Detector` → `Flare Minute Standard`（`standard_` 滑块 1=S1 / 2=S2 / 3=S3 / 4=S4 Window）→ `Flare Minute Plot._standard_series_`；`include_segments_` 可选 |
| `02 Driver Glare`（`02_Driver_Glare.ghx`） | 12.2 司机眩光 | 全部 445 个红色 driver 测点 + Solver（driver，`summary_only_=False` Full，全年）+ S1/S2 Road、S3 Road、S4 Road；**pass 可视化**：driver points → `Dispatch`（pattern = S1/S2 Road.pass）→ 两个 `Dot Display`，绿色点 = PASS、红色点 = FAIL；玻璃与遮挡体网格保持可见（`Hidden=False`），视口保留城市 context |
| `03 Single Instant`（`03_Single_Instant.ghx`） | 12.3 单时刻调查 | **研究时段限定为 1 月 1 日（Flare Period: months=[1], days=[1]）**；三个住宅立面（`P1_residential_1A_north`、`P1_residential_1B_west`、`P1_residential_1C_north` 由 P1_solid 的 mesh 面生成 Brep，并沿外法线向外偏移 **0.01 m**，避免采样点/Heatmap 预览与墙体网格重合）→ `Flare Surface Sampler`；玻璃与 28 遮挡保持可见，HOY Glare 组件 Preview 隐藏（数值仍输出）→（`grid_size_` 滑块可调，**默认 2 → 900 点**；`max_points_=2000`）→ Solver points/eye/axes/normals；Viewpoint → Nearest Detector → HOY（`detail_=True`；**HOY 滑块 0–24 小时**，默认 10.85 = 1 月 1 日约 10:51；任意 HOY 值按半个时间步就近匹配 1 分钟目录样本，如 9.77 → 09:46）；**HOY `values` 直接接 `Flare Heatmap._values`，`Surface Sampler.mesh` 接 `_mesh`** |
| `04 Face Maps`（`04_Face_Maps.ghx`） | 12.4 逐面亮度/眩光图 | 全部 462 个绿色 window 测点；主塔南/东玻璃立面细分为 **1.0 m 面板（6,400 四边形）**；`Viewpoint → Flare Nearest Detector` 的 `detector_` 同时驱动 `FlareAnnualFaceGlareMap`、`FlareFaceLumMap` 与 `Flare Minute Series`；`Flare Minute Series`（`dense_=True`）的 `indices` 接 **List Item**，`time_index_` 滑块作为 Index（默认 248 = 1 月 1 日约 12:00）；`Minute Series.times/values` 接 `Flare Minute Plot` 显示该检测点的 B 序列；`FlareAnnualFaceGlareMap`（`mode_=0`，Preview 默认关闭）与 `FlareFaceLumMap`（Preview 默认开启）旁各有 Preview 说明面板；Location & Settings 内 `disk_integration_` Toggle **默认 True**，Face Luminance 的 `show_rays_` Toggle 默认 True |
| `05 Sky Disc Dome`（`05_Sky_Disc_Dome.ghx`） | 12.5 反射天空圆盘/天球 | 无 Solver；预览电池只取 **1 个绿色测点**（`P1_residential_1A_north_0001`）+ P1 玻璃/遮挡；玻璃、遮挡与 Sample point (1) 均保持可见（`Hidden=False`），Sample point 旁面板注明可在 Rhino 视口手动拖动该点预览不同位置反射；Sky Probe（`deg45=True`）→ Sky Disc Viewer + Sky Dome Viewer，且 Dome Viewer `show_grey_=True`、`show_rays_=True`、`ray_density_=16` |
| `06 City Summary`（`06_City_Summary.gh`） | 12.6 城市级全年汇总 | 使用论文中的伦敦金融城 4B faceted sealed 场景：54 个玻璃 mesh + 820 个遮挡 mesh（共 89,316 三角形）+ 论文采样点 `exp4_receptors.csv` 57,046 个受体（54,594 window + 2,452 driver，target id = receptor id）；2001 年、51.5113°N / -0.0836°W、UTC+0、`min_altitude=0`、material `lowe_16|fresnel_schlick|0.16`、`summary_only_=True`、全年（Period 不接线）；Annual Basis、S1/S2/S3 Window、S1/S2 Road、S3 Road、S4 Window/Road、Face Glare Map（`mode_=0`）；玻璃与遮挡可见以保留城市 context |
| `Template SolverAll`（`Template_SolverAll.gh`） | 综合 Solver 展示（原 Template01，合并原 05/07/08/10/minimal） | 全部 907 个 P1Solid 测点（window+driver，Full）；**Period 端口不接线 = 全年**（已移除 1 月 1 日的 Flare Period）；主塔南/东玻璃立面细分为 **1.0 m 面板（6,400 四边形）**；完整 S1–S4 Window/Road 电池 + S2 Evidence + Solar Time Index → HOY detail / Face Luminance + Minute Series + Face Glare；新增 Point（Viewpoint）→ Nearest Detector → `Flare Minute Standard`（`standard_` 1–4）→ `Flare Minute Plot` 标准合规可视化链；`disk_integration_` Toggle 默认 False；附 “Folded variants” 面板 |
| `TemplateOPPO`（`TemplateOPPO.gh`） | OPPO 案例（自包含） | 4 个建筑立面 Brep（几何/曲线内嵌，无需外部 3dm）→ `Flare Surface Sampler`（grid 5，1,520 点）→ Solver（全年）；含 Annual Basis、S2 Window、Minute Series/Minute Plot、Face Luminance、Nearest Detector、Solar Time Index、Sky Disc 等；`Flare S2 Window.status` 通过 Annual Basis 的 `detector_target_ids` + `Member Index` + `List Item` 重排为检测点顺序后接 `Flare Heatmap`，以 `Surface Sampler.mesh` 为底图 |

01/02/03/04/05 的几何与测点读取 `P1_solid.3dm` / `P1_scene.json`（绿色 layer `Receptors` = 462 window，红色 layer `Roads` = 445 driver）；06 读取伦敦 4B faceted 场景 JSON 与 `exp4_receptors.csv`（只读）；`TemplateOPPO.gh` 的几何、曲线与所有输入数据均已内嵌在 `.gh` 内，不依赖外部文件；全部 P1 模板的主塔南/东玻璃立面均按 1.0 m 面板细分（6,400 四边形）。输入网格/点/向量预览默认隐藏（`Hidden=True`），**例外：02 Driver Glare、03 Single Instant 与 05 Sky Disc Dome 的玻璃/遮挡（以及 05 的 Sample point），以及 06 City Summary 的伦敦玻璃/遮挡，保持 `Hidden=False` 以显示城市 context**；结果面图由 Face 电池自己的 Preview 开关绘制，04/Template_SolverAll 默认只开 Face Luminance Preview，`FlareAnnualFaceGlareMap` Preview 默认关闭。01/04 的 P1 测点来自 P1_solid/P1_scene 的 `facade_offset_m=0.01` 墙外偏移（例如 1A 北墙 y=-29.99 对墙面 y=-30，1B 西墙 x=49.99 对墙面 x=50，1C 北墙 y=-119.99 对墙面 y=-120），已核对全部 907 点均在墙体外侧 0.01 m。模板采用自动边界布局，加载后验证 **0 电池重叠、0 组重叠**；默认 `_run=False`（05 无 Solver）；打开前请检查 Settings/地点/几何，再打开 `_run`。

**用法**：

1. 放置 **Flare Examples** 组件；
2. 右键 → **Examples** → 选择模板；
3. 模板对象和连线会出现在当前画布；重复选择同一模板可再次插入；
4. 检查 Settings、地点与检测点后，把 Solver 的 `_run` 打开。

**原型限制**：

- **不做 Undo**：插入前请保存当前文档；模板固定偏移 `+40,+40`，可能与已有组件重叠。
- 只扫描安装包内 `templates/`，不下载远程模板；组件通过 GUID 引用，目标机器必须已安装兼容的 Flare。
- 模板菜单优先定位已安装的 Yak 包目录（`proxy.Location`/安装包路径），不依赖 Rhino 当前工作目录；若目标机器只有旧版组件，模板可能显示未识别对象，请安装 1.12.7+ 包。

---

### 8.5 Flare Minute Plot（Flare / Analyze，9 入 / 6 出，原型；支持标准合规模式）

**用途**：把 `Flare Minute Series` 的逐分钟结果画成**全年热图 mesh**。布局参照 Ladybug HourlyPlot（365 天 × 24 小时），Y 轴扩展到 1440 分钟，并且**只生成有目录数据的格子**：

```text
X = 一年中的第几天（365 或 366 列）
Y = 一天中的第几分钟（1440 行）或小时（24 行，hourly 模式）
每个格子 = 1 分钟 / 1 小时
夜间、not_computed、非目录分钟没有数据行 → 不生成格子
```

mesh **不是矩形**：夏天白天格子多、冬天少；夜间完全删除，不再出现整片灰色。

**输入**：

| 输入 | 默认 | 说明 |
|---|---|---|
| `_times` | — | `Flare Minute Series.times`（接 `_standard_series_` 时可留空） |
| `_values` | — | **可接** `values` / `thetas` / `severities` / `event_counts`；类型按连接的输出名自动识别（标准模式下忽略） |
| `_standard_series_` | — | **1.12.4 补充**：接 `Flare Minute Standard.series`，启用 S1–S4 Window 合规模式（自动标题、标准配色/图例、code 计数与目标映射 report）；与原 B/θ/severity/count 模式互斥 |
| `hourly_` | false | 按小时聚合（每格取该小时最大 B/θ/severity/event_count）；整张图尺寸不变，60 个分钟格合并为 1 个小时格 |
| `x_size_` | 1825 | 整体 mesh 宽度（模型单位）；默认 365 天 × 5 单位 |
| `y_size_` | 0 | 整体高度；0 = 自动按分钟尺度计算（约 1440），**hourly 模式也保持同样高度** |
| `reverse_y_` | false | true = 00:00 在上、23:59 在下 |
| `max_value_` | 0 | 连续 B/θ 图的固定上限；0 = 自动。离散图忽略 |
| `origin_` | 世界原点 | 热图左下角 |

**输出**：

| 输出 | 说明 |
|---|---|
| `mesh` | 仅含数据格子的伪色网格，可直接 Bake/渲染/导出 |
| `labels` | 标题、时刻标签（每 3 小时）、月份标签 |
| `legend_mesh` | 连续色带或离散色块 |
| `legend_labels` | 图例标题与数值/等级标签 |
| `grid` | 13 条月份分隔线（竖向）+ 25 条整点分隔线（横向） |
| `report` | 年份、天数、行数、有效格子、省略格子、尺寸、series 类型、耗时 |

**自动识别 `_values` 类型**：

| 接入的输出 | 颜色 | 图例 |
|---|---|---|
| `values` | B 连续色带 `sqrt(B/Bmax)` | `B (cd/m²)` 连续 |
| `thetas` | θ 连续色带 | `θ (deg)` 连续 |
| `severities` | 0/1/2 蓝/绿/橙 | `Severity` 3 级离散 |
| `event_counts` | 按计数离散配色 | `Event count` 离散（最多 0–7+） |

类型通过 `_values` 所连输出的 `Name/NickName` 判断；请直接从 `Flare Minute Series` 的对应输出接入，不要先经过 Relay/Panel，否则会回退为 B。

**标准合规模式（`_standard_series_`）**：使用 `Flare Minute Standard` 的 `series` 后，图按该标准 code 着色，离散图例与标题固定：
- S1：1 蓝=合格 ≤30 min；2 红=合格段 >30 min；
- S2：1 蓝=时间 ≤30 min；2 橙=时间 >30 min；3 红=亮度违规；4 紫=时间 >30 min + 亮度违规；
  - S2 的判定是“时间通道 >30 min **或** 亮度通道违规”；逐分钟图只显示实际违规类别：若某分钟的亮度违规恰好落在已经 >30 min 的时间通道区间内，该分钟显示紫色 code 4（不属于新增的时间区间）；只有落在 ≤30 min 区间外的亮度违规才会以红色 code 3 单独出现。01 模板 detector 3 的实测：S2 共 23,059 行，其中 code 1=463、code 2=22,399、code 4=197、code 3=0；S2 Window 电池同一目标 `luminance_fail=True`、`peak_B_violation=4486.75 cd/m²`，说明亮度通道确实触发，只是全部 197 分钟都位于 >30 min 时间段内，因此与 S1 的区间轮廓相同但颜色/类别已改变。
- S3：1 蓝=合格（当日 ≤30 min）；2 红=合格且当日 >30 min（年 >30 h 见 report/flags）；
- S4：1 浅蓝=低于阈值；2 红=超标；3 绿=直射太阳豁免。
`max_value_` 在标准模式忽略；`hourly_` 按小时合并 code（S4 优先级：超标 > 低于阈值 > 豁免）；`report` 额外列出 target 映射规则、code 计数与 `Flare Minute Standard` 的详细报告。标准模式不使用 `_times/_values`。

**默认比例与 hourly**：

- `x_size_=1825`、`y_size_=0`：
  - 分钟模式：365 × 1440，格子 **5 × 1**；
  - 小时模式：仍是 365 × 24 个数据行，但格子为 **5 × 60**，整张图 **宽度和高度与分钟模式一致**；视觉上就是 60 个分钟格合并成一个小时格。
- 闰年自动 366 列；x 不变时格子宽略小于 5。
- 用户可直接改 `x_size_` / `y_size_` 控制整张图尺寸。

**用法**：

```text
Flare Minute Series（dense_ = True）
  ├─ times ─────► Flare Minute Plot._times
  ├─ values ────► Flare Minute Plot._values    → B 图
  ├─ thetas ────► Flare Minute Plot._values    → θ 图
  ├─ severities ► Flare Minute Plot._values    → 等级离散图
  └─ event_counts ► Flare Minute Plot._values  → 事件数离散图
```

- 必须用 `dense_=True`；否则只有有事件的分钟，mesh 会非常稀疏。
- 标准合规图：`Flare Minute Standard.series` → `Flare Minute Plot._standard_series_`；只绘制 Flare Minute Standard 返回的规则相关/事件分钟，夜间与无行分钟不生成格子；在 04 中可为同一 detector 增加第二套此连接而不改原 B 图连线。
- 夜间/无数据格子被删除；2023 年分钟模式包围盒 Y 约 294–1138。
- 网格线：月份竖线 + 每整点横线（共 38 条），便于定位时间。
- `hourly_=True` 时每格取该小时内的最大值（B/θ/severity/event_count 都是 max）；如果需要 event_counts 求和或 B 均值，可再增加聚合模式。
- 实测（Rhino 9，小时模式）：
  - B：4,745 个数据面、18,980 顶点、0.103 s；
  - θ / severity / event_counts 自动识别与离散图例已验证。
- 分钟模式约 263,523 个数据面、1,054,092 顶点、0.35 s。
- `mesh` 是平面热图，**没有 3D 高度**。

---

## 9. Materials 材质预设电池

这 3 个是 **Grasshopper Value List 用户对象**，没有输入，只有 1 个文本输出；输出可直接接到 Solver 的 `_materials`。

### 9.1 安装

**Yak 安装（推荐）**：1.9.0 的 `.yak` 已包含三个 `.ghuser`，Yak 会把它们放在包目录顶层，Grasshopper 通过 `Folders.UserObjectFolders` 自动扫描。安装后重启 Grasshopper 即可在 **Flare / Materials** 看到，图标为 24×24，**不需要手动复制**。

验证安装：

```powershell
yak list
```

应显示 `Flare (1.9.0)`；包目录 `%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\1.9.0\` 下应有三个 `.ghuser`。

**手动安装（不使用 Yak）**：把三个文件复制到：

```text
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_glazing.ghuser
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_nonglazing.ghuser
%APPDATA%\Grasshopper\UserObjects\Flare\flare_mat_ggx.ghuser
```

如果之前手动复制过，安装 Yak 包后建议删除这些旧副本，避免重复加载。

### 9.2 使用方式

- 默认 `DropDown`：选一个材质，输出 1 条字符串。
- 右键 → `CheckList`：可勾选多条，输出多条材质列表；适合一个幕墙多种材质。
- 输出项是带引号的 GH 字符串字面量（如 `"lowe_16|constant|0.16"`），避免 `|` 被表达式引擎当运算符。
- 列表下标就是 `_face_materials` 的编号。
- 含 `ggx`/`ggx_aniso` 的预设必须把 Solver 的 `enable_ggx_` 设为 `True`。

### 9.3 Flare Glazing Materials（12 项）

| 显示名 | 材质字符串 |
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

> 最后一项是 GGX：使用时必须 `enable_ggx_=True`；其余项用 `False`。

### 9.4 Flare Non-Glazing Materials（10 项）

| 显示名 | 材质字符串 |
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

> 前两项是镜面 constant，可用 `enable_ggx_=False`；其余 GGX 项需要 `True`。

### 9.5 Flare GGX Materials（12 项）

| 显示名 | 材质字符串 |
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

> 全部 GGX 预设都需要 `enable_ggx_=True`。拉丝材质的 `angle_deg` 是拉丝方向；水平/垂直是相对世界坐标的示例。

---

## 10. 数据流与连接规则

### 10.1 run_id 与结果库

```text
Solver ── run_id ──► Annual Basis / S1–S4 / HOY / Minute / FaceLum / FaceGlare / Nearest
```

- `run_id` 只在**当前 Rhino 进程**内有效；重启 Rhino 后失效，也不能传给另一个 Rhino/外部进程。
- 最多 8 条结果、默认 4096 MB；超出按 LRU 淘汰。所有读取完成后可用 `FlareResultStore.Release` 主动释放。
- 下游电池没有 `run_`，接上 `run_id` 就自动读；输入不变时命中缓存。
- 公开 `FlareReaders` 与 GH 电池使用**同一个 C# 结果库**，因此可在同一进程中共享 run；旧 Python 前端的结果库与之**互不相通**，不能跨前端使用字符串句柄。

### 10.2 典型连接

```text
Flare Location ─ location ─┐
Flare Analysis Period ─────┤（可选）
Flare Solver Settings ─────┤（可选）
_meshes ───────────────────┤
_occluders ────────────────┤（可选）
_points ───────────────────┤
_eye_directions ───────────┤
_directions ───────────────┤（默认 +Z）
_materials ────────────────┤（可选；材质预设）
_face_materials ───────────┤（可选）
_target_ids / _target_types┤（可选）
                           ▼
                Flare Reverse Glare Solver
                           │ run_id
        ┌──────────────────┼───────────────────┬──────────────────┐
        ▼                  ▼                   ▼                  ▼
   Annual Basis          HOY             Minute Series      Face Luminance
        │                  │                   │ indices ────────┘
        ├─► S1/S2/S3/S4 电池                   └──► Face Glare
        └──────────────────┴──► S4 Window / S4 Road
```

### 10.3 逐面电池的网格

- Face Luminance / Face Glare 的网格来自 Solver 结果里的 `SourceMeshes`，**不需要再连 `_meshes`**。
- 如果改了 `_meshes`，会生成新 `run_id`；旧结果的面图不适用。

### 10.4 A → B 的时间索引

```text
Flare Minute Series.indices ──► Flare Face Luminance.time_index_
```

`indices` 是目录样本索引，不是 HOY。不要拿 HOY 直接当 `time_index_`。

### 10.5 改参数后的行为

| 改动 | 行为 |
|---|---|
| 改 `solar_disk_degrees_` | 热重验收，生成新 `run_id`；事件库重建后**没有面图**，Face Glare 需重新求解 |
| 改网格/检测点/时间窗口/遮挡 | 完整重解 |
| 改 `enable_ggx_` | 1.12.4 起进入内容指纹（此前遗漏，切换后可能复用旧 `run_id`）；改变后生成新 `run_id` 并重解 |
| 改 `disk_integration_` / `curved_fine_facet_` / `summary_only_` | 内容指纹改变，完整重解；**1.11.1 起 fine 与 Summary 可同时运行**（Summary+fine，聚合证据） |
| 改 S4 Window / S4 Road 的年龄/色素/阈值/Lb/模型/豁免 | 完整事件库中为读取期参数，拖动即刷新；summary 仅限七组已预计算预设 |
| 改公开 API 的 `timeStride` | 只改变读取抽样；完整事件库可用，summary 仅允许 1 |
| 改 Viewer 的盘径/锚点/图例/文字 | 只重建 HUD 位图，不重算分析 |

### 10.6 目标合并

- Solver 的 `_target_ids` 相同 → Annual Basis 与 S 电池按目标合并。
- 合并只影响目标级输出（S1–S3 的 `status`/连续时长/段表；`Flare Annual Basis` 的 `target_ids` 行）。
- 逐检测点输出仍按检测点。
- 同一 ID 混用 `window` / `driver` 会报错。
- **summary_only_ 不支持多个检测点合并为一个目标**：每个检测点必须使用唯一目标 ID；否则 S 电池/Annual Basis/公开 Annual reader 会明确报错。需要目标合并时请关闭自动/手动 summary 并重解。

---

## 11. 指标、单位与验收口径

### 11.1 亮度与角度

- `B`：反射亮度，**cd/m²**；按 `B = ρE/π` 计算。
- `θ`：视角，度。
- 时间：本地时间 ISO 字符串（无时区后缀）。
- HOY：分数小时，0–8760。

### 11.2 严重度

| 编码 | 含义 |
|---|---|
| 0 | acceptable |
| 1 | slight |
| 2 | strong |

Face Glare 的面等级多一个 `3`：

| 编码 | 含义 |
|---|---|
| 0 | 无 |
| 1 | acceptable |
| 2 | slight |
| 3 | strong |

### 11.3 Annual Basis 与 S 电池指标

`Flare Annual Basis` 提供标准无关的逐检测点全事件指标：`total_minutes`（slight+strong 分钟并集；nickname V）、`slight_minutes`/`strong_minutes`、`max_B`；并给 `target_ids`/`target_types`/`points`/`detector_target_ids` 以固定行序。按 S1–S4 选规则时接对应 S 电池：

| 电池 | 关键指标 | 判定口径 |
|---|---|---|
| S1 Window | `status`/`pass`、`over30_counts`、`max_continuous_minutes` | window 0–45°、无亮度门；连续 >30 min 失败（30.0 通过） |
| S1/S2 Road | `status`/`pass`、`driver_prohibited` | driver：severity≥slight、|h|≤30°、垂直 0–20° 上仰、距离有限；无 100 m 上限 |
| S2 Window | `status`/`pass`、`time_fail`、`luminance_fail`、`time_max_cont_min`、`peak_B_applicable/violation` | 时间 >30 min OR 亮度分档（0–15°:2000；15–30°:4000；等号违规）；>30° 仅时长 |
| S3 Window | `status`/`pass`、`max_daily_minutes`、`annual_hours` | 10° 太阳掩膜后的日累计 >30 min OR 年累计 >30 h 失败（等号通过） |
| S3 Road | `status`/`pass`、`max_lspec_cdm2`、`s3_road_fail`、`noexempt_*` | driver `L_spec>30,000`（|h|≤30°）失败；`noexempt_*` 是全检测点保守诊断，不参与 status |
| S2 Evidence | 峰值/最不利 B·限值·比值·仰角·detector/seq/time·面号·LST/AT·最不利段 | 仅证据明细 |

统一状态码：0 PASS、1 FAIL、2 NOT_APPLICABLE（域外行保留）、3 UNKNOWN/INCOMPLETE；`pass = (status==0)`。S4 Window/Road 只给测量值（无 pass/status）。段表仅在对应电池 `include_segments_=True` 时发布，且只列本域目标；该开关不改变判定和连续时长。

### 11.4 1.10.0 新增输入与证据字段

- Solver 尾部可选 `receiver_normals_`：每个检测点的接收面法向，空时在 1.12.1 求解入口物化为逐点 `_directions`/轴回退，因此 Full 与 Summary 的投影都可用且与缓存键一致；方向贡献和继续由 `peak_irradiance` 输出，`peak_projected_irradiance` 另列投影值。仅当外部构造的旧事件库缺少投影数据时才出现 NaN + `projection_status=1`。
- 旧 Annual 尾部六个 S2 输出现拆至 `Flare S2 Window`（`time_fail`/`luminance_fail`/`time_max_cont_min`/`peak_B_applicable`/`peak_B_violation`）与 `Flare S2 Evidence`；Summary 仍要求一检测点一目标，共享 target 不能伪造跨窗连续段。
- `Flare S4 Window` / `Flare S4 Road` 保留 `raw_exceeded_minutes`、`max_daily_raw_exceeded_minutes`、`max_daily_exempted_minutes`、`peak_projected_irradiance`、`projection_status`；`max_daily_exceeded_minutes` 为 net。
- 正式 CN 2001 24 节气目录按 AT 独立采样；旧 local 目录仍可复用，只有探索导出才做 local→AT rebin，且保留完整日期进位。
- group-minute v2 见 `docs/Flare_GroupMinutes_API_CN.md` 第 9 章：逐时刻峰值/加权均值、S2 双通道、raw/net/exempt 和覆盖状态。v1 的 50 列继续可用，v2 未采样分钟必须读作 `coverage_status=1` 和 NaN，而不是合规零事件。

### 11.5 S4 失能眩光测量指标

| 指标 | 说明 |
|---|---|
| `max_Lv` | 等效 veil luminance，cd/m² |
| `max_TI` | 阈值增量，% |
| `peak_irradiance` | 峰值反射辐照度，W/m² |
| `exceeded_minutes` | `Lv > lv_threshold_` 的有效分钟并集 |
| `exceeded_pct` | 超限分钟 / 全年日照目录分钟 |
| `exempted_minutes` | 直射太阳豁免的分钟 |

### 11.6 粗糙面（GGX）口径

- `enable_ggx_=True` 时，粗糙面走独立轨道；结果只叠加进 **S4 Window / S4 Road** 与 **逐面电池**。
- Annual/HOY 仍只统计镜面轨道；报告首行给方案 A 提示。
- 因此“全拉丝幕墙”的年度分钟数不应只看 Annual/HOY；要看 S4 的 Lv/TI 或 Face 电池。

---

## 12. 典型场景配方

### 12.1 全年幕墙合规（window）

```text
Location
Meshes / Points / Eye directions
Solver（_target_types = window）
  ├─ run_id ─► Flare Annual Basis（公共行序与全事件分钟/max_B）
  ├─ run_id ─► Flare S1 Window（国标 30 min 连续判定）
  ├─ run_id ─► Flare S2 Window（上海时长 OR 亮度） / S2 Evidence
  ├─ run_id ─► Flare S3 Window（LAI 日/年累计）
  └─ run_id ─► Flare S4 Window（CIE 146/Holladay 测量）
```

看 `status` / `pass` 与对应电池的关键指标（S1：`over30_counts`、`max_continuous_minutes`；S2：`time_fail`/`luminance_fail`；S3：`max_daily_minutes`/`annual_hours`）；需要连续段表时在对应电池设 `include_segments_=True`。

### 12.2 司机眩光（driver）

```text
Solver（_target_types = driver）
  ├─ run_id ─► Flare S1/S2 Road（驾驶员禁止规则，合并 S1/S2）
  ├─ run_id ─► Flare S3 Road（FBA L_spec 筛查 + 无豁免诊断）
  └─ run_id ─► Flare S4 Road（CIE 146/Holladay 驾驶测量）
```

看 `status`、`pass`、`driver_prohibited`（S1/S2）、`s3_road_fail`/`max_lspec_cdm2`（S3 Road）；S4 Road 只给测量值。

### 12.3 单时刻调查

```text
Solver ─ run_id ─┐
                 ├─► Nearest Detector ─ detector_ ─┐
Viewpoint ───────┘                                  ├─► HOY（detail_=True）
HOY 列表 ───────────────────────────────────────────┘
```

看 `detail_times`、`detail_B`、`detail_theta`、`detail_faces`、`paths`。`top_n_` 控制明细和折线数量。

### 12.4 逐面亮度/眩光图

```text
Solver ─ run_id ─► Minute Series ─ indices ─► Face Luminance
       └────────► Face Glare
```

- Face Luminance 看单时刻亮度；`contributing_faces` 告诉你有多少面有路径。
- Face Glare 看全年最坏等级；`detector_=-1` 取全部检测点最坏。
- 视口伪色来自 `SourceMeshes`，不需要再连网格。

### 12.5 失能眩光评估

```text
Solver ─ run_id ─► Flare S4 Window（窗受体） / Flare S4 Road（驾驶受体）
```

S4 Window 推荐基线：`age_=60`、`lv_threshold_=500`、`adaptation_mode_=0`、`pigmentation_=0.5`、`exempt_direct_sun_=False`；S4 Road 默认 `age_=40`、`adaptation_mode_=1`、`exempt_direct_sun_=True`。两个电池均不输出 pass/status，需按项目阈值自行判定；域外检测点输出 NaN（`projection_status=-1`）。

### 12.6 反射天空圆盘/天球

```text
Location ─┐
Meshes ───┼─► Sky Probe ─ visset ─► Sky Disc Viewer
Point ────┤                     └─► Sky Dome Viewer
Occluders ┘
```

- `Sky Probe` 不需要 Solver/`run_id`；单点、10–50 ms。
- 先看 `has_glare_risk` 和 `report` 的风险窗口。
- 圆盘 HUD 是屏幕锁定；如果看不到，降低 `anchor_x_` 或最大化视口。
- 天球可进入内部观看；`dome_mesh`/`dome_curves` 可 Bake。

### 12.7 粗糙/拉丝幕墙

```text
GGX Materials ─ ─► Solver._materials
Solver（enable_ggx_ = True）
  ├─ run_id ─► Flare S4 Window / S4 Road（主要评估）
  ├─ run_id ─► Face Luminance / Face Glare（逐面）
  └─ run_id ─► Annual/S 电池/HOY（仅镜面轨道，注意方案 A 提示）
```

### 12.8 遮挡研究

```text
Occluders（Mesh/Brep/Surface/Extrusion）─► Solver._occluders
```

- 先保证 `min_throughput_ > 0`。
- 遮挡体不反射、不产生事件。
- 改遮挡后重新求解；`report` 会显示 `occluder meshes` 和新的 `Source faces`。
- 需要精确边界时，先把 Brep 自己 Mesh 化。

### 12.9 城市级全年汇总

```text
Surface Sampler / 城市检测点（每个点使用唯一 target_id）
  └─► Solver（summary_only_=True，或让大规模算例自动切换）
       ├─► Flare Annual Basis + S1–S3 电池
       ├─► Flare S4 Window / S4 Road（仅七组预设）
       ├─► Face Glare Map（受面图预算限制）
       └─► C# FlareReaders（几何 / Annual / S4（Disability）数组）
```

- 先核对报告确实为 `Summary-only streaming (O(D) RAM)`；自动切换使用目录样本上限估计，保守情况下也可能触发。
- 不把 5,500 点的外推耗时当作全量实测承诺；性能取决于事件密度、GPU 预算和场景。
- 需要 HOY、逐分钟、光路或 B 面亮度时，对目标建筑另跑 `summary_only_=False` 的完整事件库。
- **1.11.1 起 fine 与 Summary 可同时运行**：Summary+fine 只给年度聚合证据，不保留逐事件路径/连续段；需要这些明细时用 Full+fine。曲面局部精修仍建议使用完整事件库。

### 12.10 无需手动整理引脚的程序取数

```text
Solver.run_id ─► GH C# Script / 同进程自定义组件
                  └─► FlareReaders → managed DTO / array → CSV 或后续计算
```

读取完成后立即导出需要长期保存的数据；最后再考虑 `Release(runId)`。不要先把 run 释放再让其他 GH 电池继续读取。完整示例见第 16.3 节。

---

## 13. 排错

| 现象 | 原因 | 处理 |
|---|---|---|
| Solver 报告 `Set _run to true` | `_run` 为 false | 接 Boolean Toggle 并设为 True |
| `At least one detection point is required` | `_points` 为空 | 至少接 1 个点 |
| `Connect _eye_directions` | 视线未接 | 接每个点的视线前向 |
| `Connect _location` | 地点未接 | 接 Flare Location |
| `Unknown run_id ... rerun the Solver` | 结果被 LRU 淘汰 / Rhino 重启 / 跨前端 | 重新求解；不要跨 C#/Python 用 `run_id` |
| `Material ... requires enable_ggx_ = True` | 材质含 GGX 但 `enable_ggx_` 为 false | 打开 `enable_ggx_`，或换镜面材质 |
| S 电池无数据/全零或大量 N/A | 无事件、目标类型域不匹配（status=2）、run_id 错 | 先看 Solver `event_count` 和 `report`；核对 `_target_types` 与 `Flare Annual Basis.target_types` |
| Face Luminance 大部分为 0 | 单时刻只有镜面方向落在太阳盘内的面非零 | 物理稀疏；换时刻、看 Annual/HOY，或开 GGX |
| HUD 看不到 | GH 面板挡住视口 / 锚点在视口外 / visset 未接 | 最大化视口、降低 `anchor_x_`、检查 `visset`；Rhino 9 用 `rh9_1` 包 |
| 材质预设电池缺失 | 旧包未包含 `.ghuser`，或手动安装没复制 | 安装 1.12.7 Yak 包（已含 `.ghuser`）；手动安装则复制到 `%APPDATA%\Grasshopper\UserObjects\Flare`；删除重复旧副本 |
| 包安装后无法加载 | 装错 Rhino 版本 | Rhino 8 用 `rh8_38`，Rhino 9 用 `rh9_1` |
| `flare_ffi.dll` 加载失败 | DLL 不在 `.gha` 同目录 / 路径被覆盖 | 用 Yak 包安装；看 Solver `report` 的 `Native library` 行 |
| 报告显示旧版本或 ABI 不匹配 | 使用了开发目录遗留的通用 `FlareSolver.gha`，或混用了 DLL | 改装匹配的 1.12.7 Yak；手动安装只用 `FlareSolverRH8.gha` / `FlareSolverRH820.gha` / `FlareSolverRH9.gha` |
| 大场景没有 HOY / Minute / Face Luminance | 已自动或手动进入 summary | 对目标建筑关闭 summary 并重解；不要只切换下游电池 |
| summary 下 S 电池/Annual Basis 报 target grouping 错误 | 多检测点共享同一 `_target_id` | 改成每点唯一 ID，或关闭 summary 后使用目标合并 |
| summary 下 S4 Window / S4 Road 报 fixed presets | 年龄、阈值、Lb、模型或豁免组合不在七组预设中 | 选用默认预设或第 16.5 节预设，或关闭 summary 使用自定义参数 |
| summary 下 `timeStride > 1` 报错 | 流式只保存 stride 1 汇总 | 改为 1；需要抽样读取时关闭 summary 重解 |
| API 报 `Unknown run_id` | 跨进程、重启、结果已 Release/LRU 淘汰或来自旧 Python 前端 | 在同一 Rhino 进程重新运行 C# Solver 并立即读取 |
| C# 脚本找不到 `FlareSolver` | 未安装/加载 Flare，或脚本未引用 GHA | 先运行 1.12.7 Solver，并在脚本程序集引用中添加安装目录的 `FlareSolver.gha` |
| 曲面细面片似乎未生效 | 场景为共面归并组；或把 Summary+fine 误当成 Full+fine | 查看 `Storage mode` / `Fine facets` 报告行；Summary+fine 只给聚合证据，逐事件明细需 Full+fine |

---

## 14. 边界与限制

- **镜面轨道**：默认最多 3 次反弹；翘曲面上的多次反射依赖粗采样恰好穿过相应三角形，不保证任意曲面都完整。
- **粗糙轨道**：GGX 只进入 S4 Window / S4 Road 与逐面电池；Annual/HOY 不统计粗糙面的年度分钟。
- **亮度口径**：B = ρE/π，cd/m²；不是 DGP/DGI/UGR，也不是全年能量。
- **结果持久化**：结果只在当前 Rhino 进程；重启后 `run_id` 失效。最多 8 条/4096 MB。
- **平台**：Windows x64；`flare_ffi.dll` 是 Windows 原生库。
- **HUD**：Sky Disc Viewer 是 Rhino 视口里的屏幕锁定 HUD，不是 GH 画布组件预览；窗口布局/锚点会影响可见性。
- **材质电池**：三个 `.ghuser` 已随 Yak 包安装；只有手动安装（不使用 Yak）时才需复制到 `UserObjects\Flare`。
- **Face Luminance 稀疏**：单时刻只有镜面方向落入太阳圆盘的面非零，这是物理结果。
- **细面片边界**：Auto 只处理符合条件的未归并单三角组，截止比为 1.0 Ω_sun，不追加 q_occ；1.11.1 起 Summary+fine 可运行，但只给聚合证据，不能据此宣称所有曲面都严格守恒或拥有逐事件明细。
- **流式边界**：summary 不保留原始分钟/HOY/光路，不支持跨检测点目标合并、连续段或自定义 S4 参数；读取 stride 只能为 1；段表即使 `include_segments_=True` 也为空。
- **API 边界**：公开 C# reader 只覆盖几何、Annual、S4（Disability）聚合，不是完整逐事件导出，也不是独立结果文件或跨进程服务；1.12.0 的 S 电池是在这些读取口径上的 GH 前端拆分。
- **时间步长**：连续分析要求 `0 < time_step_minutes_ ≤ 1`。

---

## 15. 附录：材质字符串与输出速查

### 15.1 材质字符串语法

```text
model|value
tag|model|value
```

| 模型 | 参数 | 说明 |
|---|---|---|
| `constant` | `r` 0–1 | 固定镜面反射率 |
| `fresnel_single` | `n` | 单面空气-玻璃界面 |
| `fresnel_plate` | `n` | 平板玻璃双面 + 内反射 |
| `fresnel_schlick` | `F0` 0–1 | 法向反射率 + Schlick 掠射近似（1.7.2） |
| `ggx` | `F0\|alpha[\|rho_d]` | 各向同性粗糙（喷砂） |
| `ggx_aniso` | `F0\|ax\|ay\|angle_deg[\|rho_d]` | 各向异性粗糙（拉丝） |

约束：`F0` 0–1；`alpha`/`ax`/`ay` 0.005–1；`rho_d` 0–1；`F0 + rho_d ≤ 1`。

### 15.2 输出单位

| 量 | 单位 |
|---|---|
| B | cd/m² |
| θ | 度 |
| Lv | cd/m² |
| TI | % |
| 反射辐照度 | W/m² |
| 距离 | 模型单位 |
| 时间 | 本地时间 ISO |
| HOY | 分数小时 |

### 15.3 常用默认值

| 组件 | 默认 |
|---|---|
| Solver `_materials` | `fresnel_single\|1.52` |
| Solver `_directions` | `+Z` |
| Solver `_target_types` | `window` |
| Solver `max_distance_` | 0（不限） |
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

## 16. 数据获取与公开 C# API

### 16.1 有哪些取数方式

| 方式 | 能获取什么 | 是否需要编程 | 主要限制 |
|---|---|---|---|
| GH Results 电池 | Annual Basis、S1–S4、S2 Evidence、HOY、Minute、Face 等各自公开输出 | 否 | 依赖有效 `run_id`；summary 下部分电池不可用 |
| **`FlareSolver.FlareReaders` 对齐层** | 与当前 GH 电池输出对齐的强类型结果：`ReadAnnualBasis`、`ReadS1Window`、`ReadS1S2Road`、`ReadS2Window`、`ReadS2Evidence`、`ReadS3Window`、`ReadS3Road`、`ReadS4Window`、`ReadS4Road` | C# | 仅在同一 Rhino 进程内读取存活的 C# run；正式口径固定 `stride=1` |
| **`FlareSolver.FlareReaders` 详细层** | 原始低层数据：`ReadAnnualDetails`、`ReadS4Details`、`ReadGeometryDetails`，含原始索引/会计/逐检测点行与目标元数据 | C# | 需要理解原生状态码与数组长度；`stride>1` 仅 Full |
| 原生 `flare_ffi.dll` C ABI | 场景、目录、求解、读取等底层集成 | C/C++/C#/其他 FFI 语言 | 需自行管理 88 B ABI 4 参数、句柄和生命周期，不是即插即用 SDK |
| 独立结果文件 / REST / 跨进程 API | **未提供** | — | 不能用旧 `run_id` 在重启后恢复结果 |
| 完整逐事件 / 逐事件几何公开导出 | **未提供统一高级接口** | — | 内部 SoA 列不是稳定的外部序列化格式 |

因此，普通开发者**不需要另找或另下载 Flare SDK**：高层读取 API 已经编译进随包安装的 `FlareSolver.gha`。对齐层和详细层都读取同一进程结果库中的 C# Solver `run_id`；对齐层直接复用 GH 电池的读取、分组、状态码、域过滤、段表和 S2 证据格式化逻辑。

### 16.2 程序集在哪里，如何取得 `run_id`

安装 1.12.7 后，程序集通常位于：

```text
Rhino 8: %APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7\FlareSolver.gha
Rhino 9: %APPDATA%\McNeel\Rhinoceros\packages\9.0\Flare\1.12.7\FlareSolver.gha
```

- 程序集名与命名空间均为 `FlareSolver`；当前项目目标为 **.NET 8 / Windows x64**。
- Rhino 8 的 `rh8_20`（Rhino 8.20+）与 `rh8_38`（Rhino 8.38+）安装后程序集位置相同（均在 `packages\8.0\Flare\1.12.7\`）；按本机 Rhino 版本选择对应 Yak。
- 仅在 Rhino 的 GH C# Script 中调用时，不需要额外的 Flare SDK。若脚本编辑器没有自动解析命名空间，在它的程序集引用中添加上述**已安装** GHA；不要只复制 GHA 到孤立目录而遗漏同目录 `flare_ffi.dll`。
- 开发自己的 GH 组件/Rhino 插件时，可引用同一 GHA；仍需按 Rhino 与 .NET 8 配置通常的开发环境。
- 先运行 C# **Flare Reverse Glare Solver**，把输出的 `run_id` 作为字符串传给脚本或自定义组件。API 与 GH 电池共享同一进程的结果库。
- `run_id` 不能跨 Rhino 进程、跨重启、跨 C#/旧 Python 前端使用；被 LRU 淘汰或主动 Release 后也会失效。

### 16.3 可直接改用到 GH C# Script 的示例

#### 16.3.1 GH 对齐层（推荐）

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

// 与 GH 电池一致的统一状态码：0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN
s2Status = s2.Status;
s2Pass = s2.Pass;
s2EvidenceReport = s2ev.Report;

// basis.TargetIds / TargetTypes 是目标行（group）顺序；basis.Points /
// basis.TotalMinutes / basis.MaxB / basis.DetectorTargetIds 是检测点顺序。
annualRows = new object[] { basis.TargetIds, basis.TotalMinutes, basis.MaxB };
```

#### 16.3.2 详细层（原始低层数据的新名字）

```csharp
// Inputs:  runId (string), standard (int, 0..3)
// Outputs: totalMinutes, maxB, ruleVersion, geometryEvents

var detail = FlareSolver.FlareReaders.ReadAnnualDetails(
    runId, standardCode: standard, timeStride: 1, includeSegments: false);

// 探索性时间步长抽稀（仅 Full EventStore；Summary 抛 NotSupportedException）
// var strided = FlareSolver.FlareReaders.ReadAnnualDetails(
//     runId, standardCode: standard, timeStride: 5, includeSegments: false);

var s4detail = FlareSolver.FlareReaders.ReadS4Details(
    runId,
    model: 0,                 // 0 = CIE 146; 1 = Holladay
    age: 60.0,
    pigmentation: 0.5,
    lvThreshold: 500.0,
    adaptationLb: 5.0,        // 详细层保留原默认 5.0；GH 对齐层用 S4Window/S4Road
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

`detail.TargetIds` 与 `detail.TargetTypes` 是目标组（group）顺序；`detail.DetectorTargetIds` 与 `detail.Points` 是检测点顺序。`detail.S2TimeFail` 等 S2 通道字段以及 `S2PeakB0To15` 等证据字段在所有 `standardCode` 下都会返回完整原生数据（标准 2 辅助评估信息），不再出现空通道与有证据混用。

### 16.4 公开方法、参数与默认值

#### 16.4.1 GH 对齐层（返回与 GH 输出同名的强类型字段）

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

- `includeSegments=false`（默认）时 `Segment*` 数组为空；该参数只控制段表，不改变 `Status`/`Pass` 或连续时长计算。Summary 从不产生段表，即使传 True 也为空。
- 对齐层固定使用正式 `stride=1`。`ReadS4Window` 对 window 目标计算、driver 行输出 `NaN` 且 `ProjectionStatus=-1`；`ReadS4Road` 反之。
- 对齐层方法的 `Report` 与对应 GH 电池报告同格式（含规则、计数、read 秒数与存储状态）。S4 不产生 `Status`/`Pass`。
- 目标行顺序始终是 `ReadAnnualBasis` 的 `TargetIds`：Full 按唯一 target id 字典序，Summary 按检测点顺序（要求唯一 target id）。

#### 16.4.2 详细层（原低层 API 的新名字）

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

- `ReadAnnualDetails` 的 `standardCode`：`0` legacy / `1` CN_National / `2` CN_Shanghai_2024 / `3` DE_LAI。`timeStride=1` 为正式读取；`timeStride>1` 仅 Full EventStore 支持（探索性抽稀，Annual/S2/S3 与证据全部来自抽稀子集，`RequestedTimeStride == EffectiveTimeStride == timeStride`）。Summary 传 `timeStride>1` 抛 `NotSupportedException`。
- `ReadS4Details` 返回全部检测点的原始 S4 行，不做 window/driver 域过滤；默认 `adaptationLb=5.0`、`exemptDirectSun=false` 是原低层 API 的默认组合。需要 GH 口径请用 `ReadS4Window` / `ReadS4Road`。
- `ReadGeometryDetails` 返回逐检测点 16 列几何聚合；GH 对齐的 S3 道路输出请用 `ReadS3Road`。

#### 16.4.3 旧方法名兼容

`ReadAnnualWithStandardStrided`、`ReadAnnualWithStandardExploratoryStrided`、`ReadDisabilityStrided`、`ReadDetectorGeometryMetrics` 及其返回类型 `AnnualResult`、`DisabilityResult`、`DetectorGeomMetricsRow` 保留为 `[Obsolete]` 兼容别名，内部转发到上述新方法。新脚本请使用 16.4.1/16.4.2 的新名字；其中 `ReadAnnualWithStandardStrided` 仍拒绝 `timeStride>1`，`ReadAnnualWithStandardExploratoryStrided` 对应 `ReadAnnualDetails` 的 strided 读取。

#### 16.4.4 参数与错误

| 参数/情形 | 含义与注意事项 |
|---|---|
| `runId` | 当前进程结果库中的 C# Solver 句柄；无效时抛 `InvalidOperationException` |
| `standardCode` | 仅 `0`–`3`；越界抛 `ArgumentOutOfRangeException` |
| `timeStride` | 目录样本下标步长，必须 ≥1；不是固定“几分钟”。时长按 `catalog step × stride` 折算；仅详细层暴露 |
| `includeSegments` | 是否生成段表；默认 False（与 GH 一致） |
| `model` | `0` CIE 146:2002；`1` Holladay/Hassall（年龄/色素被忽略） |
| `age` / `pigmentation` | 对齐层校验 `age∈[1,120]`、`pigmentation∈[0,1.2]`；详细层由原生返回错误 |
| `lvThreshold` | `Lv` 超限阈值，cd/m²；对齐层要求 >0 |
| `adaptationMode` / `adaptationLb` | 模式 0=城市白昼 1000、1=道路 5、2=黄昏 10；`adaptationLb>0` 覆盖预设 |
| `exemptDirectSun` | 直射太阳主导豁免；Full 需要保存的 packed scene；Summary 仅支持 16.5 节七组规范预设 |
| 共享 `target_id` + Summary | 抛 `InvalidOperationException`（Summary 要求一检测点一目标） |
| 混合 window/driver 同 ID | 抛 `InvalidOperationException` |

### 16.5 summary_only_ 支持的七组 S4 预设

Summary 下 `ReadS4Window`/`ReadS4Road` 与 `ReadS4Details` 仅支持以下七组规范预设（固定 `pigmentation=0.5`、`lvThreshold=500 cd/m²`、`timeStride=1`；`adaptationMode` 映射到对应 Lb）：

| # | `model` | `age` | `adaptationLb` | `exemptDirectSun` | 用途/备注 |
|---|---|---:|---:|---|---|
| 1 | 0 CIE 146 | 20 | 1000 | True | 城市白昼，豁免 |
| 2 | 0 CIE 146 | 40 | 1000 | True | 城市白昼，豁免 |
| 3 | 0 CIE 146 | 60 | 1000 | True | 城市白昼，豁免 |
| 4 | 0 CIE 146 | 40 | 1000 | False | 城市白昼，不豁免 |
| 5 | 1 Holladay | 40 | 1000 | True | Holladay；匹配时仍需传 age=40、pigmentation=0.5 |
| 6 | 0 CIE 146 | 40 | 5 | True | 道路/driver TI 口径（等价 S4 Road 默认） |
| 7 | 0 CIE 146 | 60 | 1000 | False | 窗口常用默认组合（等价 S4 Window 默认） |

其他年龄、色素、阈值、Lb 或豁免组合需要关闭 summary 并重解。Summary 还要求：

- 每个检测点对应唯一目标，不能把多个检测点合并为一个 `_target_id`；
- `standardCode` 0–3 的 Annual Basis/S1–S4 对齐层与详细层 stride=1 均可读取，但 `Segment*` 为空；
- `timeStride > 1` 抛 `NotSupportedException`；
- `S2 Evidence` / 最不利事件、S3 道路几何诊断与 S4 规范预设可由 O(D) 汇总提供。

### 16.6 返回对象字段、数组长度与单位

#### `AnnualBasisResult`（对齐 `Flare Annual Basis`）

| 字段 | 长度/类型 | 含义 |
|---|---|---|
| `TargetIds` | `string[GroupCount]` | 目标行顺序（所有 S 电池共用） |
| `TargetTypes` | `string[GroupCount]` | `"window"` / `"driver"` |
| `Points` | `Point3d[DetectorCount]` | 检测点位置（Solver `_points` 顺序） |
| `TotalMinutes` | `double[DetectorCount]` | 每检测点 slight+strong 分钟并集（全事件） |
| `SlightMinutes` / `StrongMinutes` | `double[DetectorCount]` | 分等级分钟 |
| `MaxB` | `double[DetectorCount]` | 峰值事件亮度，cd/m² |
| `DetectorTargetIds` | `string[DetectorCount]` | 每检测点所属 target id |
| `Report` | `string` | 与 GH 同格式的报告文本 |

#### S1/S2/S3 对齐层结果

共同段表字段（`includeSegments=true` 时才有内容）：

- `SegmentTargets` `string[]`、`SegmentTypes` `string[]`、`SegmentStarts`/`SegmentEnds` `string[]`（本地标准时间 ISO）、`SegmentMinutes` `double[]`、`SegmentStartTrueSolar`/`SegmentEndTrueSolar` `string[]`（真太阳时 HH:mm:ss）。

| 结果类型 | 字段（除共同段表与 `Report`） |
|---|---|
| `S1WindowResult` | `Status int[G]`、`Pass bool[G]`、`TargetIds string[G]`、`Over30Counts int[G]`、`MaxContinuousMinutes double[G]` |
| `S1S2RoadResult` | `Status int[G]`、`Pass bool[G]`、`TargetIds string[G]`、`DriverProhibited bool[G]` |
| `S2WindowResult` | `Status int[G]`、`Pass bool[G]`、`TargetIds string[G]`、`TimeFail bool[G]`、`LuminanceFail bool[G]`、`TimeMaxContMin double[G]`、`PeakBApplicable double[G]`、`PeakBViolation double[G]` |
| `S3WindowResult` | `Status int[G]`、`Pass bool[G]`、`TargetIds string[G]`、`MaxDailyMinutes double[G]`、`AnnualHours double[G]` |
| `S3RoadResult` | `Status int[N]`、`Pass bool[N]`、`Points Point3d[N]`、`MaxLspecCdm2 double[N]`、`S3RoadFail bool[N]`、`NoexemptMaxDailyMinutes double[N]`、`NoexemptAnnualHours double[N]`、`NoexemptPass bool[N]` |

`G = GroupCount`（目标行数），`N = DetectorCount`（检测点行数）。统一状态码：`0 PASS` / `1 FAIL` / `2 NOT_APPLICABLE`（域外目标/检测点，保留行序）/ `3 UNKNOWN/INCOMPLETE`；`Pass` 仅在 `Status == 0` 时为 true。S3 Window 的 FAIL 由 `MaxDailyMinutes > 30` 或 `AnnualHours > 30` 与 coverage 派生。

#### `S2EvidenceResult`（对齐 `Flare S2 Evidence`，`G` 行）

`TargetIds string[G]`、`EvidenceStatus int[G]`（0 完整/1 不完整/2 N/A/3 不支持，**不是**统一 verdict 状态码）、`PeakB0To15`/`PeakB15To30`/`WorstB`/`WorstLimit`/`WorstExcessRatio`/`WorstElevationDeg` 各 `double[G]`、`WorstTier`/`WorstDetector`/`WorstSequence`/`WorstTimeIndex`/`WorstFirstFace`/`WorstSourceMesh`/`WorstSourceMeshFace` 各 `int[G]`、`WorstTimeLST`/`WorstTimeAT`/`WorstSegmentStartLST`/`WorstSegmentEndLST`/`WorstSegmentStartAT`/`WorstSegmentEndAT` 各 `string[G]`、`Report string`。域外/driver 行为 `EvidenceStatus=2`、数值 `NaN`、索引 `-1`、字符串空；最不利事件按 B/限值比最大选择（0–15° 限值 2000，15–30° 限值 4000）。

#### `S4Result`（对齐 `Flare S4 Window` / `Flare S4 Road`，`N` 行）

| 字段 | 类型 | 单位/含义 |
|---|---|---|
| `MaxLv` / `MaxTI` | `double[N]` | 最大等效 veil luminance（cd/m²）/ 最大阈值增量（%） |
| `PeakIrradiance` | `double[N]` | 峰值反射辐照度，W/m² |
| `ExceededMinutes` / `ExceededPct` | `double[N]` | 超限有效分钟并集 / 占目录白天分钟百分比 |
| `Points` | `Point3d[N]` | 检测点位置（全检测点顺序） |
| `ExemptedMinutes` | `double[N]` | 直射太阳豁免分钟 |
| `MaxDailyExceededMinutes` | `double[N]` | 豁免后单日最大超限分钟 |
| `RawExceededMinutes` | `double[N]` | 豁免前全年超限分钟（raw=net+exempt） |
| `MaxDailyRawExceededMinutes` | `double[N]` | 豁免前单日最大超限分钟 |
| `MaxDailyExemptedMinutes` | `double[N]` | 单日最大豁免分钟 |
| `PeakProjectedIrradiance` | `double[N]` | 投影到接收面法向的峰值辐照度，W/m²；不可用为 NaN |
| `ProjectionStatus` | `int[N]` | `0` 完整、`1` 不可用、`-1` 域外（window 电池的 driver 行或反之） |
| `Report` | `string` | 与 GH 同格式报告文本 |

域外行所有数值字段为 `NaN`、`ProjectionStatus=-1`。S4 不输出 pass/status。

#### `AnnualDetailResult`（`ReadAnnualDetails`）

- 检测点长度 (`DetectorCount`): `TotalMinutes`、`SlightMinutes`、`StrongMinutes`、`RuleQualifiedMinutes`、`MaxB`（`float[]`，cd/m²）、`DetectorTargetIds`、`Points`。
- 目标组长度 (`GroupCount`): `TargetIds`、`TargetTypes`（`uint[]` 0 window/1 driver）、`Over30Counts`、`MaxContinuousMinutes`、`Prohibited`（`byte[]`）、`MaxDailyMinutes`、`AnnualHours`、`S2TimeFail`/`S2LuminanceFail`/`S2Pass`（`byte[]`）、`S2TimeMaxContMin`、`S2PeakBApplicable`/`S2PeakBViolation`（`float[]`）、`RuleVersionCode`、`Applicability`、`CoverageStatus`、`EvaluationVerdict`、`EvidenceStatus`、`AcceptedTotal`、`RetainedRows`、`SummarizedTotal`、`S2PeakB0To15`、`S2PeakB15To30`、`S2WorstB`、`S2WorstLimit`、`S2WorstExcessRatio`、`S2WorstElevationDeg`、`S2WorstDetector`、`S2WorstSequence`、`S2WorstTimeIndex`、`S2WorstFirstFace`、`S2WorstTier`、`S2WorstSourceMesh`、`S2WorstSourceMeshFace`、`S2WorstSegmentStartMicroseconds`、`S2WorstSegmentEndMicroseconds`。
- 标量: `DetectorCount`、`GroupCount`、`RequestedTimeStride`、`EffectiveTimeStride`、`RuleVersion`（字符串，如 `1.11.0-r3`）。
- `SegmentTargets`（`uint[]` 组下标，不是目标名）、`SegmentStarts`/`SegmentEnds`（`long[]`，距当年 1 月 1 日 00:00 的微秒数）、`SegmentMinutes`（`double[]`）。需要 ISO/AT 字符串请用对齐层或 GH 电池。
- 所有 `standardCode` 下 `S2TimeFail` 等通道与 `S2*` 证据数组均为完整原生数据。

#### `S4DetailResult`（`ReadS4Details`）

`Count`（`int`）、`TargetIds`（`string[Count]`）、`TargetTypes`（`byte[Count]`）、`Points`（`Point3d[Count]`），以及全检测点原始行：`MaxLv`、`MaxTi`、`PeakIrradiance`、`ExceededMinutes`、`ExceededPct`、`ExemptedMinutes`、`MaxDailyExceededMinutes`、`RawExceededMinutes`、`MaxDailyRawExceededMinutes`、`MaxDailyExemptedMinutes`、`PeakProjectedIrradiance`（`double[Count]`）与 `ProjectionStatus`（`byte[Count]`）。详细层不做域过滤；域过滤与 `NaN` 掩码请用 `ReadS4Window`/`ReadS4Road`。

#### `GeometryDetailRow[]`（`ReadGeometryDetails`）

数组按检测点顺序排列，每个元素一行：`EventCount`、`TwoBounceEventCount`、`NegElevEventCount`（`ulong`）、`MinDistM`、`MeanFFill`、`MeanLog10OmegaRatio`、`MinThetaViewDeg`、`MeanThetaElevDeg`、`MinThetaElevDeg`、`MinThetaSunDeg`（`double`）、`MaxNPanels`（`uint`）、`S3MaxLspecCdm2`、`S3NoexemptMaxDailyMin`、`S3NoexemptAnnualHr`（`double`）、`S3RoadFail`、`S3NoexemptPass`（`bool`）。无事件检测点计数为 0，浮点几何字段为 `NaN`；`MaxNPanels` 是选中时刻的去重片区组数，不是求解上限或截断计数。

### 16.7 导出、保存与释放

1. 在 run 仍存活时完成 GH/API 读取和 CSV/group-minute 导出；没有跨重启的公开结果文件 reader。
2. 对齐层结果已包含目标 ID、目标类型、检测点坐标、格式化 LST/AT 字符串与 S2 源 mesh/face；详细层提供原始组/检测点下标与微秒时间。需要完整逐面图或 HOY/Minute 序列时使用对应 GH 电池。
3. group-minute v2 导出：`FlareReaders.ExportGroupMinutesV2(runId, groupMapCsv, groupInfoCsv, options, outputPath)` 与 `FlareReaders.ExportCalendarDaylightMask(runId, path, timeBasis)`；`summary_only_` 无逐事件行，不能导出。旧 `ExportGroupMinutes` 仍保留（v1 schema）。
4. 所有下游电池和脚本都不再需要该 run 后，才可主动释放：

```csharp
bool released = FlareSolver.FlareResultStore.Release(runId);
int releasedCount = FlareSolver.FlareResultStore.ReleaseAll();
```

`Release` 对不存在/已淘汰的 ID 返回 False；`ReleaseAll` 返回实际释放条数。释放会影响同一进程中的所有 GH 电池，不只是当前脚本。

### 16.8 底层 FFI 与目前不应承诺的能力

底层 `flare_ffi.dll` 是 **C ABI 4** 原生库，理论上可由 C/C++/C# 等调用，但它面向求解器集成，不是普通用户的结果查询服务：

- 需要自行创建场景和目录、设置求解参数、执行求解、读取句柄并按顺序释放；C# `run_id` 与原生指针句柄不是可互换的持久化标识。
- 开发树中的 `engine/crates/flare-ffi/include/flare_ffi.h` 不能只按旧布局分配 `FlareSolveParams`；Rust 与 C# 的 ABI 4 布局为 **88 B**。Yak 包没有附带完整 C/C++ SDK 或独立高级示例。
- 内部 Event/Candidate 采用 SoA 列布局，不是稳定的外部序列化 ABI；不要自行把内存块当作公开事件文件格式。
- summary 下原生 `flare_event_count` 不能当作流式总事件数；需要总量时使用 `FlareSolveStats.accepted` 等求解统计口径。
- 原生细面片接口为 `flare_set_fine_facet_mode(mode, omega_ratio)`：GH 使用 `mode=1, omega_ratio=1.0`，原生默认模式为关闭；Summary+fine 直接运行，只有 `retain_candidates_=1` 或需要逐事件明细时才转 Full。`mode=2` 和诊断环境变量不属于普通用户工作流。

**推荐结论**：需要程序直出聚合数据时，安装对应 Rhino 的 Flare 1.12.7 包，在同一 Rhino/GH 进程中引用 `FlareSolver.gha`，由 Solver 获取 `run_id` 后调用 `FlareReaders`：需要与 GH 电池一致的结果用对齐层（16.4.1），需要原始低层字段用详细层（16.4.2）。需要 HOY/Minute 等展示序列时使用对应 GH 电池；需要完整逐事件数据或独立外部求解 SDK 时，应另行评估底层 FFI 集成，而不是假设已有任意文件 API。

---

*Flare 1.12.7 中文用户手册。若组件引脚与本文不一致，请以实际 1.12.7 `FlareSolver.gha` 的引脚和 `report` 为准。*
