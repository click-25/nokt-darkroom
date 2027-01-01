# ADR-0003：完整 8 阶段 16-bit 线性调色管线、GPU 曲线可视化与 Sidecar Schema v2

- **状态**：已采纳（Accepted）
- **日期**：2026-12-18
- **关联**：[ADR-0001](0001-architecture-and-pipeline.md), [ADR-0002](0002-gpu-zero-alloc-raw-headroom-and-dual-lane-decode.md)

---

## 1. 背景（Context）

在基础 16-bit 零拷贝暗房地基与快慢双通道解码稳固后，需要把专业暗房的核心调色能力一次补齐，同时坚守「零每帧 GPU 分配、16-bit 线性不裁切 HDR 高光、预览与导出共用同一 WGSL、CPU 参考实现与 GPU 像素级对齐」的工程纪律。

---

## 2. 核心决策（Decisions）

### D1：完整 8 阶段 16-bit 场景线性调色管线（单一 1280B Uniform Buffer）
在 `develop.wgsl` 与 `nokt-color::evaluate_develop_linear_at_uv` 中以完全一致的数学公式实现 8 个串联阶段（全部默认值严格恒等）：
1. **白平衡与曝光**：As-Shot 锚点色温 + 绿品色调 + $2^{\text{EV}}$ 线性曝光。
2. **HDR 光影恢复**：基于光滑影调映射 $t = L / (L + 0.18)$ 的高光（可平滑拉回 `> 1.0` HDR 余量）、阴影、白色色阶、黑色色阶。
3. **场景线性对比度**：以 18% 中灰（`0.18`）为轴的幂律对比度。
4. **单调三次样条影调曲线**：5 区间（黑/影/中/亮/白）经 Fritsch-Carlson 无过冲样条采样为 256 项 LUT，打包进 `DevelopUniforms.curve_lut: array<vec4<f32>, 64>`，对 `> 1.0` HDR 沿顶部斜率平滑外推而不硬裁切。
5. **8 通道 HSL 混色器**：红/橙/黄/绿/青/蓝/紫/品 8 个无缝单位分解色相带，采用曝光无关色相角 + 线性 RGB 绕灰度轴 Rodrigues 旋转 + 中性灰保护蒙版。
6. **色彩与黑白暗房**：肤色保护自然饱和度（Vibrance）+ Rec.709 亮度守恒全局饱和度 + 黑白模式开关（开启后 HSL 8 通道明度自然充当光学黑白滤镜）。
7. **分离色调（Split Toning）**：置于黑白转换之后以支持传统棕调/硒调黑白暗房印相，提供阴影/高光色相、强度与冷暖平衡。
8. **光学暗角（Vignette）**：线性空间径向 EV 衰减，中心无偏移、四角自然压暗/提亮。

所有参数打包进单一 `1280` 字节 16-byte 对齐的 `DevelopUniforms`，拖动任意曲线/HSL/色调滑块只需一次 `queue.write_buffer`，全程 **0 额外纹理、0 每帧 BindGroup 分配**。

### D2：零拷贝 GPU 曲线视图与前后分屏对比
- 新增 `crates/nokt-gpu/shaders/curve_draw.wgsl`（Pass 4），复用同一 `develop_uniform_buffer` 与 Compute `histogram_bins`，在 GPU 上零拷贝渲染带背景亮度直方图剪影与 5 控制锚点的实时曲线图。
- 在出口 Pass `display_transform.wgsl` 绑定未调色的 `source_texture`（As-Shot 基准）与 `graded_texture`（修后结果），通过 `DisplayUniforms` 零开销支持 `修后 / 分屏（画布内可拖动中线）/ 原图` 三种对比模式，无需额外重复执行调色 Pass。

### D3：Sidecar Schema v2 与 v1 无损前向迁移
- `SIDECAR_SCHEMA_VERSION` 升级至 `2`，扩展 `EditParams` 完整保存全部调色参数。
- `nokt-raw::read_sidecar` 同时兼容读取 `schema_version = 1` 与 `2`：读取旧版 v1 文件时借助 `#[serde(default)]` 无损补齐中性默认值并在内存中升级至 v2，写入时统一原子落盘为 v2；遇到未知未来版本号显式返回 `InvalidSidecarSchema`。
