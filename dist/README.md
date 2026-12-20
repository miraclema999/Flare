# Flare 1.12.7 / 1.12.6 / 1.12.5 / 1.12.4 / 1.12.3 / 1.12.2 / 1.12.1 / 1.11.4 / 1.11.3 / 1.11.2 / 1.11.1 / 1.11.0 / 1.10.0 / 1.9.8 / 1.9.7 / 1.9.6 / 1.9.5 / 1.9.4 / 1.9.3 / 1.9.2 / 1.9.0 — Rhino 8 / Rhino 9 发行说明

> 文档状态：1.12.7 本地交付候选（打包元数据与版本同步；功能与 1.12.6 相同）。1.12.6 已发布到公共 Yak（manifest description 过长）；1.12.7 尚未推送；实际安装与加载证据见 `docs/Flare_1.12.7_Delivery_20261221.md`。

**1.12.7（2026-12-21，核心 ABI 4）Yak 打包元数据与版本同步**

- 1.12.6 已推送到公共 Yak 后，因 manifest `description` 为 1.7.1–1.12.6 历史发行说明逐版追加（21,610 字符）且已发布版本不可编辑，按 Yak 官方规则升级版本号重发。
- `yak/manifest.yml` 的 `description` 精简为包简介（约 0.9 KB），版本同步为 **1.12.7**：`FlareSolver.csproj`、C# 各电池报告头、`FlareInterop.EnsureAbi` 版本检查、`FlareMetricsCheck` 断言、`flare-ffi` 版本串、中英文用户手册/Agent 手册、`INTERFACE.md` 与 8 个模板内嵌的 `FlareSolver, Version=1.12.7.0`。
- 功能与 1.12.6 相同：事件/Annual/S1–S4/HOY 数值、ABI 4、规则 `1.11.0-r3`、27 个 C# 组件、8 个模板与 `.ghuser` 均未改变；仅修复 Yak 包描述与同步版本号。
- 三个 Yak 包为 `flare-1.12.7-rh8_20-win.yak`、`flare-1.12.7-rh8_38-win.yak`、`flare-1.12.7-rh9_1-win.yak`，最终 SHA-256 与验证见 `docs/Flare_1.12.7_Delivery_20261221.md`。

**1.12.6（2026-12-21，核心 ABI 4）`disk_integration_` 大椭圆足迹溢出修复**

- 修复 `DiskFootprint::mark` 的网格跨度整数溢出：掠射事件产生极大太阳圆盘投影椭圆时，原 `i32` 乘积溢出成负值，绕过 4096 格安全保护后遍历数十亿网格，导致 `disk_integration_=True` 在进度约 95% 后长时间停滞。现改为 `f64` 跨度计算并校验有限性与 i32 范围，超限直接跳过足迹；新增回归测试。
- 数值口径不变：事件生成、Annual Basis、S1–S4、HOY 等核心结果不受影响；只修复面图足迹的安全计算路径。实测 `TemplateOPPO.gh`（1,520 点、全年 Full、`disk_integration_=True`）约 1.7–2.8 s 求解完成（旧 DLL 停滞），事件 2,287,555，关闭 `disk_integration_` 为同样事件数。
- 包内 8 个 `Flare Examples` 模板已用 1.12.6 组件重新生成（前 7 个内嵌程序集版本 1.12.6.0，标题 `04 Face Maps (12.6)`；新增 `TemplateOPPO.gh` 自包含 OPPO 案例，含 S2 Window 状态经 Annual Basis `detector_target_ids` 映射到 Surface Sampler/Heatmap，内置几何无需外部 3dm）；产品版本升至 **1.12.6**；ABI 4、规则 `1.11.0-r3`、27 个 C# 组件、8 个模板与 `.ghuser` 不变；手册与 Agent 手册重命名为 `docs/Flare_1.12.6_实验调用手册_Agent版.md` / `docs/Flare_1.12.6_Experiment_Invocation_Manual_Agent_EN.md`；三个 Yak 包为 `flare-1.12.6-rh8_38-win.yak`、`flare-1.12.6-rh8_20-win.yak`、`flare-1.12.6-rh9_1-win.yak`，最终 SHA-256 见交付记录。

**1.12.5（2026-12-20，核心 ABI 4）GPU 混合裁剪默认启用**

- 产品版本升至 **1.12.5**：`Flare Solver Settings` 第 13 个输入 `mixed_cull_` 默认值由 False 改为 **True**；不连接 Settings 电池时 Solver 也默认走混合裁剪（`SolverInputs.MixedCull = True`，向 `flare_prepare_and_solve_v4` 传入 mixed 请求）。适合的密集首组走共享太阳方向页组级路径，单三角形/天顶风险/子区间序列走逐三角形路径；数值口径、ABI 4、规则 `1.11.0-r3`、27 个 C# 组件、7 个模板与 `Foton-MIT.txt` 不变。
- 关闭方式：Settings `mixed_cull_=False`，或在启动 Rhino 前设置 `FLARE_GPU_CULL_ALGO=legacy|c2`（显式环境变量仍覆盖 Settings：`mixed` 强制开，`legacy/old/0/false/off/c2` 强制关）。`FLARE_GPU_RECT_MODE` 仍独立默认 0。mixed 标记仍进入缓存键，Solver 报告保留 `Cull mixed:` 行。
- 默认开启前已在 P1 solid 三规模（window 462 / driver 445 / mixed 907，2023 上海全年 227,142 个太阳样本，Full）验证 legacy 与 mixed（环境变量与 Settings 路径）逐事件/Store/Summary/face_severity/原始 GPU 事件多重集 hash 全一致（数据见下文补充六与 1.12.5 交付记录）。
- 包内 7 个 `Flare Examples` 模板（`templates/*.ghx` / `*.gh`）已用 1.12.5 组件重新生成，内嵌程序集版本为 1.12.5.0，Settings 含第 13 个 `mixed_cull_` 引脚（默认 True）。
- 中英文用户手册与 Agent 调用手册同步更新；Agent 手册重命名为 `docs/Flare_1.12.5_实验调用手册_Agent版.md` / `docs/Flare_1.12.5_Experiment_Invocation_Manual_Agent_EN.md`。包内 `misc/manuals/` 仍安装 `User_Guide_CN.md`、`User_Guide_EN.md`、`Agent_Manual_CN.md`、`Agent_Manual_EN.md`，安装后路径为 `%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\1.12.5\misc\manuals\`。三个 Yak 包为 `flare-1.12.5-rh8_38-win.yak`、`flare-1.12.5-rh8_20-win.yak`、`flare-1.12.5-rh9_1-win.yak`；本机安装与最终 SHA-256 见 `docs/Flare_1.12.5_Delivery_20261220.md`。

**1.12.4 补充六（2026-12-20，本机 Yak；1.12.5 起默认 True，见上）**

- `Flare Solver Settings` 新增尾部可选布尔输入 **`mixed_cull_`**（默认 **False**，第 13 个输入）：开启后向原生 `flare_prepare_and_solve_v4` 传入每条求解的混合裁剪请求，适合的密集首组走共享太阳方向页组级路径，单三角形/天顶风险/子区间序列走逐三角形路径；不改变数值规则。显式环境变量 `FLARE_GPU_CULL_ALGO`（legacy/c2/mixed）仍为最高优先级诊断覆盖；开启本开关会改变缓存键并在 Solver 报告追加 `Cull mixed:` 行；ABI 4、规则 `1.11.0-r3`、27 组件与引脚数量（除 Settings 12→13）、7 模板、Foton-MIT 不变。
- P1 solid 三种规模（2023 上海全年、227,142 个太阳样本、1.0 m 网格，Full）`legacy` 对 `mixed` 逐事件/Store/Summary/face_severity/原始 GPU 事件多重集 hash 全部一致：window 462 点 7,958,206 事件、基础 hash `b2e09e86c28c1606`；driver 445 点 10,047,433 事件、`315b8cf091e4bd76`；mixed 907 点 18,005,639 事件、`9c288d2427231f1f`。追加原始 GPU 事件捕获后的多重集 hash 分别为 `d8852b87212bab6a` / `4487c944ef590769` / `69315addd2562b82`，legacy、env mixed、Settings mixed 路径一致（Settings 路径在 window 462 实测一致）。
- 上一节补充五的环境变量用法仍可用；1.12.4 补充六交付时默认值为 False（1.12.5 起 `mixed_cull_` 默认 True，不连接 Settings 也默认 mixed，见本页开头），保守矩形 `FLARE_GPU_RECT_MODE=0` 仍为默认。

**1.12.4 补充五（2026-12-20，本地 Yak）**

默认保持原有自动选择与保守矩形。ABI 4、规则 `1.11.0-r3`、27 个 Grasshopper 组件及引脚和 7 个模板保持不变。调整前请完全退出 Rhino，设置环境变量后在同一环境启动新进程。

| 目的 | 设置 |
|---|---|
| 大量共面组、夹有单三角形的城市场景 | `FLARE_GPU_CULL_ALGO=mixed`，按检测点和序列选择组级或逐三角形裁剪。太阳方向页在所有序列间共享 |
| 排查旧路径的重复分片 | 同时设置 `FLARE_GPU_CULL_ALGO=legacy` 和 `FLARE_GPU_PLAN=1`。按实际天空网格前缀和预分配连续批次 |
| 查看旧路径各阶负载和回退原因 | `FLARE_GPU_CULL_ALGO=legacy` 与 `FLARE_GPU_LOAD_DIAG=1`，向标准错误输出统计，增加一次预检和读回 |
| 对照补充四 | `FLARE_GPU_CULL_ALGO=legacy`、`FLARE_GPU_RECT_MODE=0`，清除上述预检与诊断变量 |
| 恢复产品默认 | 清除本表中的所有变量。单独设置 `FLARE_GPU_CULL=gpu` 仅选择 GPU 后端 |

混合路径仍属可选优化。实际收益随模型、太阳目录与显卡变化。事件量、运行时间和总分片开销见交付记录第 12 节。包内技术说明见 `misc/INTERFACE.md` 第 5.31.11 节。

**1.12.4（2026-12-20，核心 ABI 4）** 公开 API 与 GH 输出对齐、手册环境变量节、Rhino 8.20+ 构建（数值/规则/组件/引脚不变）：

- 公开 API 对齐层：`ReadAnnualBasis`、`ReadS1Window`、`ReadS1S2Road`、`ReadS2Window`、`ReadS2Evidence`、`ReadS3Window`、`ReadS3Road`、`ReadS4Window`、`ReadS4Road`，字段名/类型/目标行序/统一状态码/域过滤/S2 证据/报告格式与当前 GH 电池一致。
- 详细层改名并保留原低层数据：`ReadAnnualDetails`（新增 `TargetIds`/`DetectorTargetIds`/`Points`；S2 通道与证据在所有 standard 下完整填充）、`ReadS4Details`（新增目标元数据，保留全部检测点未过滤行）、`ReadGeometryDetails`；旧方法名与 DTO 名保留为 `[Obsolete]` 兼容别名。
- 实验调用手册重写为 `docs/Flare_1.12.4_实验调用手册_Agent版.md`，开头新增“环境变量设置方法与可复现启动脚本”，明确 `FLARE_*` 必须在启动 Rhino 之前设置；删除未发布版本历史迁移措辞与旧 Annual/Disability 段落；用户指南第 16 章与 `INTERFACE.md` 公开 API 段同步重写。
- 新增 Rhino 8.20+ 的 `rh8_20` 兼容包（编译引用 RhinoCommon/Grasshopper 8.20 SDK，覆盖 8.20–8.37），保留 Rhino 8.38+ `rh8_38` 与 Rhino 9.1+ `rh9_1`；不构建 Rhino 8.0–8.19 / Rhino 7。
- `Flare Examples` 模板集更新为 7 个当前 1.12.4 模板：01 Window Compliance、02 Driver Glare（新增 pass/fail 点颜色显示）、03 Single Instant（Period 限定 1 月 1 日；HOY 滑块 0–24 小时；三个立面 Brep → Surface Sampler，`grid_size_` 默认 2 → 900 点、`max_points_=2000` → HOY values → Heatmap）、04 Face Maps（`Viewpoint → Flare Nearest Detector` 的 `detector_` 同时驱动 `FlareAnnualFaceGlareMap`、`FlareFaceLumMap` 与 Minute Series；`Minute Series`（`dense_=True`）`indices` → `List Item`（`time_index_` 滑块为 Index，默认 248）→ Face Luminance `time_index_`；`Minute Series.times/values` → `Flare Minute Plot`；Face Luminance Preview 默认开启、`FlareAnnualFaceGlareMap` Preview 默认关闭且两电池旁各有 Preview 说明面板）、06 Sky Disc Dome、09 City Summary、Template_SolverAll（原 Template01 改名并合并原 05/07/08/10/minimal 变体说明）。**全部 7 个模板的 P1 主塔南/东玻璃立面均使用 1.0 m 细分面板（6,400 四边形）**，不再使用最简 2 面玻璃网格。Solver 模板测点用 `P1_solid.3dm` 真实全量绿/红点（462/445），输入预览隐藏，布局按实际 bounds 校验 0 电池/组重叠；并修复改变 period/settings 后 `_run=False` 仍显示旧 run_id 的缓存问题。
- **组件改名**：`FlareFaceGlareMap`（Flare Face Glare Map）更名为 `FlareAnnualFaceGlareMap`（Flare Annual Face Glare Map），GUID/引脚/功能不变；tooltip 与 04 模板说明面板提示右键 Preview 可切换其伪色显示（`FlareFaceLumMap` 同理）。
- **Face 图预览与圆盘渲染修复**：`Flare Face Luminance Map`、`Flare Annual Face Glare Map`、`Flare Heatmap` 重写 `ClippingBox`，把自身绘制网格（及射线）的包围盒并入 GH 预览深度范围；Face Luminance 的圆盘积分改为每个反射路径叠加 24 扇区 × 4 环（97 顶点）的圆形/椭圆太阳圆盘片（场景保持中性灰），不再依赖 3×3 逐三角形顶点场，无需为“变圆”继续细分求解网格。04/Template_SolverAll 实测开启 `disk_integration_` 并重解：580,259 事件、6,428 源面，Face Luminance `1 reflected path(s), 97 vertices in tessellated solar-disc patches`（detector 0，1 月 1 日 12:00），04 的 `FlareAnnualFaceGlareMap`（detector 0）贡献面 221（disk off）→ 283（disk on）。
- **状态更新/缓存一致性修复**：Solver `BaseKey` 补入 `enable_ggx_`（此前切换 enable_ggx 可能复用旧 `run_id`）；Face Luminance/Face Glare 缓存命中时恢复预览网格、包围盒与射线，空/错误时清空缓存与预览；HOY / Minute Series / Nearest Detector / Sky Probe 空结果清空缓存与旧预览；03 模板默认 grid 2 实测改 grid 3→2 时 Solver `run_id`、HOY values 与 Heatmap 网格均随新 run 更新。
- **手册随 Yak 包安装**：包内 `misc/manuals/` 同时包含中文/英文用户手册与 Agent 调用手册（`User_Guide_CN.md`、`User_Guide_EN.md`、`Agent_Manual_CN.md`、`Agent_Manual_EN.md`），安装后位于 `%APPDATA%\McNeel\Rhinoceros\packages\<rhino>\Flare\1.12.4\misc\manuals\`；源文件为 `docs/Flare_User_Guide_CN.md`、`docs/Flare_User_Guide_EN.md`、`docs/Flare_1.12.4_实验调用手册_Agent版.md`、`docs/Flare_1.12.4_Experiment_Invocation_Manual_Agent_EN.md`。
- 产物（含 2026-12-20 平面组 C2 与近共面修复重构建）：`dist/flare_ffi.dll` SHA-256 `b759553893db8c70ad3c3b7094aecfc3bc1f881c9e62054cb090acc03e72cda7`；`dist/FlareSolverRH8.gha` `64bfa206dfaabbc233b5f518c6435c404a1fc84b2a9b7fb6d397a360e899179e`；`dist/FlareSolverRH820.gha` `0778dd8eb6982b2417f1f1839ff3821bbf6e977a7ec5f234f08ae152e6e50cab`；`dist/FlareSolverRH9.gha` `4252799edb3afb9c78cd1684a1b8a1f0750bc1232766f2bab4c7eddfb5ab8107`；Yak 包哈希见 `docs/Flare_1.12.4_Delivery_20261220.md`。详见该报告。

- **性能与稳定性补充（2026-12-20，ABI 4 / 规则 `1.11.0-r3` / 26 组件与引脚不变）**：GPU 融合 cull 增加平面组 C2 路径（按 SkyGrid 行分块、预计算反射方向区间并与首反射组 AABB 做保守相交；资格不满足、天顶风险或 `FLARE_GPU_CULL_ALGO=legacy` 时回退 legacy），1.0 m P1 场景实测 window 462 summary items 49,765,404→170,675、times 1,867,587,046→10,812,094、solve 6.82→3.41 s；driver 445 7.87→3.75 s；mixed 907 14.41→7.32 s；所有同场景 legacy/C2 事件与输出哈希逐位一致。修复近共面检测点导致 Stage 1 `triangle_rect` 退化到全天空的根因（`|signed_distance| <= near_zero*denom_epsilon`）；新增每线程 pair time budget（`FLARE_GPU_PAIR_TIMES_BUDGET`，默认上限 128 Mi；超限显式报 `pair_budget=true`，不静默截断）、有限 fence 轮询与 poisoned 保护（`FLARE_VK_FENCE_TIMEOUT_SECS`，默认 60 s）、`FLARE_GPU_PROGRESS` 逐批/阶段日志与 GPU 时间戳；新增 `FlareCullInfoV2` / `flare_events_cull_info_v2`（旧 `FlareCullInfo` 保留）和 Solver 报告 `Cull detail:` 行。默认 auto cull 现在优先 GPU 融合（包括 1–63 点诊断切片，旧的 <64 CPU 阈值可用 `FLARE_GPU_CULL_MIN_DETECTORS=64` 恢复）；C2 方向包围表上限改为自适应：默认有效 GPU 预算的 10% 夹在 32–512 MB，`FLARE_C2_BOUNDS_MB` 可显式覆盖（1–1024 MB 并按显存/预算夹紧）。


- **城市模板 GPU cull 容量与 03 模板补充（2026-12-20）**：GPU 融合 cull 的 `times` 计数上限从 1 Gi 提升到安全 u32 上限（`u32::MAX - 64 Mi = 4,227,858,431`），解决伦敦 4B 高密度单体测点 `a single detector overflows the fused cull buffers (times=1073770622)` 的误报（64 测点块实测 49,545,812 items / 2,192,882,225 instants）；同时修复 legacy Stage1 `triangle_rect` 将小立体角远三角误判为共面而回退全天空的问题（`|scaled|<=1e-6` 仅在原始几何近共面时触发，平行微小边不再 `full_rect`），London 64 点切片事件数 2,947,572 保持不变、worklist items 50,005,135→49,545,812。模板 03 Single Instant 的 3 个立面 Brep 沿外法线偏移 0.01 m（采样点/Heatmap 预览不再贴墙），玻璃与 28 遮挡可见，HOY Glare 组件 Preview 隐藏（输出不变）；01/04 的 P1 测点经核对已位于墙外 0.01 m（`facade_offset_m=0.01`）。
- **London GPU cull 审核修复（2026-12-20 补充四，ABI 4 / 规则 `1.11.0-r3` / 组件与引脚不变）**：修复 `env_cap` 默认分支绕过上限与 `FLARE_GPU_DIAG=2` debug_rects 越界；提交前按实际活动线程计算动态 times 计数余量（64 检测点×21,479 序列时有效上限 4,206,989,311）并把 attempts/候选/射线计数改为 32+32 位高低字 64 位累计；新增 `detector → sequence → 首组 triangle → sky_times CSR 时间区间` 无损分片（单检测点合并叶子事件后一次 Stage3/去重，失败批次原子作废；最小单元显式报错含全部范围/预算；C2 按 sequence/time 分片）。CPU/GPU `triangle_rect` 对 fine-facet 加入 `solar_half+2β+1e-4` 角余量并处理天顶/极点/水平大圆/反平行兜底，Stage 2 fine β 改用检测点 origin；默认仍为保守旧矩形（`rect_mode=0`），审核收缩规则由 `FLARE_GPU_RECT_MODE=reduced|1` 显式启用。London 全量准备 8,678 组 / 21,479 序列；热点 37/47/54928/54929/55816 与 low-cap/OUT/WL/PAIR 显存档均完成且 four-way 指纹一致；独立 16 点切片 580,665 事件（与历史一致），64 点切片 2,947,581 事件（较历史 +9，来自新增的地平线/天顶细面片覆盖，已由 Stage3 f64 接受）；固定全城表前 64 点事件 3,172,651 与两矩形模式/分片一致。新增 `SkyGridPrefix` 91×361 CSR 二维前缀和（London 全天空 264,353 times / 6,148 items）与 u64 统计宽度；补充四交付时尚未提供精确负载调度与混合裁剪，补充五的启用方式见本页开头。详见 `docs/Flare_1.12.4_Delivery_20261220.md` §11。
- **HOY 与 Examples 模板补充（2026-12-20）**：`Flare HOY Glare` 改为半时间步最近目录样本匹配（1 分钟目录 ±30 s，修复 9.77 等中间值无输出；重复样本保留），`matching_times`/明细同步；模板集更新为 01 Window Compliance（Full + Minute Standard/Plot 标准链，detector 3/S1）、02 Driver Glare（Full、几何可见）、03 Single Instant（HOY 最近样本说明）、04 Face Maps（`disk_integration_=True`）、05 Sky Disc Dome（原 06 改名；几何/采样点可见+拖动说明；Dome show_grey_/show_rays_=True、ray_density_=16）、06 City Summary（原 09 改名；论文伦敦金融城 4B 54 玻璃+820 遮挡+57,046 采样点，2001/51.5113/-0.0836/UTC0/min_alt 0/lowe_16，summary_only_=True，Full-year；二进制 .gh）、Template_SolverAll（Period 不接线=全年；新增 S1–S4 Window Minute Standard/Plot 标准链）。
- **1.12.4 可视化补充（2026-12-20）**：4 个 S 电池新增尾部 `target_segments_`（与 `include_segments_` 同时 True 时 `segment_*` 按 Annual Basis target 行输出树；tooltip 明确段表为 QUALIFIED 合格连续段，不是仅失败段）；新增 `Flare Minute Standard`（10/7，读时计算单检测点 S1–S4 Window 逐分钟合规序列，不改变 Solver 速度/结果；含 S4 参数与直射太阳豁免）并将 `Flare Minute Plot` 升级为 9 入标准合规模式（`_standard_series_`，自动标题/图例/配色/report）；组件数 26→27。详见 `docs/Flare_GPU_Event153_NearCoplanar_RootCause_20261220.md`、`docs/Flare_Performance_PlaneGroupCull_Implementation_20261220.md`。

**1.12.3（2026-12-19，核心 ABI 4）** UI 分组与 tooltip/接口文案刷新（数值、规则、组件与引脚不变）：

- Results 子类在 Grasshopper 功能区按功能分三段（段间有分割线）：合规判定（Annual Basis + S1–S4 + S2 Evidence）、时间/测点读取（HOY + Minute Series + Nearest Detector）、表面图（Face Glare + Face Luminance + Heatmap）。
- 更新 Solver 描述/`_target_ids`/`enable_ggx_`、Settings 类型说明与 `summary_only_`/`min_throughput_`、HOY 报告、Face Luminance `time_index_`、分面/流式提示等旧 Annual/Disability 组件措辞；同步修正使用手册/接口文档的计数器与 Annual Basis `total_minutes` 名称。
- 产物：`dist/flare_ffi.dll` SHA-256 `a51ffbf229a26a313cdfa219e2dc9ba36cb85a7173c6e62f848d7d250f6e279b`；`dist/FlareSolverRH8.gha` `ba7b1f5ca334db9118afbdad02298bf36bd2148d6770076733d58f443225c4be`；`dist/FlareSolverRH9.gha` `8113fec1bdef4decca1e259199e3921448c40f456631cf4ae68380ab10440b84`。ABI 4、规则 `1.11.0-r3`、26 组件/全部引脚与阈值不变。详见 `docs/Flare_1.12.3_Delivery_20261219.md`。

**1.12.2（2026-12-19，核心 ABI 4）** 读取侧性能优化（数值、规则、组件与引脚不变）：

- 新增追加式 `flare_annual_bundle_v1`：一次 Annual 核心分析同时产出年度结果/extras、assessment、按需 S2 通道与证据；旧入口保持兼容。
- `include_segments_=false` 不再先做一次段数查询；S1/S3 电池读取跳过独立的标准2证据扫描；S2 电池一次标准2分析同时得到通道、证据与判定。
- `AnnualBatteryData.Read` 增加 per-run 只读 bundle 缓存，S1 Window / S1+S2 Road、S2 Window / S2 Evidence 等共享结果；`FlareReaders` 公开读取同样改走 bundle。
- FFI 单元测试确认：旧 S1 assessment 需 4 次 Annual 分析、旧 S2 assessment 需 3 次；bundle 下 S1/S3 电池（无 S2 证据需求）与 S2 电池均只需 1 次，公开 Full/S1/S3 assessment 降至 2 次；S1/S2/S3 三电池默认无段表由 16 次扫描降为 3 次（同一 run 的 S1/S2 组件间缓存可继续复用）。按用户 1020 点/78,485,585 事件截图的单次扫描量级估算，三电池合计约从 61.4 s 降至 13 s 量级（实机重跑确认）。
- 产物：`dist/flare_ffi.dll` SHA-256 `6fa3a042ad4c7f04f6021bd3f9b92b580ec7cd16c7c015a9d1a8aa3a6b6f016e`；`dist/FlareSolverRH8.gha` `7242fde8db4105ec658bf7d7a7da580ffba385b296f5a4b4d9471a6ddcfe7da4`；`dist/FlareSolverRH9.gha` `501012acf17d327d68a431c59759d1d68088fa1e03fb44475b9f6908fd078695`。ABI 4、规则 `1.11.0-r3`、26 组件/全部引脚与阈值不变。详见 `docs/Flare_1.12.2_Delivery_20261219.md`。

**1.12.1（2026-12-19，核心 ABI 4）** 正确性修复 + CPU Stage 3/accept 性能优化：

- **正确性**：Summary-only 的 S2 最不利事件检测点编号恢复全局 id（块内局部重编号不再外泄）；被跳过检测点初始化为显式“无事件”行（`pass=1`、`evidence_available=true`），不再被评估误读为 FAIL，覆盖不完整仍将 PASS 降为 UNKNOWN。`receiver_normals_` 空输入现在在求解入口物化为逐点 `_directions`/轴回退，Full/Summary 的 S4 投影恒定可用且与缓存键一致。GPU 求解路径补齐 `max_angle_error`，新增追加式 `flare_events_stats_availability_v1` 位掩码（`FLARE_STAT_STATUS_COUNTS/SEQUENCE_REJECTED/MAX_ANGLE_ERROR`）；GPU fused 未采集的状态/序列拒绝字段在报告显示 unavailable 而非误导性 0。
- **性能**：`accept_parallel` 每块只校验一次；Stage 3 无重复严格递增时所有权直通（不重建/复制）；dense pending 面索引在太阳盘积分关闭时缩成 4 B 原始事件行号并支持并行绘制；GPU 事件按检测点桶并行排序（严格递增 chunk_ids 路径）；接受后按 exact 容量分块合并（并行列拷贝，消除反复 Vec realloc/拷贝）；检测点视框/接收法向/细面片几何按检测点/三角形缓存复用，共享 elevation/θ_sun/S2 档位与单个水平角 atan2；S2 证据并行归并（保持 `supersedes` 确定性）；`EventStore` 单次范围校验+计数、检测点/时刻有序快速索引。规则阈值、数值口径（差分测试逐位/逐列验证）、ABI 4、规则 `1.11.0-r3` 与 26 个组件/引脚均不变。
- **观测性**：新增可选 `FLARE_SOLVE_PROFILE=1` 与 `FLARE_CHUNK_TIMING` 子阶段剖析；`FLARE_STAGE3_THREADS` / `FLARE_ACCEPT_THREADS` 可调线程数（默认仍 8，实测 8 线程最优）。`FLARE_CHUNK_TIMING` 的 `accepted` 现在记录实际太阳盘接受后的入库行数（而不是 Stage 3 候选数）。
- 固定 `dist/flare_ffi.dll` 与 RH8/RH9 GHA 已提供；安装产物见下方 1.12.1 段。1.12.0 的组件 UI 重排仍首次在本机包中体现（见 1.12.0 段）。

**1.12.0（2026-12-19，核心 ABI 4）** 重做未发布插件的 C# 合规 UI（不保留旧组件兼容）：

- 删除旧 `Flare Annual Glare`（`standard_` + 54 输出）与旧 `Flare Disability Glare`；新增 **7 个 S 电池** + **`Flare Annual Basis`** + **`Flare S2 Evidence`**：`Flare S1 Window`、`Flare S1/S2 Road`、`Flare S2 Window`、`Flare S3 Window`、`Flare S3 Road`、`Flare S4 Window`、`Flare S4 Road`。C# 组件总数 19 → **26**。
- S1–S3 判定电池统一 `status`：`0=PASS`、`1=FAIL`、`2=NOT_APPLICABLE`、`3=UNKNOWN/INCOMPLETE`，`pass` 仅在 `status==0` 为 True；保留完整 `Flare Annual Basis` 行序，域外行保留并标 N/A（S4 域外数值为 NaN，`projection_status=-1`）。S4 按决定**不输出 pass/status**，只给测量值。
- `Flare S1/S2 Road` 合并两标准相同的驾驶员禁止规则（|h|≤30°、垂直 0–20° 上仰、severity≥slight、有限首跳距离、跨日连续）；`Flare S3 Road` 保持道路 FBA 独立口径（`L_spec > 30,000`），并单独列出原生全检测点 `noexempt_*` 保守诊断，不混入道路判定；`Flare S3 Window` 用 10° 太阳掩膜后的日/年累计派生 LAI 时长 verdict（原生 `standard=3` 的 `EvaluationVerdict` 仍为 Unknown）；`Flare S2 Evidence` 保留 S2 最不利事件/峰值/面号/LST-AT/最不利段明细。
- `include_segments_` 的语义在 tooltip 与文档写明：只控制是否发布本电池域内目标的连续段表 `segment_*`（默认 False 时为空，减少构建/接线），**不改变** `status`/`pass`/`over30_counts`/`max_continuous_minutes` 等任何非段输出；Summary-only 不保留段，即使 True 也为空，导出段表需 Full。S4 无段表输入。
- 数值/规则/公开 API 保持 1.11.4 口径：S1–S4 阈值、S2 OR、S3 10° 掩膜/FBA、S4 CIE/Holladay、strided Annual API、规则版本 `1.11.0-r3` 与核心 ABI 4 不变；1.11.2 覆盖修正、1.11.3 strided 读取与 1.11.4 face map 性能修复均包含。

**1.11.4（2026-12-19，核心 ABI 4）** 修复流式求解的 per-chunk face map 性能瓶颈：

- Stage 3（GPU fused）与 CPU 分支改为 chunk 级本地 face map（`chunk_detector_count × face_count`），只把本 chunk 的检测点行合并进全局 `face_severity`；不再为每个 64-detector chunk 分配、清零并扫描全局 `D × F` 原子表。54,594 × 89,316 场景下，旧实现每 chunk 触碰约 48.8 亿 cell，新实现每 chunk 约 570 万 cell。
- 待绘制 face 事件改为内联 `[u32; 4]` 定长数组，消除逐事件堆分配；GPU Stage 3 事件原地排序，避免整块复制。
- 修正 GPU Stage 3 face map 绘制把 legacy `accept_limit_deg=-1` 哨兵误当限值而跳过绘制的问题；现在按 `solar_disk_degrees+1e-5` 解析，与 acceptance 一致。
- face map 布局/语义、光学事件/Annual/S2/S3/S4/group-minute 结果、规则版本 `1.11.0-r3`、ABI 4 与全部组件引脚不变。

**1.11.3（2026-12-14，核心 ABI 4）** 修复公开 Annual/S2/S3 的 strided 读取：

- `ReadAnnualWithStandardStrided` 保持正式 stride=1 合规语义，传 `timeStride > 1` 明确报错；新增 `ReadAnnualWithStandardExploratoryStrided`，在 Full EventStore 上真正按 `catalog_index % stride == 0` 抽稀并重算 S1/S2/S3（时长、`max_continuous_minutes`、`over30_counts`、`s2_time/luminance/pass`、S2 峰值与最不利证据、S3 `max_daily/annual_hours`）。
- 原生 `flare_annual_assessment_v1` 真正使用 requested stride（Full 下 `EffectiveTimeStride == RequestedTimeStride`）；stride=1 与 1.11.2 一致；Summary 仍拒绝 stride>1。S2 证据基于抽稀子集重建，不混用全样本口径。
- 规则版本仍为 `1.11.0-r3`；S1–S4 阈值、光学求解、材料/几何/采样、ABI 4 与全部组件引脚不变。旧 1.11.0 的 Exp.2b 常值结果需按 1.11.3 重算。

**1.11.2（2026-12-14，核心 ABI 4）** 修正相位偏移 AT 目录的小时覆盖裁剪回归：

- 1.10/1.11 的 `catalog_coverage_interval` 对每个采样都按本地整点裁剪；AT 目录的本地时间戳带相位偏移时，每个整点被切出秒级空隙，S1/S2 连续段被错误封顶在约 60 min，目录覆盖分钟也偏小。
- 1.11.2 仅在没有下一个选中采样截断标称区间时应用小时/日重启裁剪；连续 AT 网格跨本地整点时保持无缝衔接。0.7 min 等分数步长目录仍按小时重启裁剪（86 tick/小时 = 60 min）。
- 影响 Annual/S2 连续段、Disability 覆盖分钟、group-minute v2 `covered_minutes` 与 `flare_catalog_coverage_v1` 侧车；S1–S4 阈值、光学求解、材料/几何/采样、规则版本 `1.11.0-r3` 与核心 ABI 4 不变。受影响的旧 1.10/1.11 结果需重新求解。

**1.11.1（2026-12-13，核心 ABI 4）** 允许 Summary+fine 同时运行：

- `summary_only_=True` 与 `curved_fine_facet_=True` 不再被 C# 强制转 Full；原生 O(D) 路径直接携带 fine 的 `fill`/coverage，返回逐检测点/逐目标年度聚合。
- 不新增 Settings 引脚；`retain_candidates_=1` 仍转 Full。Summary+fine 为 aggregate-only：逐事件路径、完整段表、group-minute 导出、共享 target 证据、自定义 Disability 组合和 `time_stride>1` 明确不可用。
- Solver 报告新增 `Storage mode: ... + fine facets`、`Fine facets: on ...`、`Summary+fine: aggregate evidence only ...`；结果对象记录 `IsSummaryOnly=true`、`CurvedFineFacet=true`、`SummaryFine=true`。
- 原生 T18 扩展为 64/5001 点的 Full+fine vs Summary+fine 逐字段对照（geometry、4 个 Annual 标准、7 个 Disability 预设、S1/S2/S3/S4 关键字段、fine_fill）。
- 规则版本仍为 `1.11.0-r3`；S1–S4 阈值、太阳盘、材料、几何、采样不变。核心 ABI 4 不变。

**1.11.0（2026-12-13，核心 ABI 4）** 闭环 R3 诊断、评估状态、自适应采样与精确验收：

- **可选诊断**：容量有界的采样器记录 `generated/traced/sequence_matched/valid_fields/unique/disk_accepted/stored/summarized` 与逐事件证据；默认关闭，启用用 `FLARE_TRACE_SAMPLE*`。修复 CPU fine legacy 计数与 GPU 字段标签。
- **年度评估**：新增 `flare_annual_assessment_v1`（规则 `1.11.0-r3`），一次返回适用性、覆盖/判定状态、S2 两档峰值、按 **B/限值最大** 选出的最不利事件（含原始面、LST/AT 时刻、连续段）和接受/保留/汇总会计；Annual 尾部追加 27 个标量输出，旧 0–26 不动。
- **自适应采样**：Settings 第 12 输入 `adaptive_rounds_`（默认 0，0–4）。0 与 1.10.0 逐位兼容；启用后基线前缀不变、追加独立批次、小面定向探测，预算耗尽返回有效结果 + Incomplete，不冒充收敛。
- **覆盖语义**：group-minute v2 新增 `.coverage.csv` 与 `.run.json`，Python 自动发现并校验 SHA-256，区分无采样/未选择/计算零/仅 rough；rough-only 写 Unsupported 而非伪零。
- **实测修复**：T16 发现粗糙面可见性 pass 的 f32 端点自遮挡，按 50 m 距离可丢失约 1–2% 面元能量，已改为相对 1e-5 端点余量；精确 10° 太阳遮罩边界改为与朝向无关的余弦比较。
- 发布前回归：core 125、FFI 49（1 ignored）、pipeline/geometry/GGX 全绿，Python 7 项；真实 DLL 的 C# 公共读者、group-minute 侧车与 RH8/RH9 Yak 安装均复验。

**1.10.0（2026-12-13，核心 ABI 4）** 完成 R3 正确性升级：

- GGX 面图索引与 Aggregate 修复、候选列校验、跨 shard 结构键去重、GPU 索引/dispatch 能力检查；普通 GPU 镜面由重复 2 条恢复为与 CPU 相同的 1 条。
- S1/S2 driver 取消首跳 100 m 上限（legacy 100 m 保留）；S3 固定受体解除 CN 仰角门；S2 保持有符号仰角和时间 OR 亮度。
- 整数微秒覆盖裁剪、独立 AT 采样、raw/net/exempt 逐时刻聚合；旧 `max_daily_exceeded_minutes` 改为 net，raw/exempt 另列。
- Summary S2 六字段、GH S2/S4 尾部新引脚、`receiver_normals_` 投影和独立 Holladay 矩。
- **group-minute v2**：逐时刻峰值/加权均值、覆盖状态与 NaN-for-missing；旧 50 列 v1 冻结。新增 `ExportGroupMinutesV2`、`materialize_dense_v2` 和 `materialize_month_hour_v2`，不再把未采样白天当作零事件。
- **PR7 采样与性能证据**：双镜/三镜、双后端、三种子和 16–1024 粗样本建立精确参照；有序 Stage 3 改为结构键相邻归并，100 万行微基准的排序+去重由约 378 ms 降至 148 ms。16 样本仍可漏检，不能把 64 样本当作所有场景的收敛保证。

**1.9.8（2026-12-12，ABI 4）** 修正上海敏感建筑 S2：

- S2 不合规改为**时间违规 OR 亮度违规**：连续滞留时间超过 30 min，或任一事件亮度达到相应分档限值。合规为二者同时满足，连续 30 min 本身不违规，亮度恰好等于 2000/4000 即违规。
- 亮度分档使用**命中点 → 检测点的反射光仰角**（`EventGeomMeta.theta_elev_deg`），不再使用观察视角；0–15° 为 2000，15–30° 为 4000，30° 以上不臆造亮度限值。
- 新增 `FlareAnnualS2BuffersV1` / `flare_annual_s2_v1`：`s2_time_fail`、`s2_luminance_fail`、`s2_pass`、`s2_time_max_cont_min`、适用角内峰值、违规峰值。旧 `FlareAnnualStandardBuffers` 布局不变；核心 ABI 仍为 4。
- 窗立面 S2 不应用 S3/S4 的直射遮蔽/豁免；广场和驾驶员不套用敏感建筑亮度表。旧版 S2 结果、FSR/FAR/κ/Spearman 和图件需由主研究会话全量重算，不能混用。
- 新增长时低亮、短时高亮、阈值/分档边界、多面板同刻、跨夜、遮蔽不豁免和视角/仰角分离回归测试。

**1.9.7（2026-12-12，ABI 4）** 将 Dome 射线改为按连通彩色/灰色区域采样：

- 每个连续彩色区/灰色区独立生成射线；即使一个很大的源面只有一小块彩色或灰色区域，该区域也不会被大面稀释。
- `ray_density_` 新语义（默认 0，范围 0–16）：0 = 简化区域轮廓角点；1 = 区域面积重心 1 点；n ≥ 2 = 该区域 n 个近似均匀采样点。区域采样不再按源面轮廓/边点，也不随 `subdiv_deg_` 改变。
- `show_grey_` 控制灰色区域及灰色射线：False 跳过，True 显示；`deg45=True` 扩大灰色区域时灰色射线同步扩大。
- 原生 ABI 4 不变。

**1.9.6（2026-12-12，ABI 4）** 修正 `deg45` 的物理口径与灰色射线：

- `deg45` 现在按**命中点 → 检测点**的真实入射仰角（0–45°）筛选，而不是反射天空方向的 Z；倾斜幕墙不再被误当成天球 45° 边界。1.9.5 的竖直面碰巧正确，倾斜面会错。
- 所有能反射到天空但不满足彩色条件的区域仍保持中性灰（含太阳带内/带外），不会从 `facade_mesh` 或预览中消失；灰色区域随 `deg45` 筛选扩大。
- `show_grey_=False` 时 `show_rays_` 只画彩色风险射线，True 时才画灰色射线；灰色射线按**每个采样点**判定，与灰色区域同步扩大。
- 原生 ABI 4 不变；2.0 之前版本的结构体/光学求解不受影响。

**1.9.5（2026-12-12，ABI 4）** 升级反射天空探针与射线可视化：

- `Flare Reflected Sky Probe` 新增 `deg45` 输入：True 时仅把“检测点仰角 0–45° 且位于太阳赤纬带内”的反射保留为 CN 窗眩光风险色，其余降为中性灰；不施加连续暴露时长要求。精确 45° 边界由几何裁剪保证，与 `subdiv_deg_` 无关。
- `subdiv_deg_` 允许 0.5–10°；默认 3° 保持历史深度上限 5，低于 3° 时深度上限提高到 7，供近距/大幕墙高精度使用。
- `Flare Sky Dome Viewer` 的 `show_rays_` 改为从**原始反射面**采样：每个面的外围轮廓角点始终包含，新增 `ray_density_`（1–8）控制疏密；射线不再随 `subdiv_deg_` 变化。`show_grey_` 决定是否也画灰色面。
- Disc Viewer/Dome Viewer/Probe 的带内/灰色分类继承 `deg45`；Disc HUD 在 `deg45=True` 时只画 CN 0–45° 带。

**1.9.4（2026-12-09，ABI 4）** 新增 **AT（apparent solar time）group-minute 分箱**：

- `GroupMinuteOptions.TimeBasis=1`：每个 catalog sample 用 `true_solar_hour_of_sample` 归入 AT 分钟；Sparse 的 `date/hour/minute/minute_of_day` 为 AT，`catalog_time_index` 仍指向原生 local sample。
- `ExportCalendarDaylightMask(runId, path, 1)` 写出对应的 AT 掩膜（`15*(AT/60-12)`）；local 掩膜仍用 `time_basis=2`。
- 批处理跨纬度分析必须显式设置 `TimeBasis=1`；AT 与 local 不得混标。
- 1.9.3 的 `.csv.gz` 默认压缩和 `convert --remove-source` 保持不变；光学求解、S1–S4 阈值未变。

**1.9.3（2026-12-09，ABI 4）** 是上一版本，新增 Sparse 压缩落盘策略：

- `GroupMinuteOptions.CompressSparse` 默认 **true**：传入 `.csv` 会实际写成 `.csv.gz`，`GroupMinuteExportResult.Path` 返回真实压缩路径；设 `false` 才写未压缩 CSV。
- `flare-export convert` 新增 `--remove-source`：Parquet 写成功并校验后自动删除 `.csv.gz` 临时文件。P1 实测 CSV 373 MB → GZ 56 MB → Parquet 60 MB。
- 推荐 36 场景逐场景执行：`ExportGroupMinutes(...csv.gz)` → `convert --remove-source` → 保留 Parquet。
- 本次 `dist/` 同时提供 `group_templates/P*_group_info.csv`、完整的 `P*_group_map.csv`（P1 907 / P2 694 / P3 878 / P4 441）以及 `flare_export-0.2.0-py3-none-any.whl`。
- **1.9.3 仍不提供进程内直接写 Parquet、零临时文件**；需要后续版本新增 Parquet sink。

**1.9.2（2026-12-09，ABI 4）** 是更早版本，新增 **group-minute 导出**：

- `FlareReaders.ExportGroupMinutes(runId, groupMapCsv, groupInfoCsv, options, outputPath)` 在同一求解进程内、`run_id` 释放前，把完整 EventStore 按“物理受体组 × 日历分钟”流式写成 Sparse CSV/CSV.GZ；`groups.csv` 侧车保留整年无事件组。
- `FlareReaders.ExportCalendarDaylightMask(runId, outputPath)` 写出 2001 年 `365 × 1,440` 太阳历掩膜；Dense 物化时白天无事件格的 `available_detectors` 必须恢复为 `group_detector_count`，夜间为 0，无事件 `min_theta_view_deg` 为 NaN。
- 离线 `python -m flare_export`（包名 `flare-export`）负责 Sparse CSV/Parquet 转换、Dense/Month×Hour 物化与 manifest/hash；不跨进程读取内存 `run_id`。
- group map 独立于 `_target_ids`，不改变光学结果、S1–S4 判定或 `run_id`；P1 四条车道/坡道、P2/P3 方向、广场域均保持独立。
- 完整字段口径与验收清单见 `docs/Flare_GroupMinutes_API_CN.md` 和 `INTERFACE.md` 第 5.23 节。

**1.9.0（2026-12-05，ABI 4）** 是上一签核基线，包含 **19 个 C# 组件 + 3 个材质 Value List**：

- **曲面细面片**：Settings 第 11 输入 `curved_fine_facet_` 默认 True。Auto 使用 **1.0 Ω_sun** 截止，只处理签核路径中的未归并单三角组；False 恢复 1.8.0 行为。它不承诺任意曲面/面元大小都严格守恒，不追加 `q_occ` 射线。
- **城市流式边界**：实际进入 `summary_only_`（包括大规模自动切换）时，细面片强制关闭。summary 支持四种 Annual 标准、几何汇总和七组 Disability 预设，但仅 `stride=1`、一检测点一目标、无连续段；HOY、Minute、Face Luminance 和路径明细仍需完整事件库。
- **1.9.1 已正式取消**：本包与活动源码均已回退到签核 1.9.0 行为；严格共面归并、二三角组并集 fill 与诊断计数接口均为已取消实验，不再存在。
- **公开数据 API 随 GHA 提供**：`FlareSolver.FlareReaders` 可直接返回 Annual、Disability 和几何汇总对象；不需要另下 Flare SDK，也没有独立 REST/结果文件服务。

## 1.12.7 安装产物（2026-12-21 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.20–8.37 | `flare-1.12.7-rh8_20-win.yak` |
| Rhino 8.38+ | `flare-1.12.7-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.7-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后（按本机 Rhino 版本三选一）：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\distlare-1.12.7-rh8_38-win.yak"
# Rhino 8.20-8.37 改用:
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\distlare-1.12.7-rh8_20-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\distlare-1.12.7-rh9_1-win.yak"
```

1.12.7 为 Yak 打包元数据与版本同步更新，不改变任何计算规则、ABI 4、规则 `1.11.0-r3`、组件引脚或保存格式；1.12.6 的 `disk_integration_` 足迹溢出修复与 1.12.5 的 mixed 默认全部保留。安装后 `misc\manuals\` 中可直接查看中英文用户手册与 Agent 调用手册；`misc\Foton-MIT.txt` 与 `THIRD_PARTY_NOTICES.md` 保留（`flare-vulkan` 的通用 Vulkan 运行时与设备/场景模式改编自 Foton MIT）。

## 1.12.6 安装产物（2026-12-21 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.20–8.37 | `flare-1.12.6-rh8_20-win.yak` |
| Rhino 8.38+ | `flare-1.12.6-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.6-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后（按本机 Rhino 版本三选一）：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.6-rh8_38-win.yak"
# Rhino 8.20-8.37 改用:
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.6-rh8_20-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.6-rh9_1-win.yak"
```

1.12.6 仅为 `disk_integration_` 足迹网格跨度溢出修复，不改变任何计算规则、ABI 4、规则 `1.11.0-r3`、组件引脚或保存格式；1.12.5 的 mixed 默认与全部修复保留。安装后 `misc\manuals\` 中可直接查看中英文用户手册与 Agent 调用手册；`misc\Foton-MIT.txt` 与 `THIRD_PARTY_NOTICES.md` 保留（`flare-vulkan` 的通用 Vulkan 运行时与设备/场景模式改编自 Foton MIT）。

## 1.12.5 安装产物（历史，2026-12-20 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.20–8.37 | `flare-1.12.5-rh8_20-win.yak` |
| Rhino 8.38+ | `flare-1.12.5-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.5-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后（按本机 Rhino 版本三选一）：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.5-rh8_38-win.yak"
# Rhino 8.20-8.37 改用:
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.5-rh8_20-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.5-rh9_1-win.yak"
```

1.12.5 只把 GPU 混合裁剪设为默认（Settings `mixed_cull_` 与无 Settings 路径均为 True）并升级版本/手册/包，不改变任何计算规则、ABI 4、规则 `1.11.0-r3`、组件引脚数量或保存格式；1.12.4 的公开 API、Rhino 8.20+ 构建与全部修复保留。安装后 `misc\manuals\` 中可直接查看中英文用户手册与 Agent 调用手册；`misc\Foton-MIT.txt` 与 `THIRD_PARTY_NOTICES.md` 保留（`flare-vulkan` 的通用 Vulkan 运行时与设备/场景模式改编自 Foton MIT）。

## 1.12.4 安装产物（历史，2026-12-20 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.20–8.37 | `flare-1.12.4-rh8_20-win.yak` |
| Rhino 8.38+ | `flare-1.12.4-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.4-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后（按本机 Rhino 版本三选一）：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.4-rh8_38-win.yak"
# Rhino 8.20-8.37 改用:
# & "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.4-rh8_20-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.4-rh9_1-win.yak"
```

1.12.4 只改公开 C# API 组织、手册/接口文档与新增 Rhino 8.20+ 构建，不改变任何计算、引脚或保存格式；1.12.2 读取侧优化与 1.12.0/1.12.1/1.12.3 的全部修复与 UI 分组保留。安装后 `misc\manuals\` 中可直接查看中英文用户手册与 Agent 调用手册；`misc\Foton-MIT.txt` 与 `THIRD_PARTY_NOTICES.md` 保留（`flare-vulkan` 的通用 Vulkan 运行时与设备/场景模式改编自 Foton MIT）。

## 1.12.3 安装产物（2026-12-19 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.12.3-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.3-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.3-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.3-rh9_1-win.yak"
```

1.12.3 仅刷新 UI/文案（Results 三段分组、旧组件名清理）和文档计数器/输出名，不改变任何计算、引脚或保存格式。1.12.2 读取侧优化与 1.12.0/1.12.1 的全部修复保留。

## 1.12.2 安装产物（2026-12-19 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.12.2-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.2-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.2-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.2-rh9_1-win.yak"
```

1.12.2 在 1.12.1 的 26 组件基础上仅优化读取侧（Annual bundle 单次分析、去重复扫描、per-run 共享缓存），不改变数值、规则阈值、公开 C# API 或任何引脚。1.12.0 的 UI 重排与 1.11.2–1.11.4 修复全部保留。

## 1.12.1 安装产物（2026-12-19 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.12.1-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.12.1-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.12.1-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.12.1-rh9_1-win.yak"
```

1.12.1 在 1.12.0 的 26 组件（7 个 S 电池 + Annual Basis + S2 Evidence）基础上修复上述正确性问题并优化求解链路；旧 `Flare Annual Glare` / `Flare Disability Glare` 自 1.12.0 删除。公开 C# API、ABI 4 与规则版本 `1.11.0-r3` 不变；包含 1.11.2–1.11.4 全部修复。

## 1.11.4 安装产物（2026-12-19 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.11.4-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.11.4-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.11.4-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.11.4-rh9_1-win.yak"
```

1.11.4 不新增引脚；修复 chunk 级 face map 性能与 GPU legacy face map 绘制，数值口径、ABI 4 与规则版本不变。1.11.3 strided API 与 1.11.2 覆盖修正均已包含。

## 1.11.3 安装产物（2026-12-14 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.11.3-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.11.3-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.11.3-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.11.3-rh9_1-win.yak"
```

1.11.3 不新增引脚；正式 `ReadAnnualWithStandardStrided` 仍只接受 stride=1，时间步长抽稀请改用公开 `ReadAnnualWithStandardExploratoryStrided`（Full 模式）。1.11.2 的覆盖修正已包含在 1.11.3 中；旧 1.10/1.11 的时长与 Exp.2b 结果需按 1.11.3 重算。

## 1.11.2 安装产物（2026-12-14 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.11.2-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.11.2-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.11.2-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.11.2-rh9_1-win.yak"
```

1.11.2 不新增引脚，但会改变受旧覆盖裁剪影响的 Annual/S2/Disability/group-minute 时长；请重新求解并重读旧结果，不能与 1.10/1.11 的时长混用。

## 1.11.1 安装产物（2026-12-13 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.11.1-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.11.1-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.11.1-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.11.1-rh9_1-win.yak"
```

安装后必须**重新放置**画布上的 Flare Settings 与 Flare Annual Glare（旧实例不会自动长出新引脚）。Summary+fine 不需要新开关：把 `summary_only_` 与 `curved_fine_facet_` 同时设为 True 即可。

## 1.11.0 安装产物（2026-12-13 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.11.0-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.11.0-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.11.0-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.11.0-rh9_1-win.yak"
```

安装后必须**重新放置**画布上的 Flare Settings 与 Flare Annual Glare（旧实例保留 11 个设置输入 / 27 个 Annual 输出，不会自动长出新引脚），并重放受影响的旧电池。

## 1.10.0 安装产物（2026-12-13 构建，未签名/未推送）

| Rhino | 本地包 |
|---|---|
| Rhino 8.38+ | `flare-1.10.0-rh8_38-win.yak` |
| Rhino 9.1+ | `flare-1.10.0-rh9_1-win.yak` |

安装前完全关闭 Rhino，然后：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-1.10.0-rh8_38-win.yak"
# 或 Rhino 9:
& "C:\Program Files\Rhino 9\System\Yak.exe" install "D:\Flare\dist\flare-1.10.0-rh9_1-win.yak"
```

安装后必须**重新放置**画布上的 Flare Reflected Sky Probe / Sky Dome Viewer（旧组件实例保留自己的 8/12 个输入，不会因插件升级自动长出 `deg45` / `ray_density_`）。

## 1.9.4 安装产物

| Rhino | 签核包 |
|---|---|
| Rhino 8.37+ | `flare-1.9.4-rh8_37-win.yak` |
| Rhino 9.1+ | `flare-1.9.4-rh9_1-win.yak` |

关闭对应 Rhino 后，在 PowerShell 中执行其一：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "<目录>\flare-1.9.4-rh8_37-win.yak"
& "C:\Program Files\Rhino 9\System\Yak.exe" install "<目录>\flare-1.9.4-rh9_1-win.yak"
```

## 1.9.3 安装产物（历史）

| Rhino | 签核包 |
|---|---|
| Rhino 8.37+ | `flare-1.9.3-rh8_37-win.yak` |
| Rhino 9.1+ | `flare-1.9.3-rh9_1-win.yak` |

## 1.9.2 安装产物（历史）

| Rhino | 签核包 |
|---|---|
| Rhino 8.37+ | `flare-1.9.2-rh8_37-win.yak` |
| Rhino 9.1+ | `flare-1.9.2-rh9_1-win.yak` |

## 1.9.0 安装产物（历史）

**手动安装警告**：开发目录的通用 `dist/FlareSolver.gha` 仅用于本地工作台，不能与任意 `flare_ffi.dll` 混用。手动安装必须使用与 Rhino 对应的 `dist/FlareSolverRH8.gha` / `dist/FlareSolverRH9.gha` 和同版本 `flare_ffi.dll`；优先选择完整 Yak。

## 公开 C# 数据 API：用户如何获取

1. 安装上述 1.9.4 包；API 已编译进安装目录的 `FlareSolver.gha`，命名空间为 `FlareSolver`，目标 .NET 8。
2. 在同一 Rhino/GH 进程中运行 C# Solver，把 `run_id` 传给 GH C# Script 或自定义组件。若脚本未自动解析程序集，添加对**已安装** `FlareSolver.gha` 的引用。
3. 调用以下三个公开方法：

```csharp
DetectorGeomMetricsRow[] ReadDetectorGeometryMetrics(
    string runId, int timeStride = 1)
AnnualResult ReadAnnualWithStandardStrided(
    string runId, int standardCode, int timeStride = 1,
    bool includeSegments = true)
DisabilityResult ReadDisabilityStrided(
    string runId, int model, double age, double pigmentation,
    double lvThreshold, double adaptationLb = 5.0,
    bool exemptDirectSun = false, int timeStride = 1)

// 1.9.4 group-minute export (same process, before run_id release)
GroupMinuteExportResult ExportGroupMinutes(
    string runId, string groupMapCsv, string groupInfoCsv,
    GroupMinuteOptions options, string outputPath)
CalendarMaskExportResult ExportCalendarDaylightMask(
    string runId, string outputPath, int timeBasis = 2)
```

**1.9.4 时间基准**：`GroupMinuteOptions.TimeBasis=1` 输出 AT 分箱，配套 `ExportCalendarDaylightMask(runId, path, 1)`；`TimeBasis=2` 保留 local standard。Sparse 的 `date/hour/minute/minute_of_day` 在 AT 模式下为 AT，`catalog_time_index` 仍指向原生 local sample。

**1.9.3 落盘默认值**：`GroupMinuteOptions.CompressSparse=true`，因此即使 `outputPath` 以 `.csv` 结尾，实际文件是 `.csv.gz`；请使用返回的 `GroupMinuteExportResult.Path`。如需未压缩 CSV，显式设 `CompressSparse=false`。

**两个默认值陷阱**：Annual 的 `includeSegments` 在 API 中默认 True（GH 默认 False）；Disability 的 `adaptationLb` 在 API 中默认 5.0（不等于 GH 常用的城市白昼 1000）。建议始终显式传参。summary 下仅 `timeStride=1`，Disability 只能命中七组预计算预设。

`run_id` 只在当前 Rhino 进程有效，最多 8 条、默认 4096 MB、LRU 淘汰；不能跨进程、跨重启或跨 C#/旧 Python 前端。所有读取结束后可调用：

```csharp
FlareSolver.FlareResultStore.Release(runId);   // 释放一条
FlareSolver.FlareResultStore.ReleaseAll();     // 或清空当前进程结果库
```

高层 API 目前不提供完整逐事件/逐事件几何、独立结果文件 reader 或全套 HOY/Minute DTO；这些数据按相应 GH 电池能力读取。底层 `flare_ffi.dll` 虽暴露 C ABI 4，但开发树头文件的 `FlareSolveParams` 未同步 ABI 4 尾部字段，正确结构为 **88 B**，不能把旧头文件当作即插即用 SDK。

完整字段表、七组预设和 GH C# 示例见源码/文档工作区：

- `docs/Flare_User_Guide_CN.md` 第 16 章；
- `INTERFACE.md` 第 5.20–5.22 节。

当前 1.9.0 签核 Yak 未包含中文主手册；本段只说明文档获取路径，不声称旧安装包已经更新。

---

# Flare 1.8.0 — Rhino 8 / Rhino 9 发行说明（历史）

**1.8.0（2026-12-05）** 城市级 O(D) 流式汇总升级为全功能路径，ABI 仍为 4：

- **`summary_only_` 多标准 + 几何**：每个 64-detector chunk 在丢弃前聚合 `detector_geometry_metrics`、`standard 0/1/2/3` 与七组固定 Disability 预设（CIE 146 age 20/40/60 at Lb 1000、CIE 40 no-exempt、Holladay 40、CIE 40 at Lb 5、CIE 60 at Lb 1000 no-exempt 兼容行）；57,046 点常驻约 45 MB 汇总表，仍为 O(D)。`FlareReaders` 的三个 strided reader 不再拒绝 summary run（`stride = 1`）。
- **自动切换**：`detectors > 5,000` 且 catalog 样本上限 `> 10,000` 时，未显式开启 `summary_only_` 也会自动切换并挂 Remark；`FLARE_FORCE_FULL_EVENTS=1` 可强制全事件库。
- **城市级显存**：`vram_budget_mb_ = 0` 时 ≥10 GB 显存自动使用 4096 MB（50% worklist / 25% event / 25% scene），worklist 上限 128M tiles；4B 单 detector 91M tiles 不再溢出。
- **资源与鲁棒性**：`FlareResultStore.Release(runId)` / `ReleaseAll()` 显式释放；`FLARE_MAX_STORE_MB` 每次写入动态读取；`SourceMeshes` 纳入记账；退化三角形自动跳过并挂结构化 Warning；`summary_only` 的候选流式提示更名为 “Candidate streaming”。
- **CIE 146 下限**：确认 `veil_luminance` 已在 0.1° 夹紧，0.0314° 与 0.1° 逐位相同（新增门禁）。

> 1.8.0 需要与包内 `flare_ffi.dll`（sha256 `342756906FDA…`）配套。

---

# Flare 1.7.4 — Rhino 8 / Rhino 9 发行说明

**1.7.4（2026-12-04）** 1.7.3 `time_stride` 的日归桶热修，ABI 仍为 4、`stride == 1` 0 ULP 不变：

- **修复**：`flare_annual_with_standard_strided` 在 `stride > 1` 时把区间起点吸附到有效步长网格，但 1.7.3 的全局锚点会跨过夜间/日界，导致多个日历日被并入同一天，`max_daily_minutes` 暴涨（P1 实测 `stride=5/15` 795 min、`stride=60` 840 min，而 `stride=1` 为 270 min）。
- **1.7.4**：吸附改为局部连续吸附——仅当本样本原始 `hoy` 与“上一样本 + 有效步长”相差 ≤ 1 s 时才吸附；更大的跳变视为真实间隙（夜间、低于 `min_altitude_`、跨日），保留原始起点与本日归属。`standard = 0/1/2/3` 的 `max_daily_minutes`、`max_continuous_minutes` 同步修复。
- **门禁**：新增 365 天 × 2 段/天的全年 Rust 单测，`stride 5/15/60` 的 `max_daily_minutes` 均为 120 min（与 `stride=1` 一致），旧逻辑会得到 300+ min；`stride == 1` 0 ULP。

> 1.7.4 需要与包内 `flare_ffi.dll`（sha256 `EEE47686603D…`）配套。

---

# Flare 1.7.3 — Rhino 8 / Rhino 9 发行说明

**1.7.3（2026-12-04）** 新增原生 100% 几何特征汇总与 `time_stride` 只读接口，ABI 仍为 4：

- **`flare_read_detector_geometry_metrics`**：每个测点一行，直接读取逐事件几何侧表（首跳距离、水平仰角、反射-太阳夹角、共面片区立体角/填充率、片区组 ID、跳数、水平偏角），并汇总 2 跳数、负仰角数、单时刻最多不同片区数、FBA 2025 `L_spec`、S3 无豁免单日/全年时长。
- **`flare_annual_with_standard_strided` / `flare_disability_glare_v2_strided`**：按目录索引 `time_idx % stride == 0` 过滤，所有时长按 `catalog_step × stride` 折算；`stride = 1` 与 1.7.2 原接口逐比特一致。
- **C# `FlareSolver.FlareReaders` 公开 API**：`ReadDetectorGeometryMetrics(runId, stride)`、`ReadAnnualWithStandardStrided(runId, standard, stride, …)`、`ReadDisabilityStrided(runId, model, …, stride)`。`summary_only_` 结果明确报错，不返回伪造 0 值。
- 几何侧表仅 `summary_only_ == false` 分配（28 B/事件）；流式 50,000 点模式内存红线不变。

> 1.7.3 需要与包内 `flare_ffi.dll`（sha256 `7066A9CECB64…`）配套；gha 在加载时会校验版本串并给出明确错误。

---

# Flare 1.7.2 — Rhino 8 / Rhino 9 发行说明

**1.7.2（2026-12-04）** 新增 `fresnel_schlick` 镀膜玻璃材质，ABI 仍为 4、`FlareMaterialV3` 布局不变：

- **`_materials` 新模型 `fresnel_schlick|F0`**：`F0` 为法向可见光反射率（0–1），`R = F0 + (1-F0)(1-cos)^5`；75° 入射时 0.12→~31.7%、0.16→~34.8%、0.25→~41.8%。适合只有法向反射比参数的 Low-E / 太阳控制镀膜玻璃。
- 既有 `constant / fresnel_single / fresnel_plate / ggx / ggx_aniso`（0–4）解析与数值**零变化**（1.7.1 vs 1.7.2 DLL 固定场景逐位 A/B，0–4 全一致）。
- **`Flare Glazing Materials` 新增 3 项** Fresnel-Schlick 预设（12% / 16% / 25%），原 constant 预设保留以兼容历史文件。
- 原生 `flare_ffi.dll` 版本串 `flare-ffi 1.7.2 (ABI 4, schlick, …)`；C# 端版本锁同步为 1.7.2。

> 1.7.2 需要与包内 `flare_ffi.dll`（sha256 `16C936A15E57…`）配套；gha 在加载时会校验版本串并给出明确错误。

---

# Flare 1.7.1 — Rhino 8 / Rhino 9 发行说明

**1.7.1（2026-12-03）** 在 1.7.0 基础上增加中外多标准合规扩展，ABI 仍为 4（仅新增导出符号）：

- **`Flare Analysis Period` 第 4 输入 `preset_`**：`1` = CN 2001 二十四节气典型日（24 个精确日期），并配合 Solver 的国标 `10°` 最小太阳高度自动耦合与基准年提醒。
- **`Flare Annual Glare` `standard_`**：`0` legacy（1.7.0 原口径、0 ULP）/ `1` CN_National（window 纯几何 0–45° + 30 min 连续；driver 垂直角 0–20°）/ `2` CN_Shanghai_2024（叠加 B<2000 / B<4000 双档）/ `3` DE_LAI（10° 太阳遮蔽豁免 + `max_daily_minutes` / `annual_hours`）。新增真太阳时 AT 段列。
- **`Flare Disability Glare` `model_`**：`1` = Holladay (1927) / Hassall (1991)，并新增 `max_daily_exceeded_minutes`。
- 原生 `flare_ffi.dll` 新增 `flare_catalog_create_with_dates`、`flare_catalog_true_solar_hour`、`flare_true_solar_hour`、`flare_annual_with_standard`、`flare_disability_glare_v2`；默认路径与 1.7.0 0 ULP 一致。

> 1.7.1 需要与包内 `flare_ffi.dll`（sha256 `0AD1CE5A4449…`）配套；gha 在加载时会校验版本串并给出明确错误。

---

# Flare 1.4.1 — Rhino 8 / Grasshopper 发行说明

1.4.1 的正式前端是 **C# 的 `FlareSolver.gha`（当前开发树 18 个组件）+ `flare_ffi.dll`（ABI 3，与 1.0.1 签核件逐字节相同）**，按 Rhino 官方规则打成 **Yak 包**发布；0.6.1 的 Python 三组件（`.ghuser` + `.pyd`）保留并存，可随时回退（Python 走 PyO3 路径，与本 DLL 的 ABI 无关）。

> **1.4.1 求解器性能增量（本次发行）**：共面检测点提前跳过；反射方向链按 `(sequence, time)` 缓存；场景 AABB 死检测点预筛；`face_groups` 常驻 + 删除冗余 GPU 等待；`D > 2,000` 自动流式；`report` 增加 `build / ingest / accept` 与接受率；`FLARE_CHUNK_TIMING=1` 输出逐 chunk CSV；`Flare Surface Sampler` 新增 `exclude_roof_bottom_`。控制算例 cull 提速 **3.1–7.0×**，共面退化 **1.024 s → 0.001 s**。详见内部的 1.4.1 性能记录（不随仓库发布）。

> **0.8.0 是破坏性引脚精简**（Solver 28→13 入、7→4 出，下游取消 `run_`，C 电池免连网格，`per_triangle_` 进右键菜单，新增 3 个 Setup 电池）；0.8.1 补图标；**0.8.2** 加 `_occluders`（→14 入）、`Flare Nearest Detector`、全名引脚与详细 tooltip；**0.8.3** 加 Solver 底部进度带（后台求解 + 150 ms UI 泵 + 画布冻结 + 前台 Esc 取消）与 HOY 明细分隔线，并扩写材质/HOY tooltip。从 0.7.x 升级请**删除画布上的旧组件并重新放置**。详见 `../docs/component_io_and_connections.md`。

## 未发布开发增量：Surface Sampler + Heatmap

- **`Flare Surface Sampler`（Flare / Setup，3 入 / 4 出）**：Surface / Brep → 单元中心测点、外法向、每点一面的四边形网格；支持多 Brep 面、裁剪跳过、面朝向翻转、`max_points_` 上限；纯 C#，37k 点约 55 ms、200k 点约 240 ms。
- **`Flare Heatmap`（Flare / Results，6 入 / 2 出）**：任意标量 → 伪色网格；逐顶点 / 逐面 / 单值统一三种映射；Inferno / Viridis / Cividis / Turbo 四套 256 级 LUT；线性/log10 归一化、固定/自动范围、无效值中性灰；`DrawMeshFalseColors` 无光照预览，输出可烘焙。
- **版本号已并入 1.4.1**；上述两项已进入本地 Rhino 8/9 开发构建与外部测试包。

## 1.4.0：三套色彩方案 + HUD 显示模式颜色修复（当前发行）

- **`color_scheme_`（分析电池新增，默认 0，自动夹紧 0–2）**：A = Oklab 九锚点双线性（冬深蓝/紫、春秋青绿/洋红、夏明黄/橙红）；B = Oklch 冷暖色相 × 明度斜切（冬蓝→春秋绿→夏橙红，晨亮晚深）；C = Oklab 对立色正交平面（`a*` 绿→红编码时刻，`b*` 蓝→黄编码季节，中心明度抬升）。幕墙、HUD 圆盘、HUD 图例与天球严格同步；30 组（A/B/C × 10 点）RGB 单测逐通道通过。
- **HUD 显示模式颜色（修复）**：Rendered / Arctic 的线性工作流会在帧缓冲后处理里对 `DrawSprite` 再做一次 sRGB 编码，HUD 发白且与天球/幕墙不对应；viewer 现为每张 HUD 缓存原图 / linear / encoded 三份位图，按模式的有效线性工作流选择（`ByDocument` 读文档 `RenderSettings`，`Custom` 读模式属性）。实测 Rendered / Wireframe / Arctic 板色都回到 `#E2E5E8`。
- **配色一致性**：HUD 圆盘颜色 = 幕墙/天球同一组片段顶点色（实测 1,495 = 1,495 色）；`color_scheme_` 切换时分析缓存键、幕墙、HUD、天球一起重建。
- **门禁**：50 项数据级检查全绿（新增三方案 swatch、切换/夹紧、HUD 图例同步、HUD=幕墙色集、linear 位图检查）。详见 `../flare/tests/validation_record_1.4.0.md`。
- **零 ABI 改动**：`flare_ffi.dll` 未动；报告首行版本号统一为 1.4.0。

## 1.3.0：分析电池改名与引脚精简（历史）

- **改名**：`Flare Reflected Sky Disc` → **`Flare Reflected Sky Probe`**（电池名不再含 Disc；GUID 不变；引脚索引有变化，见下）。
- **删除失效引脚**：分析电池的 `disc_plane_` / `disc_radius_` 在圆盘绘制移走后不再参与任何几何（`disc_radius_` 只影响旧默认平面偏移与报告）→ **9 入 → 7 入**；保留 `_meshes` / `_point` / `_location` / `_occluders` / `projection_` / `check_sky_occ_` / `subdiv_deg_`。
- **天球**：`orientation_` 随盘面一起删除（原 0/1 在水平默认平面下等价）→ **12 入 → 11 入**，天球固定世界 Z 向上。
- **兼容性**：引脚索引变化，**旧 .gh 文件请删除画布上的旧分析电池 / 天球电池并重新放置**（连线需重接）。`flare_ffi.dll` 未动。
- **门禁**：39 项数据级检查全绿（新增 2 项“引脚已移除”守卫）。详见 `../flare/tests/validation_record_1.3.0.md`。

## 1.2.2：天球预览裁剪修复（历史）

- **现象**：在采样点向天球斜上观看时，天球片元在某些视角被一条直线裁掉；Rendered 略好、Wireframe 更明显。若在场景里放一个天球之外的小物体，裁切立刻消失。
- **根因**：不是天球几何，也不是可见的裁剪平面，而是 **GH 预览的深度缓冲 near/far 范围**。`GH_Component.ClippingBox` 默认只汇总“可预览输入参数”的包围盒；天球电池的输入是自定义 `visset` Goo，默认返回**空盒**，天球半径（默认 1.2×场景对角线 ≈ 34）因此没有进入深度范围。相机在球心时远裁剪面切进天球，片元 mesh 被裁；wires 不参与该深度范围，所以轨迹和标签仍在。外部小物体撑大了场景包围盒，故能“治好”。
- **修复**：重写 `Flare Sky Dome Viewer` 的 `ClippingBox`，返回 `center ± R` 与基类盒的并集（无带内片元时也有效）；`DrawViewportMeshes` 显式 `PushCullFaceMode(DrawFrontAndBack)`，球心视角两面都可见。
- **门禁**：37 项数据级检查全绿（新增 2 项：有/无带内片元时 `ClippingBox` 均为 `-33.941…34.941` 的有效盒）。详见 `../flare/tests/validation_record_1.2.2.md`。
- **零 ABI 改动**：`flare_ffi.dll` 未动；报告首行版本号统一为 1.2.2。

## 1.2.1：visset + 两个可视化电池（历史）

- **可视化从分析电池拆出**：`Flare Reflected Sky Disc` 新增 **`visset`** 输出（结果引用：采样点、地点、盘面坐标系、片元、风险面）；分析电池的预览**只保留幕墙 unlit 着色**，并且**只保留 `facade_mesh` / `has_glare_risk` / `report` / `visset` 四个输出**（`disc_mesh`、`sun_curves`、`risk_faces` 已移除）。`report` 末行提示接 viewer。
- **第 13 组件 `Flare Sky Disc Viewer`**（Flare / Analyze，14 入 / 1 出）：**屏幕锁定**的 HUD——整张圆盘、64×16 色矩阵、参考线与文字渲染进缓存位图，用 `DrawSprite` 贴到视口，并由**前景 DisplayConduit** 绘制（在全部场景对象与 GH 预览之后、关深度），因此卫星图片/贴图网格也不会盖住它；位图按**屏幕像素 1:1** 渲染、整数像素对齐，文字不再被降采样。**与显示模式无关**（Shaded/Arctic/Pen/Rendered 实测一致）。默认盘径 0.26；盘径、锚点、投影、字号、图例宽高/显隐、底板全部可调；两行标题（地点 / 投影 + 风险面数）；整点数字**放在春/秋分太阳轨迹上**（每 2 小时一个，带白色底衬），不再贴在外圈。**不随模型旋转/缩放**。
- **第 14 组件 `Flare Sky Dome Viewer`**（Flare / Analyze，12 入 / 3 出）：Ladybug SunPath 风格的**三维天球**（GH 预览绘制，可以进入天球内部向天空观看），半径/中心/朝向/透明度可调；片元默认用 **`DrawMeshFalseColors` 逐顶点 false color**——与幕墙同一调色板，无接缝、无光照、**正反面与所有显示模式颜色一致**；默认 `opacity_=1`。`opacity_ < 1` 保留旧的半透明量化壳（用于需要透视天球时，颜色会与背景混合并出现量化接缝）。**即使没有带内片元，天球壳、轨迹与标签也照常显示**。附地平圈、仰角圈、经线、节气弧、整点 8 字、`±23.705°` 带边界与标签；输出可烘焙的 `dome_mesh` 与 `dome_curves`。`show_rays_`（默认 false）显示每个源三角面的检测点 → 幕墙交点 → 天空追踪路径；两段均在地平线处截断，不向地平线以下延伸。
- **Ribbon 分组**：分析电池 + 两个 viewer 同属 **Flare / Analyze**；`Flare Nearest Detector` 从 Utilities 移到 **Results**；Solver 的组名改为 **Run**（短名保证在单组件面板里完整显示）。
- **零 ABI 改动**：`flare_ffi.dll` 未重建；既有 11 组件只改报告首行版本号（1.0.1 → 1.2.1）。
- **门禁**：1.2.1 的 30 项数据级检查全绿（修剪后的输出、分组、位图 HUD 像素、缓存命中、天球球面/色组/参考线、序列化“重算”提示）。详见 `../flare/tests/validation_record_1.2.1.md`。

## 1.1.0：Reflected Sky Disc（历史）

- **第 12 组件 `Flare Reflected Sky Disc`**（Flare / Analysis，9 入 / 7 出）：单采样点的实时反射天球圆盘，**不依赖 Solver / run_id / 原生库**，纯 C# 10–50 ms 级。自适应反射细分、两段遮挡、`±23.705°` 赤纬带精确切分、等距/球极两种投影；Oklch `色相(时刻) × 明度(赤纬)` 色带由 2D 圆盘与 3D 幕墙**共用同一组顶点色**，无光照直出。
- **零 ABI 改动**：`flare_ffi.dll` 与 1.0.1 签核件**逐字节相同**；既有 11 组件对 1.0.1 只改报告首行版本号。
- **门禁**：SD-01…SD-06 全过（4 组球面 + 15 组 RGB、双投影、三纬度、Solver 交叉校核、两段遮挡、T3 **29–49 ms**）。详见 `../flare/tests/validation_record_1.1.0.md`。

## 1.0.1：性能冲刺（历史）

- **ABI 3、11 组件、全部引脚与 1.0.0 完全一致**；纯 Rust/Vulkan 内部优化，无 `.gh` 破坏。
- **T3 压测**：纯镜面 **102.4→39.4 s**（5.59 GiB）、全拉丝 GGX **137.7→30.1 s**（5.88 GiB）、50/50 混合 **151.5→46.7 s**（6.19 GiB）。
- **零回归**：T0/T2 与 1.0.0/0.8.8 **0 ULP**（3,612 / 984,952 事件，`sequence_rejected = 57` 精确一致）；G-02…G-05 全绿。
- **OPT-1/2/3（GGX）**：1/7/19 点自适应太阳盘核；Subgroup Ballot 聚合写入 + `FLARE_ROUGH_MIN_LV` 默认 15；Pass C 8×8 workgroup + 共享位图。
- **Step A 峰值修**：`lv >= min_lv` 纯稀疏条件 + 11 KB per-detector `rough_peak_irradiance`；行数降 40–51%，`peak_irradiance` 零损失。
- **OPT-5（镜面）**：`target_paths_compact` 只回读被接受路径（32 B + 固定面 + 5 个 status 计数器）。
- **Cached staging**：优先 `HOST_VISIBLE|HOST_COHERENT|HOST_CACHED`，T3 回读从 ~58 s 降到 ~1.5 s。
- **门禁**：REVIEW_33b 终验口径全部通过（纯镜面 <65/<6.0、全拉丝 <65/<6.5、混合 <85/<7.0）。详见 `../flare/tests/validation_record_1.0.1.md`。

## 1.0.0：全 GPU GGX 粗糙轨道（历史）

- **ABI 3**：`FlareMaterialV3`（48 B）、`FlareSolveParams::enable_ggx`、`FlareSolveStats` 的粗糙统计；C# 加载时断言 `flare_ffi_abi() == 3`，混入 ABI 1/2 DLL 直接报错。
- **Solver 第 15 入 `enable_ggx_`**（默认 False）。False 时只跑镜面管线，T0/T2 与 0.8.8 基线 **0 ULP** 差异（`max_delta` 为空）；接到 `ggx`/`ggx_aniso` 材质会报 `Material '<tag>' uses rough GGX model which requires enable_ggx_ = True on Solver.`。
- **材质语法**：`ggx|F0|alpha[|rho_d]`（喷砂）、`ggx_aniso|F0|ax|ay|angle_deg[|rho_d]`（拉丝）；粗糙面在镜面 BVH 中按 reflectance-0 遮挡体提交。
- **B 电池**：粗糙面单时刻亮度（三判据 + CPU 19 点核）叠加进 `face_luminances`；900 面拉丝/喷砂实测 **900/900 面非零、900 个不同值**，report `query` 中位 **4.4–4.6 ms**（0/300 次超 10 ms）。
- **C 电池**：粗糙面分级按**原始面 id** 写入同一张 dense 面图（900 面墙 900 格）。
- **Disability**：镜面事件 + 粗糙矩双轨；报告 `Mode: Specular + GPU GGX (N rough faces)`；年龄/色素/阈值/Lb/豁免仍是读取期参数。
- **方案 A**：Annual/HOY 只统计镜面轨道，报告首行打印 `Note: N rough GGX face(s) excluded…`。
- **门禁**：G-01…G-07 全绿；G-08① 全拉丝 T3 **137.7 s / 7.93 GiB**，G-08② 50/50 混合 T3 峰值 **9.84 GiB**（REVIEW_32 按 `< 12 GiB` 口径签核）。详见 `../flare/tests/validation_record_1.0.0.md`。

## 0.9.1：C# 十一组件（历史）

**0.9.1 只补第 11 个组件图标**（`Flare Disability Glare`，24×24 嵌入资源，源目录
`D:\Flare\Flare_Disability_Glare_Icon`）；`flare_ffi.dll` 与全部数值路径未动，
T0/T2 与 0.8.8 仍逐位一致。0.9.0 保持为 REVIEW_30 签核的数值基线。


**0.9.0 变更**：`flare-ffi` 升 **ABI 2**（`flare_ffi_abi()=2`、`flare_annual` 增加同 ID 分组参数、新增 `flare_disability_glare`）；新增第 11 组件 `Flare Disability Glare`（CIE 146:2002 `max_Lv` / `max_TI` / `peak_irradiance` / `exceeded_minutes` / `exceeded_pct` / `exempted_minutes`，7 入 / 8 出）；`_target_ids` 相同的点现在在 Annual 中**按同一敏感目标合并**连续合格区间。国标 Annual/HOY/A/B/C 在 T0/T2 上与 0.8.8 **逐位一致**（见 `../flare/tests/validation_record_0.9.0.md`）。**换 DLL 必须重启 Rhino**；C# 前端加载时断言 ABI==2，旧的 ABI 1 DLL 会直接报错而不是静默错位。

| 组件 | 位置 | 引脚 |
|---|---|---|
| Flare Location | Flare / Setup | 4 入 / 1 出 |
| Flare Analysis Period | Flare / Setup | 3 入 / 1 出（可选） |
| Flare Solver Settings | Flare / Setup | 6 入 / 1 出（可选） |
| Flare Surface Sampler | Flare / Setup | **3 入 / 4 出**（Surface/Brep → points / vectors / mesh） |
| Flare Reverse Glare Solver | Flare / Run | **15 入 / 4 出**（含 `_occluders`、`enable_ggx_`） |
| Flare Annual Glare | Flare / Results | **2 入 / 17 出** |
| Flare HOY Glare | Flare / Results | **5 入 / 15 出**（明细含 distances / faces / paths） |
| Flare Minute Series（A 电池） | Flare / Results | **3 入 / 8 出** |
| Flare Face Luminance（B 电池） | Flare / Results | **3 入 / 3 出** + 伪色 mesh（`sqrt(B/Bmax)` 渐变） |
| Flare Face Glare（C 电池） | Flare / Results | **3 入 / 3 出** + 视口着色（免连网格） |
| Flare Heatmap | Flare / Results | **6 入 / 2 出**（values + mesh → 伪色 mesh；Inferno/Viridis/Cividis/Turbo） |
| Flare Nearest Detector | Flare / Results | **2 入 / 4 出**（点 + run_id → `detector_`） |
| Flare Disability Glare | Flare / Results | **7 入 / 8 出**（CIE 146:2002 Lv / TI / 辐照度 / 豁免） |
| Flare Reflected Sky Probe | Flare / Analyze | **8 入 / 4 出**（幕墙着色 + `visset`；无 run_id） |
| Flare Sky Disc Viewer | Flare / Analyze | **14 入 / 1 出**（屏幕锁定位图 HUD + 64×16 色矩阵） |
| Flare Sky Dome Viewer | Flare / Analyze | **12 入 / 3 出**（三维天球 + 参考线 + 可选追踪射线；`dome_mesh` 可烘焙） |

引脚与语义见 `../INTERFACE.md` 第 5 节与 `../docs/component_io_and_connections.md`；验证数据见 `../flare/tests/validation_record_1.4.0.md`（三套色彩方案 + HUD 模式颜色）、`../flare/tests/validation_record_1.3.0.md`（改名 + 引脚精简）、`../flare/tests/validation_record_1.2.2.md`（天球预览裁剪修复）与 `../flare/tests/validation_record_1.2.1.md`（visset + bitmap HUD + 分组）、`validation_record_1.1.0.md`（Sky Disc）、`validation_record_1.0.1.md`（性能）、`validation_record_1.0.0.md`（GGX）、`validation_record_0.9.0.md`（CIE 146）、`validation_record_0.8.0.md`（数值）、`validation_record_0.8.1.md`（图标）、`validation_record_0.8.2.md`（全名引脚 / 最近点）、`validation_record_0.8.3.md`（进度带 / 冻结 / 取消 / 数值 A/B）、`validation_record_0.8.4.md`（遮挡复核 / 分组过滤）、`validation_record_0.8.5.md`（B 伪色 mesh / Solver 分隔线与输出分布）、`validation_record_0.8.6.md`（B 辐照度通道，已回退）与 `validation_record_0.8.7.md`（回退验证）与 `validation_record_0.8.8.md`（Nearest 图标）。

**0.8.5**：B 电池改为与 C 相同的**伪色 mesh**（`face_luminances` dense + `sqrt(B/Bmax)` 五段渐变，无路径灰）；Solver 在进度区上方加一条横向分隔线，4 个输出端在分隔线上方的引脚区内**均匀分布**。

**0.8.6**：B 电池曾增加“受照辐照度”通道与第 4 输出 `face_irradiance`；按用户要求 **0.8.7 已回退**，恢复为只着色“该点该时刻看到的镜面亮度 B”（3 入 / 3 出）。镜面模型下某一时刻只有镜面方向落在太阳圆盘内的面非零，视觉稀疏是物理事实；材质（默认 fresnel 或 constant）只改变反射量，不改变角度选择性。

**0.8.8**：补齐第 10 个组件图标（`Flare Nearest Detector`，源目录 `D:\Flare\Flare_Nearest_Icon`）；10 个组件图标全部为 24×24 嵌入资源，`Icon_24x24` 实测全部非空 24×24。

**遮挡（`_occluders`）**：Mesh / Brep / Surface / Extrusion，反射率强制为 0；路径在"检测器→镜面"或"镜面→太阳"任一段被挡即无事件。要求 `min_throughput_ > 0`；Brep 会被网格化，精确几何请优先传 Mesh。
**0.8.4 遮挡复核**：功能正确。0.8.3 的「遮挡失效」是测试坐标错误；用正确检测点复测，前挡板/前向全挡板均 0 事件、部分挡板 17/40、远处挡板不影响。0.8.4 新增原生过滤：`constant|0` 三角形只参与遮挡、不进入平面分组，`Plane groups` 保持稳定。详见 `flare/tests/validation_record_0.8.4.md`。

**图标**：10 个组件图标与插件整体图标（24×24）以**嵌入资源**编进 `.gha`（`csharp/FlareSolver/Icons/`，由 `FlareIcons` 读取；`GH_AssemblyInfo.Icon` 与丝带 `Flare` 标签图标同源），Yak 包图标是唯一独立文件 `flare-package-icon.png`（64×64，`manifest.yml` 的 `icon:`）。

### 发布形式：Yak 包

`dist/flare-glare-1.0.0-rh8_37-win.yak` 按官方包结构构建
（[The Anatomy of a Package](https://developer.rhino3d.com/guides/yak/the-anatomy-of-a-package/)）：

```text
flare-glare-1.0.0-rh8_37-win.yak
├── manifest.yml
├── FlareSolver.gha        ← 插件必须在顶层（或 net8.0/ 这类多目标子目录）
├── flare_ffi.dll          ← 原生依赖与插件同目录（官方布局）
└── misc/                  ← README / 许可 / INTERFACE 文档
```

安装（本机已验证）：

```powershell
& "C:\Program Files\Rhino 8\System\Yak.exe" install "D:\Flare\dist\flare-glare-1.0.0-rh8_37-win.yak"
```

安装位置（Rhino 8，按用户）：`%APPDATA%\McNeel\Rhinoceros\packages\8.0\flare-glare\1.0.0\`
——`.gha` 与 `flare_ffi.dll` 同目录，Grasshopper/Rhino 自动加载，无需改任何搜索路径。
发布到 yak.rhino3d.com 后在 Rhino 的 PackageManager 里搜索 `flare-glare` 即可安装/升级。

**原生库定位（不再写死路径）**：`FlareNativeLoader` 在装配加载时注册 `DllImport` 解析器，按顺序尝试

1. `FLARE_FFI_DLL` 环境变量（文件或目录，开发/测试覆盖用）；
2. **插件自身所在目录**——通过组件代理的 `IGH_ObjectProxy.Location` 取得，即使 Grasshopper 以字节方式加载 `.gha`（`Assembly.Location` 为空）也能拿到安装路径，Yak 包/manual 安装都适用；
3. 程序集所在目录（按文件 `LoadFrom` 时）；
4. 宿主 `Rhino.exe` 目录；
5. `D:\Flare\dist`（本机开发布局，兜底）。

Solver 的 `report` 第 2 行打印实际加载的 DLL 路径（`Native library: …`），便于排查。

### 构建 Yak 包

`powershell -File tools\build-yak.ps1`：清理 `.tmp\yak_stage` → 复制 `yak\manifest.yml` + `dist\FlareSolver.gha` + `dist\flare_ffi.dll` + `misc/` 文档 → `yak build --platform win` → 输出到 `dist\`。
**版本号两处同步**：`yak/manifest.yml` 的 `version` 与 `csharp/FlareSolver/FlareSolver.csproj` 的 `<Version>`（当前 0.9.0）；`yak build` 会按包内 `.gha` 的 RhinoCommon 版本自动加发行标签（当前 `rh8_37-win`）。

### 开发/手动安装（可选，替代 Yak）

先完全退出 Rhino，把 `FlareSolver.gha` **和** `flare_ffi.dll` 放进同一个 Grasshopper 搜索目录（如 `%APPDATA%\Grasshopper\Libraries`），再启动 Rhino。两者必须同目录——解析器第 2 条就是"插件旁边"。

- **不要同时保留 Yak 包与手动副本**：两份 `.gha` 的组件 GUID 相同，Grasshopper 会同时注册两套，容易混淆。
- **换二进制必须换新 Rhino 进程**：`Assembly.LoadFrom` 按路径缓存，且 Rhino 会锁住已加载的 `.gha`。

### 与 0.6.1 Python 组件并存 / 回退

- 两套前端**互不干扰**：C# 组件 P/Invoke `flare_ffi.dll`；Python 组件仍用 `%APPDATA%\Grasshopper\UserObjects\Flare\_flare_engine.v26.cp39-win_amd64.pyd`（或 `dist` 下的同名文件）。
- **`run_id` 不通用**：C# 与 Python 各自维护进程内结果库（都是 `FLR-<24 hex>` 外观）。混用时各自从对应 Solver 取 `run_id`。
- **回退**：画布换回 0.6.1 的 Python 三组件即可，`dist` 不需要改动；如需同时保留，建议分两个 GH 文档/分组。
- C# 结果库上限：**8 条 / 4096 MB**（环境变量 `FLARE_MAX_STORE_MB` 可调），超出按最近最少使用淘汰并释放原生内存。

## 0.6.1：Python 三电池（并存）

### 推荐工作流

使用三个组件：

1. **Flare / Engine → Flare Reverse Glare Solver**；
2. **Flare / Results → Flare Annual Glare**；
3. **Flare / Results → Flare HOY Glare**。

将 Solver 的 `run_id` 连接到 Annual 或 HOY 的 `_run_id`。Solver 保留紧凑结果，Annual 输出年度影响时长与连续超标统计，HOY 输出指定 Ladybug HOY 的亮度/影响分布和可选单点明细。

示例：[Flare Workflow GPU Example.gh](<Flare Workflow GPU Example.gh>)；CPU 示例同名但标记 CPU。

详细规则见 `../flare/WORKFLOW.md`。

## 兼容的详细组件

原有 **Flare / CPU** 和 **Flare / GPU → Flare Reverse Glare** 组件仍保留，用于逐路径诊断和黄金对照。它们会输出全部唯一光路明细，不适合作为大规模全年分析的唯一发布方式。

## 安装

将需要的 `.ghuser` 放入 `%APPDATA%\Grasshopper\UserObjects\`。GPU 求解还需要：

`%APPDATA%\Grasshopper\UserObjects\Flare\_flare_engine.v23.cp39-win_amd64.pyd`

也可以通过 Solver 的 `engine_` 或详细 GPU 组件的同名输入指定模块目录。当前开发默认目录为 `D:\Flare\dist`。安装或更新后重启 Rhino，并重新放置画布上的 3 个组件（0.6.0 起组件内嵌的原生管线与 0.5.0 不同）。

0.6.0 起 `backend_="gpu"` 默认使用原生闭环管线（`FLARE_PIPELINE=native` + 原生太阳目录）。A/B 或排障时可显式设置 `FLARE_PIPELINE=legacy`（或 `skygrid`）与 `FLARE_NATIVE_SOLAR=0`。

0.6.1 起 Solver 新增 `max_distance_`（默认 0 = 不限）：点到网格三角面的距离超过该值的采样点跳过计算，Annual/HOY 仍显式输出 0，报告显示跳过数量。**CPU 后端已改为测试专用**：`backend_="cpu"` 在未设置 `FLARE_ALLOW_CPU=1` 时会直接报错，正式使用请保持 `gpu`（CPU 路径极慢，只用于最小规模黄金对照）。

0.8 的 C# 前端按 Rhino 实际 .NET 运行时对齐（0.8 起目标框架为 net8.0-windows，右键菜单需要 WinForms）：本机 Rhino 8.37 实测为 .NET 10.0.2，探针 `.gha` 以 net8.0 构建并可加载（net8.0 程序集在 .NET 10 上向下兼容）；不要把“Rhino 8 默认 .NET 7”当作固定前提。

目标平台为 Windows x64、Rhino 8 内嵌 CPython 3.9；GPU 驱动需要 acceleration structure、ray query、buffer device address 和 deferred host operations。

旧文件名 `.cp39...`、`.v2...` 到 `.v22...` 是早期构建，保留作回滚点；**0.6.1 发行用 v23**，0.7 的 Python 侧随 Track 1 升到 **v26**（两者都是 ABI 3，Solver 29 入 / 7 出）。0.6.0 的原生闭环把剔除、GPU 追踪、候选字段评估与验收放在同一个 Rust 调用里：T0 约 0.2 s、T2（100 点全年，98.5 万事件）约 1.9 s、T3（2,832 点全年，1.135 亿事件）约 116 s / 约 5.4 GB（干净进程）。0.7 的 C# 前端走同一内核：T0 0.19 s、T2 0.87 s、T3 101 s / 5,608 MB（见 `../flare/tests/validation_record_0.7.0.md`）。事件库 30 B/条（22 B 热列 + 8 B 双索引）；候选在不超过 1,000 万条时保留，改太阳圆盘可毫秒级重验收，超出后自动流式写事件（改圆盘时透明重跑）。

组件按**文件**识别同一 Rhino 会话里已加载的原生模块：只要已加载的是另一个文件，就明确报错并要求重启，而不只比较 ABI。因此**从 2026-11-25 之前的任何组件升级（包括已经装了 v7 的）都要先完全退出并重启 Rhino**，再放置 `dist` 里的新组件。`engine_` 留空时默认从 `D:\Flare\dist` 加载 v8，不需要另外复制 `.pyd`；只有用 `engine_` 指定别的目录时才需要把 v8 放到那里。

## 当前边界

- 最大镜面反射次数默认 3，可用户自定义；
- 翘曲面上的两次及以上反射序列仍依赖粗采样恰好穿过相应的三角形；平面组数最多等于三角形数，目标数随之增长；
- `_meshes` 可以直接接入翘曲（非平面）的四边形网格，不需要先三角化：Solver 把每个四边形沿较短对角线拆成两个三角形（与 Rhino 三角化的结果相同），按三角形做精确反射，输出仍用原始面号。同一个网格直接接入与先在 Rhino 里三角化，结果一致；平面网格的结果与之前逐位相同。翘曲面上相邻三角形的法线夹角小于约 0.08° 时并为一组，接受路径最多偏离日心约 0.16°（默认太阳圆盘 0.266° 之内）；镜面点恰好落在两个三角形公共边上时归属不确定。详见 `../flare/WORKFLOW.md`；
- Solver 使用解析目标路径、按时间块流式生成与候选缓存；改视角/目标/太阳圆盘只重做验收归并，不重追目标；
- GPU 在设备侧过滤未逃逸与面序列失配的目标记录；`max_targets_` 可选上限超限报错；
- Annual 新增 `rule_qualified_minutes`；无事件目标显式输出零；HOY 的 B/等级/theta/命中面来自同一代表事件，HOY 范围按目录覆盖；
- `run_=False` 时输入变化显示 `STALE`；传感器网格给出质心偏移诊断；
- Solver/Annual/HOY 自动记录分阶段运行时间到 `D:\Flare\.runs\timing\`（`FLARE_TIMING=0` 关闭），用 `tools\summarize_timing.py` 查看；HOY 范围按分析年份的日历长度，目录未覆盖的时刻输出 `night`/`not_computed`；
- 目标生成、追踪、验收、缓存按计划完成并有小规模对照；Vulkan 侧完成持久 staging 池与 fence 提交等待，dispatch/read 合批、材质/变换局部更新与 AS compaction 未实现；
- 连续分析支持 `0 < time_step_minutes_ ≤ 1`；
- B=rho×E/π，单位 cd/m²；不是 DGP/DGI/UGR；
- 年度主指标为影响区间分钟数、连续超标次数和最长连续时间，不使用无时间权重的样本总和；
- 结果目前保存在当前 Rhino 进程内，尚未实现跨重启持久化；
- GPU 原生调用同步执行，不能在调用中途响应 GH ESC；
- 原生场景 revision 改变时首版整体重建；
- 已完成小规模 CPU/GPU 和 GH 验证，未进行百万射线、真实模型或全年 1 分钟性能基准。

许可与改编来源见 `THIRD_PARTY_NOTICES.md` 和 `Foton-MIT.txt`。
