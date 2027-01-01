# ADR-0002：GPU 零分配管线、RAW 无裁切高光余量、As-Shot 白平衡与快慢双通道解码

- **状态**：已采纳（Accepted）
- **日期**：2026-12-18
- **关联**：[ADR-0001](0001-architecture-and-pipeline.md)

---

## 1. 背景（Context）

在完成第 0 步骨架的深度工程评审后，识别出 5 项在接入真实尼康 45MP NEF 照片前必须提前封死的底层隐患：
1. `ViewportSession` 每帧拖动滑块时重复重建 3 个 `wgpu::BindGroup`，存在不必要的热路径分配。
2. `uniform_buffer` 挂载在 `DevelopPipeline` 上，无法并发安全地支撑「前后分屏对比」或「前台预览 + 后台导出」共享同一套已编译 Pipeline。
3. 真实相机 RAW（尤其是 Nikon NEF）的 3 个关键坑：
   - 缺少 EXIF Orientation（1..=8）旋转，竖拍图会横躺。
   - `rawler::imgop::raw::map_3ch_to_rgb` 内部调用了 `clip_euclidean_norm_avg`，会在进入 `Rgba16Float` 之前提前裁切 `> 1.0` 的 14-bit 高光余量。
   - 相机已应用 As-Shot 白平衡后若 UI 写死 `5500 K`，打开 3200K 室内 NEF 会产生语义混淆。
4. 单线程 `DecodeQueue` 会让慢速 45MP RAW 去马赛克阻塞毫秒级内嵌预览提取；且单张 45MP 全尺寸 `Rgba16Float`（~360 MiB）会瞬间打爆 256 MiB LRU 缓存。
5. Compute 直方图虽已在显存算完 1024 个 bin，但尚未以零拷贝纹理形式呈现在暗房界面中。

---

## 2. 核心决策（Decisions）

### D1：不可变 `DevelopPipeline` + 会话隔离 Uniform Buffer + 缓存 BindGroup
- `DevelopPipeline` 改为纯不可变结构（仅持有编译好的 Shader / Layout / Pipeline），可通过 `Arc<DevelopPipeline>` 被多个渲染会话安全共享。
- `develop_uniform_buffer` 与 4 个 `FrameBindGroups` 全部下放至 `ViewportSession`（及独立 headless 导出任务），初始化时一次性构建并缓存。
- 交互拖动滑块期间严格只执行 `queue.write_buffer` + 命令提交，做到 **0 per-frame BindGroup/Buffer 分配**。

### D2：RAW 无裁切线性校准 + EXIF 方向归正 + As-Shot 绝对色温锚点
- **高光余量保留**：`RawlerDecoder` 显式跳过 `rawler` 的 `ProcessingStep::Calibrate` 与 `SRgb`，仅做 `Rescale -> Demosaic -> FujiRotate -> CropActiveArea -> CropDefault`，随后由 `nokt-raw` 直接执行 D65 `cam2rgb` 与绿色归一化 `wb_coeffs`，仅钳制 `< 0.0` 负噪声，完整保留 `> 1.0` 线性 HDR 高光至 `Rgba16Float`。
- **方向归正**：新增 `nokt-raw::orientation::apply_orientation`，对 `StandardImageDecoder` 与 `RawlerDecoder`（含内嵌预览）统一执行 EXIF 1..=8 旋转翻转。
- **白平衡语义**：采用「**绝对色温 + As-Shot 参考锚点**」模型。`EditParams` 新增 `reference_temperature`（兼容默认 5500K）：
  - RAW 解码时根据相机 `wb_coeffs` 与 `cam2xyz` 反演估算拍摄色温 `as_shot_temperature_k`，无历史编辑的 RAW 打开时自动将 `reference_temperature` 与 `temperature` 锚定到真实拍摄色温（如 3200K）。
  - `nokt-color::white_balance_multipliers_relative(temperature, reference_temperature, tint)` 保证当 `temperature == reference_temperature && tint == 0` 时为严格 `[1.0, 1.0, 1.0]` 恒等变换，彻底消除二次白平衡与界面读数混淆。

### D3：快慢双通道解码队列 + 事件驱动唤醒 + 屏幕级预览分层缓存
- `DecodeQueue` 拆分为两条独立后台线程：
  - **快通道（`nokt-fast-preview`）**：只抽内嵌 JPEG 预览，绝不被慢速 45MP 去马赛克阻塞。
  - **慢通道（`nokt-slow-linear`）**：全线性解码并在纯线性空间降采样至 `DEFAULT_PREVIEW_MAX_EDGE = 2560`（约 25~35 MiB/张，256 MiB 缓存可稳存 8~10 张秒切）。1:1 放大与全分辨率导出独立按需解码，不污染预览 LRU。
- 注入无 UI 依赖的 `WakeupCallback`（L5 桥接至 `slint::invoke_from_event_loop`），彻底避免 UI 定时器轮询。

### D4：显存闭环零拷贝 GPU 直方图渲染
- 新增 `crates/nokt-gpu/shaders/histogram_draw.wgsl`（Pass 3），直接消费 Compute Pass 产出的 1024-bin Storage Buffer，在 GPU 上渲染 `256 × 112` 的 RGB 叠加 + Luma 轮廓暗房直方图纹理（双缓冲），经 `slint::Image::try_from(wgpu::Texture)` 零拷贝展示在右侧 `DEVELOP` 面板上方，全程零 CPU 回读。
