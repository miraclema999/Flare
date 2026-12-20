# Flare 材质预设 Value List（3 个 `.ghuser`）

Grasshopper Value List 用户对象，预置 Flare 典型幕墙材质字符串，直接连到
`Flare Reverse Glare Solver` 的 `_materials` 引脚。**不改变 1.0.1 版本与任何二进制**。

| 文件 | Name / NickName | 项数 | sha256 |
|---|---|---|---|
| `flare_mat_ggx.ghuser` | `Flare GGX Materials` / `MatGGX` | 12 | `f7bf6b83da24ef4fbbcc6f8e8cf6c175035e69883a4d345b5adfe577db9cf6be` |
| `flare_mat_glazing.ghuser` | `Flare Glazing Materials` / `MatGlass` | 9 | `73dfca9c9f88d268e1c92d2e8b394c31a911f66e41f3bb405f1e10591b8726f9` |
| `flare_mat_nonglazing.ghuser` | `Flare Non-Glazing Materials` / `MatFacade` | 10 | `116b8b1190916e313bf342bf770417b568ce37918f2f17c033cadda8627d4e4c` |

- **GGX（12）**：喷砂/拉丝不锈钢、阳极氧化铝、PVDF、磨砂玻璃、石材等，需 `enable_ggx_ = True`。
- **Glazing（9）**：浮法/夹层玻璃、Low-E、光伏 BIPV、磨砂玻璃。
- **Non-Glazing（10）**：镜面不锈钢/铝、石材、陶瓷、钛锌、铜、耐候钢、混凝土。

- **Category / SubCategory**：`Flare` / `Materials`；`Exposure = primary`。
- **ListMode**：默认 `DropDown`；右键菜单可切 `CheckList`，一次勾选多条直接作为
  `_materials` 列表输入。
- 每个选项的 `Expression` 是带双引号的 GH 字符串字面量（如 `"lowe_16|constant|0.16"`），
  避免 `|` 被表达式引擎当作运算符。
- GGX 预设必须配合 Solver 的 `enable_ggx_ = True`；镜面/玻璃预设用 `False`。
- 全部 31 个预置项已在 fresh Rhino 8.37 中逐项通过 Solver 解析（0 报错）；
  CheckList 多选（3 项）求解通过。
- **图标**：三枚 24×24 透明 PNG 已嵌入 `.ghuser`（`GH_UserObject.Icon`，24×24 逐像素与
  源图一致），源文件在 `D:\Flare\Flare_Materials_Icons\`（png_24 / png_512 / svg）。
  嵌入后 fresh Rhino 加载显示 24×24、无 Warning/Error。

## 安装

已复制到：`%APPDATA%\Grasshopper\UserObjects\Flare\`
（GH 递归扫描该目录；重开 Grasshopper 后出现在 `Flare` Tab 的 `Materials` 栏，带上述图标）。

## 重新生成

在 Rhino 8 的 RhinoCode Python 3 中运行本目录的
`build_material_value_lists.py`（写入本目录、嵌入
`D:\Flare\Flare_Materials_Icons\png_24\` 的图标并同步安装）。
