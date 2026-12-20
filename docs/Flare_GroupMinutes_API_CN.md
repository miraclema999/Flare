# Flare 1.12.7 Group-Minute 导出 API

日期：2026-12-19  
状态：源码实现（`flare_ffi.dll` ABI 4 追加导出，`FlareSolver.gha` 1.12.7）  
对应规格：Group-Minute API 规格（内部文档，不随仓库发布）

---

## 1. 它做什么

一次求解得到的 `run_id` 在**同一进程内、释放之前**，可以按“物理受体组 × 日历分钟”流式导出稀疏表：

- 主键：`(scenario_id, group_id, date, minute_of_day)`；
- 默认只写有事件的行（Sparse）；可选 `include_inactive` 输出白天无事件行；
- 同时导出每纬度一张 `365 × 1,440` 的**太阳历掩膜**，离线补零时用它恢复白天分母；
- 组映射独立于 `_target_ids`，不会改变光学求解或 Annual/S1–S4 判定。

原生入口：`flare_group_minutes_v1`（C ABI v1，结构体均以 `struct_size` 开头）。  
C# 入口：`FlareReaders.ExportGroupMinutes` / `ExportCalendarDaylightMask`。  
离线工具：`python -m flare_export`（包名 `flare-export`）。

> 注意：C# 在进程内写 **Sparse CSV/CSV.GZ**（1.9.3 默认压缩）；Parquet 由离线 CLI 转换。  
> 1.9.3 起 `CompressSparse=true` 为默认：传入 `.csv` 会实际写成 `.csv.gz`，`GroupMinuteExportResult.Path` 返回真实路径；设 `CompressSparse=false` 才写未压缩 CSV。
> 1.9.4 起 `TimeBasis=1` 输出**事件级 AT 分箱**（跨纬度分析用），`TimeBasis=2` 保留 local standard；AT 主表必须配套 `ExportCalendarDaylightMask(runId,path,1)`。  
> `summary_only_ = True` 的求解不保留逐事件行，导出会明确报错。

---

## 2. C# 用法

```csharp
using FlareSolver;

// Solver 返回 runId 后，趁结果还在会话库（最近 8 个）里调用：
var options = new GroupMinuteOptions
{
    IncludeInactive = false,          // Sparse
    ApplyDirectSunExemption = true,   // 有 packed scene 时按 CIE40 直射豁免
    ScenarioId = "P1_lowe_16_lat35",  // 写入 scenario_id 列
    Prototype = "P1",
    Material = "lowe_16",
    Latitude = 35.0,
    RhoNormal = 0.16,                 // 该场景的法向反射率
    CompressSparse = true,            // .csv -> .csv.gz
    TimeBasis = 1,                    // 1.9.4: apparent solar (AT)
};

GroupMinuteExportResult sparse = FlareReaders.ExportGroupMinutes(
    runId,
    @"D:\exp\P1_lat35_group_map.csv",
    @"D:\exp\P1_group_info.csv",
    options,
    @"D:\exp\P1_lowe_16_lat35_sparse.csv.gz"); // 36 场景建议 .csv.gz

CalendarMaskExportResult mask = FlareReaders.ExportCalendarDaylightMask(
    runId, @"D:\exp\calendar_daylight_mask_lat35.csv");

// sparse.RowCount / GroupCount / EventCount / TimeBasis / ExemptionApplied / Sha256
// mask.RowCount == 525600（2001 年）；mask 表首列为 latitude
```

输出旁会多一个 `<同名>.groups.csv` 侧车文件，保证整年无事件的组也保留元数据，供离线 Dense 物化使用。

**场景元数据必填**：每次导出必须设置 `ScenarioId`、`Prototype`、`Material`、`Latitude`、`RhoNormal`。`Prototype/Material` 使用 `P1` 和 `lowe_16` 这类短名；`Latitude` 必须等于该 run 的 catalog 纬度；`RhoNormal` 必须是材料法向反射率 `F0`。遗漏时 ABI 不会报错，但 Sparse 的对应列为空白/NaN，且不能从 `run_id`/`target_ids` 反推；Python CLI 的 `--prototype/--material/--latitude/--rho-normal` 只是物化覆盖，不能修复原 Sparse 文件。

### 2.1 group map CSV

必须覆盖全部 detector，且每个 detector 恰好映射一次：

```csv
detector_index,group_code
0,P1_1A
1,P1_1A
2,P1_1B
```

- `detector_index` 是 Solver 输入点列表的顺序（与 `Points` 下标一致）；也接受 `detector_id`（当前 Solver 中二者相同）。
- 不接受未映射的 detector；同一 detector 重复映射会报错。

### 2.2 group info CSV

```csv
group_id,group_code,group_name,receptor_domain,receptor_type,group_detector_count
0,P1_1A,residential_1A_north,FACADE_WINDOW,WINDOW,88
1,P1_1B,residential_1B_west,FACADE_WINDOW,WINDOW,140
```

- `group_id` 可省略（按行序 0..N-1）；给出时必须连续。
- `receptor_domain`：`FACADE_WINDOW` / `STATIONARY_PLAZA` / `DRIVER_ROAD`（或 0/1/2）。
- `receptor_type`：`WINDOW` / `PLAZA` / `ROAD_FLAT` / `ROAD_SLOPE`（或 0/1/2/3）。
- `group_detector_count` 可省略；给出时必须与 map 的实际计数一致。
- P1–P4 的标准组表见 `docs/group_templates/P*_group_info.csv`；完整 detector→group map 见同目录 `P*_group_map.csv`（P1 907 / P2 694 / P3 878 / P4 441）。

---

## 3. 原生 C ABI

`include/flare_ffi.h` 末尾新增：

```c
uint32_t flare_group_minutes_abi(void);          // 1
int32_t flare_group_minutes_v1(
    const void *events, const void *catalog,
    const uint32_t *detector_group, uint32_t detector_count,
    const FlareGroupInfoV1 *groups, uint32_t group_count,
    const FlareGroupMinuteOptionsV1 *options,
    FlareGroupMinuteCallbackV1 callback, void *user_data,
    uint64_t *out_rows);

uint32_t flare_calendar_mask_abi(void);          // 1
int32_t flare_calendar_daylight_mask_v1(
    const void *catalog, FlareCalendarMaskRowV1 *out,
    size_t capacity, size_t *out_count);
```

- 回调按 `(catalog_time_index, group_id)` 升序，每批 4,096 行；返回非 0 取消。
- `callback = NULL` 只计数。
- `FlareGroupMinuteOptionsV1` 为 32 B；把 `struct_size` 设为 56 可额外提供 `scene / detector_positions / eye_directions`，S4 才应用直射太阳豁免。32 B 时两列 S4 都等于“无豁免”计数。
- `FlareGroupMinuteRowV1` 为 216 B，`FlareCalendarMaskRowV1` 为 40 B。

---

## 4. 字段口径

Sparse CSV 的表头依次包含：`scenario_id, run_id, prototype, material, latitude, rho_normal, group_*`、`date, year, month, day, hour, minute, minute_of_day, day_of_year, time_basis` 以及下表指标。`prototype/material/latitude/rho_normal` 来自 `GroupMinuteOptions`；未提供时为空白/NaN，分析时应从场景矩阵补齐。

| 字段 | 口径 |
|---|---|
| `available_detectors` | 该分钟该组拥有 catalog sample 的 detector 数（正常为 `group_detector_count`） |
| `active_detectors` | 该分钟 `event_count > 0` 的 detector 数 |
| `mean_lv_*` / `mean_irefl` | 在 **active detectors** 上求平均；无 active 为 0 |
| `p50/p95_lv_cie40` | active detectors 的 `Lv(CIE40)` 线性插值分位，与 NumPy `quantile(method="linear")` 一致 |
| `min_theta_view_deg` | 该分钟所有事件的最小 θ；**无事件严格为 NaN**（CSV 空字段），绝不填 0 |
| `s1_active_detectors` | 至少一个满足 CN 国标几何条件事件的 detector 数 |
| `s2_active_detectors` | v1 历史标志计数：window 表示至少一个上海亮度违规事件，driver 表示道路几何合格事件；**不是** 1.9.8 Annual S2 的时间 OR 亮度合并判定 |
| `s3_qualified_detectors` | 固定受体至少一个 LAI qualified 且未被 10° 太阳掩膜排除事件的 detector 数；不受 CN 0–45° 仰角门限制 |
| `s4_lv_exceeded_detectors` | `Lv(CIE40) > 500 cd/m²`（不豁免）的 detector 数 |
| `s4_failed_detectors` | 应用直射豁免后仍失败（`Lv > 500` 且未豁免，或 `I_refl > 800 W/m²`） |
| `s4_failed_noexempt_detectors` | 不做豁免的 S4 失败数 |
| `max_lspec_cdm2` | `|horizontal_deg| <= 30°` 事件的最大 `L_spec`；无则为 0。`L_spec = B·π/Ω_sun·EventGeomMeta.fill_ratio`，`Ω_sun = 6.77e-5 sr`（0.266° **角半径**对应的立体角，不是 0.266 这个数值本身）；Lv 与反射辐照度则使用量化的 `fill_ratio_u16` |
| `max_n_panels` | 该组 active detector 的分钟 panel 数（按 `patch_group_id`）最大值 |

**时间基准**：`time_basis=1` 为 **AT 事件分箱**：每个 catalog sample 用 `true_solar_hour_of_sample` 归入 AT 分钟，`date/hour/minute/minute_of_day` 为 AT，`catalog_time_index` 仍指向原生 local sample；相邻 local sample 可合并到同一 AT 分钟。`time_basis=2` 为 local standard。AT 主表必须配套 `ExportCalendarDaylightMask(runId, path, 1)`；local 掩膜用 `time_basis=2`。

**AT 边界与批处理**：AT 分钟是 `[m, m+1)` 分箱；若事件在日出边界而掩膜在 `m` 的太阳高度略低于 0，`convert_group_minutes.py` 会把“下一分钟已白天”的当前格标记为白天并抬升高度，避免 Dense 把 active 行误清零。批处理入口：`run_group_minutes_batch.py`（daemon：`run_group_minutes_daemon.py`），转换：`convert_group_minutes.py`，最终清单：`finalize_group_minutes.py`。

**亚分钟 catalog**：导出按 `(day, hour, minute)` 合并同一分钟内的多个 sample；`catalog_time_index` 取该分钟第一个 sample。S4 豁免按该分钟首 sample 判定（P1–P4 的 1 min catalog 为精确口径）。

---

## 5. 离线物化 CLI

```bash
# 1) 稀疏 CSV -> Parquet
python -m flare_export convert \
  --input P1_lowe_16_lat35_sparse.csv \
  --out   P1_lowe_16_lat35_sparse.parquet

# 2) Dense：group_count x 525,600，白天无事件用掩膜补 available=group_count
python -m flare_export materialize \
  --sparse P1_lowe_16_lat35_sparse.parquet \
  --calendar-mask calendar_daylight_mask_lat35.csv \
  --groups P1_lowe_16_lat35.groups.csv \
  --scenario-id P1_lowe_16_lat35 \
  --prototype P1 --material lowe_16 --latitude 35 --rho-normal 0.16 \
  --mode dense --format parquet \
  --out P1_lowe_16_lat35_dense.parquet

# 3) Month x Hour 曝光率 + 24 节气盲区
python -m flare_export materialize \
  --sparse P1_lowe_16_lat35_sparse.parquet \
  --calendar-mask calendar_daylight_mask_lat35.csv \
  --prototype P1 --material lowe_16 --latitude 35 \
  --mode month_hour --format parquet \
  --out P1_lowe_16_lat35_month_hour.parquet
```

- `--sparse` / `--calendar-mask` 接受 `.csv`、`.csv.gz` 或 `.parquet`。
- **C# 不直接写 Parquet**；只写 Sparse CSV/CSV.GZ。36 场景建议直接导出 `.csv.gz`（P1 实测 CSV 373 MB → GZ 56 MB → Parquet 60 MB），用 `flare-export convert --remove-source` 转换后自动删除 `.csv.gz`。当前版本不支持“进程内直接写 Parquet、零临时文件”，该能力需要后续版本新增 Parquet sink。
- `--groups` 省略时自动查找 `<sparse 同名>.groups.csv`；再缺省则从稀疏行推断（要求每个组至少有一行）。
- Dense 补零规则：
  - 白天无事件：`available_detectors = group_detector_count`、`active_detectors = 0`、`min_theta_view_deg = NaN`，其余数值 0；
  - 夜间：`available_detectors = 0`、`active_detectors = 0`、`min_theta_view_deg = NaN`，其余数值 0。
- 每次输出伴随 `<out>.manifest.json`，含 `schema_version`、`run_id`、`group_map_hash`、`time_basis`、`row_count`、`sha256`、源文件哈希。
- Dense **CSV** 支持单场景断点续跑：`--resume` 会按 `group_count` 边界检查已有行数并追加缺失的组；Parquet 不支持原地续跑（先续跑 CSV，再 `convert`）。

依赖：`numpy`、`pandas`、`pyarrow`（Python ≥ 3.9），不依赖 Rhino。

---

## 6. 验收要点

1. `event_count` 总和与逐 detector-minute 一致；`active_detectors` 为事件数 > 0 的 detector 数。
2. `0 <= p50 <= p95 <= max`、`0 <= mean <= max`；无事件 `min_theta = NaN`。
3. 同一 `run_id` 更换 group map 重复导出，光学结果、`run_id`、总事件数不变。
4. Dense 行数 `group_count × 525,600`（2001 年），主键无重复；正午无眩光分钟 `available_detectors == group_detector_count`，午夜为 0。
5. `s1..s4_*_detectors <= active_detectors <= available_detectors <= group_detector_count`。
6. 公开读取 API 的底层行为不变（ABI 4 未改）：`ReadAnnualDetails` 为正式 stride=1 读取、`timeStride>1` 为仅 Full 的探索性抽稀；`ReadS4Details`、`ReadGeometryDetails` 保留原低层字段；旧方法名 `ReadAnnualWithStandardStrided` / `ReadAnnualWithStandardExploratoryStrided` / `ReadDisabilityStrided` / `ReadDetectorGeometryMetrics` 为 `[Obsolete]` 兼容别名。GH 对齐读取见 `docs/Flare_User_Guide_CN.md` 第 16 章。

---

## 7. 真实 P1 验证

`P1 / lowe_16 / 35°N / 2001 全年 1 min`（907 测点、8 组）在 1.9.2–1.9.4 同一 group-minute ABI 上实测（AT 样本 time_basis=1）：

| 项目 | 结果 |
|---|---:|
| catalog samples | 263,640 |
| accepted events | 20,247,115 |
| sparse rows | 1,020,121 |
| sparse CSV / Parquet | 373 MB / 60 MB |
| dense rows | 4,204,800（8 × 525,600） |
| calendar mask | 525,600 |
| dense 正午 / 午夜 available | 88 / 0（P1_1A） |
| P1 N–S S1 | 0（已批准的 Gate M2-Road 物理事实） |

证据：内部 P1 验证报告（不随仓库发布）。

---

## 8. 文件一览

| 文件 | 作用 |
|---|---|
| `engine/crates/flare-core/src/solar.rs` | 本地分钟太阳位置、2001 24 节气日、日历辅助 |
| `engine/crates/flare-ffi/src/group_minutes.rs` | `flare_group_minutes_v1` / `flare_calendar_daylight_mask_v1` 与单测 |
| `engine/crates/flare-ffi/include/flare_ffi.h` | 新增 C 结构体与入口 |
| `csharp/FlareSolver/FlareGroupMinutes.cs` | `ExportGroupMinutes` / `ExportCalendarDaylightMask`、CSV 流式写出 |
| `python/flare_export/` | `flare-export` 离线 CLI（convert / materialize） |

---

## 9. group-minute v2（1.10.0）

### 9.1 与 v1 的兼容边界

v1 的 50 列和聚合语义冻结。`ExportGroupMinutesV2` 写独立 `flare.group_minutes.v2`，使用 `flare_group_minutes_v2_abi()==2`、独立 `FlareGroupMinuteRowV2` 和回调。`summary_only_` 仍需 Full。

新增/拆分字段：

- `covered_minutes`：该分钟的实际目录覆盖，不是固定 tick×step；
- `raw_s4_exceeded_minutes` / `net_s4_exceeded_minutes` / `exempt_s4_minutes`：逐时刻 raw/net/exempt；
- `s2_time_qualified_detectors` / `s2_luminance_exceeded_detectors`：分开统计，不再用旧 `s2_active_detectors` 冒充完整 S2；
- `s4_raw_exceeded_detectors` / `s4_net_failed_detectors`；
- `peak_projected_irefl_wm2`：接收面投影峰值；
- `coverage_status`：0=完整计算，1=缺测/不完整，2=不适用，3=不支持；
- `rough_coverage`：0=specular only，1=specular+rough，2=rough 导出不支持；
- `exemption_model`：0=无豁免，1=逐时刻直射太阳豁免。

均值是**逐时刻覆盖加权平均**，峰值是**逐时刻最大值**；不是整分钟各采样点之和。两个半分钟 Lv=300 的峰值/均值均为 300；同刻 600 后接零半分钟时，峰值 600、均值 300、raw 超限 0.5 min。

### 9.2 Python 物化

`materialize_dense_v2` / `materialize_month_hour_v2` 保留缺测与计算零值的区别：

- 稀疏行覆盖的分钟才有计算值；
- 未采样分钟为 `coverage_status=1`，浮点指标 NaN；
- 已计算但无事件的分钟为 0/status 0；
- 不再用太阳历掩膜把未采样的白天伪装成完整计算；
- run、日期、时基、地点和掩膜不兼容时直接拒绝，禁止跨 catalog 拼接。

Month×Hour 先保留分钟缺测状态，再按实际 `covered_minutes` 加权；某小时只要有缺测分钟，其 `coverage_status` 就不完整。

### 9.3 实际目录覆盖侧车（1.11.0）

`ExportGroupMinutesV2` 在写 Sparse 的同时写两个配套文件：

- `<sparse>.coverage.csv`：逐 `catalog_time_index` 的实际目录覆盖（日期、时基、`covered_minutes`、`hoy`），不依赖 Sparse 是否有事件；
- `<sparse>.run.json`：规则版本 `1.11.0-r3`、run/scenario、catalog SHA-256、月份/日期/小时与最低仰角、导出窗口、组映射、Sparse/groups/coverage 的 SHA-256。

Python `flare-export` 会自动发现这两个文件（也可用 `--coverage` / `--run-metadata` 显式指定），并校验 coverage 与 Sparse 的 SHA-256：

- 只存在其中一个时明确报错，不会静默按旧 v2 猜测；
- 四种状态可辨：**无采样**（缺失 → NaN）、**白天但分析窗口未选择**（N/A）、**已计算无事件**（0/status 0）、**仅粗糙事件**（`rough_coverage=2`，Sparse 指标 NaN，不写伪零）；
- 旧 v2 文件没有侧车时继续保守标 `coverage_status=1`，不凭空推断完整覆盖。

> 1.11.2 覆盖修正：相位偏移的 AT 目录不再在本地整点被误裁剪，逐时刻 `covered_minutes` 恢复为实际采样步长（例如 1 min 目录每个采样 1.0 min），与 `.coverage.csv` / Dense 物化一致；1.10/1.11 导出的旧侧车与 Sparse 时长需重新求解导出，不能与 1.11.2 混用。
>
> 1.11.3 strided Annual/S2/S3：`ReadAnnualWithStandardExploratoryStrided` 在 Full EventStore 上按 `catalog_index % stride == 0` 重算 Annual、S2（含证据）与 S3 固定受体时长；group-minute v2 导出本身不按 stride 抽稀，Sparse/coverage 侧车仍描述完整 `run_id` 的逐分钟时间轴。

> `rough_coverage=1` 只在真正支持 specular+rough 逐事件导出时使用；当前仅 rough 的分钟写 2/Unsupported。
| `docs/group_templates/` | P1–P4 标准 group info 表与完整 detector→group map |
