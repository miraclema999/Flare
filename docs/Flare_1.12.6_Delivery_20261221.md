# Flare 1.12.6 交付记录（2026-12-21）

> 版本：**1.12.6**　　核心 ABI：**4**　　规则版本：**`1.11.0-r3`**　　组件数：**27 C# + 3 材质 Value List `.ghuser`**　　模板：**8（含 TemplateOPPO）**
>
> 交付范围：修复 `disk_integration_=True` 时掠射事件大椭圆足迹导致的求解停滞（`DiskFootprint::mark` 网格跨度整数溢出），升级版本/手册/模板/Yak 并安装验证 Rhino 8.38 与 Rhino 9.1。未修改系统级环境变量，未上传公共包源，未 commit / push Git；外部实验数据目录保持只读未改动，`Foton-MIT.txt` 保留。

---

## 1. 问题与根因

用户用例 `TemplateOPPO.gh`（1,520 个采样点、全年 Full、`disk_integration_=True`）：
- `disk_integration_=False` 时 Solve 约 1.8–2.3 s 完成；
- `disk_integration_=True` 时进度很快到达 95%，随后长期停滞（阶段文字停在 `cancelling...`）。

根因位于 `engine/crates/flare-pipeline/src/lib.rs` 的 `DiskFootprint::mark`：

- 该函数用太阳圆盘椭圆近似为每个事件涂布面图足迹，并先计算其世界空间 AABB 覆盖的 8 m 网格范围：
  ```rust
  if (i1 - i0 + 1) * (j1 - j0 + 1) * (k1 - k0 + 1) > 4096 {
      return;
  }
  ```
- 对近乎平行于反射面的掠射事件，`cosine = |axis·normal|` 很小（阈值仅 `>1e-6`），而 `major_radius = minor_radius / cosine` 可达数百公里甚至更大；AABB 在多个轴上的网格跨度可达数万到数十万格。
- 三个 `i32` 跨度相乘会整数溢出回绕；当回绕结果为负或小于 4096 时，`> 4096` 保护被绕过，随后三重循环遍历数十亿个网格单元，表现为求解停在 95% 不再前进。
- 进度停在 95% 也符合现有进度机制：C# 仅在 chunk 边界（以及 prepare 取消回调）更新进度，`0.08 + 0.87*seen/estimate` 封顶 0.95；1,520 点 / 128 点每 chunk 估计 12 个 chunk，第 12 次回调后进度达到 95%，此后进入最后一个 chunk 的 Stage3 面图绘制/脚印循环，没有进一步进度回调；且该长循环没有取消检查，所以 Esc 只能等它返回。
- `disk_integration_=False` 时不创建 `DiskFootprint`，走 `FacePending::Indices` 的紧凑面图路径，因此不受影响。

## 2. 修复内容

`engine/crates/flare-pipeline/src/lib.rs`：
- 在 `DiskFootprint::mark` 增加 `major_radius` 有限性/正值检查与 `extent/min/max` 有限性检查。
- 网格范围改为先以 `f64` floor 保存 `bounds`，校验每对 low/high 有限且 `low <= high`、落在 `i32` 可表示范围；再用 `f64` 计算三个 span 并检查每个 span 有限且 `> 0`；最后用 `spans[0] * spans[1] * spans[2] > 4096.0` 判断是否跳过足迹。这样彻底避免 `i32` 溢出绕过保护，同时保持原有“超过 4096 格跳过足迹”的安全设计。
- 新增回归测试 `disk_footprint_tests::grazing_footprint_skips_instead_of_overflowing_grid_span`：构造平面 `x+y=0` 与近掠射射线（余弦约 `4e-6`，major radius 约 464 km，x/y 网格跨度约 8.2 万格），验证修复后立即返回且不再进入数十亿格循环；原有 `footprint_paints_neighbour_panels` 继续通过。

数值口径不变：事件生成、亮度/角度/严重度、Annual Basis、S1–S4、HOY 等核心结果不受影响；仅修复面图足迹的安全计算路径。

## 3. 版本与文档

- 产品版本升级为 **1.12.6**：C# 报告头、`FlareInterop.EnsureAbi` 版本锁/错误文案、`FlareSolver.csproj`、`FlareMetricsCheck` 断言、`flare-ffi` 版本串（`flare-ffi 1.12.6 (ABI 4, ...)`）与 `yak/manifest.yml` 同步。
- Agent 手册重命名为 `docs/Flare_1.12.6_实验调用手册_Agent版.md` / `docs/Flare_1.12.6_Experiment_Invocation_Manual_Agent_EN.md`，中英文用户手册、`INTERFACE.md`（新增 §5.31.14）、`dist/README.md`、`docs/Flare_GroupMinutes_API_CN.md` 与 `tools/build-yak.ps1` 同步。
- 7 个 `Flare Examples` 模板在 Rhino 8.38 中使用已安装的 1.12.6 GHA 重新生成：`.ghx` 内嵌 `FlareSolver, Version=1.12.6.0`；`.gh` 加载验证为 `1.12.6.0`；`04 Face Maps` 标题为 `12.6`；Settings 仍为 13 个输入含 `mixed_cull_`（默认 True）。
- 同时将自包含的 `TemplateOPPO.gh`（4 个建筑立面 Brep、采样点、曲线及输入均内嵌，无外部 3dm；1,520 点，含 Annual Basis + S2 Window -> Heatmap 的 `detector_target_ids`/`Member Index`/`List Item` 映射链）复制到 `templates/`，包内 Examples 共 **8 个模板**；三个 Yak 包已重建并重新安装。

## 4. 验证记录

### 4.1 自动化测试
- `flare-pipeline` 单元测试：`34 passed; 0 failed; 1 ignored`（含新增 `grazing_footprint_skips_instead_of_overflowing_grid_span` 与 `footprint_paints_neighbour_panels`）。
- `flare-vulkan` `mixed_cull_uses_settings_unless_env_overrides`：通过。
- C# `RhinoVersion=8`、`8.20`、`9` 三套 Release 构建：0 errors。
- `FlareMetricsCheck`（1.12.6 DLL）：native 版本 `flare-ffi 1.12.6 (ABI 4, ...)`；`public readers check: PASS`；`summary+fine native smoke: PASS`；对齐层报告断言 1.12.6 通过。
- 本轮未重跑 GPU parity / C2 diff（除该面图安全修复外求解路径未变；前版 1.12.5 已通过 5/5、12/12）。

### 4.2 Rhino 8.38 fresh（安装版 `packages\8.0\Flare\1.12.6`）
- 加载程序集：`FlareSolver, Version=1.12.6.0`；DLL 路径 `...\packages\8.0\Flare\1.12.6\flare_ffi.dll`（sha256 `a0e0f2de`）。
- `TemplateOPPO.gh`（1,520 点、全年 Full、`disk_integration_=True`）：**1.75 s** 完成，事件 **2,287,555**，run_id `FLR-c981b7d06dba037795627125`，0 errors/warnings；报告首行 `Flare Reverse Glare Solver 1.12.6 / flare-ffi 1.12.6`，`Cull path: GPU fused (auto)`，`Face map: per-detector; 13,362,320 cells`，`Disk integration: on`。
- 同一 `TemplateOPPO.gh` 关闭 `disk_integration_`（Rhino 9.1 验证）：**2.32 s**，事件同为 **2,287,555**，run_id `FLR-f8d59ec60577df416ff86bb3`，0 errors；证明开关只改变面图/显示与缓存，不改变事件数。
- 模板 01 默认：**7,957,896** 事件、run_id `FLR-d2223118c38197b59657ea4a`、报告 1.12.6、`Cull mixed:` 行、0 errors/warnings。

### 4.3 Rhino 9.1 fresh（安装版 `packages\9.0\Flare\1.12.6`）
- 加载程序集 `FlareSolver, Version=1.12.6.0`；DLL 路径 `...\packages\9.0\Flare\1.12.6\flare_ffi.dll`（sha256 `a0e0f2de`）。
- `TemplateOPPO.gh`（disk=True）：**1.71 s** 完成，事件 **2,287,555**，run_id `FLR-c981b7d06dba037795627125`，0 errors；报告 1.12.6、`Cull path: GPU fused (auto)`、`Disk integration: on`。
- 模板 01 默认：7,957,896 事件、run_id `FLR-d2223118c38197b59657ea4a`、报告 1.12.6、`Cull mixed:` 行、0 errors/warnings。

### 4.4 包与安装一致性
- 三个 Yak 包各 **23** 个文件（新增 `TemplateOPPO.gh`）；`misc/manuals/` 四手册、8 模板、GHA/DLL、README/INTERFACE 与源文件逐文件哈希一致。
- Rhino 8.38 已安装的 `1.12.6`（`rh8_38`）与 Rhino 9.1 已安装的 `1.12.6`（`rh9_1`）逐文件与包内容一致；`rh8_20` 包内容对照源码一致。
- 本机旧 `1.12.5` 目录可能仍被用户已打开的 Rhino 会话占用；新的 Rhino 进程按包管理器 active manifest 加载 1.12.6（已通过 fresh 验证）。关闭旧 Rhino 会话后重新打开即可使用 1.12.6。

## 5. 最终产物 SHA-256（2026-12-21 1.12.6）

| 文件 | SHA-256 |
|---|---|
| `dist/flare_ffi.dll` | `a0e0f2dea61fc9467fa6283a1014ea797eea225a71edad1b5369f9b8da438b18` |
| `dist/FlareSolverRH8.gha` | `631c6f0069485cf618dc889b277861dc43e03087faed6b7ff181006101e9c42b` |
| `dist/FlareSolverRH820.gha` | `ab553f0bd9ac4c21baa8432b3b7afb15d532d2640e51aeff3633750716dd3c41` |
| `dist/FlareSolverRH9.gha` | `c254d6e46312bd18294d83aebe8f3fbedfa1a0fedbfbddad4e10ddcd2ca3b2b5` |
| `dist/flare-1.12.6-rh8_38-win.yak` | `a5b57e9e5c47bbcb58e6de2d3e3c944c001e75593726c09cd8295c6af6dc2f2a` |
| `dist/flare-1.12.6-rh8_20-win.yak` | `5aed554bf3076117e1fcaa0570653a24fd8b409af013dfe1679e62213caa371c` |
| `dist/flare-1.12.6-rh9_1-win.yak` | `1f0572f60318a1465506a4c6965358a67b85b6d9585a796f933161da2b621272` |
| `dist/README.md` | `9cfd8da5cfefb76daa91f8f57ba7227dc4f6b7e46674894519ab524691441623` |
| `INTERFACE.md` | `af53f27a4835f819c827f132d0d3148a8e67cf2e5300c3c7034418dadea19c5c` |
| `yak/manifest.yml` | `4932a04b68fe3e1451095354633a3b000d67bf4a10d325cb338b2f1bea812185` |
| `docs/Flare_User_Guide_CN.md` | `ff08b05e7c07326b8ef5917d8cc067d83937fb69cac97f3cc38e7354fca0a2d5` |
| `docs/Flare_User_Guide_EN.md` | `8a151c33ac0c8c59716d908a7f3cb80b7155eaf3cab0f32bb4ee731135d62ad0` |
| `docs/Flare_1.12.6_实验调用手册_Agent版.md` | `189f7b9bdca20b7a188dbf707c17387e6da9d1c99185144e675675d5171159b5` |
| `docs/Flare_1.12.6_Experiment_Invocation_Manual_Agent_EN.md` | `e252526031d8f98db970f4b370271b7cd15dee422f904efe2e51922699043eed` |
| `templates/01_Window_Compliance.ghx` | `1a87a721a6d9c4201d275aa7171e7828c0937c1c6bab9133c7cf856d4db7ab5b` |
| `templates/02_Driver_Glare.ghx` | `c385feae1ffeb3cc7a717a8ec7c88caffee99c488971f114a5cdafa28dce5ade` |
| `templates/03_Single_Instant.ghx` | `69a7981a00a85a0a757daa49d8c7b559e1f7088ca73aa0106a728c9c2b59e01c` |
| `templates/04_Face_Maps.ghx` | `f2f006e81daed20261646af877a51c1ec8f7c6dd8869acc171a49825057750e1` |
| `templates/05_Sky_Disc_Dome.ghx` | `2ca9de4650719e23d95db1747d19dc79117a5ab8f92c84ad1fbe2550e821116b` |
| `templates/06_City_Summary.gh` | `5d51cde6434b15714f65f1866a33d7e2fead2b8a5a39350c3328815b64a5b2d8` |
| `templates/Template_SolverAll.gh` | `7d75915fe16b99210f3c90eb2f3c761ea4ddd9ab3334305f3ce7f4f8c8a54e9c` |
| `templates/TemplateOPPO.gh` | `8007ad496058d74a8a12e8b6270df51f65ce341f9f95ca0cad77de55a6ef13c9` |
