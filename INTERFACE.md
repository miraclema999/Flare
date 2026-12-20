# Flare 引脚级接口附录

> 配套文档：[ARCHITECTURE.md](ARCHITECTURE.md)。
> 依据：`flare/build_workflow_ghuser.py` 的引脚清单，以及 `solver_component.py`、`workflow.py`、`sampling.py`、`core.py` 中对各输入的实际处理（2026-11-25）。
> **0.7 起另有 6 个 C# 组件（`dist/FlareSolver.gha`），引脚见第 5 节（2026-11-26）。**
> 说明：
> - 每个 GH Python 组件另有一个自带的 `out` 输出（未使用），下表只列业务引脚；C# 组件没有隐式 `out`。
> - “访问”为 GH 参数访问类型：`item` 单值、`list` 列表。
> - “必选”按引脚配置（`Optional=False`）；标注“运行时必需”的引脚在配置上可选，但不给会报错。
> - 所有方向向量为 Rhino `Vector3d`，检测点为 `Point3d`，ID 为字符串。

## 1. Flare Reverse Glare Solver（Flare / Engine）

### 1.1 输入（29 个，0.6.1 起）

| 引脚 | 访问 | 必选 | 默认值与语义 |
|---|---|---|---|
| `_meshes` | list | 否 | 反射/遮挡网格，可为空（直射测试）。四边形自动沿较短对角线拆成两个三角形。 |
| `_points` | list | **是** | 检测点；至少一个，顺序即输出 `points`/`values` 的顺序。 |
| `_directions` | list | 否 | 采样半球轴。留空为 **+Z**；一个值则广播到全部点，否则每点一个。 |
| `_eye_directions` | list | 否（**运行时必需**） | 眩光分类用视线前向；一个值或每点一个。任何点为 None 都会报 `Connect _eye_directions for glare classification`。只影响 θ/严重度，不影响路径搜索。 |
| `_target_ids` | list | 否 | 敏感目标 ID，用于连续事件归并；一个值或每点一个。默认每点 `detector_<index>`。 |
| `_target_types` | list | 否 | `window` 或 `driver`；一个值或每点一个，默认 `window`。决定连续规则。 |
| `_sensor_mesh` | item | 否 | 可选传感器网格；若给，面数必须等于检测点数。面序对应检测点序；只报质心偏移诊断，不强制重合。 |
| `samples_` | item | 否 | 粗拓扑采样数/点，默认 **64**。只用于发现多次反射序列。 |
| `seed_` | item | 否 | 采样种子，默认 **0**。 |
| `_materials` | list | 否 | 材质定义：`model|value` 或 `tag|model|value`；`model ∈ constant / fresnel_single / fresnel_plate / fresnel_schlick / ggx / ggx_aniso`。constant 与 fresnel_schlick 的 value 为反射率 [0,1]（后者为法向 F0），Fresnel 的 value 为折射率。留空为 `fresnel_single|1.52`。 |
| `_face_materials` | list | 否 | 材质索引映射：一个全局值、每 mesh 一个、或每个原始面一个；GH DataTree 可按 mesh 分支（每支 1 个或面数个）。留空全 0。 |
| `_year` | item | **是** | 日历年，用于太阳目录与 HOY 范围（8760/8784）。 |
| `_latitude` | item | **是** | 纬度，北正。 |
| `_longitude` | item | **是** | 经度，东正。 |
| `_timezone` | item | **是** | 标准时 UTC 偏移，不做夏令时修正；HOY/时刻按此本地时间。 |
| `months_` | list | 否 | 月份过滤，1–12；不接为全年 12 个月。 |
| `days_` | list | 否 | 每月日号过滤；不接为所选月的每一天。不是起止区间。 |
| `hours_` | list | 否 | 本地小时过滤，0–23；不接为全天 24 小时。 |
| `time_step_minutes_` | item | 否 | 连续分析步长，默认 **1**，**必须 0 < 步长 ≤ 1**（分钟）。分钟 tick 由整数计数生成。 |
| `max_bounces_` | item | 否 | 最大镜面反射次数，默认 **3**。为 1 时跳过粗采样（单组序列已穷举）。 |
| `min_throughput_` | item | 否 | 累计反射率终止阈值，默认 **0.001**。 |
| `solar_disk_degrees_` | item | 否 | 太阳圆盘角半径（度），默认 **0.266**，**必须 0 < 值 ≤ 1**。最终几何判据；改它只重做验收，不重追目标。 |
| `min_altitude_` | item | 否 | 最低太阳高度角（度），默认 **0**。 |
| `max_distance_` | item | 否 | 采样点—网格距离上限（点到三角形欧氏距离），默认 **0 = 不限**。超过上限的点跳过计算，Annual/HOY 仍输出显式 0；报告给出跳过数量。仅当 > 0 时写入 `run_id` 元数据。 |
| `max_targets_` | item | 否 | 目标射线数上限；**超过即报错而不是截断**。不给则只有 u32 契约上限。 |
| `batch_rays_` | item | 否 | 每次原生调用/批次的路径上限，默认 **500000**。改小只影响批次划分与开销，不应改变结果（v8 起多批次已修正）。 |
| `backend_` | item | 否 | `gpu`（默认，Vulkan native 管线）或 `cpu`（**测试专用** RhinoCommon 黄金参照，需设置 `FLARE_ALLOW_CPU=1`，否则报错）。 |
| `engine_` | item | 否 | 原生模块文件或目录。查找顺序：`engine_` → `D:\Flare\dist` → `%APPDATA%\Grasshopper\UserObjects\Flare`。会话里若已加载另一个文件会要求重启 Rhino。 |
| `_run` | item | 否 | `True` 才求解；`False` 保留上次轻量输出（没有则为空）。 |

### 1.2 输出（7 个 + 自带 `out`）

| 引脚 | 语义 |
|---|---|
| `run_id` | ResultStore 句柄，形如 `FLR-<24位>`，供 Annual/HOY 的 `_run_id` 使用。进程内最多保留 8 个结果，重启后失效。 |
| `detector_count` | 检测点数。 |
| `ray_count` | 粗拓扑采样总射线数（`samples_ × 点数`；`max_bounces_=1` 时为 0）。 |
| `match_count` | 唯一物理路径数（检测点 × 时刻 × 面序列 × 三角形组序列去重后）。 |
| `event_count` | 反射眩光事件数（不含直射）。 |
| `status_counts` | 终止状态计数，形如 `escaped:N`、`max_bounces:N`、`below_threshold:N`、`invalid_reflection:N`。 |
| `report` | 求解摘要 + 分阶段耗时 + 缓存状态 + 计时日志路径。含 `Source faces / plane groups` 与 `Planar faces / warped faces handled per triangle` 两行；出现 `face-pair table` 说明仍是旧组件实例。 |

## 2. Flare Annual Glare（Flare / Results）

### 2.1 输入（3 个）

| 引脚 | 访问 | 必选 | 语义 |
|---|---|---|---|
| `_run_id` | item | **是** | Solver 的 `run_id`。 |
| `include_segments_` | item | 否 | `True` 时发布连续区间表，默认 `False`。 |
| `standard_` | item | 否 | 合规规则集，默认 `0`（1.7.0 legacy，0 ULP）：`1` CN_National、`2` CN_Shanghai_2024、`3` DE_LAI。 |

### 2.2 输出（21 个）

| 引脚 | 语义 |
|---|---|
| `values` | 每检测点 **slight+strong 影响分钟数的区间并集**，与 `points` 对齐；无事件目标显式为 0。 |
| `slight_minutes` | 每点 slight 事件的区间并集分钟数。 |
| `strong_minutes` | 每点 strong 事件的区间并集分钟数。同一分钟两类事件并存时，`slight + strong` 可大于 `values`。 |
| `max_B` | 每点最大事件亮度（cd/m²），**包含可接受事件**。 |
| `rule_qualified_minutes` | 每点按 `standard_` 选中的合格事件所覆盖的分钟并集。 |
| `points` | 检测点，顺序同 `values`。 |
| `target_ids` | 敏感目标 ID（带连续规则汇总）。 |
| `target_types` | 每个目标的 `window` / `driver`。 |
| `over30_counts` | 每目标窗口连续事件**严格超过 30 分钟**的次数（按日合并）。 |
| `max_continuous_minutes` | 每目标最长合格连续区间分钟数。 |
| `driver_prohibited` | 任一合格驾驶员事件即为 `True`（CN/上海要求垂直角 `0..20°`）。 |
| `segment_targets` / `segment_types` | 可选区间表的目标 ID / 类型（`include_segments_=True`）。 |
| `segment_starts` / `segment_ends` | 可选区间的 ISO 起止时间（**当地标准时 CST**）。 |
| `segment_minutes` | 可选区间时长（分钟）。 |
| `report` | 指标、规则集、AT 说明与连续规则定义。 |
| `max_daily_minutes` | **每目标**（仅 window）单日最大累计合格分钟（1.7.1）。 |
| `annual_hours` | **每目标**（仅 window）全年合格分钟并集 / 60（1.7.1）。 |
| `segment_start_true_solar` / `segment_end_true_solar` | 可选区间起止的**真太阳时 AT**（`HH:mm:ss`），与 CST 列并列（1.7.1）。 |

## 3. Flare HOY Glare（Flare / Results）

### 3.1 输入（7 个）

| 引脚 | 访问 | 必选 | 语义 |
|---|---|---|---|
| `_run_id` | item | **是** | Solver 的 `run_id`。 |
| `_hoys` | list | **是** | Ladybug 分数 HOY，范围按分析年 `[0,8760)`（闰年 `[0,8784)`）。保持输入顺序与重复值。 |
| `detail_` | item | 否 | `True` 时输出单点明细，默认 `False`。 |
| `detector_` | item | 否 | 明细检测点的 0 基序号，默认 0。 |
| `top_n_` | item | 否 | 明细事件上限，默认 20（按严重度、B、时间、ray_id 排序）。 |
| `preview_limit_` | item | 否 | 明细 Polyline 上限，默认 20；0 关闭。 |
| `run_` | item | 否 | `True` 读取；`False` 保留上次轻量输出。 |

### 3.2 输出（17 个 + 自带 `out`）

| 引脚 | 语义 |
|---|---|
| `values` | 按 HOY 分支：每检测点该时刻最大事件亮度 B（cd/m²）。`not_computed` 时为空。 |
| `severity_codes` | 按 HOY 分支：0 acceptable、1 slight、2 strong。 |
| `thetas` | 按 HOY 分支：代表事件（最高 B）的视线夹角 θ（度）。 |
| `event_counts` | 按 HOY 分支：每检测点反射事件数。 |
| `points` | 检测点，顺序同 `values`。 |
| `mesh` | 可选传感器网格。 |
| `hoys` | 请求的 HOY，按输入顺序。 |
| `sun_up` | 该 HOY 几何太阳是否在地平线上。 |
| `statuses` | 每 HOY：`computed` / `night` / `not_computed`（目录未覆盖且太阳在线）。 |
| `detail_times` | 明细事件的 ISO 时间（`detail_=True`）。 |
| `detail_B` | 明细事件亮度（cd/m²）。 |
| `detail_theta` | 明细事件视线夹角（度）。 |
| `detail_severity` | 明细事件严重度名称。 |
| `detail_distances` | 首次可见命中距离（模型单位）。 |
| `detail_faces` | 有序 `mesh:face` 命中序列（**原始面号**，四边形的两个三角形同面）。 |
| `paths` | 有界明细 Polyline（仅去重后的有效路径）。 |
| `report` | HOY 语义与明细摘要。 |

## 4. 使用时的组合约定

1. **最小可用组合**：`_points` + `_eye_directions` + `_year/_latitude/_longitude/_timezone` + `_meshes`/`_materials`；`_run=True`。Annual/HOY 需要 Solver 的 `run_id`。
2. **时间过滤示例（9 月 25–29 日，全天）**：`months_ = [9]`，`days_ = [25,26,27,28,29]`，`hours_` 不接，`time_step_minutes_ = 1` → `5 × 24 × 60 = 7200` 个目录样本。只要中午：`hours_ = [12]` → 300 个。
3. **`_face_materials` 映射形式**：`[0]`（全局）、`[0,1,2]`（每 mesh 一个）、或总面数等长的逐面值；DataTree 时每支对应一个 mesh，支内 1 个或该 mesh 面数个。
4. **run_id 生命周期**：只在当前 Rhino 进程的 `scriptcontext.sticky` 中有效（`Flare.ResultStore.v1`，最多 8 个，按创建时间淘汰）。跨文档可复制 `run_id` 字符串，跨重启无效。
5. **缓存与计时**：组件会话按 `InstanceGuid` 区分，新实例必为冷启动；`target_candidates` 缓存键**不含** `solar_disk_degrees_`，所以改圆盘半径只重做验收。GH 一次 Solution 可能解两遍，第二遍为缓存命中，报告显示第一遍的计时报表。
6. **与旧详细组件的区别**：`Flare Reverse Glare CPU/GPU` 是另一套引脚（`angle_tolerance_`、`tail_length_`、`preview_limit_`、`minutes_` 等，见 `flare/build_ghuser.py` 的 `INPUTS/OUTPUTS`），逐路径明细输出，不属于本三电池工作流，也未随 2026-11-25 的三角形级改动更新。

---

## 5. C# 组件（0.8–1.12；当前版本 1.12.7）

**当前版本（1.12.7）**：`FlareSolver.gha` 内含 **27 个 C# 组件**，另有 3 个材质 Value List `.ghuser`；原生库为 **ABI 4**，规则仍为 `1.11.0-r3`。1.12.0 重做了未发布插件的合规 UI，**删除旧的 `Flare Annual Glare`（3/54）与 `Flare Disability Glare`（8/14）**，改为 **7 个 S 电池 + `Flare Annual Basis` + `Flare S2 Evidence`**（详见 5.31）：`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S3 Window`、`Flare S3 Road`、`Flare S4 Window`、`Flare S4 Road`。1.12.1 修复 Summary S2 最不利事件全局检测点编号、被跳过检测点的 Summary 默认语义、空 `receiver_normals_` 的投影回退物化、GPU `max_angle_error`/统计可用性掩码，并优化 Stage 3/accept 性能；1.12.2 增加 Annual 读取 bundle/缓存（三电池 16→3 次扫描）；1.12.3 按功能分三段组织 Results 子类并更新旧组件名 tooltip；1.12.4 将公开 `FlareReaders` API 与当前 GH 电池输出对齐，原低层接口改名为 `ReadAnnualDetails`/`ReadS4Details`/`ReadGeometryDetails`（旧名保留为 Obsolete 别名），并增加 Rhino 8.20+ 的 `rh8_20` 构建；1.11.2 覆盖修正、1.11.3 strided 公开读取与 1.11.4 face map 性能/GPU 绘制修复均保留；组件引脚、光学、规则阈值、ABI 4 与规则版本在 1.12.4 主交付未变；2026-12-20 后续补充新增 `Flare Minute Standard`、`Flare Minute Plot` 标准模式与 4 个 S 电池的 `target_segments_`（组件数 26→27、相关输入数 +1，见 5.31.7）。1.12.5 将 GPU 混合裁剪设为默认启用（`Flare Solver Settings` 的 `mixed_cull_` 默认 True，不连接 Settings 时 Solver 也默认 True；显式 `FLARE_GPU_CULL_ALGO` 仍优先；设 False 或环境变量 legacy/c2 可回到旧路径），其余 ABI 4、规则 `1.11.0-r3`、27 组件与 7 模板不变。以下早期版本段落用于说明引脚演化；涉及当前使用时，以本节 1.12.7 口径和实际 GHA 为准。1.12.6 的 `disk_integration_` 足迹溢出修复保留；1.12.7 为 Yak 打包元数据与版本同步更新（精简 manifest description、同步产品版本与模板引用），不改变 ABI 4、规则 `1.11.0-r3`、27 个组件或数值结果。

**1.0.1** 的 C# 前端是**同一** `.gha` 里的 **11 个组件**（3 个 Setup + 7 个读取电池 + 1 个工具电池），直接 P/Invoke `flare_ffi.dll`（**ABI 3**，随包安装、从插件目录解析；加载时断言 `flare_ffi_abi() == 3`，混入 ABI 1/2 旧 DLL 会直接报 `flare_ffi.dll ABI mismatch: expected 3 (1.0.0), got N`）。1.0.1 在 1.0.0（全 GPU GGX 粗糙轨道、CIE 146:2002、`_target_ids` 同 ID 合并）之上只做**纯性能优化**：ABI 3 与 11 组件引脚 100% 不变；T3 纯镜面 **102.4→39.4 s**、全拉丝 **137.7→30.1 s**、50/50 混合 **151.5→46.7 s**，T0/T2 与 1.0.0 **0 ULP**。它们不读 `.ghuser`、不依赖 CPython 3.9 与 `.pyd`，与第 1–3 节的 Python 组件**并存**：两边各自持有独立的结果库，`run_id` 不通用（都是 `FLR-<24 hex>` 的**外观**，但内容指纹不同）。原生数值与 Python 路径共享同一 `flare-pipeline` 内核。

0.8.0 只改前端：**原生库与数值路径未动**；引脚精简见下表（Solver 28→13 入、7→4 出，下游取消 `run_`，C 电池免连网格）。0.8.1 加图标（嵌入资源，见 `flare/tests/validation_record_0.8.1.md`）。0.8.2 加 `_occluders`（→14 入）、`Flare Nearest Detector`、全名引脚、详细 tooltip 与运行期进度消息，原生库仍为 0.7.0 / ABI 1。0.8.3 把进度升级为**组件底部进度带**（58 px：轨道 + 蓝/绿填充 + `百分比 / 秒 / 阶段` 两行文字），求解在**后台线程**执行、UI 每 150 ms 泵消息，求解期间**冻结 GH 画布**（`ActiveCanvas.Enabled=false`，`finally` 恢复），支持**前台 Esc 取消**；HOY 组件在全局 HOY 区与单检测点明细区之间画**分隔线**。

**0.8.4 遮挡复核结论**：`_occluders` 功能正确。0.8.3 记录的「遮挡失效」是测试坐标错误（挡板放在了
`(61.31, 29.15, 0)` 附近，而网格 0 号检测点实际是 `(-81.61, -50.11, 1.30)`）。用正确检测点复测：
检测器前 0.31 m / 前向 21 m 全挡板 → 0 事件，横向部分挡板 → 17（0<N<40），远处挡板不影响。
0.8.4 另加原生过滤：`constant|0` 三角形只参与遮挡、不进入平面分组，`Plane groups` 在增删遮挡时保持稳定。
详见 `flare/tests/validation_record_0.8.4.md`。

**引脚全名**：所有电池的输入/输出 `NickName` 均已等于 `Name`（`FlarePins.UseFullNames`），GH 关闭 "Draw full names" 时也显示 `_run_id`、`max_continuous_minutes` 等全名。

0.8.2 起 Solver 在求解期间于组件消息区显示 `preparing...` → `solving | chunk N | X.X s`（每 350 ms 刷新）→ `N events | X.XX s`；会话缓存命中时显示 `N events | cached`。

结果生命周期：当前 Rhino 进程内最多保留 **8 条**、默认总字节预算 **4096 MB**（`FLARE_MAX_STORE_MB`），超出按最近最少使用淘汰并释放原生事件库/候选/目录。1.8.0 起预算在每次写入时动态读取；`FlareResultStore.Release(runId)` / `ReleaseAll()` 可在所有读取结束后主动释放。`run_id` 不能跨进程、跨重启或跨 C#/旧 Python 前端使用。C 电池使用的网格来自结果里保存的 `SourceMeshes`/`SourceFaces`。

### 5.1 Flare Location（Flare / Setup，4 入 / 1 出）

`_year`、`_latitude`、`_longitude`、`_timezone`（均 item、**必选**）→ `location`（`FlareLocationGoo`，接 Solver 的 `_location`）。组件下方显示 `2026 | 32.00,113.00 UTC+8`。

### 5.2 Flare Analysis Period（Flare / Setup，4 入 / 1 出，可选）

`months_`（1–12）、`days_`（日号，不是区间）、`hours_`（0–23）均为 list；空列表 = 全年全天。`preset_`（1.7.1，默认 0）：
- `0`：自定义，沿用 `months_ × days_` 过滤；
- `1`：**CN 2001 二十四节气典型日**，锁定 24 个精确 `(month, day)` 对（1/5, 1/20, 2/4, …, 12/22），忽略 `months_`/`days_`，`hours_` 仍可叠加以筛选局部时段。

选中 `preset_=1` 且未显式设置非零 `min_altitude_` 时，Solver 自动采用国标 `10°`；`_location._year` 不是 2001 时报告温和提醒（不强制改年份）。预设与有效 `min_altitude_` 都进入 C# 内容指纹。输出 `period` 接 Solver 的 `period_`。

### 5.3 Flare Solver Settings（Flare / Setup，13 入 / 1 出，可选）

`max_bounces_`(3)、`samples_`(64)、`min_throughput_`(0.001)、`solar_disk_degrees_`(0.266)、`min_altitude_`(0)、`time_step_minutes_`(1)、`vram_budget_mb_`(0 = 按显存自动)、`summary_only_`(False；1.8.0 在 D > 5,000 且目录样本上限估计 > 10,000 时自动切换，`FLARE_FORCE_FULL_EVENTS=1` 可强制保留完整事件库)、`face_map_budget_mb_`(0 = 按内存自动)、`disk_integration_`(False，1.7.0)、`curved_fine_facet_`(**True**，1.9.0；1.11.1 起可与 Summary 同时运行，Summary+fine 只给聚合证据)、`adaptive_rounds_`(0，1.11.0；0–4)、`mixed_cull_`(**True**，1.12.4 补充六；1.12.5 起默认开启，不接 Settings 也默认 True；GPU 混合裁剪，显式环境变量仍覆盖，设 False 或 `FLARE_GPU_CULL_ALGO=legacy|c2` 可回到旧路径)。输出 `settings` 接 Solver 的 `settings_`；不接则用括号内默认值。

**`vram_budget_mb_`（1.8.0）**：自动档为 <6 GB → 512 MB、6–<10 GB → 1024 MB、≥10 GB → 4096 MB；手动值夹紧 `[256, min(4096, 60% 设备显存)]`。候选流式与 O(D) summary 是不同层级，不能把报告中的 Candidate streaming 当作已启用 Summary-only。

**`face_map_budget_mb_`（1.6.2）**：逐面严重度图的内存预算，1 MB = 1 M 格（每格 1 字节）。自动档按物理内存：< 16 GiB → 1,024 MB；16–32 GiB → 4,096 MB；≥ 32 GiB → 8,192 MB；手动值夹紧 [256, 8192] MB。`D × faces` 超出预算时自动降级为**逐面聚合图**（每个面取全检测点最坏值，只占 `faces` 字节），C 电池的 `detector_ = -1` 视图在任何规模都可用；按检测点查询会给出明确提示。环境变量 `FLARE_FACE_MAP_LIMIT`（格数）优先级最高。

**`disk_integration_`（1.7.0，默认 False）**：圆盘太阳积分。关闭时每次采样镜面路径只给**命中三角形所在的那一个原始面**上色（点是离散的，面与面之间会留洞；B 电池只显示一个小面板）。开启后：
- **C 面图**：每个事件把太阳圆盘在反射平面上的真实像（半轴 `d·tan(0.266°)` 与 `d·tan(0.266°)/|cos i|` 的椭圆）覆盖到的**所有原始面**都涂上该事件的等级，空洞随之消失；
- **B 电池**：每个反射路径按同一椭圆在显示网格上生成一个**参数化细分的圆形/椭圆圆盘片**（24 扇区 × 4 环，每路径 97 顶点；内部均匀色、18% 边缘抗锯齿渐隐；1.12.4 起替代旧的每三角形 3×3 逐顶点场，圆盘形状不再依赖源网格密度）。
代价：求解时面图标记变多（Template01 约 +5%，10.0 → 10.5 s），B 的路径查询约 20 ms。该开关进入 C# 内容指纹（改开关 → 新 `run_id`，不会误用旧结果）。它服务于 B/C 面图与可视化，不改变 Annual/HOY/Disability 的统计口径。

**`curved_fine_facet_`（1.9.0，默认 True）**：对符合条件的**未归并单三角组**启用 Auto 细面片，截止比为 **1.0 Ω_sun**，以 `2β` 宽进并计算 `min(1, c·Ω/Ω_sun)`；False 恢复 1.8.0 legacy 行为。平面共面归并路径不变，不追加 `q_occ` 射线，也不承诺任意面元大小均严格守恒。**1.11.1 起 `summary_only_=True` 与 `curved_fine_facet_=True` 直接以 Summary+fine 运行**：原生 O(D) 聚合保留 fine 的 fill/coverage，组件给出“aggregate-only”Warning 但不转 Full；逐事件路径、完整段表、group-minute 导出、共享 target 证据、自定义 Disability 组合和 `time_stride>1` 仍不可用，需改用 Full。`retain_candidates_=1` 仍转 Full。改变此输入会完整重解。

### 5.4 Flare Reverse Glare Solver（Flare / Run，**16 入 / 4 出**）

| # | 输入 | 访问 | 默认 |
|---|---|---|---|
| 1 | `_meshes` | list | — |
| 2 | `_occluders` | list | 空（无遮挡） |
| 3 | `_materials` | list | `fresnel_single\|1.52` |
| 4 | `_face_materials` | tree | 全 0 |
| 5 | `_points` | list | —（**必选**） |
| 6 | `_eye_directions` | list | —（**必选**） |
| 7 | `_directions` | list | `+Z` |
| 8 | `_target_ids` | list | `detector_<i>` |
| 9 | `_target_types` | list | `window` |
| 10 | `_location` | item | —（**必选**，来自 5.1） |
| 11 | `period_` | item | 全年（来自 5.2，可选） |
| 12 | `max_distance_` | item | 0（不限） |
| 13 | `settings_` | item | 标准默认（来自 5.3，可选） |
| 14 | `enable_ggx_` | item | `false`（**1.0.0**） |
| 15 | `_run` | item | `false` |
| 16 | `receiver_normals_` | list | 空 = 求解入口物化为逐点 `_directions`/轴回退（1.12.1）；S4 投影 Full/Summary 均可用，不改原方向贡献和 |

输出（4）：`run_id`、`detector_count`、`event_count`、`report`（含事件/粗射线/唯一路径、**终止状态计数**、平面组/序列/候选、面数、遮挡网格数、太阳圆盘、分阶段耗时；1.0.0 在启用粗糙轨道时另加 `Rough track: N faces; M moment rows; vis/shadow/reduce` 一行）。

**1.7.1 CN 2001 预设**：当 `period_.preset_ = 1` 时，报告增加 `CN 2001 24-Solar-Term preset: 24 typical days; effective min altitude 10 deg (auto national 10 deg).`；若 `_location._year ≠ 2001` 或显式 `min_altitude_` 在 `(0,10)` 之间，另给 Warning 行（不篡改输入）。

**`enable_ggx_`（1.0.0）**：`false`（默认）只跑 0.9.0 理想镜面管线，零额外开销；此时 `_materials` 里**不允许**出现 `ggx`/`ggx_aniso`，否则 Solver 直接报 `Material '<tag>' uses rough GGX model which requires enable_ggx_ = True on Solver.`，绝不静默降级。`true` 时镜面面仍走 1–3 次反射追踪，粗糙面（喷砂/拉丝）走全 GPU 的 1 次静态可见性 + 19 点太阳盘核 BRDF，结果只以每 `(检测点, 时刻)` 的四阶矩 + 反射辐照度归约回传（约 24 B/活跃行），并**只**叠加进 `Flare S4 Window` / `Flare S4 Road`。粗糙面在镜面 BVH 中按 reflectance-0 遮挡体提交，因此镜面路径不会穿板；`Flare Annual Basis`、S1–S3 与 `HOY` 仍只统计镜面轨道，并在报告首部给出方案 A 提示（见 5.11）。

**`_materials` / `_face_materials`**：见 5.11 与 `docs/component_io_and_connections.md`；材料列表下标即 `_face_materials` 的取值，`tag|model|value` 的 tag 只是标签但仍进指纹。

**`_occluders`（0.8.2）**：Mesh / Brep / Surface / Extrusion 列表。遮挡三角形以 reflectance 0 的专用材质并入场景，路径碰到即被判阻挡——检测器→镜面、镜面→太阳两段都生效，且遮挡体自身永不产生眩光事件。要求 `min_throughput_ > 0`（默认 0.001）。Brep 用 Rhino 默认网格参数三角化，精确几何请传 Mesh。遮挡会进入场景指纹（改遮挡 → 新 `run_id`），并计入 `report` 的 `Source faces` / `occluder meshes`。
**注意（0.8.4）**：遮挡三角形（`constant|0`）只保留在 BVH 中参与遮挡，不进入平面分组；因此增删遮挡不会改变 `Plane groups`，也不会产生遮挡体自身的目标射线。几何正确时检测器段与太阳段都会被截断。

**`_materials` / `_face_materials`**：见 `docs/component_io_and_connections.md`；材料列表下标即 `_face_materials` 的取值，`tag|model|value` 的 tag 只是标签但仍进指纹。

**删除的引脚**：`_sensor_mesh`、`samples_`、`seed_`、`max_targets_`、`batch_rays_`、`backend_`、`_year`/`_latitude`/`_longitude`/`_timezone`、`months_`/`days_`/`hours_`、`time_step_minutes_`、`max_bounces_`、`min_throughput_`、`solar_disk_degrees_`、`min_altitude_`（以及 0.7.2 删掉的 `engine_`）；输出 `ray_count`/`match_count`/`status_counts` 移入 `report`。
**环境变量保留**：`FLARE_NATIVE_BATCH_RAYS`、`FLARE_MAX_TARGETS`、`FLARE_RETAIN_CANDIDATES`、`FLARE_CHUNK_DETECTORS`；`seed_` 固定 0。

### 5.5 Flare Annual Glare（1.12.0 起已删除；历史说明）

> **1.12.0 起该组件已删除**（插件未发布，不保留旧组件兼容）。当前请使用 5.31 的 `Flare Annual Basis`、`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S3 Window`、`Flare S3 Road` 与 `Flare S2 Evidence`。以下为历史口径记录。

`_run_id`、`include_segments_`(false)、`standard_`(0) → `values`、`slight_minutes`、`strong_minutes`、`max_B`、`rule_qualified_minutes`、`points`、`target_ids`、`target_types`、`over30_counts`、`max_continuous_minutes`、`driver_prohibited`、`segment_targets`/`segment_types`/`segment_starts`/`segment_ends`/`segment_minutes`、`report`、`max_daily_minutes`、`annual_hours`、`segment_start_true_solar`、`segment_end_true_solar`，以及尾部六个 S2 输出 `s2_time_fail`、`s2_luminance_fail`、`s2_pass`、`s2_time_max_cont_min`、`s2_peak_B_applicable`、`s2_peak_B_violation`。

**`standard_`（1.7.1）**：

| 值 | 规则集 | window 事件集 | driver |
|---|---|---|---|
| `0` | Legacy / Compat | 1.7.0 原口径（severity + 仰角 0–45°），**0 ULP** | `\|v\| ≤ 20°`、`\|h\| ≤ 30°`、≤100 m |
| `1` | CN_National（GB 55016—2021 / GB/T 18091—2015） | **纯几何**：反射光仰角 0–45°，连续 ≤30 min（不含上海亮度门） | 垂直角 **0…20°**（不再接受负俯角）、水平 ±30°；1.10.0 起无首跳距离上限，连续 100 m 由逐点结果人工判读 |
| `2` | CN_Shanghai_2024（沪环评〔2024〕98 号） | 时间违规 OR 亮度违规；按检测点→首命中面的仰角 φ：0≤φ<15° 时 B≥2000 违规；15≤φ≤30° 时 B≥4000 违规；φ>30° 仅时长判定 | 同 CN |
| `3` | DE_LAI（BImSchG / LAI） | 固定受体候选不受 CN 0–45° 仰角门限制，**减去**与直射太阳夹角 ≤10° 的事件；输出单日累计与全年小时 | 不在本项范围（输出 0） |

`max_daily_minutes`/`annual_hours` 是**目标级**（仅 window；driver 目标显式 0），分别对表 LAI `30 min/日` 与 `30 h/年`。`segment_*_true_solar` 用 `AT = CST + e − (120° − λ)/15°` 折算（`HH:mm:ss`）；ISO 列仍为 CST，两列不混用。1.8.0 起 `summary_only_` 结果同样保留 `standard_ = 0…3` 的汇总与两个时长列（按 detector chunk 流式聚合），不再降级为 legacy；但 summary 要求一检测点一目标、仅 `stride=1`，且不返回连续段。

**0.9.0 同 ID 合并**：`_target_ids` 相同的多个检测点现在**合并成一个敏感目标**——它们的规则命中分钟区间先并集，再判 `over30_counts` / `max_continuous_minutes` / `driver_prohibited` 与段表；`target_ids`（按 ordinal 排序的唯一值）、`target_types`、`over30_counts`、`max_continuous_minutes`、`driver_prohibited`、`max_daily_minutes`、`annual_hours` 与段表的长度都是**目标数**，而 `values`/`slight_minutes`/`strong_minutes`/`max_B`/`rule_qualified_minutes`/`points` 仍是**每检测点一行**。同一 ID 下混用 window 与 driver 会报错 `Target ID '<id>' has conflicting target_types (window vs driver)`。ID 全不重复时（默认 `detector_<i>`）且 `standard_=0` 时结果与 1.7.0 逐位一致。**summary_only_ 不支持多检测点共享 ID**，需要合并目标时必须关闭 summary 重解。

### 5.6 Flare HOY Glare（Flare / Results，**5 入 / 15 出**）

`_run_id`、`_hoys`(list)、`detail_`(false)、`detector_`(0，仅明细时读取)、`top_n_`(20，**同时限制明细行数与 `paths` 折线数**) → `values`、`severity_codes`、`thetas`、`event_counts`、`points`、`hoys`、`statuses`、`detail_times`、`detail_B`、`detail_theta`、`detail_severity`、`detail_distances`、`detail_faces`、`paths`、`report`。
（删除了 `preview_limit_`、`run_` 输入与 `sun_up`、`mesh` 输出；`sun_up` 可由 `statuses` 推导：computed→真、night→假、not_computed→真。`paths` 首点是检测点。）

### 5.7 Flare Minute Series（A 电池，**3 入 / 8 出**）

`_run_id`、`detector_`(0)、`dense_`(false) → `times`、`indices`、`hoys`、`values`、`thetas`、`severities`、`event_counts`、`report`。
（删除了 `run_` 输入与 `rows` 输出；`indices` 是 B 的 `time_index_`。）

### 5.8 Flare Face Luminance Map（B 电池，**8 入 / 4 出**，1.6.1 改名，1.7.0 加 `show_rays_`）

`_run_id`、`detector_`(0)、`time_index_`(0)、`colormap_`(0：Inferno/Viridis/Cividis/Turbo)、`use_log_`(true)、`min_value_`、`max_value_`、`show_rays_`(false，1.7.0) → `face_luminances`（dense，逐原始面峰值 B）、`contributing_faces`、`report`、`mesh`（伪色副本，可烘焙）。
**显示**：用结果里的 `SourceMeshes` 生成伪色副本，颜色取共享 256 级色带（与 Flare Heatmap 同一套 `FlareScalarColormap`），默认 log10 归一化；`max_value_ > 0` 时改用固定区间；无镜面路径的面为中性灰。
**口径**：这是“该检测点在该时刻看到的镜面反射亮度”——某一时刻只有镜面反射方向落在太阳圆盘（0.266°）内的面非零，因此视觉上必然稀疏；这不是着色遗漏，也不是材质选择造成的（默认 `fresnel_single|1.52` 或 `constant` 都只改变反射量，不改变角度选择性）。
**1.0.0 粗糙面**：`enable_ggx_=True` 时同一次读取还会叠加粗糙面的单时刻亮度（三判据 + CPU 19 点核），因此喷砂/拉丝墙会出现**整面连续渐变**：`face_luminances` 仍是逐原始面 dense 数组，`contributing_faces` 是带路径的原始面数；report 的 `query` 是本次读取耗时（900 面约 4–7 ms）。`enable_ggx_=False` 时行为与 0.9.0 完全一致。
（0.8.6 曾加过“受照辐照度”着色与第 4 输出 `face_irradiance`，按用户要求已在 **0.8.7 回退**。）

**1.7.0 `disk_integration_`（在 Settings 上）开启时**：B 改用 `flare_face_paths` 返回的完整反射路径，把每条路径的太阳圆盘像（椭圆半轴 `d·tan(0.266°)`、`d·tan(0.266°)/|cos i|`）画成显示网格上的**参数化圆盘片（24 扇区 × 4 环，每路径 97 顶点）**；场景本体保持中性灰，圆盘片内部均匀色、18% 边缘渐隐，并沿检测点方向微抬升避免 z-fighting。1.12.4 起替代旧的每原始三角形 3×3 逐顶点场：旧实现在 1.0 m 粗面板上只能产生模糊块状光斑，需极高密度求解网格才能变圆；新实现直接给出圆形/椭圆太阳像（真实直径约 `d×0.0093 m`，596 m 处约 9.7 m），无需为“变圆”继续细分镜面网格。`face_luminances` 仍为逐面 dense 数组。report 增加 `Disk integration: on; N reflected path(s), M vertices in tessellated solar-disc patches ...`。
**1.7.0 `show_rays_`**：true 时在视口画出该检测点/时刻的反射路径：检测点 → 各反射点（橙/琥珀）→ 该时刻太阳中心（浅黄），在 `z = 0` 地平线处截断；report 增加 `Rays: N segment(s)`。路径同样来自 `flare_face_paths`（主机端 f64 重建），多反射路径会完整折线显示。
**1.12.4 预览裁剪修复**：B 电池没有几何输入且隐藏了 `mesh` 输出，旧 `GH_Component.ClippingBox` 默认只汇总可预览输入参数 → 返回空盒；上游 P1 网格预览关闭时，视口远裁剪面会把伪色场景裁掉，开启组件 Preview 也看不到；上游网格预览打开时才可见。现在重写 `ClippingBox`，并入伪色 mesh（以及射线）的包围盒；`Flare Annual Face Glare Map` 与 `Flare Heatmap` 同样修复。结果面图（反射体着色、遮挡体中性灰）的可见性**只由组件自己的 Preview 开关控制**，不依赖上游几何预览；模板默认隐藏输入几何预览。1.12.4 起右键 `FlareFaceLumMap` → Preview 的说明已写入组件 tooltip；04 模板旁另设 Preview 说明面板。

### 5.9 Flare Annual Face Glare Map（C 电池，**4 入 / 4 出**，1.6.1 由 Flare Face Glare 改名；1.12.4 显示名/昵称改为 Flare Annual Face Glare Map / FlareAnnualFaceGlareMap）

`_run_id`、`detector_`(-1 = 全部取最坏)、`mode_`(1：0 全部 / 1 slight+strong / 2 仅 strong)、`colormap_`(0：Inferno/Viridis/Cividis/Turbo) → `face_severities`（dense 0/1/2/3）、`contributing_faces`、`report`、`mesh`（伪色副本，可烘焙）；`t = code / 3` 取色，灰 = 无路径。
**1.6.1 面图容量**：逐面图改为 Stage 3 各分片**共享一张** `D × faces` 的原子表（旧实现每线程各一份），上限 16M → **128M 格**（`FLARE_FACE_MAP_LIMIT` 可覆盖），Template01（9,316 × 9,030 = 84M 格）与 50k × 900（45M 格）的 C 电池现已可用；rough 侧 4 B/格单独限制在 32M 格。
**网格来自结果**（`SourceMeshes`），无需连线；（删除了 `_meshes`、`run_` 输入与 `face_count` 输出。）
**1.7.0 圆盘积分**：Settings 的 `disk_integration_ = True` 时，求解阶段每个事件把太阳圆盘像覆盖到的所有原始面都涂上该等级（同一份面图，`D × faces` 单元格与内存不变；Template01 求解约 10.0 → 10.5 s）。报告增加 `Disk integration: on (...) / off (...)` 一行。实测 detector 1951：贡献面 1,016 → **1,170**，显示网格“洞”三角形 94 → **21**（剩余为区域边界凹口），CPU skygrid 与 GPU 融合给出的面图**逐项相同**（2,116 / 21 / 1,170）。1.12.4 起组件 tooltip 明确提示 **右键 → Preview** 可切换本电池的视口伪色显示；04 模板将 `Flare Nearest Detector.detector_` 接入本电池 `detector_` 并加了 Preview 说明面板（默认关闭 Preview）。
**1.0.0 粗糙面**：Pass C 的粗糙面分级按**原始面 id** 写入同一张 dense 面图，与镜面事件取最坏等级；`mode_` 语义不变。喷砂/拉丝墙的粗糙面高光带与镜面事件共用 `colormap_` 所选色带（`t = code / 3`，灰 = 无路径），`contributing_faces` 为有等级的面数。

### 5.10 Flare Nearest Detector（Flare / Results，**2 入 / 4 出**）

`_run_id`、`_point` → `detector_`（最近检测点的 0 基下标）、`distance`、`point`（该检测点坐标）、`report`。用它在 `_points` 顺序不直观时给 `detector_` 类输入（HOY 明细、A/B/C 电池）取值；`result.Points` 的顺序就是 Solver `_points` 的输入顺序。未知 `run_id` 或空点时输出 `detector_ = -1` 并报错。

### 5.11 1.0.0 粗糙材质（GGX）语法、双模式与方案 A

**材质定义**（`_materials` 的每一项，`|` 分隔；可带 `tag|` 前缀）：

| 写法 | 模型 | 参数与范围 |
|---|---|---|
| `constant\|r`、`fresnel_single\|n`、`fresnel_plate\|n` | 0/1/2 | 0.9.0 镜面：`r` 为反射率 0–1，`n` 为折射率 |
| `fresnel_schlick\|F0` | 5 | **1.7.2** 镀膜玻璃：`F0` 为法向反射率 0–1，`R = F0 + (1-F0)(1-cos)^5`（75° 时 0.12→~31.7%） |
| `ggx\|F0\|alpha[|rho_d]` | 3 | 各向同性（喷砂）：`F0` 0–1，`alpha` 0.005–1，`rho_d` 0–1 |
| `ggx_aniso\|F0\|ax\|ay\|angle_deg[|rho_d]` | 4 | 各向异性（拉丝）：`ax`/`ay` 0.005–1，`angle_deg` 为拉丝方向，`rho_d` 0–1 |

另要求 `F0 + rho_d ≤ 1`；越界/参数个数不对会在 Solver 输入解析阶段直接报错。粗糙材质在镜面 BVH 中按 **reflectance-0 遮挡体**提交：不透光、不产生镜面事件，只参与粗糙轨道。

**双模式**：`enable_ggx_=False`（默认）只跑镜面管线；此时任何 `ggx`/`ggx_aniso` 材质都会让 Solver 报 `Material '<tag>' uses rough GGX model which requires enable_ggx_ = True on Solver.`，不会静默按镜面处理。`True` 时两条轨道并行（见 5.4）。

**方案 A**：`Annual`/`HOY` 只统计玻璃/镜面轨道，报告首行给出
`Note: N rough GGX face(s) excluded from domestic B=rhoE/pi metrics; use Flare S4 Window / Flare S4 Road for rough-surface evaluation.`
`N` 是**原始面数**（900 面墙全粗糙 = 900；50/50 混合 = 450），不是三角形数。

**B 电池（粗糙）**：单时刻、单检测点，对每个原始面取两三角形的峰值；可见性 + 太阳阴影走一次合并的 GPU 零弹跳射线批，随后用 CPU 19 点 `vogel_mean_brdf`（与 `ggx.rs` 同源）。每个 detector 的可见性在结果内缓存，后续时刻只重追太阳阴影；900 面拉丝/喷砂实测中位查询 **4.4–4.6 ms**（report 的 `query` 字段），0/300 次超过 10 ms。
**C 电池（粗糙）**：Pass C 的 `atomicMax` 面图按**原始面 id** 着色（900 面墙 900 格），与镜面事件取最坏等级后合并。
**Disability（双轨）**：镜面事件 + 粗糙面四阶矩相加；报告 `Mode: Specular + GPU GGX (N rough faces)`。年龄/色素/阈值/`Lb`/豁免仍是读取期参数，拖动不重追。
**内存边界（1.0.1）**：粗糙矩为 **24 B/活跃 `(detector, instant)` 行**；1.0.1 把稀疏条件改为纯
`lv >= min_lv`（默认 15），T3 全拉丝 **1.543 亿行**、50/50 混合 **1.250 亿行**，峰值
**5.88 / 6.19 GiB**；`peak_irradiance` 由独立的 11 KB per-detector 原子最大值精确保留。
T3 纯镜面在 cached staging 下 **39.4 s / 5.59 GiB**。详见 `flare/tests/validation_record_1.0.1.md`。

### 5.12 Flare Disability Glare（1.12.0 起已删除；历史说明）

> **1.12.0 起该组件已删除**，改为 `Flare S4 Window` 与 `Flare S4 Road`（见 5.31；S4 不输出 pass/status，输出类型与参数沿用本节，仅增加 window/driver 域过滤与各自默认参数）。以下为历史口径记录。

GUID `9f4d2b35-7a0e-4c6b-8e81-3d4f5a6b7c83`。输入：`_run_id`、`age_`(60)、`lv_threshold_`(500)、`adaptation_mode_`(0 = 城市白昼 1000 / 1 = 道路 5 / 2 = 黄昏 10 cd/m²)、`adaptation_Lb_`(0 = 用预设，>0 覆盖)、`exempt_direct_sun_`(false)、`pigmentation_`(0.5)、`model_`(0，1.7.1)。
输出：`max_Lv`（cd/m²）、`max_TI`（%）、`peak_irradiance`（W/m²）、`exceeded_minutes`、`exceeded_pct`（% 日照目录分钟）、`points`、`exempted_minutes`、`report`、`max_daily_exceeded_minutes`（net 日最大）、`raw_exceeded_minutes`、`max_daily_raw_exceeded_minutes`、`max_daily_exempted_minutes`、`peak_projected_irradiance`、`projection_status`。

**`model_`（1.7.1）**：`0` = CIE 146:2002 通用公式（`age_`/`pigmentation_` 参与）；`1` = Holladay (1927) / Hassall (1991)（Sydney DCP 基线）`Lv = 10·E_glare/θ²`，θ 夹紧到 `[1.5°, 60°]`，忽略年龄与色素并在报告注明。`max_daily_exceeded_minutes` 与 `model_` 无关地按日历日统计同一阈值下的最大累计分钟，可直接对表国标 30 min 连续与 LAI 30 min/日。1.8.0 起 `summary_only_` 保存七组固定预设（见 5.21）；参数落在预设内时直接命中，自定义参数会得到列出预设的明确错误。
**口径**：`Lv` 按所选模型；同一 `(检测点, 时刻)` 的多条反射路径**按各自 θ 分别算 `Lv,s` 后相加**（不平均角）。`TI` 用 CIE 31 / EN 13201 分段式（`Lb ≤ 5`：`65·Lv/Lb^0.8`；否则 `95·Lv/Lb^1.05`）。辐照度为反射群直接相加。年龄/色素/阈值/`Lb` 与豁免开关全是**读取期参数**：拖动即刷新，绝不重追。开启豁免时按需提交结果里的 `PackedScene`（`using` 内即时释放）并以**一次批量零弹跳 GPU 追踪**判定直射太阳是否被挡；Holladay 模式下太阳与反射的比较也用同一简化式。
**Message**：`32/2832 > 500 cd/m2 | 0.42 s`。

### 5.13 组件组合约定

```text
Flare / Setup:  Flare Location ─┐
                Flare Analysis Period ─┤（可选）
                Flare Solver Settings ──┤（可选）
                Flare Surface Sampler ──┤（可选：测点 / 法向 / 面网格）
                                        ▼
Flare / Run:    Flare Reverse Glare Solver（16 入 / 4 出）
                                        │ run_id
        ┌───────────────┬───────────────┼───────────────┬──────────────┐
        ▼               ▼               ▼               ▼              ▼
Flare / Results: Annual Basis(1/9) + S1–S4 batteries (1.12.4 补充：S1 Window 3/13, S1/S2 Road 3/12,
                 S2 Window 3/16, S2 Evidence 1/22, S3 Window 3/13, S3 Road 1/9,
                 S4 Window/Road 8/14) —— 合规判定
                 HOY(5/15) / Minute Series(3/8) / Minute Standard(10/7) / Nearest Detector(2/4) —— 时间/测点查询（Minute Plot 9/6）
                 Face Luminance(8/4) / Face Glare(4/4) / Heatmap(6/2) —— 表面图
                 Flare Solar Time Index（run_id + 年月日时分 → time_index）

Flare / Analyze:   Flare Reflected Sky Probe（独立单点实时；不接 run_id / 原生库）
                                   │ visset
                   Flare Sky Disc Viewer（屏幕锁定位图 HUD + 64×16 色矩阵）
                   Flare Sky Dome Viewer（三维天球 + 参考线；可烘焙 dome_mesh）
```

1. **`run_` 只在 Solver 上**：下游 5 个电池接上 `run_id` 即读（缓存按输入键，未变化时命中）。
2. **度数口径**：`times`/`severity`/`faces` 精确；`B`/`theta`/`distances` 为 f32（跨实现比较用 1e-5 相对、distance 用 1e-6 相对/1e-9 绝对）；`paths` 点为 f64。
3. **C# 与 Python 结果库互不相通**：同一 `run_id` 字符串不能跨前端使用。
4. **部署**：`.gha` 以 net8.0-windows 构建（需要 WinForms 供右键菜单），Rhino 8.37（.NET 10.0.2）直接加载；官方发布形式是 Yak 包，`flare_ffi.dll` 由 `FlareNativeLoader` 按 `FLARE_FFI_DLL` → 插件目录（`IGH_ObjectProxy.Location`）→ 程序集目录 → 宿主目录 → `D:\Flare\dist` 解析，Solver 的 `report` 第 2 行打印实际路径。**升级 0.8.x 必须删除画布上的旧 0.7.x 组件并重新放置**（引脚数变化）。

### 5.14 Flare Reflected Sky Probe（第 12 组件，Flare / Analyze，**9 入 / 4 出**）

GUID `c9e1a3b5-7d2f-4f60-9a48-1e3b5c7d9f02`。**完全不依赖 Solver / run_id / 原生库**：纯 C# 几何管线，单采样点、10–50 ms 级，改任何输入立即重算。

**输入**：`_meshes`、`_point`（单采样点；一个点一次分析）、`_location`（接 `Flare Location` 输出，或文本 `"lat,lon,tz"`，可前置年份成 `"2026,39.9,116.4,8"`）、`_occluders`、`projection_`（0 = 等距极坐标，默认；1 = 球极；仅作为 viewer 的默认投影随 `visset` 下传，分析几何不做投影）、`check_sky_occ_`（true）、`subdiv_deg_`（3.0，夹紧 1–10，越界给 Warning）、`color_scheme_`（0 = A / 1 = B / 2 = C，自动夹紧 0–2，默认 0）。1.3.0 移除了 `disc_plane_` / `disc_radius_`，1.4.0 新增 `color_scheme_`（7 入 → 8 入）。
**输出（4）**：`facade_mesh`（与 viewer 同顶点色的细分幕墙；带外/地平线以下为中性灰，遮挡剔除）、`has_glare_risk`（有无带内片元）、`report`（模式、点、地点、细分前后三角数、带内/带外/地平线下面片数、风险面数、时刻与赤纬范围、耗时、接 viewer 提示），以及 **`visset`**（结果引用：采样点、地点、片元、风险面；供两个可视化电池消费）。1.3.0 移除了不再参与计算的 `disc_plane_` / `disc_radius_`（原 9 入 → 7 入）。
**已移除的输出**：`disc_mesh`、`sun_curves`、`risk_faces`——分析电池现在只承担 `facade_mesh` 着色与结果计算；圆盘/曲线/图例由 viewer 从 `visset` 派生，风险面数仍在 `report` 与 `visset` 内。
**预览**：分析电池只保留 `facade_mesh` 的 unlit 顶点色；模型空间圆盘、文字与图例不再由分析电池绘制（它们改由 `Flare Sky Disc Viewer` / `Flare Sky Dome Viewer` 消费 `visset` 绘制）。`report` 末行会提示接线。

**几何口径**：四边形按**短对角线**拆（与 `ScenePacker` 一致）；单层开放幕墙法线翻向采样点，`|N·d|<1e-5` 掠射跳过；自适应 4 分（张角 > `subdiv_deg_`、深度 ≤5）；两段遮挡（`P→质心` 与 `质心→反射方向`）；地平线按 `rz ≥ −sin(0.266°)`；太阳带按等效赤纬 `sinδ = sinφ·rz + cosφ·ry` 精确切 `±23.705°`。分析结果只保存单位方向与颜色；投影 `ρ = 1−α/(π/2)`（等距）或 `ρ = tan((π/2−α)/2)`（球极）由 viewer 端使用。

**颜色（1.4.0 起三套可选方案）**：所有方案共用归一化坐标 `u = (clock−5)/14`（0 = 05:00，1 = 19:00）、`v = (decl+23.439)/46.878`（0 = 冬至，1 = 夏至），统一走 `SolarSkyColor.EvalColor(scheme, clock, decl)`。
- **A（0，默认）**：Oklab 3×3 锚点分片双线性（冬 `#0D47A1`→`#6A1B9A`，春秋 `#009688`→`#AD1457`，夏 `#FFEE58`→`#D50000`），综合冬夏与早晚辨识度最高；
- **B（1）**：Oklch 冷暖色相 × 明度斜切（冬蓝 255° → 春秋绿 145° → 夏橙红 35°，晨亮 L=0.86 → 晚深 L=0.38，C=0.16）；
- **C（2）**：Oklab 对立色正交平面（`a*` 绿→红编码时刻，`b*` 蓝→黄编码季节，中心高斯明度隆起，春秋分正午为 `#C6C4BD`）。
三者共用 16 次 **笛卡尔 a/b 缩放**色域裁剪（保持 L 与色相、只降彩度）。带外反射与无风险幕墙 `#B4B9C0`、底盘 `#E2E5E8`、参考线 `#2B2F36`。幕墙、HUD 圆盘、HUD 图例与天球**共用同一组顶点色**（实测 HUD 1,495 色 = 幕墙 1,495 色）；30 组（A/B/C × 10 点）RGB 已写入 `FlareSkyDiscTests`，容差 ±1。

**实现偏差（附实测理由）**：① 遮挡改用自己的双面三角形 BVH（`SolarSkyOcclusion.cs`），不用 `Intersection.MeshRay`——实测平面四边形网格在共享边命中与零厚度包围盒相交上不可靠（100 条视线只判 48 条，薄挡板会被整块漏掉），BVH 语义仍是“距离窗口内任意命中”；② 反射全朝地下的叶片只在 `facade_mesh` 保留为中性灰，不进入圆盘/天球。

**实测（本机 24 核，Rhino 8.37 fresh 进程）**：T3 规模 900 面 / 1,800 三角、单点、3° 细分，`report` 的 `Elapsed` **29–49 ms**（低于 SD-06 的 100 ms）；20×20 m 墙 100 面（200 三角）首解 58 ms。SD-01 的 4 组球面 + **30 组 RGB（A/B/C × 10 点）**全过（`csharp/FlareSkyDiscTests`，`dotnet run -c Release`）；Rhino 内 **50 项**数据级检查全绿（1.4.0）；SD-04 北京场景 82 个风险面，Solver 81 个面**全部落在其中**（20,894 分钟 / 75,415 事件），悉尼同几何 0 事件且 `has_glare_risk = False`。

### 5.15 Flare Sky Disc Viewer（第 13 组件，Flare / Analyze，**14 入 / 1 出**）

GUID `a7f3c2e1-5b9d-4e60-8c14-2d6f8a3b7c95`。消费分析电池的 `visset`，在视口里贴一张**屏幕锁定**（不随模型旋转/缩放）的 HUD：圆盘 + 64×16 色彩矩阵 + 参考线 + 两行标题 + 全部文字；所有显示参数都在本组件上。

**输入**：`_visset`；`disc_size_`（盘径 = 视口短边比例，0.26）；`anchor_x_` / `anchor_y_`（归一化屏幕锚点，0.82 / 0.18 = 右上）；`projection_`（-1 = 用分析投影，0 等距，1 球极）；`text_scale_`（0.5–3.0）；`legend_width_` / `legend_height_`（相对盘径，0.9 / 0.28）；`show_title_`、`show_hours_`、`show_seasons_`（节气弧）、`show_rings_`（仰角圈与标签）、`show_legend_`、`background_`。
**输出**：`report`（结果 revision、片元数、显示设置、HUD 位图尺寸）。
**实现（1.4.0）**：整张 HUD 用 GDI+ **按屏幕像素 1:1** 渲染进 `Bitmap`（白卡片 → 浅灰底盘 → 5,306 个彩色面片 → 64×16 色矩阵 → 参考线 → 文字），再用 `DrawSprite(DisplayBitmap, Point2d, w, h)` 在**整数像素坐标**贴图；HUD 由**前景 `DisplayConduit.DrawForeground`** 绘制（在全部场景对象与 GH 预览之后、深度测试/写入关闭），所以卫星图片/贴图网格也不会盖住它；`DrawViewportWires` 只作 conduit 不可用时的兜底。**显示模式颜色管理（1.4.0 修复）**：Rendered/Arctic 的线性工作流会在帧缓冲后处理里对 sprite 再做一次 sRGB 编码（HUD 发白），而天球/幕墙的 false color 不受影响；viewer 现在为每张 HUD 额外缓存 **linear（sRGB 解码）** 与 **encoded（再编码）** 两份位图，按模式的有效线性工作流选择：`ByDocument` 读文档 `RenderSettings.LinearWorkflow`，`Custom` 读模式属性；pre+post → 用 linear，仅 pre → 用 encoded，否则用原图。实测 Rendered / Wireframe / Arctic 下板色都回到 `#E2E5E8`（不再出现 `#F1F3F4`）。位图与显示模式无关的部分：模型旋转/缩放不触发重绘；只在视口尺寸、投影、图例尺寸、字号或开关变化时重建，缓存命中约 0.1–0.3 ms。HUD 块按视口边界自动夹紧；标签布局：方位字母 1.15R、**整点数字放在春/秋分太阳轨迹上**（每 2 小时一个，带白色底衬，不再贴外圈）、标题/副标题 1.48/1.32。
**实测（fresh Rhino 8.37，991×557 视口）**：位图 **225×274 px**（1:1、整数对齐），首次 **12–14 ms**、命中 **0.08–0.31 ms**；白色卡片 9,245 采样、深色文字/线条 1,581、饱和色 1,327（293 个色桶）、图例区饱和 1,287；盘面 1,495 种色 = 幕墙 1,495 种（同一组片段顶点色）；图例左上角与 `EvalColor` 逐通道一致（scheme B：`#FFC29E`）；标题两行完整；用全屏红色 2D 卡片模拟后绘制图片时 HUD 完全置顶，3× 放大检查文字无降采样模糊。

### 5.16 Flare Sky Dome Viewer（第 14 组件，Flare / Analyze，**13 入 / 3 出**）

GUID `b8e4d3f2-6c0e-4a71-9d25-3e7f9b4c8d06`。把同一批片元放到**可调半径的三维天球**上（Ladybug SunPath 风格），并画地平圈、仰角圈、经线、节气弧、整点 8 字、`±23.705°` 带边界与方位/整点/季节/仰角标签。

**输入**：`_visset`；`dome_radius_`（0 = 1.2×场景包围盒对角线，可调）；`dome_center_`（未接时 = 采样点）；`opacity_`（默认 1.0 = 逐顶点 false color，与幕墙同一调色板；0.05-0.999 = 旧的量化半透明壳，颜色会与背景混合）；`text_scale_`；`show_shell_`、`show_seasons_`、`show_analemmas_`、`show_band_`、`show_labels_`、`show_grey_`（默认 false，只显示带内）；`show_rays_`（默认 false，显示每个源三角面的追踪路径）。1.3.0 删除了随 `disc_plane_` 一起失效的 `orientation_`，天球固定世界 Z 向上。`show_rays_` 绘制两段（检测点 → 幕墙交点，幕墙交点 → 天空），两段都在地平线 `z = dome_center_.Z` 处截断，不向地平线以下延伸；`report` 统计有可见路径的源三角面与可见线段数。
**输出**：`dome_mesh`（顶点色，可直接烘焙/渲染）、`dome_curves`、`report`。
**实现**：片元方向 → `center + R·(dx, dy, dz)`（世界 Z 向上）；片元在 `DrawViewportMeshes`、壳线/轨迹/标签在 `DrawViewportWires` 绘制（GH 预览，可进入天球内部观看；模型与天球按深度正常遮挡）。默认 `opacity_=1` 用 **`DrawMeshFalseColors`**——与 `facade_mesh` **完全同一套逐顶点颜色**，无光照、无接缝、正反面与所有显示模式一致。`opacity_ < 1` 保留旧的量化半透明路径（RGB 各 2 bit，`DrawMeshShaded`，`Emission = BackEmission = 组均色`、`Specular/BackSpecular = 黑`、`Shine = 0`、`Transparency = BackTransparency`），颜色会与背景混合，仅用于需要透视天球时。**即使带内片元为 0，壳线/轨迹/标签也照常绘制**。组数量与片元数写进 `report`。天球网格只在 `visset`/半径/中心/透明度/灰面片开关变化时重建。
**预览深度范围（1.2.2 修复）**：GH 的 `GH_Component.ClippingBox` 默认只汇总**可预览输入参数**的包围盒；本电池的输入是自定义 `visset` Goo，默认返回**空盒**。于是 Rhino 为 GH 预览设置的深度缓冲 near/far 只覆盖分析幕墙（默认天球半径 1.2×场景对角线 ≈ 34，远在幕墙 20 之外）：相机在球心时，远裁剪面切进天球，片元 mesh 看起来像被“隐藏平面”裁掉；wires 不参与这段深度范围，所以轨迹/标签仍然可见。在场景里放任何天球外的小物体（撑大场景包围盒）即可消除——用户的手工实验正是如此。1.2.2 重写 `ClippingBox`，返回 `center ± R` 与基类盒的并集（**带内片元为 0 时也有效**），并显式 `PushCullFaceMode(DrawFrontAndBack)` 双面绘制。实测文档级 `GH_Document.PreviewBoundingBox` 由此前的幕墙盒 `-10,0,0 - 10,10,20` 变为 `-36.293…37.293`（含 ±33.941 天球 + 边距）。
**实测（fresh Rhino 8.37）**：天球片元颜色集合随方案变化，scheme A 为 **1,330 种 ⊆ 幕墙 1,331 种**（同一调色板，逐顶点，无量化接缝；`color_scheme_` 切换时天球与幕墙同步重建）；默认 `opacity_=1`；旧半透明路径材质为 `Emission == BackEmission = 268`、`Specular = BackSpecular = 0`、`Shine = 0`、`Transparency = BackTransparency = 0.35`；全部顶点径向误差 **1.43e-6**（R=33.941）；6 + 8 = 14 条壳线、3 条节气弧、15 条 8 字、2 条带边界、21 个标签；构建 **2–6 ms**。无带内片元的悉尼南墙场景：patch faces **0**，壳线 **14**、标签 **21** 照常生成。1.2.2 另加 2 项裁剪盒检查（有/无带内片元均返回 `-33.941…34.941` 的有效盒）；1.4.0 起共 **50 项检查全绿**。

### 5.17 Flare Surface Sampler（Flare / Setup，**4 入 / 4 出**）

GUID `a72c927d-8d3e-46dd-a480-42bfb8cdfbbc`。把 Surface / Brep 按物理网格尺寸采样为测点、外法向和面网格，定位同 Ladybug `GenPts`，但纯 C# 实现。

**输入**：`_geometry`（Surface / Brep 列表；Brep 逐面处理）、`grid_size_`（目标边长，模型单位，默认 1.0，>0）、`max_points_`（总测点安全上限，默认 200000，0 = 不限制）、`exclude_roof_bottom_`（默认 true；跳过 `|n_z| > 0.707` 的近竖直外法线单元，即屋顶顶面与其下侧/底面都排除，而非只排除朝下法线）。
**输出**：`points`（单元中心测点）、`vectors`（对应外法向，尊重 Brep 面朝向）、`mesh`（每测点一个四边形面，`Faces.Count == points.Count`）、`report`。
**实现**：每个 Brep 面按 U/V 参数域均分；U/V 长度用中位等参曲线长度估计（失败时退回角点距离）；裁剪面用 `BrepFace.IsPointOnFace` 判断单元中心，边界单元按中心是否在面内决定；网格顶点预计算后复用，避免逐单元重复求值。`max_points_` 超限时按比例降采样并报告 `coarsened/reached`。测点位于曲面单元中心，网格为独立四顶点，故可直接逐面着色。
**实测**：Rhino 9 四边球 Brep，grid 0.1 → **37,446 点 / 37,446 面 / 149,784 顶点，55 ms**；grid 0.04 → **199,974 点，240 ms**（上限 200,000，报告 reached=yes）；Rhino 8 平面 10×10 / grid 1 → 100 点 / 100 面 / 400 顶点，3.8 ms。

### 5.18 Flare Heatmap（Flare / Results，**6 入 / 2 出**）

GUID `ec3a64c7-ece4-4856-ad88-775c697bd2a8`。通用标量到伪色网格的映射；不做求解、不依赖 `run_id`。

**输入**：`_values`（标量列表）、`_mesh`、`colormap_`（0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo，默认 0，夹紧 0–3）、`use_log_`（默认 false）、`min_value_`、`max_value_`（`max_value_ > 0` 时启用固定范围；否则自动）。
**输出**：`mesh`（顶点色副本）、`report`。
**映射规则**：值数 == 顶点数 → 逐顶点；值数 == 面数 → 逐面（复制顶点保证独立颜色）；值数 == 1 → 全场统一；其他数量报错。`NaN/Infinity` → 中性 `#E2E5E8`，不参与范围。对数归一化用 `log10`，范围整体 ≥1 时下限 1.0，否则 1e-3；负值压到下限。
**实现**：`FlareScalarColormap` 内嵌四套 256×3 sRGB LUT（每套 768 B），线性插值；`DrawMeshFalseColors` 无光照预览，输出 mesh 参数隐藏预览以避免双重绘制，Bake 仍得到完整顶点色网格。实测 Rhino 9 / Rhino 8：100 面逐面 0.5–1.8 ms；37,446 面逐面 37.7 ms。

### 5.19 Flare Solar Time Index（Flare / Setup，**6 入 / 5 出**，1.7.0）

GUID `0a7c4d52-3e91-4f6b-9c28-5d1e7b8a4f03`。把本地日历时间换成该 run 的 catalog 采样下标，供 B 电池 `time_index_` 使用；不需要手数“第几个日照样本”。Minute Series 是另一条输出 `indices` 的路径，本身没有 `time_index` 输入。

**输入**：`_run_id`、`_year`（0 = 用 run 的年份）、`_month`(1)、`_day`(1)、`_hour`(12)、`_minute`(0)。
**输出**：`time_index`、`timestamp`（ISO 本地时间）、`hoy`、`found`（请求的那一分钟是否真的在 catalog 里；夜间 / 低于 `min_altitude_` / 落在样本之间时为 false，但仍返回最近样本供检查）、`report`。
**实现**：读取 run 的 catalog（每样本 80 B：年月日时、分、太阳方向、照度、HOY），对单调时间做二分查找；容差 = 中位步长的一半 + 1 s（1 min 步长 → 31 s），整分钟输入不会因为样本落在 :30 秒而误报 false；夜间最近样本可能落在日出/日落附近，`found=false` 并报告 Δ 分钟。实测 Template01：2001-12-09 12:45 → index **249,925**、`found=true`、Δ 0.0 min。

### 5.20 原生几何汇总与 `time_stride` 只读接口（1.7.3）

1.7.2 的求解事件现在在 `summary_only_ == false` 下额外保存 28 B/事件的几何侧表（首跳距离、仰角、太阳夹角、片区立体角/填充率、片区组 ID + 跳数、水平偏角）；1.8.0 起 `summary_only_ == true` 也在 64-detector 临时 chunk 内分配该侧表，chunk 聚合后立即丢弃，常驻仍为 O(D)。新增 3 个 FFI 导出：

- `flare_read_detector_geometry_metrics(events, catalog, target_types, time_stride, out, capacity, out_count)`：每测点一行 `FlareDetectorGeomMetricsV1`（120 B）；无事件时浮点字段为 `NaN`、计数为 0。`target_types` 为每测点 window/driver 字节；`s3_road_fail` 仅 driver 有意义。
- `flare_annual_with_standard_strided(..., time_stride)`：仅统计 `catalog_index % stride == 0` 的事件，时长按 `catalog_step × stride` 折算。
- `flare_disability_glare_v2_strided(..., time_stride)`：同上；`exceeded_minutes` / `max_daily_exceeded_minutes` 同步折算。

C# 公开 API（`FlareSolver.FlareReaders`，按 `run_id` 取存活的 run；1.12.4 起重排）：

```csharp
// GH-aligned high-level API (fields/types/status/domain semantics match GH batteries)
AnnualBasisResult ReadAnnualBasis(string runId)
S1WindowResult ReadS1Window(string runId, bool includeSegments = false)
S1S2RoadResult ReadS1S2Road(string runId, bool includeSegments = false)
S2WindowResult ReadS2Window(string runId, bool includeSegments = false)
S2EvidenceResult ReadS2Evidence(string runId)
S3WindowResult ReadS3Window(string runId, bool includeSegments = false)
S3RoadResult ReadS3Road(string runId)
S4Result ReadS4Window(string runId, double age = 60.0, double lvThreshold = 500.0,
    int adaptationMode = 0, double adaptationLb = 0.0,
    bool exemptDirectSun = false, double pigmentation = 0.5, int model = 0)
S4Result ReadS4Road(string runId, double age = 40.0, double lvThreshold = 500.0,
    int adaptationMode = 1, double adaptationLb = 0.0,
    bool exemptDirectSun = true, double pigmentation = 0.5, int model = 0)

// Detailed (former low-level API under new names)
AnnualDetailResult ReadAnnualDetails(string runId, int standardCode,
    int timeStride = 1, bool includeSegments = false)
S4DetailResult ReadS4Details(string runId, int model, double age, double pigmentation,
    double lvThreshold, double adaptationLb = 5.0,
    bool exemptDirectSun = false, int timeStride = 1)
GeometryDetailRow[] ReadGeometryDetails(string runId, int timeStride = 1)
```

**对齐层口径**：与当前 GH 电池（`Flare Annual Basis`、S1 Window、S1/S2 Road、S2 Window、S2 Evidence、S3 Window、S3 Road、S4 Window/Road）输出字段同名同型、同目标行序、同统一状态码（0 PASS / 1 FAIL / 2 N/A / 3 UNKNOWN）与域过滤（S1–S3 域外行保留并标 2；S4 域外数值 NaN、`ProjectionStatus=-1`），`includeSegments` 默认 false 且只控制段表。S4 不输出 pass/status。对齐层固定使用正式 stride=1，直接复用 GH 电池的 Annual bundle 缓存、分组、段表、S2 证据字符串与报告格式。

**详细层口径**：`ReadAnnualDetails` 保留原低层字段并新增 `TargetIds`/`DetectorTargetIds`/`Points`；`S2TimeFail` 等通道与 `S2*` 证据在所有 `standardCode` 下均返回完整原生数据（不再半填充）；`timeStride>1` 仅 Full EventStore 探索性抽稀（Summary 抛 `NotSupportedException`），`RequestedTimeStride == EffectiveTimeStride == timeStride`。`ReadS4Details` 返回全检测点原始行、不做域过滤，默认 `adaptationLb=5.0`/`exemptDirectSun=false`；`ReadGeometryDetails` 返回 16 列几何聚合。`ReadGeomMetrics` 旧名与 `AnnualResult`/`DisabilityResult`/`DetectorGeomMetricsRow` 旧类型保留为 `[Obsolete]` 兼容别名。

**summary_only_**：stride=1 时对齐层与详细层支持 Annual Basis、S1–S4（S4 仅七组 canonical 预设）、S2 Evidence、S3 道路几何诊断；要求一检测点一唯一 target id，`Segment*` 为空；自定义 S4 参数报错。

**返回与生命周期**：所有结果为普通托管数组对象；同一 Rhino 进程的 C# Solver `run_id` 必须仍在结果库中。对齐层已带目标 ID/类型、检测点坐标与格式化 LST/AT 字符串；详细层 `SegmentStarts`/`SegmentEnds` 为距当年 1 月 1 日的微秒数，组下标通过 `TargetIds` 映射。没有高级 HOY/Minute 或完整逐事件公开 reader。完整字段表与 GH C# 示例见 `docs/Flare_User_Guide_CN.md` 第 16 章。

### 5.21 城市级 O(D) 多标准汇总（1.8.0）

`summary_only_ = True` 的 64-detector chunk 在丢弃前依次调用同一套核心函数：

- `detector_geometry_metrics(..., 1)`：16 列几何汇总，`stride = 1`；
- `annual_analysis_standard_strided(..., standard, 1)`：`standard = 0/1/2/3` 四套 Annual；
- 七组固定 Disability 预设（`lv_threshold = 500`、`pigmentation = 0.5`）：
  1. CIE 146，age 20，Lb 1000，直射太阳豁免；
  2. CIE 146，age 40，Lb 1000，豁免（S4 基准）；
  3. CIE 146，age 60，Lb 1000，豁免；
  4. CIE 146，age 40，Lb 1000，不豁免；
  5. Holladay 1927，age 40，Lb 1000，豁免；
  6. CIE 146，age 40，Lb 5，豁免（driver TI）；
  7. CIE 146，age 60，Lb 1000，不豁免（1.7.x `DisabilityParams::default()` 兼容行）。

`SummaryStore` 每测点约 0.8 KB（57k 点约 45 MB），仍为 O(D)。当 `detectors > 5,000` 且 catalog 样本上限 `> 10,000`、用户未显式开启 `summary_only_` 时，Solver 自动切换并挂 `Remark`；`FLARE_FORCE_FULL_EVENTS=1` 可强制全事件库（挂 Warning）。`FlareResultStore.Release(runId)` / `ReleaseAll()` 可显式释放结果，`FLARE_MAX_STORE_MB` 现在每次写入前动态读取。

### 5.22 1.9.0 细面片与公开数据获取边界

**正式版口径**：GH 的 `curved_fine_facet_=True` 对应 `flare_set_fine_facet_mode(1, 1.0)`，只走签核的未归并单三角路径；False 对应 mode 0。原生导出为：

```c
int32_t flare_set_fine_facet_mode(uint32_t mode, double omega_ratio);
```

`mode`：0 legacy / 1 Auto / 2 always-unmerged 诊断；`omega_ratio` 必须有限且 >0。原生默认关闭，C# GH 默认 Auto=1.0 Ω_sun，summary 下 C# 强制 mode 0。1.9.0 不包含未发布实验版的二三角组并集、严格共面判定或额外诊断计数接口。

**用户获取公开 C# API**：安装 `flare-1.12.7-rh8_20-win.yak`（Rhino 8.20+）、`flare-1.12.7-rh8_38-win.yak`（Rhino 8.38+）或 `flare-1.12.7-rh9_1-win.yak`（Rhino 9.1+）后，API 已在包内 `FlareSolver.gha` 中，命名空间 `FlareSolver`，目标 .NET 8；不需要额外 Flare SDK。GH C# Script/同进程插件从 Solver 取得 `run_id` 后调用 `FlareReaders` 即可。完整示例见 `docs/Flare_User_Guide_CN.md` 第 16 章。

**不要误用底层 FFI**：`flare_ffi.dll` 虽可由 C/C++ 等调用，但不是独立结果文件或跨进程查询服务。开发树 `engine/crates/flare-ffi/include/flare_ffi.h` 的 `FlareSolveParams` 缺少 ABI 4 尾部字段，正确布局为 **88 B**，应以 Rust `src/lib.rs` 或 C# `FlareInterop.cs` 为准，不能仅按旧头文件分配内存。内部 Event/Candidate SoA 不是稳定外部文件格式；summary 下原生 `flare_event_count` 也不能作为流式总事件数，应读取 `FlareSolveStats.accepted`。1.9.0 Yak 未提供完整 C/C++ SDK、独立结果文件 reader 或完整逐事件公开导出。

### 5.23 Group-minute 导出（1.9.4）

`FlareReaders.ExportGroupMinutes(runId, groupMapCsv, groupInfoCsv, options, outputPath)` 在求解同进程内、`run_id` 释放前，把完整 EventStore 按“物理受体组 × 日历分钟”流式写成 Sparse CSV/CSV.GZ；1.9.3 起 `GroupMinuteOptions.CompressSparse=true` 为默认，传入 `.csv` 会实际写 `.csv.gz`，`Path` 返回真实压缩路径；`CompressSparse=false` 才写未压缩 CSV。**1.9.4** 起 `GroupMinuteOptions.TimeBasis=1` 输出事件级 **AT** 分箱（`date/hour/minute/minute_of_day` 为 AT；`catalog_time_index` 仍指向 local sample），`TimeBasis=2` 保留 local standard；AT 主表必须配套 `ExportCalendarDaylightMask(runId, outputPath, 1)`。`ExportCalendarDaylightMask(runId, outputPath)` 写 2001 年 `365 × 1,440` local 掩膜（白天 / `h >= 10°` / 24 节气日）；三参数重载可指定 1=AT / 2=local。原生追加导出为 `flare_group_minutes_v1`（组内 Lv 20/40/60、Holladay、`I_refl`、`L_spec`、S1–S4 计数）、`flare_calendar_daylight_mask_v1` 与 `flare_calendar_daylight_mask_with_basis_v1`；ABI 仍为 4。C# 不写 Parquet，离线用 `python -m flare_export convert/materialize` 生成 Dense / Month×Hour 与 manifest；`convert --remove-source` 可在成功写 Parquet 后删除 `.csv.gz` 临时文件。`summary_only_` 结果不能导出（无逐事件行）。完整字段口径、CSV 格式、P1–P4 组模板见 `docs/Flare_GroupMinutes_API_CN.md`。

### 5.24 FlareSkyProbe 的 subdiv / 射线 / deg45（1.9.7 修订）

- `subdiv_deg_` 是反射叶三角的**最大角尺寸**（度），夹紧 0.5–10，默认 3.0；默认路径保持历史深度上限 5，低于 3° 时上限 7。它只影响颜色/遮挡/片元数，不影响 `deg45` 的真实入射角度裁剪。
- `FlareSkyDomeViewerComponent` 的 `show_rays_` 从**最终彩色/灰色片元的连通区域**采样，而不是按源面平均：每个区域独立采样；`ray_density_`（0–16，默认 0）为 0 = 简化区域轮廓角点，1 = 面积重心，n ≥ 2 = 区域内 n 个近似均匀点。这样大面中的小色块不会被稀释，且与 `subdiv_deg_` 解耦。
- `FlareSkyDiscComponent` 的 `deg45`（默认 false）按**命中点 → 检测点**的入射仰角（0–45°）且太阳赤纬带内保留 CN 风险色，其余全部保持中性灰；不是反射天空方向的仰角，倾斜幕墙也正确。不施加连续暴露时长要求。`facade_mesh` 和预览均保留全部几何/灰色上下文，灰色区域随筛选扩大。
- `show_grey_` 同时控制 Dome 的灰色片元与灰色区域射线：False 跳过灰色区域，True 才显示；CN 筛选扩大灰色集合时，灰色射线同步扩大。

### 5.25 R3 正确性与 group-minute v2（1.10.0）

- 原生核心 ABI 保持 4；`flare_apparent_catalog_abi()`、`flare_disability_extended_abi()` 与 `flare_group_minutes_v2_abi()` 分别返回 1、1、2。旧结构体和 v1 50 列 schema 冻结。
- S1/S2 共用 driver 分支取消首跳 100 m 上限，保留距离、视框和 severity 条件；legacy standard 0 不改。连续 100 m 道路区间仍由逐点 Full 结果人工判读。
- S3 固定受体不再受 CN 0–45° 仰角门限制，保留 10° 直射太阳掩膜和 driver 独立 FBA 规则。S2 继续使用有符号仰角和时间 OR 亮度规则。
- 时间覆盖统一为整数微秒半开区间，按下一有效采样、小时重启和日边界裁剪；0.7 min 的 86 tick 每小时计 60 min。正式 Annual/S2 自动使用 stride 1。
- S4 `max_daily_exceeded_minutes` 为 net；新增 `raw_exceeded_minutes`、`max_daily_raw_exceeded_minutes`、`max_daily_exempted_minutes`、`peak_projected_irradiance` 和 `projection_status`。直射豁免逐时刻执行，raw/net/exempt 日最大分别聚合。
- 正式 CN preset 通过 `flare_catalog_create_apparent_v1` 独立生成 AT 采样，再换算 LST；local→AT rebin 仅为探索导出，完整日期进位保留。
- `receiver_normals_` 是 Solver 的可选逐点接收法向，空时在求解入口物化为 `axis` 回退（1.12.1 起 Full/Summary 投影均可用）；`peak_irradiance` 保留方向贡献和，投影量另列。独立 Holladay 矩覆盖 1.5–60°，不再由 `2*m1` 近似。
- `FlareReaders.ExportGroupMinutesV2` 写 `flare.group_minutes.v2`：逐时刻峰值/覆盖加权均值、S2 时间/亮度双通道、raw/net/exempt、`coverage_status`、`rough_coverage`、`exemption_model`。Python `materialize_dense_v2` / `materialize_month_hour_v2` 将未采样分钟标为 `coverage_status=1` 和 NaN，已计算无事件仍为 0/status 0；run/date/time basis/mask 不兼容直接拒绝。
- PR7 的 GPU Stage 3 在结构键排序后执行相邻归并，不再为有序热路径建立 HashMap；未排序的内部回退仍按全块结构键去重。`GpuCullStats.prepare_seconds` 单独记录静态上传和池分配，核心 C ABI 不变。

### 5.26 R3 闭环、诊断与自适应（1.11.0）

- 原生核心 ABI 仍为 4；新增子接口 `flare_annual_assessment_abi()==1`、`flare_adaptive_sampling_abi()==1`、`flare_solve_diagnostics_abi()==1`、`flare_catalog_coverage_abi()==1`。旧 `FlareSolveParams` 88 B、v1/v2 求解入口和 AnnualS2 V1 结构冻结。
- `FlareAnnualAssessmentBuffersV1` 一次返回规则版本 `1.11.0-r3`、applicability/coverage/verdict/evidence 状态、旧 S2 六项、两档峰值、最不利事件（B、限值、B/限值、仰角、detector/sequence/time、原始面/mesh/mesh face、tier、LST/AT 时刻）、最不利连续段与 accepted/retained/summarized。Summary 多点共享 target 返回 evidence Unsupported。
- Annual GH 输出 0–26 不变，27–53 为上述标量；逐 target 与 `target_ids` 对齐。无违规事件时 `s2_worst_*` 为空。
- `FlareAdaptiveOptionsV1` + `flare_prepare_and_solve_v3`：`MaxRounds` 0–4，0 表示旧路径；启用时基线序列不变、补充批次追加、小面首跳探测，`Incomplete` 在预算耗尽仍增长时置位。`flare_events_adaptive_sampling_v1` 返回 enabled/stable/incomplete/rounds/baseline/supplemental/total rays。
- `flare_solve_diagnostics_v1` 返回 availability mask 与 generated/traced/sequence_matched/valid_fields/unique/disk_accepted/stored/summarized；`flare_event_diagnostic_sample_json` 需先查长度再填充，默认零采样。
- `flare_catalog_coverage_v1` 输出逐 catalog 时刻的 `covered_minutes`/`hoy`/时基；C# v2 导出同时写 `<sparse>.coverage.csv` 与 `<sparse>.run.json`。Python 自动发现并校验 SHA，区分无采样/未选择/计算零/仅 rough；manifest 中未设置的地点/反射率写 `null`。
- 组件报告统一 1.12.7（历史 1.11.4 报告仅用于该版本记录）；`FlareAutoSummary` 纯策略覆盖 5000/5001 点、10000/10001 样本与 force-full 边界。

### 5.27 Summary+fine（1.11.1）

- 不新增 Settings 引脚；`summary_only_=True` 与 `curved_fine_facet_=True` 同时成立时，实际模式为 **Summary+fine**，不再警告转 Full。
- 行为矩阵：Full+coarse、Full+fine、Summary+coarse 保持原样；Summary+fine 为新增；`retain_candidates_=1` 仍转 Full。
- 原生参数仍为 `summary_only=1`、`fine_facet_mode=1`；O(D) SummaryStore 保留 fine 处理后的 `fill`/coverage，Annual/Disability 聚合字段与 Full+fine 逐字段对照。
- Solver report 必须出现 `Storage mode: Summary-only streaming (O(D) RAM) + fine facets`、`Fine facets: on ...`、`Summary+fine: aggregate evidence only (no per-event paths/segments)`；结果对象 `IsSummaryOnly=true`、`CurvedFineFacet=true`、`SummaryFine=true`、`Retained=false`。
- Summary+fine 不提供逐事件路径/完整段表/group-minute 365×1440/共享 target 证据/自定义 Disability 组合/`time_stride>1`；请求这些能力时明确报错或改用 Full。
- 规则版本仍为 `1.11.0-r3`；S1–S4 阈值、太阳盘、材料、几何、采样均不变。

### 5.28 相位偏移目录的连续覆盖修正（1.11.2）

- 修正 `catalog_coverage_interval`：仅当标称区间没有被下一个选中采样截断时，才按本地整点/日重启裁剪。相位偏移的 AT 目录（ET 元数据与本地整点不齐）以 `start + step` 连续衔接，不再在每个本地整点被切出秒级空隙。
- 影响路径：Annual/S2 连续段与时长、specular/rough Disability 覆盖分钟、group-minute v2 `covered_minutes` 与 `flare_catalog_coverage_v1` 侧车；逐扇区 S3/S4 判定、光学求解和规则阈值不变。
- 现有 0.7 min 等分数步长目录仍按小时重启裁剪（86 tick/小时 = 60 min，而不是 60.2 min）；核心 ABI 4 与规则版本 `1.11.0-r3` 不变。

### 5.29 真正的 strided Annual/S2/S3 读取（1.11.3）

- 公开 API（1.12.4 起正式名为 `ReadAnnualDetails` / `ReadS4Details` / `ReadGeometryDetails`；旧名保留为 `[Obsolete]` 兼容别名）：
  - `ReadAnnualDetails(runId, standardCode, timeStride = 1, includeSegments = false)`：正式 stride=1 合规读取；`timeStride > 1` 为探索性抽稀（旧 `ReadAnnualWithStandardStrided` 仍拒绝 >1）。
  - 探索性时间步长抽稀：仅 Full EventStore；按 `catalog_index % timeStride == 0` 重新计算 Annual/S2/S3 与证据，`EffectiveTimeStride == timeStride`。Summary 在 `timeStride > 1` 时抛 `NotSupportedException`。
- 原生 `flare_annual_assessment_v1` 将 `requested_time_stride` 真正传入 `flare_annual_with_standard_strided`、`flare_annual_s2_v1` 与 strided S2 证据扫描；Full 下 `effective_time_stride == requested_time_stride`，Summary 仍只接受 1。`S2PeakB0To15`/`S2PeakB15To30`/`S2Worst*` 与 `s2_time_fail`/`s2_luminance_fail`/`s2_pass` 均来自抽稀子集，不混用全样本口径。
- S3 道路几何细节继续使用 `ReadGeometryDetails(runId, timeStride)`（旧 `ReadDetectorGeometryMetrics`），S4 原始行使用 `ReadS4Details`（旧 `ReadDisabilityStrided`）；均已支持 stride。S1/S2/S3 固定受体的 `max_daily_minutes`/`annual_hours` 走 strided Annual；S3 `EvaluationVerdict` 仍为 Unknown。

### 5.30 流式 face map 性能修复（1.11.4）

- Stage 3（GPU fused）与 CPU 分支改为**每 chunk 本地 face map**（`chunk_detector_count × face_count`），只把本 chunk 的 detector 行合并进全局 `face_severity`；不再为每个 64-detector chunk 分配、清零并扫描全局 `D × F` 原子表。
- `PendingFaceEvent` 的命中面列表改为内联 `[u32; 4]` + count，消除逐事件堆分配；GPU Stage 3 事件在传入时原地排序，避免整块事件复制。
- 修正 GPU Stage 3 face map 绘制把 legacy `accept_limit_deg = -1` 哨兵当成度限值而跳过绘制的问题；现在按 `solar_disk_degrees + 1e-5` 解析，与 `accept_candidates_range` 一致。
- 语义不变：face map 布局（PerDetector/Aggregate/Off）、预算降级、光学事件/Annual/Disability/group-minute 结果、ABI 4、规则 `1.11.0-r3` 与全部引脚不变。

### 5.31 1.12.0 S 合规电池重排（26 个 C# 组件；1.12.1 口径不变）

旧 `Flare Annual Glare`（`standard_` 0–3 + 54 输出）与旧 `Flare Disability Glare` 已在 1.12.0 删除（插件当时尚未发布，不做旧组件兼容）；1.12.1 保留相同 26 组件与全部引脚。新的 9 个 Results 电池为：

| 电池 | 入/出 | 域 | 作用 |
|---|---|---|---|
| `Flare Annual Basis` | 1/9 | 全部目标+检测点 | 公共基准：`target_ids`/`target_types`/`points`/`total_minutes`/`slight_minutes`/`strong_minutes`/`max_B`/`detector_target_ids`/`report`；定义所有 S 电池的行顺序。Full 按唯一 target id 的 ordinal 排序；Summary 保持检测点顺序（要求一测点一唯一 target）。 |
| `Flare S1 Window` | 2/13 | window | S1 国标窗：0–45° 反射仰角 + 连续 >30 min（严格大于；30.0 min 通过），无亮度门。输出 `status`/`pass`/`target_ids`/`over30_counts`/`max_continuous_minutes`/`segment_*`/`report`。 |
| `Flare S1/S2 Road` | 2/12 | driver | 合并 S1/S2 驾驶员禁止规则（两标准相同）：severity≥slight、水平 |h|≤30°、垂直 0–20°（拒绝负俯角）、首跳距离有限 ≥ 下限（1.10.0 起无 100 m 上限）；任一合格区间即禁止。输出 `status`/`pass`/`target_ids`/`driver_prohibited`/`segment_*`/`report`。 |
| `Flare S2 Window` | 2/16 | window | S2 上海 2024 窗：时长通道连续 >30 min（严格大于）OR 亮度通道；亮度按检测点→首命中面的有符号仰角 `[0,15)` B≥2000、`[15,30]` B≥4000（等号违规），>30° 仅时长；无直射太阳豁免，不用视角 θ 代替仰角。输出 `status`/`pass`/`target_ids`/`time_fail`/`luminance_fail`/`time_max_cont_min`/`peak_B_applicable`/`peak_B_violation`/`segment_*`/`report`。 |
| `Flare S2 Evidence` | 1/22 | window | S2 明细证据：`target_ids`/`evidence_status`/两档峰值/最不利事件 B·限值·比值·仰角·tier·detector·sequence·time_idx·LST/AT·面与源 mesh/最不利连续段 LST/AT/`report`。与 `Flare S2 Window` 同 target 行序；driver 行进 N/A。 |
| `Flare S3 Window` | 2/13 | window | S3 德国 LAI 固定受体：10° 直射太阳掩膜、无 CN 0–45° 仰角门；单日累计 >30 min 或全年累计 >30 h 判 FAIL（等号通过）。原生 `standard=3` 的 `EvaluationVerdict` 按设计保持 Unknown；本电池据原生 masked 时长+覆盖状态派生 `status`。输出 `status`/`pass`/`target_ids`/`max_daily_minutes`/`annual_hours`/`segment_*`/`report`。 |
| `Flare S3 Road` | 1/9 | driver（诊断列全检测点） | S3 德国 FBA 2025 道路筛查：仅 driver 检测点据 `L_spec > 30,000 cd/m²`（|horizontal|≤30°，几何原生指标，等号通过）判 FAIL；window 检测点 status=2 N/A。`noexempt_max_daily_minutes`/`noexempt_annual_hours`/`noexempt_pass` 是原生**全检测点**保守诊断（不加仰角门/10° 掩膜），不参与道路 status，也不混同 S3 Window 判定。输出 `status`/`pass`/`points`/`max_lspec_cdm2`/`s3_road_fail`/`noexempt_*`/`report`。 |
| `Flare S4 Window` | 8/14 | window | CIE 146:2002 / Holladay 失能眩光，逐检测点完整保留行序；window 行有效、driver 行为 NaN（`projection_status=-1`）。默认 age 60 / Lb 1000 / 不豁免（匹配 Summary 规范预设）。**不输出 pass/status**。 |
| `Flare S4 Road` | 8/14 | driver | 同上，driver 行有效、window 行为 NaN；默认 age 40 / Lb 5 / 豁免开（匹配 Summary 驱动预设）。**不输出 pass/status**。 |

**统一状态码（S1–S3 判定电池）**：`status`: `0=PASS`、`1=FAIL`、`2=NOT_APPLICABLE`（目标/检测点不在本电池 window/driver 域内）、`3=UNKNOWN/INCOMPLETE`（覆盖不完整或原生判定不可用）。`pass` 布尔仅在 `status==0` 时为 True。域外行**保留完整 target/检测点顺序**，状态为 2；target 级电池的域外数值列为中性 0/空，S4 域外数值列为 NaN。S4 按用户决定不输出 `status`/`pass`，避免把测量值伪装成统一合规门限。

**`include_segments_`（S1 Window / S1/S2 Road / S2 Window / S3 Window）**：默认 `False`。控制是否发布连续段表 `segment_targets`、`segment_types`、`segment_starts`/`segment_ends`（本地标准时 ISO）、`segment_minutes` 及 `segment_start_true_solar`/`segment_end_true_solar`（真太阳时 AT `HH:mm:ss`），只列本电池域内目标的段。**所有段都是合格连续段（QUALIFIED continuous segments），不是只列 >30 min 或失败段**（短段也列出；S1 仰角 0–45°；S2 时间通道 0–45°、亮度违规另见 luminance_fail/S2 Evidence；S3 10° 掩膜后；Road 合格驾驶员区间）；各电池 tooltip 已逐项说明。**不改变** status/pass/over30_counts/max_continuous_minutes 等；Summary 保持空表。**`target_segments_`（默认 False，同一组 4 电池）** 与 include_segments_ 同时 True 时，`segment_*` 输出为数据树，每 Annual Basis target 行一个分支（分支 i = target_ids[i]，排序唯一 ID；共享 target_id 合并；用 detector_target_ids 映射；空分支保留；S4 无此输入）。

**Results 功能分组**：1.12.3 起 Results 子类在 Grasshopper 功能区按 `GH_Exposure` 分为三段（带分割线）：① 合规判定：`Flare Annual Basis`、S1 Window、S1/S2 Road、S2 Window、S2 Evidence、S3 Window、S3 Road、S4 Window、S4 Road；② 时间/测点读取：`Flare HOY Glare`、`Flare Minute Series`、`Flare Nearest Detector`；③ 表面图：`Flare Annual Face Glare Map`、`Flare Face Luminance Map`、`Flare Heatmap`。

**规则不变**：S1–S4 阈值、S2 OR 口径、S3 10° 掩膜与道路 FBA、S4 CIE/Holladay、group-minute、公开 `FlareReaders` API、ABI 4 与规则版本 `1.11.0-r3` 均与 1.11.4 一致；1.12.0 重排 C# 前端组织，1.12.1 修复 Summary S2 证据/跳过检测点语义、接收面法向回退物化、GPU 报告可用性并优化 Stage 3/accept。2 个旧组件删除后，`FlareSolver.gha` 内具体组件总数由 19 变为 **26**（7 个 S + Basis + S2 Evidence + 其余 17 个既有电池）。


### 5.31.1 1.12.1 正确性修复与观测性

- Summary-only S2 最不利事件的 `worst_detector` 恢复全局检测点 id；被跳过检测点的 Summary 行初始化为显式无事件 S2 行（`pass=1`、`evidence_available=true`），覆盖不完整仍由评估降为 UNKNOWN；空块 S2 证据可用性保持 true。
- `receiver_normals_` 空输入在求解入口物化为逐点 `_directions`/轴回退（C# 读取端同步物化），因此 Full 与 Summary 的 S4 投影都可用并与 `BaseKey` 回退一致；不同法向改变 `peak_projected_irradiance`，不改变 `peak_irradiance`。
- GPU fused 路径补齐 `max_angle_error`；新增追加式导出 `flare_events_stats_availability_v1(handle, out_mask)` 及掩码 `FLARE_STAT_STATUS_COUNTS=1`、`FLARE_STAT_SEQUENCE_REJECTED=2`、`FLARE_STAT_MAX_ANGLE_ERROR=4`（ABI 4 与 `FlareSolveStats` 布局不变）。GPU fused 未采集 status/sequence 字段，C# 报告显示 `unavailable on GPU fused`，不再打印误导性 0。
- 可选剖析：`FLARE_SOLVE_PROFILE=1`（可选 `FLARE_SOLVE_PROFILE_PATH`）输出 Stage 3 validate/sort/compute/merge/dedup/face、accept 直通/回退、事件合并与 EventStore validate/range/S2/index 子阶段；`FLARE_STAGE3_THREADS` / `FLARE_ACCEPT_THREADS` 可覆盖线程（默认 8）。完整交付与合成基准见 `docs/Flare_1.12.1_Delivery_20261219.md`。
### 5.31.2 1.12.2 读取侧优化（ABI 4 追加接口，不改数值口径）
- 新增追加式 `flare_annual_bundle_v1`：一次 `Annual` 核心分析同时填充年度结果/extras、assessment、必要时 S2 通道与证据；旧 `flare_annual_*` / `flare_annual_assessment_v1` 入口保持原布局与行为。
- `ReadAnnualWithStandard` 在 `include_segments=false` 时跳过段数查询；S1/S3 电池的 assessment 读取传 `include_s2_evidence=0`，不再触发独立的标准2证据扫描；S2 从自身分析同时得到通道、证据与判定。
- `AnnualBatteryData.Read` 在 `FlareResult` 上按 `(standard, include_segments, assessment, S2 证据)` 缓存 bundle；同一 run 的 S1 Window/S1+S2 Road、S2 Window/S2 Evidence 共享只读数组，结果释放/淘汰时清空。
- `FlareReaders` 公开 Annual/assessment 读取改走 bundle，重复扫描次数显著减少；ABI 4、规则 `1.11.0-r3`、26 组件/引脚与全部规则阈值不变。

### 5.31.3 1.12.3 UI 分组与 tooltip/接口文案刷新

- Results 子类按功能用 Grasshopper `GH_Exposure` section 分三段显示（段间有分割线）：
  1. 合规判定（primary）：`Flare Annual Basis`、`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S2 Evidence`、`Flare S3 Window`、`Flare S3 Road`、`Flare S4 Window`、`Flare S4 Road`；
  2. 时间/测点读取（secondary）：`Flare HOY Glare`、`Flare Minute Series`、`Flare Nearest Detector`；
  3. 表面图（tertiary）：`Flare Annual Face Glare Map`、`Flare Face Luminance Map`、`Flare Heatmap`。
- Tooltip/描述/报告文案去除旧 Annual Glare / Disability Glare 名称：Solver `_target_ids`、`enable_ggx_` 与 Summary 提示改为 Annual Basis / S1–S4；HOY 报告指向 Flare S4 Window / S4 Road；Solver Settings 的 `summary_only_`、`min_throughput_` 与类型说明按当前 12 个输入/流式能力更新；Face Luminance `time_index_` 提示 Flare Solar Time Index / Minute Series。
- 指南/接口文档修正 Settings 12 入、Face Glare 4 入、Sky Probe 9 入、Sky Dome 13 入、Annual Basis `total_minutes` 输出名等；数值、规则 `1.11.0-r3`、ABI 4、26 组件与全部引脚不变。

### 5.31.4 1.12.4 公开 API 对齐、手册环境变量节与 Rhino 8.20+ 构建

- 公开 API 对齐：`FlareReaders` 新增与当前 GH 电池输出对齐的高层方法（`ReadAnnualBasis`、`ReadS1Window`、`ReadS1S2Road`、`ReadS2Window`、`ReadS2Evidence`、`ReadS3Window`、`ReadS3Road`、`ReadS4Window`、`ReadS4Road`），字段名/类型/目标行序/统一状态码/域过滤/S2 证据/报告格式与电池一致，复用 `AnnualBatteryData`/`AnnualBundleCache` 与段表/状态辅助逻辑。
- 详细层保留原低层内容并改名：`ReadAnnualDetails`（新增 `TargetIds`/`DetectorTargetIds`/`Points`；S2 通道与证据在所有 `standardCode` 均完整填充）、`ReadS4Details`（新增目标元数据；保留全检测点未过滤行与旧默认 `adaptationLb=5.0`/`exempt=false`）、`ReadGeometryDetails`。旧方法名与旧 DTO 名保留为 `[Obsolete]` 兼容别名。
- 实验调用手册重写为 `docs/Flare_1.12.4_实验调用手册_Agent版.md`，开头新增“环境变量设置方法与可复现启动脚本”，明确所有 `FLARE_*` 进程环境变量必须在启动 Rhino 之前设置，并给出 PowerShell/CMD/`setx`/Agent wrapper 示例与变量速查表；删除未发布版本历史迁移措辞与旧 Annual/Disability 组件段落。
- Rhino 低版本兼容：新增 `RhinoVersion=8.20` 构建配置（引用 `.toolchain/rh8_20_sdk` 的 RhinoCommon/Grasshopper 8.20 程序集），生成 `flare-1.12.7-rh8_20-win.yak`（Rhino 8.20+）；保留 `rh8_38`（Rhino 8.38+）与 `rh9_1`（Rhino 9.1+）。本轮不构建 Rhino 8.0–8.19 / Rhino 7。
- `Flare Examples` 模板集刷新为 7 个当前 1.12.4 模板：`01_Window_Compliance`、`02_Driver_Glare`（新增 Dispatch + Dot Display 点颜色 PASS/FAIL 可视化）、`03_Single_Instant`（**Period 限定为 1 月 1 日 months=[1]/days=[1]；HOY 滑块 0–24 小时**，默认 10.85 = 10:51；三个立面 Brep → Flare Surface Sampler，`grid_size_` 默认 **2 → 900 点**、`max_points_=2000` → HOY values → Flare Heatmap）、`04_Face_Maps`（主塔南/东玻璃立面细分为 1.0 m 面板共 6,400 四边形；`Viewpoint → Flare Nearest Detector` 的 `detector_` 同时驱动 `FlareAnnualFaceGlareMap`、`FlareFaceLumMap` 与 Minute Series；`Minute Series`（`dense_=True`）的 `indices` → `List Item`（`time_index_` 滑块作为 Index，默认 248）→ Face Luminance `time_index_`；`Minute Series.times/values` → `Flare Minute Plot`；Settings 新增 disk_integration_ Toggle；Face Glare Preview 默认关闭、Face Luminance Preview 默认开启；两电池旁各有 Preview 说明面板）、`06_Sky_Disc_Dome`（单绿色预览点）、`09_City_Summary`、`Template_SolverAll`（原 Template01 改名，合并原 05/07/08/10/minimal 变体说明；同样使用 1.0 m 细分玻璃面板与默认 Preview 设置）。Solver 模板测点仍为 P1_solid.3dm 真实全量点（绿 462 window / 红 445 driver）；全部模板均使用 1.0 m 细分主塔玻璃网格（6,400 四边形）；布局按实际 bounds 校验 0 重叠。另修复 Solver `_run=False` 时输入改变（含 period/settings）仍返回旧 run_id 的过期缓存问题（现按当前输入 BaseKey 匹配，不匹配则清空等待重算）。
- 预览裁剪修复：`Flare Face Luminance Map`、`Flare Annual Face Glare Map`、`Flare Heatmap` 重写 `ClippingBox`，把自身绘制网格（及射线）包围盒并入 GH 预览深度范围，解决上游几何预览关闭时 Face 图不可见、上游预览开启时才能看到着色的问题；反射体/遮挡体着色显示仅由对应 Face 电池的 Preview 开关控制；两个 Face 电池的 tooltip/模板说明面板均提示右键 Preview 可切换显示。
- 圆盘积分显示改进（1.12.4 本轮）：Face Luminance 的圆盘模式从“每个原始三角形 3×3 逐顶点场”改为“中性灰场景 + 每路径 24×4 细分圆盘片”（97 顶点/路径），圆盘形状不再依赖镜面网格密度；04/Template_SolverAll 开启 `disk_integration_` 重解实测 report 为 `1 reflected path(s), 97 vertices in tessellated solar-disc patches`（detector 0，1 月 1 日 12:00），04 的 `FlareAnnualFaceGlareMap`（detector 0）贡献面 221（disk off）→ 283（disk on）。1.0 m 细分面板继续保留（用于 Face Glare 足迹与真实 6,400 源面）；**全部 7 个模板**均使用该 1.0 m 细分主塔玻璃网格（6,400 四边形），不再使用最简 2 面玻璃网格。
- 状态更新/缓存一致性修复（1.12.4 本轮）：Solver `BaseKey` 补入 `enable_ggx_`（此前遗漏，切换 enable_ggx 可能复用旧 run_id）；Face Luminance / Face Glare 缓存命中时恢复 `_displayMesh`、`_previewBounds` 与射线（此前空结果清空预览后再次命中会丢失预览），并在空/错误时清空 `_cached`；HOY / Minute Series / Nearest Detector / Sky Probe 的空结果或错误分支清空缓存与旧预览。03 模板默认 grid 2 实测（Period 1 月 1 日）：900 点 / 43,599 事件 / 约 5 s，HOY 滑块 0–24 扫动时 Heatmap 更新（10.85 总和 788,574；14:00 总和 394,255）；改 grid 3→2 时 run_id、HOY values、Heatmap 网格均随新 run 更新（0 errors）。
- 无计算/规则/ABI/引脚变更：ABI 4、规则 `1.11.0-r3`、26 组件与全部引脚/默认值不变。

### 5.31.5 2026-12-20 补充：平面组 C2 GPU cull、近共面修复与 FFI v2

- GPU 融合 cull 新增方案 C2（`gpu_cull_c2_worklist.comp`）：按 SkyGrid 行构造 ≤64 个时间块的 CSR worklist，预计算每条反射序列/块的方向分量区间（f32 反射链 + 1e-4 边距）并对首反射组 AABB 做保守区间相交；条目编码 `detector_local, sequence|0x80000000, time_count, time_start`。Stage 2 对 C2 条目跳过逐三角形 md 预筛，追踪真实 BVH 首命中并在实际首命中三角形上恢复 Möller 资格校验与组归属检查。非恒等场景面、单三角形、fine_mode=0、天顶风险或 `FLARE_GPU_CULL_ALGO=legacy` 时自动回退 legacy；`FLARE_GPU_CULL_ALGO=c2` 请求密集 C2（仍受资格限制）。
- 输出一致性：1.0 m P1 window/driver/mixed 场景及 0.5 m 场景的 legacy/C2 summary 与 full 输出 hash 逐位一致；C2 将 items 降至 legacy 的约 0.34%，solve 加速约 1.97–2.10×。
- 近共面根因修复：Stage 1 的跳过条件改为 `|signed_distance| <= near_zero * denom_epsilon`（默认 2e-13，严格分母 2e-18），防止 y≈-1.4e-17 的检测点在玻璃平面触发 `triangle_rect` 全天空退化（详见 `docs/Flare_GPU_Event153_NearCoplanar_RootCause_20261220.md`）。
- 运行时保护：legacy worklist 每线程 `pair_times_budget`（默认 `min(times_cap, 128 Mi)`，`FLARE_GPU_PAIR_TIMES_BUDGET` 可覆盖，最小 64），超限置 `control.values[5].z` 并被 prep 并入 overflow，单测点仍超限时显式报 `pair_budget=true`；`Context::submit` 使用 1 s 分片 fence 轮询，`FLARE_VK_FENCE_TIMEOUT_SECS`（默认 60 s）超预算标记 poisoned 并暂停新提交，保留资源；`FLARE_GPU_PROGRESS`/`FLARE_VK_PROGRESS` 输出逐 chunk、逐阶段与 submit/fence 日志。
- 诊断追加：GPU 时间戳查询池输出 Stage1/prep/Stage2 GPU 时间；新增导出 `flare_events_cull_info_v2` 与结构 `FlareCullInfoV2`（保留旧 `FlareCullInfo` 不变）；C# `FlareResult.CullInfoV2`、Reaccept 复制与 Solver 报告 `Cull detail: algorithm ...` 行。

### 5.31.6 2026-12-20 后续：默认 GPU 小切片与自适应 C2 预算

- `select_cull_backend` 默认 auto 不再因活跃检测点 `<64` 自动回退 CPU skygrid：1–63 个检测点的诊断/切片也优先走 GPU 融合；仅在显式 `FLARE_GPU_CULL=cpu`、`max_bounces > 4` 或 GPU 静态准备失败时使用 CPU。`FLARE_GPU_CULL_MIN_DETECTORS=N` 可恢复旧的 `<N` 阈值（例如 `64`）；`active_detectors == 0` 仍不分配 GPU 缓冲。
- C2 方向包围表上限改为自适应：`compute_c2_bounds_cap_entries` 取 `compute_gpu_pool_caps` 有效预算的 10%，夹在 `[32, 512] MB`；环境变量 `FLARE_C2_BOUNDS_MB` 覆盖值夹在 `[1, min(1024, device_local/4, effective_budget/2)] MB`；仍只按实际 `bounds_entries` 分配，`FLARE_GPU_PROGRESS` 的 `[gpu_cull] prepare` 行输出 `bounds_entries`/`c2_bound_cap_entries`/`device_local_mb`/`vram_budget_mb`。

### 5.31.7 2026-12-20 后续：target_segments_、Flare Minute Standard 与 Minute Plot 标准模式

- **S 电池树形段表**：`Flare S1 Window`/`Flare S1/S2 Road`/`Flare S2 Window`/`Flare S3 Window` 新增尾部布尔输入 `target_segments_`（默认 False）；`segment_*` 输出参数改为 `GH_ParamAccess.tree`：include=false 空；include=true & target=false 单分支保持旧扁平顺序；两者均 true 时每 Annual Basis target 行一个分支（分支 i = `target_ids[i]`，`target_ids` 为排序唯一 ID；共享 `target_id` 合并；空/域外 target 空分支；Summary 全空）。tooltip 明确段表是 QUALIFIED 合格连续段，不是只列失败段；新输入数为 3（原 2）。
- **FFI additive 读接口**：`flare_minute_standard_series(events, catalog, scene, detector, standard, params, model, out, capacity, out_count)` 与 `FlareMinuteStandardRow {time, code, flags, reserved, value}`（头文件同步）；`standard` 1=S1 Window、2=S2 Window、3=S3 Window、4=S4 Window；S1–S3 使用 EventStore `standard_flags` 与覆盖区间/日边界/10° 掩膜逻辑；S4 复用 CIE146/Holladay 逐时刻 veiling/irradiance 与直射太阳阴影豁免；只在读取时执行，不改变 Solver。旧 ABI 4、旧 `flare_minute_series` 与规则 `1.11.0-r3` 不变。
- **新组件 `Flare Minute Standard`（10 入 / 7 出，Results，secondary）**：面板在 `standard_` 与 `age_` 之间绘有横向分隔线（自定义 `FlareMinuteStandardAttributes`）；`_run_id`、`detector_`、`standard_`（1..4）及 S4 参数 `age_(60)`、`lv_threshold_(500)`、`adaptation_mode_(0)`、`adaptation_Lb_(0)`、`exempt_direct_sun_(false)`、`pigmentation_(0.5)`、`model_(0)` → `series`（Goo）、`times`、`indices`、`codes`、`values`（S4 每分钟 Lv，S1–S3 为 0）、`flags`、`report`。Summary-only 与 driver detector 给 Warning/空；Full 按 detector 读取；report 明确 detector → target_id → Annual target row 映射（共享 target 合并规则；04 462 个唯一 target 但行序按 target_ids，需 detector_target_ids 映射）。code：S1 1=≤30 合格段/2=>30 失败贡献；S2 1=时间≤30/2=时间>30/3=亮度违规/4=两者；S3 1=当日≤30/2=当日>30（年>30h 见 flags bit16）；S4 1=≤阈值/2=>阈值/3=直射太阳豁免。
- **Minute Plot 升级（9 入 / 6 出）**：新增尾输入 `_standard_series_`（副出 Goo）；连接后忽略 `_times/_values`，按标准 code 使用固定离散配色/图例/标题与 report（含 code 计数、target 映射、Minute Standard 报告）；`max_value_` 忽略；`hourly_` 按优先序合并；原 B/θ/severity/event_count 模式不变。`_times`/`_values` 变为可选。

### 5.31.8 2026-12-20 补充：HOY 最近样本匹配与 Examples 模板更新

- **HOY 匹配修复**：`events::nearest_catalog_times(index, hoy, time_step_minutes)` 以 `window = max(time_step_minutes / 120, 1e-9)` 小时在目录样本中按最近时间选取，并保留同 HOY 的全部重复样本；`matching_times` 与 `event_details` 同步改为最近样本。1 分钟目录下任意 HOY 在 ±30 s 内匹配最近样本（如 9.77 → 09:46），修复此前严格 ±1e-9 h 精确匹配导致中间值无输出（9.70/9.85 有、9.77 无）的问题；超出半时间步仍为 `not_computed`。ABI/规则/组件引脚不变。
- **Examples 模板更新（7 个）**：`01_Window_Compliance.ghx`（Full、Viewpoint→Nearest Detector→Minute Standard→Minute Plot 标准链，默认 detector 3/S1）、`02_Driver_Glare.ghx`（Full、玻璃/遮挡可见）、`03_Single_Instant.ghx`（HOY 任意值半时间步最近样本说明）、`04_Face_Maps.ghx`（`disk_integration_=True`）、`05_Sky_Disc_Dome.ghx`（原 06 改名；玻璃/遮挡/Sample point 可见，Sample point 拖动说明面板；Dome `show_grey_=True`、`show_rays_=True`、`ray_density_=16`）、`06_City_Summary.gh`（原 09 改名并换用伦敦金融城 4B faceted sealed 场景：54 玻璃 + 820 遮挡 + 57,046 论文采样点，2001/51.5113/-0.0836/UTC0/min_alt 0/lowe_16，summary_only_=True，全年；保存为二进制 .gh 以控制体积）、`Template_SolverAll.gh`（Period 不接线=全年；新增 Point→Nearest Detector→Minute Standard→Minute Plot 标准链）。全部模板布局校验 0 电池/组重叠。

### 5.31.9 2026-12-20 补充：London 高密度检测点 GPU cull 容量、Stage1 小三角回退修复与 03 模板

- **GPU fused cull `times` 上限**：`GPU_TIMES_CAP_DEFAULT` 从 1 Gi（1,073,741,824）提高到安全 u32 上限 `u32::MAX - 64 Mi = 4,227,858,431`（`GPU_TIMES_CAP_LIMIT` 同步）。`times` 只是候选时间槽计数/上限守卫，不分配 times 缓冲；每个 worklist item 自带 `time_start/time_count` 并直接索引全局 sky CSR。London 4B 场景 64 测点块实测 49,545,812 items / 2,192,882,225 instants；单个高密度测点曾以 1,073,770,622 instants 触发旧 1 Gi 上限并报 `a single detector overflows the fused cull buffers (times=true)`。错误消息现附带全局 detector 索引（测试仍匹配 `single detector overflows`）。
- **legacy Stage1 `triangle_rect` 误判修复**：`gpu_cull_worklist.comp` 不再仅凭 `|scaled|<=1e-6` 就把三角映射退化为全天空；该阈值对远距离/小立体角三角也会成立，造成城市场景 worklist 虚增。现改为先用原始三角几何计算 detector 到三角平面的距离（`plane_distance <= max(1e-5, 1e-5 * triangle_span)`）判断真正近共面；仅近共面且 `|scaled|<=1e-6` 才 `full_rect`。平行微小角度边（`axis_length<=1e-6 && dot>=0`）按 CPU 语义忽略 bulge 而非全天空，反平行仍 fallback。London 64 切片事件数 2,947,572 逐项不变，items 50,005,135→49,545,812；GPU cull parity 5/5、C2 diff 6/6、CPU 全测试通过。
- **03 Single Instant 模板**：`P1_solid` 三个住宅立面 Brep 沿外法线偏移 0.01 m（1A north y=-29.99、1B west x=49.99、1C north y=-119.99），使 Surface Sampler 采样点与 Heatmap/sampler 预览不再与墙面/遮挡重合，并避免共面检测点；玻璃与 28 遮挡 `Hidden=False` 显示 context；HOY Glare 组件 `Hidden=True` 隐藏预览（`values` 等输出不变）。实测 900 点 / 43,614 事件（偏移后比旧 43,599 多 15 个合法事件）、HOY 9.77 正常。
- **01/04 测点位置核对**：P1_solid/P1_scene `facade_offset_m=0.01`，全部 907 个 P1 测点已在墙体外侧 0.01 m（如 1A north y=-29.99 vs 墙 y=-30、1B west x=49.99 vs 50、1C north y=-119.99 vs -120）；模板未再叠加偏移，04 的 Viewpoint/Nearest Detector 同源 0.01 m。
- **S2 Minute Plot 说明**：S2 逐分钟 code 4（时间>30 且亮度违规）仅落在既有 >30 min 时间通道区间内时不会扩大占用区间；只有时间通道 ≤30 min 之外的亮度违规才显示红色 code 3。01 detector 3 实测 S2：23,059 行（code1 463 / code2 22,399 / code4 197 / code3 0），S2 Window 电池 `luminance_fail=True`、`peak_B_violation=4486.75 cd/m²`。
- **本轮产物**：`dist/flare_ffi.dll` SHA-256 `b759553893db8c70ad3c3b7094aecfc3bc1f881c9e62054cb090acc03e72cda7`；GHA 三套不变（RH8 `64bfa206…` / RH820 `0778dd8e…` / RH9 `4252799e…`）；Yak 三包重打（哈希见交付报告 §10）。

### 5.31.10 2026-12-20 补充：London GPU cull 审核修复（容量安全、分片、矩形覆盖、u64 计数）

- **配置/计数安全**：`env_cap` 的默认分支现在同样夹到上限（修复单独设置 `FLARE_GPU_WL_CAP=67,108,864` 时默认 `times_cap` 变成 4,294,967,295 的漏洞）；每次提交按实际活动线程计算 64 槽过冲的动态余量 `effective_times_cap = min(user/default, u32::MAX - 64*threads)`，不再依赖固定 64 Mi；`item_attempts/time_attempts/trace_candidates/ray_queries` 在 control 中改用 64 位高低字合并，`GpuCullOutput` 对应字段为 `u64`（`GpuCullStats` 已是 `u64`，公共 ABI/FFI 结构不变）。`FLARE_GPU_DIAG=2` 的 `debug_rects` 写入按 1024 序列×4 槽与缓冲 12,288 u32 双重限界，并显式检查 `base+2 < 12288`；日志打印 prepare 资格条件与每次提交的 cap/线程/分片范围。
- **分片路径**：多检测点超限时按 detector 折半；单检测点由 `run_gpu_single_detector` 依次按全局 sequence 区间 → 首组 triangle 区间 → 全局 `sky_times` CSR 位置区间（半开 `time_start..time_end`）拆分。每个叶子提交使用全局 sequence/time 索引，不重建 PreparedScene/组/fine_flags；所有叶子成功后合并原始事件再一次性进入 Stage 3（与未拆分的排序/去重代表行逐位一致）。C2 路径按 sequence→time 拆分（无逐三角形循环）；最小单元仍溢出时显式报错，包含全局检测点、sequence/time 区间、首组与 triangle 范围、item/times/out/pair 实际预算。失败批次不读回事件、不进入 Stage 3/Summary/Face Map。
- **矩形覆盖修复与独立开关**：CPU skygrid（`mapped_cell_range`）与 GPU `triangle_rect` 对单三角形 fine-facet 候选在任何 `empty_rect` 判断前加入 `solar_half + 2*beta + 1e-4 rad` 角余量，并按三角形天顶锥检测把高度上界扩到 90°/全方位；修复 GPU 天顶/极点/反平行兜底与水平大圆分支。Stage 2 fine-facet 的 `triangle_angular_radius` 改用追踪前的检测点位置（`trace_origin`），与 Stage 3 f64 准备一致。GPU `rect_mode` 默认 0 = 保守旧规则（`|scaled|<=1e-6` 或短边轴回退 `full_rect`）；`FLARE_GPU_RECT_MODE=reduced|new|reviewed|1|true|on` 启用审核收缩规则（仅真正近共面回退）。
- **验证**：`appendices A` CPU/GPU 3 个候选（46007/46008/209918）全部保留且非全天空；CPU skygrid 10/10、vulkan 单测 9/9、pipeline 单测 33/33、GPU parity 5/5、C2 diff 9/9（含强制低 `WL/TIMES/OUT/PAIR` 分片、sequence 拆分、C2 time 拆分、four-way 与 Appendix A）。London 4B 全量一次 prepare：8,678 组 / 21,479 序列（1/2/3 阶 8,678/7,143/5,658）；37/47/55816 与 54928/54929 热点在保守旧矩形/审核新矩形与低容量下全部完成且 four-way 指纹一致；固定全城表的 64 点与独立 16/64 点切片验证见交付记录 §11。
- **补充四交付时的 P1/P2 状态**：新增 `SkyGridPrefix`（91×361 u64 times/items 二维前缀和，London 全天空 264,353 times / 6,148 items）与 64 位计数宽度审计；按真实序列负载的精确调度、full_rect 原因/一至三阶负载诊断（P1）及 C2 block 分页/混合调度/方向表分页（P2）留作后续独立工作；C2 单三角形序列仍整体回退 legacy。

### 5.31.11 1.12.4 补充五（2026-12-20）GPU 调度与共享太阳方向页

本次沿用 ABI 4 和规则 `1.11.0-r3`。变量作用于新求解。复核时使用独立进程和相同的场景、探测点顺序、反射序列表、太阳目录及求解设置。工程诊断输出使用标准错误流。安装后请核对 Solver 报告的 `Native library` 路径及哈希。

- `FLARE_GPU_CULL=cpu|gpu` 选择后端。`FLARE_GPU_CULL_ALGO=legacy` 选择逐三角形工作表。`c2` 请求旧的密集 C2，仍受资格检查。未设置时沿用原自动选择。矩形默认 `FLARE_GPU_RECT_MODE=0`，收缩方案仍须显式设置为 1。
- `FLARE_GPU_CULL_ALGO=mixed` 启用混合路径。三角形面号须为恒等映射，要求有效 CSR、单位方向与有限几何。每个检测点和序列只分配一条路径。细面片模式关闭、首组仅一个三角形、天顶射线可能穿过首组、三角形子区间或共享表无法容纳时走逐三角形路径。组级工作项保留全局序列号，Stage 2 在实际首命中处复核归属和 Möller 条件。所有子批仍按原流程合并、排序、去重并进行 f64 复核。
- 共享表按首组缓存局部轴和包围盒，每组 4 个 vec4。太阳页按 CSR 位置建树，节点用 2 个 vec4 记录方向上下界和跳转位置。默认每个非空网格按 64 个位置分叶。预算较低或设置 `FLARE_GPU_MIXED_PAGE_LIMIT=N`（正整数，测试用）时合并连续页，命中后仍按实际范围拆为最多 64 个时间位置的工作项。页表不随序列数线性复制。较少的页可能增加误选和耗时。
- `FLARE_GPU_PLAN=1` 启用逐三角形路径的负载预检，建议搭配 `FLARE_GPU_CULL_ALGO=legacy`。Rust 构造 SkyGridPrefix，GPU 复用实际矩形、判退和细面片角余量代码。按闭区间运算，跨方位零点的两段分别求和。每对返回 times、items 及其单三角形峰值。u32 饱和标志按过载处理，主机累加为 u64。估算只决定连续检测点和序列的边界，零估算也会执行。单点高负载按 Y 维拆首组三角形，每条调用独立执行时间预算，动态计数余量纳入扩展的调用数。普通溢出仍可继续拆三角形和 CSR 时间段。事件输出容量无法由矩形预知。
- `FLARE_GPU_LOAD_DIAG=1` 可独立开启预检日志，报告前缀查询、各阶序列数、首组三角形数、峰值检测点、序列、组、单对负载和矩形原因。全天空原因依次为退化、距离过短、映射异常、平面轴过短、scaled、近共面、边轴过短。天顶和水平边另列，均不必然使用全天空。预检没有可用空间、密集 C2 或混合路径生效时跳过。诊断增加读回与原子操作。测试夹具可附加 `FLARE_GPU_PLAN_RECTS=1` 读取最多 6,144 对的首个三角形矩形。
- 复原默认配置时清除上述变量。比较回归时同时记录工作量、含失败尝试的开销、原始事件与最终事件。仅对比事件条数不足以证明各列一致。分批 Summary 不能用于重建全部原始事件，也不会把不同批次的面映射自动拼为一张全城图。
### 5.31.12 1.12.4 补充六（2026-12-20）：Settings `mixed_cull_` 开关与 P1 solid 对照

- `Flare Solver Settings` 尾部新增可选布尔输入 **`mixed_cull_`**（默认 `False`，Settings 输入数 12→13）。它通过新的追加式 C FFI `flare_prepare_and_solve_v4(..., uint32_t mixed_cull, ...)` 传入每条求解；旧的 v1/v2/v3 入口保持原样（环境变量行为不变），ABI 4 不变。`SolveOptions.mixed_cull` → `GpuCullStatic.mixed_cull` → `gpu_cull::prepare`。
- 优先级：显式 `FLARE_GPU_CULL_ALGO` 仍覆盖 Settings：`mixed` 强制开；`legacy/old/0/false/off/c2` 强制关；未设置/`auto` 等则采用 `mixed_cull_`。开关为 True 时进入 C# `BaseKey()`（`mixed-cull-v1`），会生成新 `run_id`，并在报告追加 `Cull mixed: requested by Solver Settings (explicit FLARE_GPU_CULL_ALGO still overrides)`；为 False 时不改变既有缓存键。
- 默认关闭，保持原自动选择与保守矩形 0；`FLARE_GPU_RECT_MODE` 仍独立。P1 solid 验证覆盖 window 462 / driver 445 / mixed 907 三组、Full、2023 上海全年目录：legacy 与 mixed（环境变量及 Settings 路径）逐事件/Store/Summary/face_severity/原始 GPU 事件多重集 hash 全部一致；详见交付记录 §13。
- 旧画布上已经放置的 Settings 组件实例可能保留旧 12 输入；升级后重新放置即可获得 `mixed_cull_`（旧实例行为等同于 False）。

### 5.31.13 1.12.5（2026-12-20）：GPU 混合裁剪默认启用

- 产品版本升至 **1.12.5**；ABI 4、规则 `1.11.0-r3`、27 个 C# 组件、7 个模板与 `.ghuser` 不变。
- `Flare Solver Settings` 的 `mixed_cull_` 默认值由 False 改为 **True**；`SolverInputs.MixedCull` 默认值也改为 **True**，因此不连接 Settings 电池时 Solver 同样向 `flare_prepare_and_solve_v4` 传入 mixed 请求。
- 优先级保持：显式 `FLARE_GPU_CULL_ALGO` 仍覆盖单次求解设置（`mixed` 强制开；`legacy/old/0/false/off/c2` 强制关；未设置/`auto` 等采用 Settings）。关闭方式：Settings `mixed_cull_=False`，或启动 Rhino 前设置 `FLARE_GPU_CULL_ALGO=legacy|c2`。`FLARE_GPU_RECT_MODE` 仍独立默认 0。
- P1 solid window/driver/mixed 三规模此前已验证 legacy 与 mixed 逐事件/Store/Summary/face_severity/原始 GPU 事件多重集 hash 全一致（见 5.31.12 与 1.12.5 交付记录）；默认开启不改变数值规则；mixed-cull 标记仍进入缓存键，报告保持 `Cull mixed:` 行。旧画布上的旧 12 输入 Settings 实例请重新放置，以获得第 13 个 `mixed_cull_` 引脚（默认 True）。
- 手册已更名为 `docs/Flare_1.12.5_实验调用手册_Agent版.md` / `docs/Flare_1.12.5_Experiment_Invocation_Manual_Agent_EN.md`，中英文用户手册、`dist/README.md` 与 `yak/manifest.yml` 同步为 1.12.5；三个 Yak 包（rh8_38 / rh8_20 / rh9_1）与 Rhino 8/9 安装验证见 `docs/Flare_1.12.5_Delivery_20261220.md`。

### 5.31.14 1.12.6（2026-12-21）：`disk_integration_` 大椭圆足迹网格跨度溢出修复

- 修复 `DiskFootprint::mark`（`engine/crates/flare-pipeline/src/lib.rs`）：掠射反射事件可产生极大的太阳圆盘投影椭圆，原代码用 `i32` 直接计算 `(i1-i0+1)*(j1-j0+1)*(k1-k0+1)` 并与 4096 比较；整数溢出回绕成负值后可绕过 4096 格保护，随后三重循环遍历数十亿网格单元，表现为 `disk_integration_=True` 求解在接近完成后长期停滞（`disk_integration_=False` 不创建足迹索引进而正常快速结束）。
- 修复改为在 `f64` 中计算并校验有限性、网格范围、span 乘积；超出安全范围（>4096 格）或坐标越出 i32 时直接跳过该事件足迹（保持原有安全设计）；同时检查 `major_radius` 与 extent 的有限性。新增回归测试 `grazing_footprint_skips_instead_of_overflowing_grid_span`。
- 数值口径不变：事件生成/Annual/S1–S4/HOY 等核心结果不受影响；只修复 `Flare Annual Face Glare Map` 等面图在 `disk_integration_` 开启时的安全保护逻辑。`TemplateOPPO.gh`（1,520 点、全年 Full、`disk_integration_=True`）修复后求解约 2.76 s（旧 DLL 会停滞），事件 2,287,555，`disk_integration_=False` 仍为同事件数。
- 产品版本升至 **1.12.6**；ABI 4、规则 `1.11.0-r3`、27 个 C# 组件与 `.ghuser` 不变；包内 Examples 模板后续加入自包含 `TemplateOPPO.gh`（模板共 8 个）；手册、`dist/README.md`、`yak/manifest.yml` 同步。

### 5.31.15 1.12.7（2026-12-21）：Yak 打包元数据与版本同步

- 1.12.6 首次推送至公共 Yak 后，manifest `description` 因历史逐版追加达 21,610 字符（含 1.7.1–1.12.6 changelog 与内部措辞）；已发布版本不可编辑、yank 后的版本不能重新 push，因此按官方要求升级版本号重发。
- 1.12.7 将 `yak/manifest.yml` 的 `description` 精简为包简介（约 0.9 KB），并把版本号同步到产品版本：`FlareSolver.csproj` `<Version>`、C# 各电池报告头、`FlareInterop` 版本锁/错误文案、`FlareMetricsCheck` 断言、`flare-ffi` 版本串（`flare-ffi 1.12.7 (ABI 4, ...)`）、手册/文档与 8 个模板的 `FlareSolver, Version=1.12.7.0` 引用。
- 数值与接口不变：功能与 1.12.6 相同，ABI 4、规则 `1.11.0-r3`、27 个 C# 组件、8 个模板、引脚与保存格式均未变化。三个 Yak 包（`rh8_20`、`rh8_38`、`rh9_1`）重建并安装验证；1.12.6 是否 yank 由用户在 1.12.7 上线核验后决定。
