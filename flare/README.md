# Flare Reverse Glare CPU

Flare 的独立 CPU 参考组件，不依赖 Foton、Open3D 或第三方 Python 包。宿主为 **Rhino 8 / Grasshopper 1 / Python 3**，求交使用 RhinoCommon；此后端同时是后续 GPU 实现的数值黄金参照。

## 计算路线

1. 将输入 Mesh 确定性地三角化，保留原始面 ID、Mesh 范围和逐面材料映射。
2. 每个检测点建立局部正交坐标架，自动生成均匀立体角半球样本。采样由稳定检测点 ID、样本序号和 seed 决定，与分批顺序无关。
3. 每条样本执行最近命中和镜面反射，累计 `throughput = R1 * R2 * ...`。
4. 逃逸方向通过单位球 RTree 与太阳目录匹配，并用精确夹角复核。
5. 按 `(detector_id, sun_sample_index, source_face_sequence)` 归并；同一物理键选择角误差最小的代表样本，并记录支持样本数。
6. 每条唯一光路的离散太阳贡献仍为：

   `path_illuminance = sun_illuminance * representative_throughput`

   均匀半球样本的 `solid_angle_weight = 2π/N` 和 PDF 保留在批量契约中，供未来角向积分使用；它们**不会**乘到当前离散太阳的直接法线等效照度上，也不会按支持样本数放大 lux。

晴空太阳直接法线照度模型为：

`E = 137000 * exp(-0.223 / sin(altitude))`

## 文件

- `dist/Flare Reverse Glare CPU.ghuser`：自包含 Grasshopper 用户对象；
- `dist/Flare Reverse Glare CPU.py`：同一份自包含源码；
- `flare/core.py`：显式方向黄金追踪器、材料、太阳目录和 RTree 匹配；
- `flare/contracts.py`：后端无关场景、射线和路径记录；
- `flare/sampling.py`：局部坐标架、低差异均匀半球采样和分批；
- `flare/cpu.py`：调用黄金追踪器的批量 CPU 适配器；
- `flare/reduction.py`：物理光路归并；
- `flare/runtime.py`：分域缓存与计数器；
- `flare/preview.py`：有限的有效光路预览；
- `flare/tests/`：合成测试和 GH 端到端测试。

## 在 Grasshopper 中使用

将 `.ghuser` 复制到 `%APPDATA%\Grasshopper\UserObjects\`，重启 Rhino 后在 **Flare / CPU** 分类中找到组件。也可以将发行版 `.py` 粘贴进 Python 3 组件，并按 `build_ghuser.py` 的参数清单配置。

必需输入：

- `_points`：检测点列表，每个点自动采样，无需为方向复制点；
- `_year`、`_latitude`、`_longitude`、`_timezone`；
- `_run = True`。

`_directions` 现在表示**半球轴**：可留空（全部 +Z）、给一个全局轴，或每个检测点一个轴。`samples_` 默认为每点 256；`seed_` 默认为 0；`batch_rays_` 默认为 500,000。CPU 版用于小样本正确性分析，不应把该默认值理解为 CPU 性能建议。

`_meshes` 可以为空，用于无遮挡直射测试。连接 Mesh 后，默认所有面使用材料 0。

### 材料定义

`_materials` 接受文本列表：

```text
glass|fresnel_single|1.52
plate|fresnel_plate|1.52
mirror|constant|0.92
```

也可省略标签，写成 `fresnel_single|1.52`。

- `fresnel_single`：单个空气—介质界面的非偏振 Fresnel 反射率，数值为折射率；
- `fresnel_plate`：`2R/(1+R)` 双界面近似，数值为折射率；
- `constant`：固定反射率，范围 0–1。

`_face_materials` 支持一个全局值、每个 Mesh 一个值、展开后的每个原始面一个值，或每个 Mesh 一个分支。Quad 拆成的两个三角形继承同一原始面材料和面 ID。

### 时间目录

- `months_`、`days_`、`hours_`、`minutes_` 可限制生成范围；默认全年、每小时、分钟为 0；
- 时区为当地标准时 UTC 偏移，不处理夏令时；经度东经为正，纬度北纬为正；
- `min_altitude_` 默认 0°；太阳方向采用 +Y 北、+Z 向上；
- `angle_tolerance_` 默认 1°。容差内多个太阳时刻仍分别保留，不会因方向重叠而被当成同一时刻。

## 输出

所有唯一光路输出使用 `GH_Path(detector_index, path_index)` 分支：

- `detector_ids`、`sun_times`、`sun_altitudes`、`angle_errors`、`path_gains`、`illuminances`：每个分支一个值；
- `support_counts`：归并到该物理键的角向样本数，仅作诊断；
- `representative_rays`：最小角误差代表样本的稳定 ray ID；
- `hit_faces`：该分支内按命中顺序保存 `mesh_index:face_index`；
- `paths`：仅为有效唯一光路生成 Polyline，受 `preview_limit_` 限制；空分支表示未生成预览；
- `status_counts`：所有采样射线的 `status:count` 统计；
- `report`：数量、缓存状态及分阶段耗时。

`tail_length_` 只控制逃逸段显示长度，不参与匹配；`preview_limit_ = 0` 禁用预览。预览修改不使数值缓存失效。

## 缓存与计时

场景内容、材料映射、检测点/采样参数、太阳目录和匹配/归并分别使用内容指纹。相同输入重复求解可复用追踪结果；改变太阳容差只重建匹配和归并，不重追射线。`_run=False` 保留上一次成功输出。

报告分别列出指纹、场景构建、太阳目录、追踪、匹配、预览和总时间。这些数值用于区分开销，不能将包含缓存或场景准备的总时间称为纯光追性能。

## 物理边界

`illuminances` 是每条唯一光路的**直接法线等效照度贡献（lux）**，不是太阳亮度，也不是 DGP/DGI/UGR。没有为离散时刻附加时间权重，任何求和都不能直接称为全年累积能量。

当前仅模拟镜面反射；不包含透射、漫反射、粗糙度、大气云量或 EPW 气象年变化。真实镀膜和金属材料需要校准的角向模型。

## 已实际验证

2026-11-23 在本会话的独立 Rhino 8 实例中实际运行：

- 原有 9 组 CPU 合成测试；
- 7 组契约/采样/CPU 分批测试（含近掠射回归）；
- 5 组归并/缓存/预览测试（含真实追踪后的 Quad 角向重复归并）；
- 3 组内容指纹与场景缓存测试；
- 3 组分钟步长与小数 HOY 测试；
- 16 组事件分级、角度、连续时段、驾驶员规则测试；
- 解析单镜和非平行双镜逆镜面校正测试；
- Solver／Annual／HOY 三电池的 CPU 与 GPU 端到端工作流；
- 自动半球版 GH 端到端测试，包括 64 样本、7 条/批、解析单镜、唯一光路、缓存复用、`_run=False` 保留及预览开关。

以上为小规模、单线程正确性测试，不是性能基准。结果文件位于 `flare/tests/`。

GPU 版现也已构建，并在 Rhino 内完成 PyO3 加载、96 条记录 CPU/GPU 对照及 GH Vulkan 求解。安装和限制见 `dist/README.md`，原生验证范围见 `engine/README.md` 与 `flare/tests/gpu_validation_summary.json`。GPU 首版同步执行，不把原生批间取消等同于 GH 中途 ESC 响应。
