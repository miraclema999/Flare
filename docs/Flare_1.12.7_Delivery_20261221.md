# Flare 1.12.7 交付记录（2026-12-21）

> 版本：**1.12.7**　　核心 ABI：**4**　　规则版本：**`1.11.0-r3`**　　组件数：**27 C# + 3 材质 Value List `.ghuser`**　　模板：**8（含 TemplateOPPO）**
>
> 交付范围：1.12.6 已推送公共 Yak 后发现 manifest `description` 为历史发行说明逐版追加（21,610 字符）且已发布版本不可编辑，故按 Yak 官方规则发布 **1.12.7**：精简 description、同步产品版本/程序报告/FFI 版本串/文档/模板引用，并重打三个 Yak 包。**功能与 1.12.6 完全相同，不改变 ABI 4、规则 `1.11.0-r3`、组件/引脚、数值结果或保存格式。** 1.12.7 已推送公共 Yak（三个 distribution 均成功）并发布 GitHub Release v1.12.7；1.12.6 保留未 yank；未修改系统级环境变量。`Foton-MIT.txt` 保留。

---

## 1. 背景与合规路径

- 公共 Yak 的 `Flare 1.12.6` 已上线（三个 distribution：`rh8_20`、`rh8_38`、`rh9_1`；owner 马辰龙；`download_count=0`）。
- 1.12.6 的 manifest `description` 包含 1.7.1–1.12.6 逐版追加的英文 changelog 与 `unreleased plugin`/`local Yak` 等内部措辞，共 **21,610 字符 / 2,969 词 / 311 行**。
- Yak 已发布版本不可覆盖/编辑；`yak yank Flare 1.12.6` 只从索引隐藏，被 yank 的版本不能重新 push，官方要求升级版本号重发；全部 yank 会使包暂时从索引消失；联系 McNeel 删除包会导致包名不可复用。
- 因此发布 1.12.7：新 manifest 使用精简 description（**788 字符 / 106 词**），版本号全链路同步；1.12.7 上线并核验后是否 `yak yank Flare 1.12.6` 由用户决定。

## 2. 1.12.7 改动内容

- `yak/manifest.yml`：`version: 1.12.7`；`description` 替换为包简介（功能概述、27 组件、ABI 4、规则 `1.11.0-r3`、8 模板、3 材质 `.ghuser`、`misc/manuals/` 文档、并说明 1.12.7 为打包元数据与版本同步更新）。
- 产品版本同步：
  - `csharp/FlareSolver/FlareSolver.csproj` `<Version>1.12.7</Version>`；
  - C# 各组件报告头、`FlareInterop.cs` 的 `EnsureAbi` 版本锁/错误文案（26 个 C# 文件共 48 处 1.12.6→1.12.7）；
  - `csharp/FlareMetricsCheck/Program.cs` 报告断言；
  - `engine/crates/flare-ffi/src/lib.rs` 版本串 → `flare-ffi 1.12.7 (ABI 4, ...)`；
  - `docs/Flare_User_Guide_CN.md`、`docs/Flare_User_Guide_EN.md`、`docs/Flare_GroupMinutes_API_CN.md`；
  - Agent 手册重命名为 `docs/Flare_1.12.7_实验调用手册_Agent版.md` / `docs/Flare_1.12.7_Experiment_Invocation_Manual_Agent_EN.md`；
  - `INTERFACE.md` 新增 §5.31.15，并同步当前版本引用；
  - `dist/README.md` 增加 1.12.7 发行说明与安装章节；
  - `tools/build-yak.ps1` 指向 1.12.7 Agent 手册；
  - 8 个模板（5 个 `.ghx` XML + 3 个 `.gh` 原始 deflate GH_IO 流）内嵌 `FlareSolver, Version=1.12.7.0`；`04 Face Maps` 标题更新为 `04 Face Maps (12.7)`。
- 历史 1.12.6 记录与发行说明段落保持为历史文本，不追溯改写。

## 3. 验证记录

### 3.1 原生与 FFI

- `powershell -File .tmp/build_ffi_release.ps1`：release 构建成功；`dist/flare_ffi.dll` 3,819,585 B，SHA-256 `a8696ef3…`；DLL 内含 `flare-ffi 1.12.7 (ABI 4, ...)`，不含 `flare-ffi 1.12.6`。
- Rust lib 单元测试（`.tmp/cargo_tests_1127.log`）：
  - `flare-core`：**145 passed; 0 failed**；
  - `flare-ffi`：**55 passed; 0 failed; 1 ignored**；
  - `flare-pipeline`：**34 passed; 0 failed; 1 ignored**（含 `grazing_footprint_skips_instead_of_overflowing_grid_span`）。
- `FlareFfiSmoke.exe`（`FLARE_FFI_DLL=D:\Flare\dist\flare_ffi.dll`，`.tmp/smoke_1127.log`）：ABI 4、catalog 3561 samples、solve 3032 events、annual/hoy/disability/group-minutes/calendar-mask/annual-s2 全部 status 0，**`smoke failures: 0`**；末行版本串 `flare-ffi 1.12.7 (ABI 4, ...)`。
- `FlareMetricsCheck.exe dist/flare_ffi.dll`（`.tmp/metrics_1127.log`）：`native: flare-ffi 1.12.7 (ABI 4, ...)`；events 14；annual detail 240.000 / maxB 14666.3；stride S1/S2/S3 结果与 1.12.6 一致；`summary+fine native smoke: PASS`；**`public readers check: PASS`**。

### 3.2 C# 三套 GHA

- `dotnet build csharp/FlareSolver/FlareSolver.csproj -c Release -p:RhinoVersion=8|8.20|9 -t:Rebuild`：三套均 **0 errors**（208 warnings，均为既有可空/模块初始化器警告）。
- `AssemblyName.Version` 实测：
  - `dist/FlareSolverRH8.gha` → `1.12.7.0`（526,848 B）
  - `dist/FlareSolverRH820.gha` → `1.12.7.0`（526,848 B）
  - `dist/FlareSolverRH9.gha` → `1.12.7.0`（527,360 B）
- 二进制内无 `1.12.6` 字符串；UTF-16 字符串含 `1.12.7`。

### 3.3 模板与安装后 Rhino 8 / Rhino 9 fresh 验证

- 三个 1.12.7 Yak 包已本地 `yak install`：
  - Rhino 8：`%APPDATA%\McNeel\Rhinoceros\packages\8.0\Flare\1.12.7`（`rh8_38` 包；`FlareSolver.gha` = `2679db21…`，`flare_ffi.dll` = `a8696ef3…`）；
  - Rhino 9：`%APPDATA%\McNeel\Rhinoceros\packages\9.0\Flare\1.12.7`（`rh9_1` 包；`FlareSolver.gha` = `62dd10c1…`，`flare_ffi.dll` = `a8696ef3…`）；
  - 两处 `manifest.txt` 均为 `1.12.7`，安装文件哈希与包内一致。
- 分别启动全新 Rhino 8.38 与 Rhino 9.1 实例（MCP slot，验证后关闭）加载已安装包（日志 `.tmp/verify_1127_rh8.json`、`.tmp/verify_1127_rh9.json`）：
  - 加载程序集：`FlareSolver, Version=1.12.7.0`；
  - 反射调用 `FlareNative.Version()`：`flare-ffi 1.12.7 (ABI 4, ...)`；
  - 8 个模板全部通过 `GH_IO` 静默加载（未触发求解），Flare 组件实例均引用 `1.12.7.0`，**0 errors**：

| 模板 | 对象数 | Flare 组件数 | 版本 | errors |
|---|---:|---:|---|---:|
| `01_Window_Compliance.ghx` | 39 | 12 | 1.12.7.0 | 0 |
| `02_Driver_Glare.ghx` | 36 | 6 | 1.12.7.0 | 0 |
| `03_Single_Instant.ghx` | 33 | 8 | 1.12.7.0 | 0 |
| `04_Face_Maps.ghx` | 44 | 9 | 1.12.7.0 | 0 |
| `05_Sky_Disc_Dome.ghx` | 22 | 4 | 1.12.7.0 | 0 |
| `06_City_Summary.gh` | 36 | 12 | 1.12.7.0 | 0 |
| `TemplateOPPO.gh` | 45 | 16 | 1.12.7.0 | 0 |
| `Template_SolverAll.gh` | 55 | 20 | 1.12.7.0 | 0 |

> 说明：本轮只做版本/元数据同步，未重跑 GPU parity/C2 diff/模板全量求解（前版 1.12.6 的求解数值未改）；fresh Rhino 仅验证程序集/原生版本加载与模板反序列化。已有 Rhino 会话需重启后才会加载 1.12.7；旧画布电池需重新放置或等待下一次加载（组件实例保留旧程序集会话）。

### 3.4 Yak 包内容一致性

- 三个包各 **23 个文件**：`manifest.yml`、`FlareSolver.gha`、`flare_ffi.dll`、`flare-package-icon.png`、3 个 `.ghuser`、`misc/`（README/INTERFACE/THIRD_PARTY_NOTICES/Foton-MIT + 4 手册）、`templates/`（8 模板）。
- 包内 `manifest.yml`：`version: 1.12.7`、`authors: Chenlong Ma <miraclema999@gmail.com>`、`platform: win`、`icon: flare-package-icon.png`、包含 `guid:c3f1c3a2-45a1-4f2b-9a6f-6a1d2b7e5c88` 关键字；description 为 788 字符精简文本。
- 包内 `misc/README.md`、`misc/INTERFACE.md`、`misc/manuals/` 四手册与源文件逐文件哈希一致；8 个模板内嵌 `1.12.7.0`。
- 三包工具链：`tools/build-yak.ps1`（Rhino 8 Yak 0.15.5），`rh8_38` 用 `FlareSolverRH8.gha`、`rh8_20` 用 `FlareSolverRH820.gha`、`rh9_1` 用 `FlareSolverRH9.gha`，均 `yak build` 成功。

## 4. 最终产物 SHA-256（2026-12-21 1.12.7）

| 文件 | SHA-256 |
|---|---|
| `dist/flare_ffi.dll` | `a8696ef3755af9e2d7c58bc63263cf90dfe88e1391817350e22cf638a6568be2` |
| `dist/FlareSolverRH8.gha` | `2679db210ba27b197ce9699ae951525a5fba9a3472ca83f7090b4a759d275020` |
| `dist/FlareSolverRH820.gha` | `a678c9cb2bd9a3482c3b4c508a6361791002b44c4b5dca8b5c496e5bbb2b408f` |
| `dist/FlareSolverRH9.gha` | `62dd10c10a3c3a3c46e6b0b40549dec4f324c23c91da6e15a1ab45bd60638491` |
| `dist/flare-1.12.7-rh8_20-win.yak` | `021a40a9430d6bb22b68420b33404775ee844c7cf0ac46364c21f48305ec9133` |
| `dist/flare-1.12.7-rh8_38-win.yak` | `23be98e4d8f42112b337613bccadc895a7b40473384db270938a44f6c9a45a86` |
| `dist/flare-1.12.7-rh9_1-win.yak` | `63988715520988c61f8afa83ab148d2dae2c567a4533d8cbe1141054269af9f6` |
| `yak/manifest.yml` | `6984ab8f9d2c993a7a9adc34b875b796d751f5d2ba06e12255698f7aa58e41a9` |
| `dist/README.md` | `44e79ff59d49d89ed92fbf37791fbe203ee190c9cdfcf7675a14636760fad6e7` |
| `INTERFACE.md` | `7c3d2e9021051638eac1d9cb6d3461f960e4a765f7e623be4828f0cd6cb4d452` |
| `docs/Flare_User_Guide_CN.md` | `d52eb58a03bfe1dc2d5a1564da3d06582e877cc6fa20684f719fd3174625635b` |
| `docs/Flare_User_Guide_EN.md` | `09ffe87247dab2dd8f3ac8dfde9efb4cc1c97d643ee1e61ab4cf9444bafc9559` |
| `docs/Flare_1.12.7_实验调用手册_Agent版.md` | `7566697db7691344a9950baa308a7cbd5c41c48bcd272d77a123540604a60104` |
| `docs/Flare_1.12.7_Experiment_Invocation_Manual_Agent_EN.md` | `c9e2601302868d06021dc3dbecdb9619c547b1680bceeb06f3917e2472de3da0` |
| `templates/01_Window_Compliance.ghx` | `2313a200de3ebb10364bfae224bf49da78a606808f338c2dbe72ae1bbb0818fe` |
| `templates/02_Driver_Glare.ghx` | `902378c293d559e051ef91543815d500cafb21b9a48a223dd7e0a0a76adf949c` |
| `templates/03_Single_Instant.ghx` | `c456dd907fb7031e1a1cde18cd85d43d75bb4eda2bd0a9c03b511ea57c5bd3eb` |
| `templates/04_Face_Maps.ghx` | `beafb81b6bdb9d68590fa3d0257fbc69c658e26cb45d93f92f3b38125a0d6a50` |
| `templates/05_Sky_Disc_Dome.ghx` | `c187b400c49cf46daef53146d895ca6e5976361601fac3758a7a56907e8b894a` |
| `templates/06_City_Summary.gh` | `db8d0bcbc9b9fee75e43f86a5a86e9f0ca6e41064d392a6a9206c41f610f221a` |
| `templates/TemplateOPPO.gh` | `9c3b05ae6e3d08829404b15c9e86636da5c1af288a7bd7e47fe02ab4cd164a15` |
| `templates/Template_SolverAll.gh` | `fb94669d0fc539973b2de03a8ef7cb9043755d178deca7cf7acb942655c72044` |

## 5. 发布状态（2026-12-21 完成）

1. 公共 Yak：`Flare 1.12.7` 已推送成功（`rh9_1`、`rh8_38`、`rh8_20` 三个 distribution）；`GET https://yak.rhino3d.com/packages/Flare` 返回最新 `1.12.7`，`/versions/Flare` 含 `1.12.7`（description 787 字符）与 `1.12.6`；从 `files.mcneel.com` 下载的三个 1.12.7 包 SHA-256 与本地 `dist/` 逐字节一致。
2. `yak yank Flare 1.12.6` **未执行**：保留 1.12.6 不影响 `Flare` 包名/所有权；1.12.7 为最新版与默认展示。若以后需要隐藏旧版可执行 `yak yank Flare 1.12.6`（可被 `yak unyank` 反向恢复；yank 的版本不能重推，已安装用户不受影响）。
3. GitHub `miraclema999/Flare`：`main` 已更新到 1.12.7（`489da8b`、`cba66e6` 及后续文档提交）；GitHub Release **v1.12.7** 已创建并设为 latest，附三个 1.12.7 Yak（GitHub 返回的 asset sha256 digest 与本地一致）；旧 **v1.12.6** Release 按用户要求保留可见。
