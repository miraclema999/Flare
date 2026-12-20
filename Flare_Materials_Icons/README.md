# Flare — 三类材质 Value List 图标

三枚图标属于 Materials 下拉／勾选列表数据源，用于给 Solver 提供材质字符串。底部共用同一白色下拉字段和橙色三角，上部用样片区分体系。

- GGX：银灰单片与三条方向性拉丝，表示粗糙／拉丝材质预设库。
- Glazing：青色叠层玻璃和清晰反光线，表示玻璃／光伏材质预设库。
- Non-Glazing：金属灰、铜绿灰与暖陶土实心片叠放，表示非玻璃围护混合材质预设库。

## 交付

- png_24：三张正式 24×24、8-bit RGBA 透明 PNG。
- svg：同源可编辑 SVG 母版，无内嵌位图。
- png_512：同源矢量导出的高清透明 PNG。
- preview：整体、原尺寸浅／深底及像素放大预览。
- concept_masters：分别生成的原始设计母图；正式嵌入请使用 png_24。
- icon_semantics.md：逐枚释义与文件名对应。
- validation.json：尺寸、alpha 边框、公共下拉区域一致性和哈希检查。
- generation_prompts.md：实际使用的提示词。
- export_icons.cjs：安装 Node.js 与 sharp 后可以从 SVG 重新导出。

文件名沿用现有资源命名习惯，ComponentIcon 仅为资源文件名后缀，不表示这三个 Value List 执行求解。若工程中资源名不同，可按实际绑定重命名。

全部正式图标四周 2 px 完全透明，主要线宽为 1.1–1.2 px，无可读文字、渐变或投影。公共下拉框内区在三张原尺寸 PNG 中逐像素一致。颜色和纹理是类别识别符号，不是反射率或具体材质参数的可视化。已检查 24 px 原尺寸与像素放大；**三枚图标已通过 `GH_UserObject.Icon` 嵌入 `dist/user_objects/flare_mat_*.ghuser` 并在 fresh Rhino 8.37 中实际加载验证：图标 24×24、逐像素与 png_24 一致、实例化与求解 0 Warning/Error**。
