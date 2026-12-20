# Flare native engine — BUILT / SMALL-SCALE VALIDATED (v8)

**当前状态：Rust、SPIR-V 和 PyO3 已实际构建；原生模块已在 Rhino 8 CPython 3.9 内加载；小规模 GPU/CPU 逐路径对照及 GH GPU 端到端求解已通过。** 这不是百万射线或真实模型性能验证。

设备为 NVIDIA GeForce RTX 4080 Laptop GPU（驱动 581.57，Vulkan 1.4.312）。已确认 acceleration structure、ray query、buffer device address、deferred host operations 等所需能力。

## 已实际执行

- `flare-core`：4/4 Rust 测试通过；
- `flare-vulkan`：shader 经 Khronos glslang 16.6.0 编译为 SPIR-V；
- 显式 `FLARE_VULKAN_TEST=1`：3/3 GPU 测试通过，覆盖解析镜面、批不变性、空场景、取消，以及目标序列验收在各批次大小下一致（v8 新增）；
- `target_paths.comp`：显式目标射线 + 设备侧序列验收（`accept_sequences`），原始模式保留逐路径对照；已通过解析单镜、非平行双镜、平行对称双镜、混合场景、腔体和 CPU/GPU 对照。v8 起每批上传的期望序列以该批第一个目标为偏移基准（v7 及更早沿用了整次调用的绝对偏移，第二批起读越界）；
- PyO3：在 Rhino 外部 CPython 3.9 和 Rhino 进程内均成功导入并创建 Vulkan Engine；
- `flare/tests/test_gpu_cpu.py`：96 条记录的 GPU/CPU 逐路径比较通过，覆盖 constant、Fresnel 单界面/双界面、多 Mesh、批次和空场景；
- GH：CPU 和 GPU 用户对象均完成解析案例求解；GPU 报告明确为 `Backend: vulkan`，并验证缓存、归并、预览和 idle 行为。

测试记录位于 `flare/tests/gpu_cpu_results.json`、`gh_gpu_end_to_end.txt` 和 `gpu_validation_summary.json`。

## 结构

- `flare-core`：扁平场景/检测点/路径契约、材料和 Fresnel、稳定采样、SceneHandle 和 Backend trait；
- `flare-vulkan`：设备检查、常驻 BLAS/TLAS、device-local buffer、staging 读回、分批 compute dispatch 和批间取消；另有显式目标射线管线 `target_paths.comp`；
- `flare-python`：独立 `_flare_engine` PyO3 模块，不依赖 NumPy；
- `specular_paths.comp`：一次 invocation 追一条完整反向镜面路径。

太阳目录、RTree 匹配、物理光路归并、日期反查和 GH DataTree 留在 CPU/Python。

## 数值约束与浮点补偿

- 采样器镜像 `flare/sampling.py` 的整数哈希、位反转、jitter、局部坐标架和 ray ID；
- 初始起点为 `point + direction * epsilon`，`tMin=0`；几何法线朝向入射侧；
- 反射后两端都加入入射侧法线偏移；GPU 另用 `max(epsilon, hit_distance * 1e-4)` 补偿 float32 求交误差。该规则由实际近掠射自交失败驱动，并通过随后回归；
- `max_bounces` 是允许的反射次数，终止命中也记录，面槽位为 `max_bounces + 1`；
- 固定反射率、单界面 Fresnel 和 `2R/(1+R)` 双界面近似；
- 空场景走显式无几何逃逸分支，不声称执行了 GPU 光追；
- 不产生 DGP/DGI/UGR，不在 GPU 上做年度累计。

## 紧凑读回

GPU 每路径写 32 字节记录和固定步长面 ID；第一个可见命中距离复用记录头的原保留字段。PyO3 输出头为 36 字节并默认只保留有效逃逸路径：

1. `records_bytes()`：每条 36 字节，小端字段 `ray_id:u32, status:u32, hit_count:u32, hit_offset:u32, escape_xyz:3*f32, throughput:f32, visible_distance:f32`；
2. GPU 内部 `GpuPathRecord` 为 40 字节（含设备侧验收标志），PyO3 输出仍为 36 字节头；`trace_targets` 额外接收期望序列（`expected_meta` 每目标一对（偏移，长度），指向 `expected_flat`）与 `face_groups` 缓冲；
3. 每次提交使用持久 fence 等待，staging 缓冲从进程池复用（上限 8 个），不再逐次创建/销毁或整队列 idle。
4. v7 起 `timings()` 另含 `buffer_seconds`（每批输入缓冲上传与输出缓冲分配）、`assemble_seconds`（读回后的主机侧记录组装）、`submit_count`（本次追踪的 GPU 提交次数，目标追踪每批 7 次）与 `submit_wait_seconds`（其中等待围栏的时间）；模块导出 `FLARE_ABI`，`native.py` 据此拒绝同一会话里残留的旧版本模块。这些键只用于计时，不参与任何数值。
2. `hit_faces_bytes()`：变长 `u32` 数组，每项是 `triangle_faces[命中三角形]`，`hit_offset` 是元素偏移。引擎把这两个表当作不透明的 `u32`：Python 绑定上传的 `triangle_faces` 是三角形编号，`face_groups` 相应地按三角形给出平面组，Python 侧再把三角形映射回原始面。

原生结果另外保留 `total_ray_count` 和完整 `status_counts`，因此有效路径压缩不会丢失统计。`record(index)` 仅用于小样本诊断。

## 可重复构建

工具链全部位于 `D:\Flare`：Rust GNU 1.100.0、项目内 glslang 和最小 dlltool/zlib。构建封装为：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File D:\Flare\tools\build-native.ps1 -RunGpu
```

省略 `-RunGpu` 时只构建 Vulkan，不执行 GPU 测试。脚本以 `-j 1` 限制构建任务，GPU 测试使用单测试线程。产物写入 `dist\_flare_engine.v8.cp39-win_amd64.pyd`；文件已存在时脚本拒绝覆盖。原生二进制每次改动都换一个新的模块版本号（同时修改这里的文件名和 `flare/native.py` 的 `MODULE_SUFFIX`），旧文件原样保留作回滚点，因此不存在被运行中的 Rhino 锁定而写不进去的问题。

## 当前限制

- 原生场景 revision 改变时首版整体重建；材料只更新 buffer、实例只更新 TLAS 的细粒度优化尚未完成；
- Python/GH 首版为同步 trace，原生调用期间不能响应 GH 的 ESC；Rust 后端批间取消已测试；
- 尚未执行百万射线、真实模型或性能基准；
- `runtime.rs` 的通用 Vulkan 模式改编自 Foton，保留 MIT 版权；详见 `THIRD_PARTY_NOTICES.md` 和 `licenses/Foton-MIT.txt`。
