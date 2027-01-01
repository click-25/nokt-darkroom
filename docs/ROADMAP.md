# Nokt 功能路线图（ROADMAP）

本路线图按 **「日常修图出片痛点 × 工程性价比 × 6 层架构平滑演进」** 排序，所有演进严格遵循 [AGENTS.md](../AGENTS.md) 的工程红线（6 层单向依赖、显存零拷贝闭环、原图只读、原子 Sidecar 向后兼容、`#![forbid(unsafe_code)]`）。

---

## P0｜日用顺手度与出片刚需

### P0-1 导出工作流补全
- **[已完成]**（[ADR 0028](adr/0028-configurable-export-exif-icc-and-pipeline.md)）：
  - 导出保留机身、镜头、曝光、拍摄时间等常用 EXIF 字段，默认去除 GPS，可选择包含 GPS 或移除 EXIF。厂商私有数据不复制，方向归一化为 `Orientation = 1`。原片保护和错误处理见 [ADR 0045](adr/0045-export-originals-and-frame-limits.md)。
  - JPEG / PNG（8 & 16-bit）/ TIFF 16-bit / WebP（无损）全格式嵌入 ICC 配置文件（支持 sRGB / Display P3 / Linear sRGB）。
  - 导出参数配置化：JPEG 质量（50–100）、长边/短边/百分比 Lanczos3 缩放与不放大开关、亮度输出锐化、自定义命名模板、重名策略（自动编号/跳过/覆盖且严禁覆盖原图）及内置/自定义导出预设持久化（`export.json`）。
  - 批量导出采用有界三级流水线（后台预解码 / GPU 顺序渲染 / 后台缩放锐化编码写盘重叠）。

### P0-2 桌面基础体验与可自定义快捷键
- **[已完成] 完整暗房快捷键系统**（[ADR 0027](adr/0027-customizable-shortcuts-and-hover-tooltips.md)）：
  - 覆盖文件/导出、撤销重做与重置、复制/粘贴全局调色、图库/暗房切换、前后对比/分屏、1:1 原图缩放、专注/胶片条/面板显隐、溢出提示、裁剪、白平衡吸管、蒙版与红罩叠加、画笔半径调节、星级/收藏/废片与设置打开。
  - 设置面板内置「快捷键」独立分页，支持录制改键、冲突检测、清除绑定、单项/全部恢复默认，并原子持久化至 `shortcuts.json`。
  - 所有绑定快捷键的操作按钮在鼠标悬停（Hover）时动态显示当前快捷键。
- **[已完成] 欢迎页工作空间和本机调整记录**（[ADR 0035](adr/0035-local-workspaces.md)）。打开照片或文件夹后自动记录，支持从欢迎页恢复最近的照片、图库视图与筛选。编辑参数集中保存在本机，兼容读取旧版同目录侧车。
- **[已完成]** 深浅主题、界面语言、窗口位置、大小和最大化状态保存在本机。显示器 ICC 单独保存。见 [ADR 0048](adr/0048-desktop-preferences-and-drop.md)。
- **[已完成]** 支持把照片或文件夹拖入窗口打开。裁剪提供原图比例、4:3、4:5、5:7 等快捷项，可切换横竖。

### P0-3 选择性批量同步与预设库管理
- **[已完成]**（[ADR 0030](adr/0030-selective-sync-preset-library-and-named-snapshots.md)）：
  - 跨图复制/粘贴/批量同步弹窗：按 8 组勾选（白平衡 / 光影 / 曲线 / HSL 与色彩 / 细节 / 镜头 / 裁剪与几何 / 蒙版），提供「默认调色 / 仅已调整 / 全选 / 清空」快捷选择，始终保护目标 RAW 标定与 As-Shot 锚点。
  - 将单文件预设导入升级为内置（8 套双语精选）+ 用户目录预设库（`<config_dir>/presets`，后台线程加载与原子持久化、列表浏览、内联重命名/删除、外部文件导入/导出，以及 0–100% 非破坏性预设强度滑杆）。
  - 编辑快照升级为支持自定义命名与内联重命名（Sidecar v12，向后无损读取 v1–v11 旧快照）。

---

## P1｜核心暗房深度能力

### P1-1 图库高效选片
- **[已完成]** 见 [ADR 0031](adr/0031-library-culling-and-recycling.md)。
  - 图库按文件名、拍摄时间、评分、焦段或 ISO 升降序排列。支持 RAW / JPG、机身、镜头、颜色标签与原有标记联合筛选。
  - 同目录同名 RAW + JPEG 可折叠，RAW 作封面。两份文件保留各自的编辑和标记。
  - 双图对比可固定左图、切换右图、交换左右、联动缩放与平移。评分和颜色标签作用于右图。
  - 废片移入系统回收站前列出当前可见的目标路径，要求再次确认。保留侧车和未列出的配对照片。操作失败时不执行永久删除。

### P1-2 蒙版系统进阶
- **[已完成]** 见 [ADR 0032](adr/0032-mask-groups-and-sidecar-v13.md) 与 [ADR 0034](adr/0034-offline-semantic-selections.md)。
  - 「蒙版」中新增图层后可选择与上方蒙版添加、减去或相交。支持画笔橡皮擦和擦后重画，每层最多 4096 段，每张照片最多 32 层。红罩保留在显存中。
  - 局部调节新增白色、黑色、清晰度、纹理、去雾和色相偏移。同组共用一套调节。
  - 主体、天空、背景一键生成可继续修整的软选区。首次识别需要本机安装对应 ONNX 权重和运行库，部署步骤见 [ADR 0034](adr/0034-offline-semantic-selections.md#本机部署)。保存后重开和导出无需模型。
  - 支持重命名、复制层或整组、选择「蒙版」跨图同步。同步沿用原图相对坐标，构图不同可在目标图重新识别。

### P1-3 修复工具与胶片质感
- **[已完成]** 见 [ADR 0033](adr/0033-linear-retouch-and-film.md)。
  - 「细节 → 污点修复」支持修复和仿制，点按目标并拖动取样点。每图最多 64 个可单独编辑的修复点，在线性管线前置处理。
  - 「细节」提供胶片颗粒数量、大小、粗糙度及紫边、绿边抑制。「光影」增加暗角中点、羽化和圆度。预览与导出共用着色器。

**P1 验证范围**

在 Windows 上用 JPEG / PNG 样图检查了 960×640 和 1320×860 窗口及中英文布局。手动验证了双图切换、颜色标签、回收站弹窗取消、天空选区与画笔修整、修复取样点拖动、颗粒滑杆提交与复位撤销、重开恢复。系统回收站集成测试只使用新建的临时 JPEG。macOS 实机和真实 RAW 文件的整套交互尚未验收。

---

## P2｜v0.2 专业硬件兼容性与色彩科学

实现、工具安装与验证范围见 [ADR 0046](adr/0046-compatibility-and-color-management.md)。

### P2-1 LibRaw 可选后端与现代格式
- [x] 统一扫描和打开对话框的扩展名。默认启用 `libraw` 后备解码，先用 rawler，遇到不支持的压缩或解码失败时调用本机 LibRaw。
- [x] HEIC / AVIF / JPEG XL 单帧读取、缩略图和 SDR 导出，需安装本机编解码工具。
- [x] 常规图的内嵌 ICC 经 `moxcms` 转入线性工作空间，覆盖缩略图、预览和导出。
- [ ] 用真实 Nikon HE 和 HE* 两种压缩样片分别验收，记录机身与固件。目前实拍验证覆盖了 LibRaw 的 DNG 解码。

### P2-2 全链路色彩管理与镜头库
- [x] 显示器可跟随当前屏幕（Windows WCS / macOS ColorSync）、选择 sRGB 或载入 ICC。切屏时重新解析。
- [x] 在显示出口支持矩阵/TRC 和 LUT 型显示器 ICC、RGB/CMYK 软打样与超色域提示，仅影响预览。
- [x] 扩充内置 Lensfun 数据库，按 EXIF 匹配畸变、横向色差与暗角，支持保存和撤销。
- [ ] 在有不同 ICC 的多屏环境验证跨屏变化，在 macOS 实机核验 ColorSync 和外部编解码工具。

---

## P3｜产品化分发与跨平台打磨

- **[已完成]** 打包发布与合规基线（[ADR 0047](adr/0047-packaging-release-and-licensing.md)）：
  - 移除 `nokt-ai::grade` 中的开发期本地硬编码路径，统一基于环境变量、程序目录与平台应用数据目录探测。
  - 补齐根 [README.md](../README.md)、[LICENSE-MIT](../LICENSE-MIT)、[LICENSE-APACHE](../LICENSE-APACHE) 与 [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)（完整覆盖 Slint、rawler、Lensfun、Lucide/Feather 及可选外部编解码器中的 GPL/LGPL 组件）。
  - 提供 Windows 便携版 ZIP / Inno Setup 安装包脚本（`tools/packaging/package-windows.ps1`、`nokt-windows.iss`）、macOS `.app` / `.dmg` 签名公证脚本（`tools/packaging/package-macos.sh`）及 CI 发布工作流（`.github/workflows/release.yml`），默认不包含外部 GPL 编解码器。
- **[已完成]** 本机离线 ONNX 模型包应用内路径管理、原子安装、SHA-256 完整性校验、ONNX Runtime 引导、故障恢复与 AI 隐私边界透明化（[ADR 0049](adr/0049-ai-models-management-and-privacy.md)、[docs/ai-models.md](ai-models.md)）。
- **[待完成]** macOS 原生标题栏体验融合与浅色主题在 960×640 / 1320×860 双语下的实机渲染验收，以及配置生产签名/公证密钥后的正式发布演练。
