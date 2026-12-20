# Flare 1.0.1 组件引脚、连接规则与冗余输入分析

适用版本：**1.0.1**（Yak 包 `flare-glare`，11 个组件：3 个 Setup + 7 个读取电池 + 1 个工具电池）。
1.0.1 在 1.0.0（全 GPU GGX 粗糙轨道、CIE 146:2002、ABI 3）之上只做**纯性能优化**，
**ABI 3 与全部引脚不变**：T3 纯镜面 39.4 s、全拉丝 30.1 s、50/50 混合 46.7 s，T0/T2 0 ULP。
1.0.0 在 0.9.0（CIE 146:2002 失能眩光、`_target_ids` 同 ID 合并、**ABI 2**）之上新增
**全 GPU GGX 粗糙反射轨道**：Solver 第 15 入 `enable_ggx_`、`ggx`/`ggx_aniso` 材质、
B 电池粗糙面亮度、C 电池粗糙面分级、Disability 双轨归并，`flare_ffi.dll` 升为 **ABI 3**。
`enable_ggx_=False` 时镜面路径与 0.9.0 逐位一致；0.7.x–0.9.x 的 T0/T2/T3 数值证据继续有效
（T3 资源读数需按新轨道另行核对，见 `flare/tests/validation_record_1.0.0.md`）。
0.8.1 加图标（嵌入 `.gha`）；0.8.2 加 `_occluders`、`Flare Nearest Detector`、全名引脚与详细 tooltip。

---

## 1. 数据流总览

```text
  Flare Location        Flare Analysis Period (可选)     Flare Solver Settings (可选)
    4 入 / 1 出                 3 入 / 1 出                    6 入 / 1 出
        └──────────────┬──────────────┬──────────────────────────┘
                       ▼              ▼
          ┌────────────────────────────────────────────┐
          │     Flare Reverse Glare Solver  15 入 / 4 出 │
          └───────────────────┬────────────────────────┘
                   run_id（内含 SourceMeshes）
     ┌──────────────┬──────────┴──────────┬─────────────────┬──────────────────┐
     ▼              ▼                     ▼                 ▼                  ▼
  Annual          HOY             Minute Series        Face Luminance        Face Glare
  2 / 17        5 / 15                3 / 8                 3 / 3              3 / 3
                                （A：indices ─► B 的 time_index_）

  Flare Nearest Detector（工具）：_run_id + _point → detector_ / distance / point / report
```

**0.8.0 的四个体验变化**：Solver 输入 28→13；下游 5 个只读电池取消 `run_`（连上 `run_id` 即出数）；C 电池不再需要重复连网格（直接读结果里的 `SourceMeshes`）；`per_triangle_` 改成 B 电池的右键菜单项。

**0.8.2 的变化**：Solver 增加 `_occluders`（13→14 入）；新增 `Flare Nearest Detector`（点 + `run_id` → 最近 `detector_`）；全部引脚 `NickName` = 全名（不依赖 GH 的 "Draw full names"）；`_meshes`/`_occluders`/`_materials`/`_face_materials`/`_target_ids` 写详细 tooltip；求解期消息区显示阶段与已耗时。

---

## 2. 逐组件引脚

### 2.1 Flare Location（Flare / Setup，4 入 / 1 出）

| 输入 | 访问 | 语义 |
|---|---|---|
| `_year` | item | 日历年（**必选**） |
| `_latitude` | item | 纬度，北正（**必选**，[-90, 90]） |
| `_longitude` | item | 经度，东正（**必选**，[-180, 180]） |
| `_timezone` | item | UTC 偏移小时（**必选**，[-12, 14]，不做夏令时） |

输出 `location`（`FlareLocationGoo`）；组件下方 `Message` 显示 `2026 | 32.00,113.00 UTC+8`。数值越界时报错并不输出。

### 2.2 Flare Analysis Period（Flare / Setup，4 入 / 1 出，可选）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `months_` | list | 全年 | 月份 1–12 |
| `days_` | list | 整月 | 每月日号 1–31（**不是区间**） |
| `hours_` | list | 全时 | 本地小时 0–23 |
| `preset_` | item | 0 | `0` 自定义；`1` = CN 2001 二十四节气典型日（锁定 24 个精确日期，忽略 `months_`/`days_`；未设非零 `min_altitude_` 时自动 10°） |

输出 `period`（`FlarePeriodGoo`）；不接在 Solver 上就是全年全天。

### 2.3 Flare Solver Settings（Flare / Setup，13 入 / 1 出，可选）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `max_bounces_` | item | 3 | 最大镜面反射次数（≥0） |
| `samples_` | item | 64 | 每点粗拓扑采样数（>0） |
| `min_throughput_` | item | 0.001 | 累计反射率截止 |
| `solar_disk_degrees_` | item | 0.266 | 太阳圆盘角半径（0 < 值 ≤ 1） |
| `min_altitude_` | item | 0 | 最低太阳高度角（[0, 90)） |
| `time_step_minutes_` | item | 1 | 连续分析步长（0 < 步长 ≤ 1） |
| `vram_budget_mb_` | item | 0 | GPU 融合 cull 显存预算（0 = 按显存自动，1.6.0） |
| `summary_only_` | item | False | O(D) 流式汇总（1.6.0） |
| `face_map_budget_mb_` | item | 0 | 逐面图内存预算（0 = 按内存自动；1 MB = 1 M 格；超出降级为逐面聚合，1.6.2） |
| `disk_integration_` | item | False | **1.7.0**：把太阳圆盘像（椭圆）覆盖到的所有面涂色；B 电池改为逐顶点圆盘积分。关闭 = 每次采样只涂命中面（更快） |
| `curved_fine_facet_` | item | True | **1.9.0**：未归并曲面三角面元的细面片立体角守恒；可与 Summary 同开（1.11.1+） |
| `adaptive_rounds_` | item | 0 | **1.11.0**：有界方向空间加密轮数 0–4 |
| `mixed_cull_` | item | True | **1.12.4 补充六；1.12.5 默认开启**：GPU 混合裁剪；适合的密集首组走共享方向页组级路径，其余走逐三角形路径；不接 Settings 也默认 True；设 False 回到旧路径；显式 `FLARE_GPU_CULL_ALGO` 仍可覆盖 |

输出 `settings`（`FlareSettingsGoo`）；不接在 Solver 上就用上表默认值。

**`disk_integration_`（1.7.0）**：默认关闭。开启后 C 面图按每条事件的太阳圆盘像（半轴 `d·tan(solar_disk_degrees)` 与 `d·tan(...)/|cos i|`）标记周围面，B 电池按同一椭圆做逐顶点积分并把 `mesh` 输出 3×3 细分；该开关进入内容指纹（新 `run_id`），并且只在 `face map` 被采集时生效。

### 2.4 Flare Reverse Glare Solver（Flare / Engine，**15 入 / 4 出**）

| # | 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|---|
| 1 | `_meshes` | list | — | 反射网格（同时存入结果的 `SourceMeshes` 供 C 电池复用） |
| 2 | `_occluders` | list | 空 | 遮挡几何（Mesh/Brep/Surface/Extrusion），见下方说明 |
| 3 | `_materials` | list | `fresnel_single\|1.52` | 材质定义 `model\|value` 或 `tag\|model\|value` |
| 4 | `_face_materials` | tree | 全 0 | 材质索引映射（全局/每 mesh/逐面/按 mesh 分支） |
| 5 | `_points` | list | — | 检测点（**必选**） |
| 6 | `_eye_directions` | list | — | 视线前向（**必选**；只影响 θ/严重度） |
| 7 | `_directions` | list | `+Z` | 采样半球轴（粗采样与半球过滤） |
| 8 | `_target_ids` | list | `detector_<i>` | 目标标签（Annual 按其排序并打印；**C# 不做同 id 合并**） |
| 9 | `_target_types` | list | `window` | `window` / `driver`（决定验收规则） |
| 10 | `_location` | item | — | 来自 **Flare Location**（**必选**） |
| 11 | `period_` | item | 全年 | 来自 **Flare Analysis Period**（可选） |
| 12 | `max_distance_` | item | 0（不限） | 点到三角面距离上限 |
| 13 | `settings_` | item | 标准默认 | 来自 **Flare Solver Settings**（可选） |
| 14 | `enable_ggx_` | item | false | **1.0.0**：是否启用全 GPU GGX 粗糙轨道；False + `ggx`/`ggx_aniso` 材质直接报错 |
| 15 | `_run` | item | false | `true` 才求解 |

**`_occluders`（0.8.2）**：列表内任一 Mesh / Brep / Surface / Extrusion 都当作不透明挡板。实现上把遮挡三角形以 **reflectance 0** 的专用材质并入场景：路径一旦穿过它，累计吞吐量跌破 `min_throughput_` 而被截断，因此

- 检测器 → 镜面 段被挡 → 无事件；
- 镜面 → 太阳 段被挡 → 无事件；
- 遮挡体自身**不会**产生眩光事件（即使被太阳直射）。

要求 `min_throughput_ > 0`（默认 0.001；设 0 会报错）。Brep 用 Rhino 默认网格参数三角化，**精确几何请传 Mesh**。遮挡三角形会计入 `report` 的 `Source faces`/`occluder meshes`，并进入场景指纹（改遮挡 → 新 `run_id`）。

**`_materials`**：每个元素是一行定义：
- `model|value`：自动命名 `material_<下标>`；
- `tag|model|value`：自定义标签。

`model` 接受六种：

| model | 参数 | 说明 |
|---|---|---|
| `constant` | `value` = 反射率 0–1 | 固定镜面反射，无角度依赖 |
| `fresnel_single` | `value` = 折射率 | 单面空气-玻璃界面 |
| `fresnel_plate` | `value` = 折射率 | 平板玻璃双面 + 内反射级数 |
| `fresnel_schlick` | `value` = 法向反射率 F0 0–1 | **1.7.2** 镀膜玻璃：`F0 + (1-F0)(1-cos)^5`，含掠射激增 |
| `ggx` | `F0\|alpha[\|rho_d]` | **1.0.0** 各向同性粗糙（喷砂） |
| `ggx_aniso` | `F0\|ax\|ay\|angle_deg[\|rho_d]` | **1.0.0** 各向异性粗糙（拉丝） |

`ggx`/`ggx_aniso` 的 `F0` 0–1、`alpha`/`ax`/`ay` 0.005–1、`rho_d` 0–1，且 `F0 + rho_d ≤ 1`；越界或参数个数不对在输入解析阶段直接报错。粗糙材质在镜面 BVH 中按 reflectance-0 遮挡体提交，只有 `enable_ggx_=True` 才计算。**列表下标**就是 `_face_materials` 要引用的编号；`tag` 只是标签，但它参与 `run_id` 指纹。空列表 = 单个 `fresnel_single|1.52`。

**`_face_materials`**：把"面"映射到 `_materials` 下标，接受四种写法：
1. 1 个值 → 所有反射面同材质；
2. 每 mesh 1 个值（N 个 mesh → N 个值）；
3. 全部反射面的逐面值（总面数长度，按 mesh 顺序拼接）；
4. DataTree，每个 mesh 一个 branch，branch 内 1 个值或该 mesh 的逐面值。

空 = 全 0 号材质。**只作用于反射面**；遮挡网格永远使用内置的 reflectance-0 材质。

**`_target_ids`**：每个检测点的目标名（1 个共享值或每点一个），默认 `detector_<i>`。
**0.9.0 起 C# 与 Python 同语义**：同一 id 的多个检测点在 Annual 里合并成一个敏感目标——合格分钟区间先并集，再判 `over30_counts`/`max_continuous_minutes`/`driver_prohibited` 与段表；
`values`/`slight_minutes`/`strong_minutes`/`max_B`/`rule_qualified_minutes`/`points` 仍逐检测点。
同一 id 下混用 `window` 与 `driver` 会报错 `Target ID '<id>' has conflicting target_types (window vs driver).`

**`_target_types`**：`window` 或 `driver`（1 个共享或每点一个）。它在**验收阶段**决定该候选是否 `rule_qualified`（window：severity ≥ slight 且太阳高度 ∈ [0°, 45°]；driver：水平 |h| ≤ 30°、垂直 |v| ≤ 20°、距离 ∈ [0, 100] 且 severity ≥ slight），因此会改变 `rule_qualified_minutes`/`over30`/`driver_prohibited` 的结果；**不会减少求解计算量**（射线与事件照常产生与存储）。

**`enable_ggx_` 与粗糙轨道（1.0.0）**：`False`（默认）只跑镜面管线；`_materials` 含 `ggx`/`ggx_aniso` 时报
`Material '<tag>' uses rough GGX model which requires enable_ggx_ = True on Solver.`。
`True` 时镜面面仍走 1–3 次反射，粗糙面走全 GPU 的静态可见性 + 19 点太阳盘核 BRDF，结果按
`(检测点, 时刻)` 归约为四阶矩 + 反射辐照度（24 B/活跃行），只叠加进 Disability Glare。
Annual/HOY 仍只统计镜面轨道，报告首行打印方案 A 提示
`Note: N rough GGX face(s) excluded from domestic B=rhoE/pi metrics; use Flare Disability Glare for rough-surface evaluation.`
（N 为原始面数，不是三角形数）。粗糙面亮度见 B 电池、分级着色见 C 电池。

| 输出 | 语义 |
|---|---|
| `run_id` | 会话库句柄 `FLR-<24 hex>` |
| `detector_count` | 检测点数 |
| `event_count` | 反射眩光事件数（唯一路径数与之相等） |
| `report` | 版本、原生库路径、事件/粗射线/唯一路径、**终止状态计数**、平面组/序列/候选、面数（含遮挡）、太阳圆盘、分阶段耗时、会话库占用 |

已删除的输入：`_sensor_mesh`、`samples_`、`seed_`、`max_targets_`、`batch_rays_`、`backend_`、`_year/_latitude/_longitude/_timezone`、`months_/days_/hours_`、`time_step_minutes_`、`max_bounces_`、`min_throughput_`、`solar_disk_degrees_`、`min_altitude_`、`engine_`。
**环境变量保留**：`FLARE_NATIVE_BATCH_RAYS`（默认 500000）、`FLARE_MAX_TARGETS`（默认 0 = 不限）、`FLARE_RETAIN_CANDIDATES`、`FLARE_CHUNK_DETECTORS`。`seed_` 固定 0。
已删除的输出：`ray_count`、`match_count`、`status_counts`（都打印在 `report` 里）。

### 2.5 Flare Annual Glare（Flare / Results，**3 入 / 21 出**）

输入：`_run_id`（item）、`include_segments_`（item，默认 false）、`standard_`（item，默认 0：0 legacy / 1 CN_National / 2 CN_Shanghai_2024 / 3 DE_LAI；1.7.1）。
输出（21）：`values`、`slight_minutes`、`strong_minutes`、`max_B`、`rule_qualified_minutes`、`points`、`target_ids`、`target_types`、`over30_counts`、`max_continuous_minutes`、`driver_prohibited`、`segment_targets`、`segment_types`、`segment_starts`（CST）、`segment_ends`（CST）、`segment_minutes`、`report`、`max_daily_minutes`、`annual_hours`、`segment_start_true_solar`、`segment_end_true_solar`（AT）。
`standard_` 规则：CN 的 window 为**纯几何** 0–45° + 连续 30 min，driver 垂直角 `0..20°`；上海叠加 `B<2000 (θ<15°)` / `B<4000 (15–30°)`；DE_LAI 再剔除与太阳夹角 ≤10° 的事件并给出单日/全年时长。`max_daily_minutes`/`annual_hours` 只对 window 目标有值，driver 目标为 0。
已删除：输入 `run_`；输出 `mesh`（传感器网格已移除，避免永远为空）。

### 2.6 Flare HOY Glare（Flare / Results，**5 入 / 15 出**）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `_run_id` | item | — | Solver 的 `run_id` |
| `_hoys` | list | — | 分数 HOY（保持顺序与重复） |
| `detail_` | item | false | 输出单检测点明细 |
| `detector_` | item | 0 | **仅 `detail_=True` 时读取** |
| `top_n_` | item | 20 | 明细行数上限，**同时是 `paths` 折线上限** |

输出（15）：`values`、`severity_codes`、`thetas`、`event_counts`、`points`、`hoys`、`statuses`、`detail_times`、`detail_B`、`detail_theta`、`detail_severity`、`detail_distances`、`detail_faces`、`paths`、`report`。
已删除：输入 `preview_limit_`（与 `top_n_` 合并；不要折线时把 `top_n_` 设小或用 GH 的 Preview 开关）、输入 `run_`；输出 `sun_up`（可由 `statuses` 完全确定：computed→真、night→假、not_computed→真）、输出 `mesh`。

### 2.7 Flare Minute Series（A 电池，**3 入 / 8 出**）

输入：`_run_id`、`detector_`（默认 0）、`dense_`（默认 false）。
输出（8）：`times`、`indices`（→ B 的 `time_index_`）、`hoys`、`values`、`thetas`、`severities`、`event_counts`、`report`。
已删除：输入 `run_`；输出 `rows`（= 列表长度）。

### 2.8 Flare Face Luminance Map（B 电池，**8 入 / 4 出**，1.6.1 改名，1.7.0 加 `show_rays_`）

输入：`_run_id`、`detector_`（默认 0）、`time_index_`（默认 0，取自 A 的 `indices` 或 **Flare Solar Time Index** 的 `time_index`）、`colormap_`（0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo）、`use_log_`（默认 true）、`min_value_`、`max_value_`（后者 >0 时改用固定区间）、`show_rays_`（默认 false，1.7.0）。
输出（4）：`face_luminances`（dense，逐原始面峰值 B，0 = 无镜面路径）、`contributing_faces`、`report`、`mesh`（伪色副本，可烘焙）。
**视口/网格**：用结果里的 `SourceMeshes` 画伪色副本，颜色取共享 256 级色带（与 Flare Heatmap 同一 `FlareScalarColormap`），默认 log10；无路径的面为中性灰。
**口径**：镜面模型下某一时刻只有镜面方向落在太阳圆盘内的面非零，视觉稀疏是物理事实；材质（默认 fresnel 或 constant）只改变反射量，不改变这一角度选择性。
**1.0.0 粗糙面**：`enable_ggx_=True` 时同一次读取叠加粗糙面亮度（可见性 + 太阳阴影 + 同侧三判据，CPU 19 点核），喷砂/拉丝墙呈整面连续渐变；report 的 `query` 为本次读取耗时（900 面约 4–7 ms，逐 detector 缓存可见性）。
**1.7.0 圆盘积分**（Settings 的 `disk_integration_ = True` 且已重解）：改用 `flare_face_paths` 的完整路径，按太阳圆盘像逐顶点积分，`mesh` 每个原始三角形 3×3 细分（Template01：146,178 三角形 / 162,420 顶点），显示真实的 ~9.7 m 光斑；report 增加 `Disk integration: on; N reflected path(s), M vertices ...`。关闭时保持旧的逐面着色。
**1.7.0 `show_rays_`**：true 时画检测点 → 各反射点（橙/琥珀）→ 该时刻太阳中心（浅黄），在 `z=0` 截断；report 增加 `Rays: N segment(s)`。路径为 f64 主机重建（`flare_face_paths`），多反射路径完整折线显示。
（0.8.6 的“受照辐照度”通道已在 **0.8.7 回退**，恢复 3 入/3 出。）

### 2.9 Flare Annual Face Glare Map（C 电池，**4 入 / 4 出**，1.6.1 改名）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `_run_id` | item | — | Solver 的 `run_id` |
| `detector_` | item | -1 | 检测点索引；`-1` = 全部检测点取最坏 |
| `mode_` | item | 1 | `0` 全部反射 / `1` slight+strong / `2` 仅 strong |
| `colormap_` | item | 0 | 0 Inferno / 1 Viridis / 2 Cividis / 3 Turbo；`t = code / 3` |

输出（4）：`face_severities`（dense 0/1/2/3）、`contributing_faces`、`report`、`mesh`（伪色副本，可烘焙）；灰 = 无路径。
**1.6.1 面图容量**：Stage 3 各分片改为共享一张原子表，上限 128M 格（`FLARE_FACE_MAP_LIMIT` 可覆盖），Template01 的 84M 格与 50k × 900 的 45M 格均可用。
**1.7.0 圆盘积分**（Settings 的 `disk_integration_ = True` 且已重解）：每个事件把太阳圆盘像（椭圆）覆盖到的所有原始面涂上该等级，灰洞大幅减少（Template01 detector 1951：贡献面 1,016 → 1,170，洞 94 → 21，剩余为区域边界凹口）；面图内存与 `D × faces` 单元数不变，求解约 +0.5 s。report 增加 `Disk integration: on/off` 一行。
**1.0.0 粗糙面**：Pass C 的粗糙面分级按**原始面 id** 写入同一张 dense 面图（900 面墙 900 格），与镜面事件取最坏等级；`mode_` 语义不变。
**网格来自结果本身**（`FlareResult.SourceMeshes`，Solver 求解时保存的副本），不再需要 `_meshes` 连线；面数不一致只会警告并停用着色（正常不会发生）。
已删除：输入 `_meshes`、输入 `run_`；输出 `face_count`（在 `report` 里）。

### 2.10 Flare Nearest Detector（Flare / Utilities，**2 入 / 4 出**）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `_run_id` | item | — | Solver 的 `run_id` |
| `_point` | item | — | 查询点（通常是视点/相机位置） |

输出（4）：`detector_`（最近检测点的 0 基下标）、`distance`（模型单位）、`point`（该检测点坐标）、`report`（`Run/Run 内第 i/N 点/目标名/距离/坐标` + 会话库占用）。

- 检测点顺序就是 Solver `_points` 的**输入顺序**；用本电池把"视点"映射成 `detector_`，再接 HOY 的 `detail_`、A/B/C 的 `detector_`。
- 未知 `run_id` 或点无效：`detector_ = -1`，`report` 给出错误文本（不会静默输出 0 号点）。
- 线性扫描 O(N)（N = 检测点数；T3 的 2,832 点也是微秒级），结果按输入键缓存。

### 2.11 Flare Solar Time Index（Flare / Setup，**6 入 / 5 出**，1.7.0）

| 输入 | 访问 | 默认 | 语义 |
|---|---|---|---|
| `_run_id` | item | — | Solver 的 `run_id`（决定 catalog） |
| `_year` | item | 0 | 本地年；0 = 用 run 的年份 |
| `_month` | item | 1 | 1–12 |
| `_day` | item | 1 | 日号 |
| `_hour` | item | 12 | 0–23 |
| `_minute` | item | 0 | 0–59 |

输出（5）：`time_index`（可直接接 B 的 `time_index_`）、`timestamp`（ISO 本地时间）、`hoy`、`found`（该分钟是否真有样本；夜间/低于 `min_altitude_` 为 false，但仍返回最近样本）、`report`。
二分查找 run 的 catalog（80 B/样本，含太阳方向与照度）；容差 = 中位步长的一半 + 1 s。实测 2001-12-09 12:45 → **249,925**、`found=true`、Δ 0.0 min。

---

## 3. 连接规则

1. **Solver 必须最先跑**：下游都通过 `run_id` 从**进程内**会话库取结果（最多 8 条 / 4096 MB，LRU 淘汰）。被淘汰后旧 `run_id` 报 `Unknown run_id … rerun the Solver if it was evicted`。
2. **`run_id` 只在当前 Rhino 进程有效**；重启失效。C# 与 Python 组件的会话库互不相通。
3. **下游 5 个电池没有 `run_`**：接上 `run_id` 即读；输入变化自动重读（有按输入键的缓存，未变化时命中缓存）。
4. **A → B**：`indices` ↔ B 的 `time_index_`（同一目录序号）。
5. **C 电池的网格**来自结果，无需连线；`_meshes` 改动会生成新 `run_id`（新场景指纹）。
6. **HOY 明细**：`top_n_` 同时限制行数与折线数；实际折线数 ≤ 有预览的行数。
7. **单位**：B = cd/m²；θ = 度；时间 = 本地时间 ISO（无时区后缀）；HOY = 分数小时。
8. **改 `settings_` 里的 `solar_disk_degrees_`**：只要其余输入不变，走热重验收（毫秒级，`run_id` 变、事件库重建）；**重建的事件库没有面图**，C 电池需在该圆盘下重新求解。改网格/点/时间窗口/遮挡会完整重解。
9. **遮挡（`_occluders`）**：遮挡几何不参与反射；它只需挡住"检测器→镜面"或"镜面→太阳"任一段。要求 `min_throughput_ > 0`；Brep 会被网格化，需要精确边界时请先自己 Mesh。
10. **升级 0.8.x 必须重放画布组件**：引脚数量大幅变化（Solver 28→14 等），旧 0.7.x 组件实例不可用。
11. **求解读数**：Solver 消息区在计算中显示 `solving | chunk N | X.X s`，结束显示 `N events | X.XX s`；命中会话缓存显示 `N events | cached`。

---

## 4. 冗余输入 / 输出分析（0.8.0 之后）

### 4.1 已删除（0.8.0）

| 项 | 理由 |
|---|---|
| Solver `engine_`（0.7.2 已删） | 说明性文本，原生库按插件目录解析 |
| Solver `_sensor_mesh` + Annual/HOY `mesh` | 只做质心偏移诊断，不参与求解；删后下游不再有永远为空的输出 |
| Solver `backend_` | 只接受 `gpu`，无选择余地 |
| Solver `batch_rays_`、`max_targets_` | 性能旋钮/安全阀，改环境变量 `FLARE_NATIVE_BATCH_RAYS` / `FLARE_MAX_TARGETS` |
| Solver `seed_` | 固定 0（粗采样种子只影响发现完备性，默认已验证） |
| Solver `ray_count`、`match_count`、`status_counts` | 只读诊断，移入 `report` 文本 |
| 下游 `run_`（Annual/HOY/A/B/C） | 读取只需 1–40 ms，自动出数 |
| HOY `preview_limit_` | 与 `top_n_` 合并 |
| HOY `sun_up` | 可由 `statuses` 完全确定 |
| A `rows` / B `face_count` / C `face_count` | 列表长度即行数/面数 |
| B `per_triangle_` | 每次切换才用的粒度开关，移入右键菜单（随文档保存） |
| C `_meshes` | 结果里已保存 `SourceMeshes` |

### 4.2 保留但"看似冗余"

| 项 | 分析 |
|---|---|
| `_directions` vs `_eye_directions` | 不同语义：采样半球轴 vs 视线前向；墙挂传感器需要前者不等于 +Z |
| `max_distance_` | 与 `min_altitude_` 无关的几何过滤；大场景性能/正确性都需要 |
| Annual `include_segments_` | 分段表较重，按需开启 |
| HOY `detector_` | 仅 `detail_=True` 时读取（条件有效，不是冗余） |
| C `contributing_faces` | 可由 `face_severities` 统计，但省一次列表统计 |
| A `times`/`hoys`/`indices` | 同一行的三种表示，分别服务人读/Ladybug/B 索引 |
| Annual `segment_types` | 每行等价于 `target_types[segment_targets[i]]`，但区间表可独立使用 |

### 4.3 结论

0.8.0 之后**没有结构性重复输入**：C 电池的网格来自结果，Solver 只剩算法/位置/时段/安全参数。若还要更简，唯一的候选是把 `_target_ids`/`_target_types` 也并入一个"目标设置"电池（当前按用户旧习惯保留两个 list 引脚）。

---

## 5. 典型连线（最小可用）

```text
[Flare Location] ── location ──┐
[Flare Analysis Period] ───────┤（可选）
[Flare Solver Settings] ───────┤（可选）
_meshes ──┐                    ▼
_points ──┼──► [Solver 15→4] ── run_id ──► [Annual 3→21]
_eye_dir ─┘        │                    ├─► [HOY 5→15]
                   │                    ├─► [A 3→8] ── indices ──► [B 3→3]
                   │                    └─► [C 3→3]（免连网格、免连 run_，视口着色）
_occluders ────────┘（可选，挡住即无事件）

国际标准轨道（0.9.0 起；1.7.1 增加 Holladay / 单日峰值）与上面并行，共用同一个 run_id：
[Disability Glare 8→9]（age_ / lv_threshold_ / adaptation_mode_ / adaptation_Lb_ /
                        exempt_direct_sun_ / pigmentation_ / model_ → max_Lv / max_TI /
                        peak_irradiance / exceeded_minutes / exceeded_pct /
                        points / exempted_minutes / report / max_daily_exceeded_minutes）
```

"从我的视点找最近检测点"：用 **`Flare Nearest Detector`**（`_run_id` + 视点 → `detector_`）。
等价的原生做法是 GH `Closest Point`（`P`=视点，`C`=Solver 的 `_points`）取 `I`，但没有未知 `run_id` 的错误提示，也不会给出目标名/距离。
