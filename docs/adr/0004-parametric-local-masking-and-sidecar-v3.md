# ADR-0004：参数化非破坏性局部蒙版系统与 Sidecar Schema v3

- **状态**：已采纳（Accepted）
- **日期**：2026-12-18
- **关联**：[ADR-0001](0001-architecture-and-pipeline.md), [ADR-0002](0002-gpu-zero-alloc-raw-headroom-and-dual-lane-decode.md), [ADR-0003](0003-complete-linear-color-grading-and-sidecar-v2.md)

---

## 1. 背景（Context）

在 8 阶段全局线性调色管线的基础上，风景与人像暗房修图高度依赖局部光影与色温压制（如天空压暗、主体径向提亮、仅针对高光或暗部区域的亮度范围调整）。
我们需要在不违背 Nokt 核心工程红线的前提下引入局部蒙版：
- 全程停留在 16-bit 场景线性 `Rgba16Float` 显存闭环内，零 CPU 回读、零额外纹理、零每帧 BindGroup 分配；
- 预览与全分辨率导出继续共用同一套 `develop.wgsl`，并与 `nokt-color` CPU 参考实现像素级对齐；
- 蒙版宝石红叠加（Ruby Overlay）与几何交互参考线绝不能污染线性调色纹理或实时 Compute 直方图；
- 保持原图永久只读、Sidecar 原子持久化与向下兼容。

---

## 2. 核心决策（Decisions）

### D1：参数化蒙版模型与 1616B 单一 Uniform Buffer（最多 4 层并发蒙版）
在 `nokt-types`（L0）定义版本化纯数据结构 `MaskLayer`（`MAX_MASKS = 4`）：
- **三种参数化蒙版类型（`MaskKind`）**：
  1. **线性渐变（`LinearGradient`）**：以起点 `(start_x, start_y)` 至终点 `(end_x, end_y)` 沿投影轴做平滑过渡，支持画布内直接拖拽定义起止方向与羽化宽度。
  2. **径向渐变（`RadialGradient`）**：以中心 `(center_x, center_y)`、半轴 `(radius_x, radius_y)` 与 `feather` 定义椭圆衰减区域，支持画布内直接拖拽定位中心。
  3. **亮度范围（`LuminanceRange`）**：基于进入局部阶段前的当前场景线性相对亮度 $t = L / (L + 0.18)$，经下限 `luma_min`、上限 `luma_max` 与平滑羽化 `luma_feather` 无缝选取阴影/中灰/高光区域。
- **每层独立属性与局部 16-bit 线性调色参数（`MaskAdjustments`）**：
  - 图层控制：`enabled`、`inverted`（反转选区）、`opacity`（不透明度）。
  - 局部调色：局部色温偏移（`temp_shift`）、局部色调偏移（`tint_shift`）、局部曝光（`exposure`，单位 EV）、局部高光/阴影恢复（`highlights` / `shadows`）、局部 18% 灰轴对比度（`contrast`）与局部饱和度（`saturation`）。
- **零额外分配打包**：在 `nokt-color`（L1）扩展 `DevelopUniforms`（由 `1280` 字节扩展至 `1616` 字节，严格 16-byte 对齐），内嵌 `mask_meta` 与 `masks: [MaskUniforms; 4]`（每层 80 字节 = 5×`vec4<f32>`）。所有局部参数改动仍仅通过一次 `queue.write_buffer` 推送至显存，无动态纹理或每帧 BindGroup 重建。

### D2：局部调色作为 Stage 8 接入线性管线，严格隔离显示叠加
- **管线位置**：在 `develop.wgsl` 与 `nokt-color::evaluate_develop_linear_at_uv` 中，局部蒙版评估位于全局调色（白平衡 → 光影 → 对比度 → 曲线 → HSL → 色彩/黑白 → 分离色调）之后、光学暗角（Stage 9）之前，形成完整的 9 阶段线性调色管线。
- **显示叠加严格停留在 ODT 出口**：在 `display_transform.wgsl` 新增只读绑定 `@binding(3) develop_uniforms`（初始化时一次性缓存进 `FrameBindGroups`）与 `MaskOverlayMode`（`Off` / `GuidesOnly` / `RubyOverlay`）：
  - 当用户位于「蒙版」标签页且存在激活蒙版时，出口 Pass 绘制克制的暗房几何引导线（线性渐变的起止点与连线、径向渐变的椭圆轮廓与中心十字准星）；
  - 开启「叠加显示」时，在 ODT sRGB 输出阶段以经典暗房宝石红（Ruby Mask）半透明着色显示选区权重；
  - `graded_texture`（`Rgba16Float`）与 Compute `histogram_bins` 全程不受叠加层和参考线影响，全分辨率导出始终使用 `MaskOverlayMode::Off`。

### D3：Sidecar Schema v3 与 v1 / v2 无损前向迁移
- `SIDECAR_SCHEMA_VERSION` 升级至 `3`，`EditParams` 新增 `#[serde(default)] pub masks: Vec<MaskLayer>`（保留默认值恒为空数组，兼容全中性参数行为）。
- `nokt-raw::read_sidecar` 同时兼容读取 `schema_version = 1`、`2` 与 `3`：读取旧版 v1/v2 Sidecar 时借助 `#[serde(default)]` 无损补齐空蒙版列表并在内存中平滑升级至 v3；保存时继续严格执行同目录临时文件 → `sync_all()` → 原子 `rename` 写入 v3；遇到未知未来版本号明确返回 `InvalidSidecarSchema`。
- 配套将 UI 界面语言收口为纯单语体系（通过 `ui/l10n.slint` 与设置弹窗切换简体中文 / English，彻底消除界面双语混排），同时维持 `L0 ~ L4` 零 `slint` 依赖红线。

---

## 3. 后果与验证（Consequences & Verification）

- **正面影响**：
  - 滑块与画布拖拽交互保持 60+ FPS 零分配显存闭环；
  - `nokt-gpu` 新增 9 阶段全管线与局部蒙版 headless GPU 回归测试，端到端验证 GPU 渲染结果与 `nokt-color` CPU 参考实现的绝对误差 `< 0.015`，并验证开启 `RubyOverlay` 绝不污染线性缓冲。
- **后续演进（v0.2+ 预留）**：
  - 当前参数化架构为未来增加画笔蒙版（R8Unorm 稀疏笔触纹理）或 AI 主体/天空分割蒙版预留清晰边界，无需推翻现有 `MaskAdjustments` 局部线性着色器与 Sidecar v3 数据契约。
