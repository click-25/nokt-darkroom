# ADR-0029：逐笔触画笔半径、Sidecar v11 与蒙版画布交互增强

- **状态**：已采纳（Accepted）
- **日期**：2026-12-25
- **关联**：[ADR-0004](0004-parametric-local-masking-and-sidecar-v3.md), [ADR-0016](0016-masks-denoising-and-export-queue.md), [ADR-0027](0027-customizable-shortcuts-and-hover-tooltips.md)

---

## 1. 背景（Context）

在支持更精细的蒙版尺寸（画笔半径低至 `0.05%`、径向渐变半轴低至 `0.2%`、颜色范围容差低至 `0.1%`）后，原有画笔与画布蒙版交互暴露出若干结构性瓶颈：

1. **画笔半径整层共享**：`MaskLayer` 仅存单一 `radius_x`，在同一画笔层先涂大面积再缩小画笔修细节时，历史笔触会随之一起变细。
2. **128 段上限在极小画笔下迅速耗尽**：细笔触步长更密，且落笔圆点与共线拖段未压缩，单条短细线即可占满 128 个槽位。
3. **蒙版模式下画布被锁定无法缩放平移**：编辑精细画笔或小径向渐变时，滚轮缩放和平移失效，用户无法放大并移动到画面边缘精细涂抹。
4. **局部交互与边界缺陷**：画笔每帧触发全量 UI 重建、`[` / `]` 快捷键连按污染撤销栈、小径向渐变外圈易被内羽化环抢占命中、空白处 1px 误触覆写蒙版、线性渐变平移截断画外端点、颜色范围未取样前纯黑或高容差误选中、负坐标取样饱和到 0。

---

## 2. 核心决策（Decisions）

### D1：逐笔触独立半径、`MAX_BRUSH_STROKES = 256` 与 Sidecar Schema v11
- 在 `nokt-types`（L0）新增统一边界常量（`BRUSH_RADIUS_MIN = 0.0005`、`BRUSH_RADIUS_MAX = 0.30`、`RADIAL_RADIUS_MIN = 0.002`、`COLOR_RANGE_TOLERANCE_MIN = 0.001`、`MAX_BRUSH_STROKES = 256`）。
- `MaskLayer` 新增 `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub stroke_radii: Vec<f32>`，与 `strokes` 一一对应记录每段涂抹时的画笔半径；修改当前画笔半径仅影响后续新笔触与实时预览圈，不回改既有笔触。
- `SIDECAR_SCHEMA_VERSION` 升级至 `11`，避免旧版 v10 程序截断超出 128 段的笔触或静默丢弃 `stroke_radii`。`nokt-raw::read_sidecar` 无损读取并迁移 v1–v10：旧版不含 `stroke_radii` 的画笔段在 `MaskLayer::clamped()` 时自动继承该层 `radius_x`。

### D2：172,176B 统一 Storage Buffer 与 1:1 CPU/WGSL 数学对齐
- `nokt-color::DevelopUniforms` 保持 16 字节对齐与单次 `queue.write_buffer` 零每帧分配架构：
  - `strokes: [[[f32; 4]; 256]; 32]`（131,072B）
  - `stroke_radii: [[[f32; 4]; 64]; 32]`（32,768B，每 `vec4<f32>` 紧凑打包 4 段半径）
  - 总大小 `172,176` 字节，在 `develop.wgsl`、`display_transform.wgsl` 与 `curve_draw.wgsl` 中 1:1 声明，并用 `Zeroable::zeroed()` 就地填充避免额外栈拷贝。
- 画笔覆盖度在 CPU 参考（`nokt-color::grading::local::coverage_with_radii`）与着色器中统一采用归一化胶囊并集距离 $\min_i (\|d_i\| / r_i)$，确保多半径笔触在同一图层平滑融合且预览/红罩/导出像素级一致。
- 颜色范围蒙版在 CPU 与 WGSL 同步增加全零样本/纯黑像素短路（返回距离 `1e6`），避免未点击取样前纯黑像素或高容差误选整图。

### D3：共线笔触无损合并与蒙版画布交互闭环
- `AppState::paint()`（L4）在同半径连续拖动时原地替换落笔圆点，并以弧高估计误差 $\le \max(0.15 r, 0.00015)$ 原地合并近似共线微段，大幅延长实际可涂抹长度且曲线不漂移。
- 新增可撤销的 `AppState::clear_active_brush_strokes()`（面板提供「清空 / Clear」按钮）；`nudge_active_brush_radius()` 改为 live 更新，避免连按 `[` / `]` 向撤销栈灌入碎片步骤。
- `nokt-app`（L5）画笔涂抹走零 `VecModel` 重建快速路径并正确标记 `interactive_gesture_active`；画布在画笔、颜色范围、线性与径向蒙版激活时均支持滚轮以光标为中心缩放以及右键/中键平移，并修复小径向命中优先级、空白处 4px 重画死区、线性渐变 `[-0.5, 1.5]` 平移范围及滑杆 `cancel` 提交。

---

## 3. 验证（Verification）

- `nokt-types` / `nokt-raw` 验证 v10→v11 侧车无损迁移与逐笔触半径裁剪。
- `nokt-color` / `nokt-gpu` 无头 GPU 回归测试验证同层多半径画笔、极小径向/画笔蒙版以及未取样颜色范围蒙版的 CPU/GPU 像素级一致性。
- `nokt-state` 验证共线合并、弧线防漂移、独立半径保持、清空笔触撤销、`[` / `]` 不污染撤销栈及负坐标取样拒收。
