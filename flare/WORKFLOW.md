# Flare 0.6.0：Solver → Annual / HOY 工作流

## 组件关系

```text
Flare / Engine / Flare Reverse Glare Solver
    │ run_id
    ├─→ Flare / Results / Flare Annual Glare
    └─→ Flare / Results / Flare HOY Glare
```

Solver 将完整结果保存在 Rhino 进程内的 ResultStore。默认不把全部路径和事件展开成 GH DataTree。结果目前可在当前 Rhino 会话内复用；尚未实现跨重启的文件持久化。

## 原生闭环管线（0.6.0 默认）

`backend_="gpu"` 时默认 `FLARE_PIPELINE=native` + 原生太阳目录：剔除、GPU 目标追踪、候选字段评估（θ/B/severity/规则）和圆盘验收都在原生模块内完成，Python 只负责场景/输入打包与 GH 输出。

- 候选行 26 B、事件行 30 B（含双索引）；T3（1.135 亿事件）事件库约 3.4 GB，干净进程约 5.4 GB。
- `FLARE_RETAIN_CANDIDATES=auto`（默认）在累计候选 ≤1,000 万时保留候选，`solar_disk_degrees_` 改动可在毫秒级重验收；超出后自动把已保留部分验收进事件并转流式，改圆盘会透明重跑一次。
- `detail_=True` 在原生结果上可用：只取该检测点前 `top_n_` 条事件，用本次求解保存的 `sequences` 对每个 `(检测点, 时刻)` 单点重追（<5 ms/条），恢复 `hit_faces`、`escape_direction` 与 Polyline。
- `FLARE_PIPELINE=legacy|skygrid` 与 `FLARE_NATIVE_SOLAR=0` 保留为 A/B 与应急回退；`backend_="cpu"` 仍走 RhinoCommon 黄金路径。

## Solver 输入

- `_meshes`：反射与遮挡 Mesh；
- `_points`：敏感采样点；
- `_directions`：局部采样半球轴，单值或逐点；
- `_eye_directions`：观察前向，单值或逐点；启用分级时必须连接；
- `_target_ids`：敏感目标 ID，多个采样点可属于同一窗台面/驾驶员；
- `_target_types`：`window` 或 `driver`；
- `_sensor_mesh`：可选热图网格，面数必须等于检测点数且面序一致；
- `samples_`、`seed_`：粗拓扑采样数量与种子，默认 64；不再负责太阳方向命中；
- `max_targets_`：可选目标数上限，超限报错而非截断；`max_bounces_<=1` 时跳过粗采样；
- `_materials`、`_face_materials`：可见光角向反射模型与逐面索引；
- 地点、年份和 `months_/days_/hours_`：太阳目录范围；
- `time_step_minutes_`：默认 1，连续分析要求 `0 < step ≤ 1`；
- `max_bounces_`：默认 3，表示最大镜面反射次数；直射 0、单镜 1；
- `min_throughput_`、`batch_rays_`；
- `solar_disk_degrees_`：最终太阳圆盘角半径，默认 0.266°；不再使用固定 `angle_tolerance_` 做 RTree 匹配；
- `max_distance_`：用户可选的“采样点—网格”距离上限（点到三角形的欧氏距离），默认 0 表示不限；超过上限的检测点不参与剔除/追踪，Annual/HOY 中仍以显式 0 出现，报告给出跳过数量。该输入只在大于 0 时写入 `run_id` 元数据，默认 0 不改变既有指纹；
- `backend_`：`gpu`（默认）或显式 `cpu`；**CPU 仅为测试/黄金参照路径**，未设置 `FLARE_ALLOW_CPU=1` 时直接报错并提示使用 GPU；
- `engine_`：原生模块路径或目录；
- `_run`：True 计算，False 保留轻量统计。

输出：`run_id`、检测点/射线/匹配/事件数量、状态统计和报告。直射路径默认不进入反射眩光事件。

## 事件定义

对每条唯一反射光路：

```text
B = rho × E / π = path_illuminance / π
```

- `E` 为太阳直射法线照度；
- `rho` 为路径累计可见光反射比；
- `B` 单位 cd/m²；
- 不乘角向采样权重或支持样本数。

`theta` 是 `eye_direction` 与“采样点指向第一个可见反射面”的初始反向射线夹角。多镜路径不使用最后的太阳逃逸方向计算视角。

分级：

- `theta < 15°`：B<1500 可接受；1500≤B<2000 轻微；B≥2000 强；
- `15°≤theta≤30°`：B<2000 可接受；2000≤B<4000 轻微；B≥4000 强；
- `theta>30°`：可接受。

阈值使用仅用于消除浮点舍入的极小容差。

## Annual 输出

- `values`：每个检测点的轻微+强影响区间并集分钟数；
- `rule_qualified_minutes`：仅通过目标类型规则（窗台面高度角或驾驶员资格）的事件区间并集，与 values 分开；
- `slight_minutes` / `strong_minutes`：分别归并的分钟数；
- `max_B`：每点最大事件亮度；
- `target_ids` 现在遍历完整输入目标表：无事件目标显式输出 0 分钟、0 连续、`driver_prohibited=False`；
- `points` / `mesh`：与 values 同序；
- `target_ids` / `target_types`：连续规则目标；
- `over30_counts`：窗台面连续超过 30 分钟的次数；
- `max_continuous_minutes`：最长合格连续时段；
- `driver_prohibited`：驾驶员是否存在合格有害事件；
- 可选连续区间表。

### 窗台面规则

只统计轻微和强影响，且采样点指向反射源面的射线高度角满足：

```text
0° ≤ asin(initial_direction.z) ≤ 45°
```

同一目标、同一时刻的多条路径只计算一次时间覆盖。区间按日期合并，不跨夜间。连续时长严格 `>30 min` 才超标，恰好 30 分钟不超标。

### 驾驶员规则

轻微或强影响事件满足以下全部条件即不合格，无最小连续时间阈值：

- 水平视场角绝对值 ≤30°；
- 相对 eye_direction 的垂直视场角绝对值 ≤20°；
- 第一个可见反射面距离在 0–100 模型单位内（按当前使用场景解释为米）。

## HOY 输出

`_hoys` 接受 Ladybug 风格小数 HOY：

```text
HOY = (day_of_year - 1) × 24 + hour + minute / 60
```

- 每个输入 HOY 一个输出分支；
- `values`：每点该时刻**代表事件**（最差等级，平局取更大 B）的 B；B、等级、theta、ray_id、命中面全部来自同一条事件；
- `severity_codes`：0/1/2 = 可接受/轻微/强；
- `thetas`、`event_counts`；
- `sun_up` 与 `statuses`。

`computed` 但无事件和 `night` 均输出零；`not_computed` 返回空分支，避免把未计算伪装成零。当前 HOY 接口使用 `[0,8760)` 的标准年约定。

- HOY 接受范围按分析年份的日历长度（平年 [0,8760)，闰年 [0,8784)）；太阳目录只含日出后的时刻，目录未覆盖的时刻按 `night` / `not_computed` 输出，不报错；
- `run_=False` 时若 `_run_id`/`_hoys` 相对缓存已变化，输出 `STALE` 而非旧数值；
- 只有 `detail_=True` 并提供 `detector_` 时，才读取单点事件、面序列和有限 Polyline。

## 计算分工与运行时间记录

`backend_` 默认 `gpu`。GPU（Vulkan）只承担光线追踪：粗半球采样、目标射线追踪、设备侧面序列验收、BLAS/TLAS 构建。其余步骤都在 CPU 的 Python 里：场景指纹与展开、太阳目录生成、平面分组、原生场景打包、**目标方向生成**、目标打包、结果解码、太阳圆盘验收、事件与 Annual/HOY 归并。“GPU 模式”不等于大部分时间在用 GPU，实际占比以计时记录为准。

Solver、Annual、HOY 每次求解都把互斥的墙钟阶段写进各自的 `report`，并追加一行 JSON 到 `D:\Flare\.runs\timing\flare_timing_history.jsonl`（同时刷新 `<component>_latest.json`）。计时不进入 `run_id`、缓存键或任何数值结果。

| 阶段 | 含义 |
|---|---|
| `inputs`、`scene_fingerprint`、`scene_build` | 输入解析；网格指纹哈希；`Scene` 展开 |
| `catalog` | 太阳目录生成；请求范围内每分钟迭代一次 |
| `registry` | 平面分组（每次求解重新构建） |
| `engine_init` | 首次使用时的 Vulkan 设备与管线创建，每个 Solver 实例一次 |
| `coarse_trace` | 粗半球采样追踪（含解码） |
| `native_scene` | 原生场景：Python 打包 + BLAS/TLAS + 场景缓冲上传 |
| `target_generate` | 纯 Python 生成目标方向，逐（检测点 × 面序列 × 时刻）计算 |
| `target_overhead` | 每块的 ESC 轮询与进度回调 |
| `target_pack` | 目标射线与面组表的二进制打包 |
| `target_native` | 原生调用墙钟；明细含 Rust 的缓冲区建立上传、dispatch、读回、GPU 提交次数与围栏等待 |
| `target_decode`、`target_collect` | Python 解码；候选收集 |
| `acceptance` | 太阳圆盘验收与唯一路径重建 |
| `events`、`result` | 事件构建；结果入库 |
| `unattributed` | 不落在任何阶段内的时间 |

各阶段互斥，加总应接近墙钟；`overlaps` 为嵌套计数的自检值，应为 0。

读记录时注意：

- Grasshopper 在一次 Solution 里通常把组件求解两遍，第二遍命中缓存。看冷启动请用历史里 `cold_build=true` 的记录，`*_latest.json` 可能是热求解。面板上的 Solver 报告来自最后一遍，所以 Solver 会保留并显示同一 run 第一遍的阶段表，并在其上方注明本遍命中缓存与耗时；
- 报告的 `Timing log` 一行给出记录文件路径；若显示 `FAILED; 原因`，说明目录不可写等落盘失败，与 `disabled (FLARE_TIMING=0)` 的主动关闭不同；
- 缓存命中时 `target_*` 分项为 0，只记 `target_cache_lookup`；
- 记录里的 `model_tolerance` 是 Rhino 文档的模型绝对容差。它进入场景指纹和追踪 epsilon，不同容差下的 `run_id` 与耗时不可直接比较；
- `process_working_set_delta_mb` 是整个 Rhino 进程的工作集变化，不只是 Flare 占用。

环境变量：`FLARE_TIMING=0` 关闭落盘；`FLARE_TIMING_DIR` 更换目录；`FLARE_TIMING_TRACE=1` 额外记录每个阶段的起止事件；`FLARE_TIMING_TAG` 给记录打标签。`python D:\Flare\tools\summarize_timing.py` 把记录打印成阶段表。

## 精度与验证

Solver 现采用解析目标路径：

1. 把每个三角形归入平面组：共面的三角形同组，翘曲四边形的两个三角形分属两组；
2. 对每个平面组和太阳时刻，反向施加反射求出初始方向；
3. 对检测点做半球和首平面可见性筛选；
4. 发射显式目标射线，并核对实际经过的三角形组序列；
5. 最终只接受逃逸方向落入 `solar_disk_degrees_` 的路径。

单平面反射不依赖粗采样是否碰到太阳；粗采样仅用于发现两次及以上反射的组序列。

0.5.0 的目标管线：目标按时间块（默认 1024 时刻）流式生成、追踪、验收与压缩，峰值内存不随目录线性增长；候选缓存（场景/检测点/目录/粗采样键）使改视角、目标、太阳圆盘或预览只重做验收与事件归并，不重追目标；GPU 在设备侧过滤未逃逸与序列失配记录（`accept_sequences`），原始模式保留逐路径对照。解析单镜、非平行双镜、平行对称双镜、腔体、翘曲 Quad、太阳圆盘拒绝、直射排除和 CPU/GPU 目标路径对照均已验证。

### 输入网格：翘曲面自动按三角形处理

`_meshes` 可以直接接入含翘曲（非平面）四边形的网格，不需要先三角化。Solver 对每个网格这样处理：

- 每个四边形沿**较短的对角线**拆成两个三角形，与 Rhino 的 `MeshFaces.ConvertQuadsToTriangles` 完全一致；两条对角线等长时沿 A–C。每个三角形都是一个精确平面，彼此共面的三角形并成同一个平面组。
- 输入网格本身不被修改。`hit_faces`、`detail_faces` 里的面号仍是输入网格的**原始面号**，四边形的两个三角形都归属原来的面；`_face_materials` 仍按原始面指定。
- 因此同一个网格“直接接入”与“先在 Rhino 里三角化再接入”给出相同的路径和相同的年度结果（已在 Solver + Annual 组件上验证，GPU 与 CPU 均如此）。

平面网格的行为与之前完全相同：精确平面的四边形仍是一个平面组，既有平面算例的 run_id 与数值逐位不变。

报告多出一行 `Planar faces: N; warped faces handled per triangle: M`，分别是输入面中严格平面的个数和按三角形处理的翘曲面个数。

#### 需要知道的边界

- **近共面容差。** 法线夹角小于约 0.08° 且平面偏移相差不超过 1e-6 的三角形并成一组，解析方向只对组的代表平面精确。翘曲面上因此接受的路径最多偏离日心约 0.16°（合成墙实测 0.090°），在默认太阳圆盘 0.266° 之内；把 `solar_disk_degrees_` 调到 0.16° 以下可能丢掉翘曲面上的路径。精确平面的网格不受影响。
- **结果取决于拆分方式。** 翘曲四边形没有唯一的表面，拆分方式决定折痕方向，也就决定哪些精确反射存在。Flare 与 Rhino 的拆分一致，所以与在 Rhino 里手工三角化的结果相同；用别的方式三角化（例如换一条对角线）会得到不同的路径。
- **公共边上的命中。** 镜面点恰好落在两个三角形的公共边上时（例如检测点、网格线和太阳方位恰好共面的对称配置），归到哪个三角形由浮点舍入决定，CPU 与 GPU 可能给出不同的面号。合成测试里 1,128–1,755 个目标中有 10–15 条属于这种情况，两侧找到的时刻一致。真实太阳数据里出现精确命中的概率极低。
- **多次反射。** 翘曲面上两次及以上的反射序列仍依赖粗采样恰好穿过相应的三角形。
- **规模。** 平面组数最多等于三角形数，目标数随之增长；19,040 个检测点 × 全年 1 分钟的算例在当前实现下仍不可行。

#### 验证（2026-11-25，原生模块 v8）

合成双曲翘曲墙 `y = 1 + k·x·z`，100 个四边形，1 个检测点，15 个太阳方向：

| 输入 | 平面组 | 目标射线 | 找到的路径 | 与日心最大偏角 |
|---|---|---|---|---|
| 精确平面 | 1 | 15 | 15/15 | < 1e-5° |
| 亚毫米翘曲 `k=1e-4` | 52 | 780 | 15/15 | 0.090° |
| 明显翘曲 `k=2e-3`（每个三角形独立分组） | 193 | 2,895 | 15/15，与独立的逐面镜面点参考完全一致 | < 1e-5° |
| 强翘曲 `k=5e-2` | 129 | 1,128 | 15/15 | < 1e-5° |

GPU 与 CPU 逐条对照：三面翘曲墙共 3,692 个目标（每批 97 个，多批次），状态、命中面、命中三角形、透过率和出射方向全部一致，设备端验收与 Python 判定相同，最终路径相同。

组件级对照：16 个翘曲四边形、5 个检测点、60 个时刻、`batch_rays_=7`，四边形直接接入与手工三角化各跑 GPU、CPU，四次都是 6,300 条目标射线、42 条路径、42 个事件，年度输出一致。

`tools\planar_faces_diagnostic.py` 现在只用来了解网格的翘曲程度，不再是求解前的必要检查。

当前限制：未被粗采样发现的多反射序列仍可能漏检；目标路径数量随“检测点 × 组序列 × 太阳时刻”增长，但逐块流式化后峰值内存有界；全年一分钟真实模型尚未进行性能基准。传感器网格除面数校验外，报告中给出面质心与检测点的最大偏移与散布作为诊断，不强制质心重合。
