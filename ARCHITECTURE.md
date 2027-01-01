# Nokt 系统架构说明（ARCHITECTURE.md）

## 1. 设计目标

Nokt 定位为跨平台（Windows DX12/Vulkan + macOS Metal）极简原生 RAW 暗房软件，核心工程目标：

1. **反臃肿**：零 Catalog 数据库、零 WebView/Electron、纯 Rust 原生二进制。
2. **反卡顿**：UI 线程零重 I/O 与零解码，预览与直方图全程 GPU 显存闭环零拷贝。
3. **色彩严谨**：管线内部统一线性工作空间 + 16-bit 浮点纹理（`Rgba16Float`），预览与导出共享同一套 WGSL Shader。
4. **演进稳健**：编译期强制 6 层单向依赖，以 Trait 隔离解码器、镜头数据库和外部编解码工具。

---

## 2. 六层单向 Cargo Workspace

```mermaid
flowchart TD
    L5["L5: nokt-app (Slint 桌面外壳，仅绑定与展示)"]
    L4["L4: nokt-state (无 UI 应用状态机 / 扫描 / LRU / Undo-Redo / AI 会话协调 / 可取消队列)"]
    L3["L3: nokt-gpu (wgpu 16-bit 线性引擎 / WGSL / Compute 直方图 / 离屏导出 / AI 双纹理分屏)"]
    L2R["L2: nokt-raw (RawDecoder Trait / 常规图 + 现代格式 + rawler/LibRaw / EXIF / 原子 Sidecar)"]
    L2A["L2: nokt-ai (协议适配 / 凭据库 / 传输 / 补丁校验 / 视觉遥测 / 质量检查)"]
    L1["L1: nokt-color (纯色彩数学 / 曲线采样 / Uniform 打包 / CPU 参考实现 / 强度混合与预览快照)"]
    L0["L0: nokt-types (纯数据结构 / EditParams / MaskLayer / Sidecar v14 Schema)"]

    L5 --> L4
    L5 --> L3
    L5 --> L1
    L5 --> L0
    L4 --> L2R
    L4 --> L2A
    L4 --> L1
    L4 --> L0
    L3 --> L1
    L3 --> L0
    L2R --> L1
    L2R --> L0
    L2A --> L1
    L2A --> L0
    L1 --> L0
```

### 各层职责边界

| 层级 | Crate | 核心职责 | 允许的外部重依赖 | 严格禁止 |
| :--- | :--- | :--- | :--- | :--- |
| **L0** | `nokt-types` | `PhotoId`、`EditParams`、`MaskLayer`、`CompareBaseline`、`SidecarFile`、`SCHEMA_VERSION = 14`、元数据与通道结构 | 仅 `serde` | 任何图形/IO/UI/解码库 |
| **L1** | `nokt-color` | ICC 输入与显示/打样查表、sRGB↔Linear、曝光 EV、白平衡矩阵、线性对比度、高光滚降、三向调色、自由曲线、清晰度/纹理/去雾、`.cube` 解析、WGSL Uniform 布局、强度混合与 CPU 预览快照 | `bytemuck`、`half`、`moxcms`、`thiserror` | `wgpu`、`slint`、文件 IO |
| **L2** | `nokt-raw` | `RawDecoder` Trait、`StandardImageDecoder`、`RawlerDecoder`、LibRaw 后备、现代格式、ICC 提取、Lensfun、内嵌预览、EXIF、原子 Sidecar 读写 | `image`、`rawler`、`roxmltree`、`kamadak-exif`、`half`、`serde_json`、`tempfile`、`thiserror` | `wgpu`、`slint`、修改原图 |
| **L2** | `nokt-ai` | AI 调色协议适配（7 格式 + 2 云路由）、本机/远程传输、系统凭据库、能力缓存、提示词与出站 DTO、严格补丁校验、CPU 视觉遥测与质量检查 | `rustls`、`rustls-platform-verifier`、`keyring`、`base64`、`url`、`image`、`serde`、`serde_json`、`half`、`tempfile`、`thiserror`、`tracing` | `nokt-raw`、`nokt-state`、`nokt-gpu`、`wgpu`、`slint`、原图写入 |
| **L3** | `nokt-gpu` | `GpuContext`（共享/Headless）、`DevelopPipeline`、`develop.wgsl`、`display_transform.wgsl`（含 AI 基准纹理 `@binding(5)`）、`histogram.wgsl`、全分辨率离屏导出 | `wgpu`、`bytemuck`、`half`、`pollster`、`thiserror` | `slint`、实时预览 CPU 回读 |
| **L4** | `nokt-state` | 屏幕配置与软打样任务、零 Catalog 文件夹扫描、[相机卡离线编辑](docs/adr/0037-offline-card-previews.md)、LRU 预览缓存、不可变 `EditHistory`（含 `EditOrigin::AiGrade`）、统一渲染快照、AI 会话/提案/设置状态机、可取消后台队列 | `lru`、`serde`、`serde_json`、`image`、`moxcms`、`tiff`、`fs2`、`crc32fast`、`tempfile`、`thiserror`、`tracing`、`nokt-ai` | `slint`、`wgpu`、直接协议/凭据 I/O |
| **L5** | `nokt-app` | Slint 界面（`.slint`）、`BackendSelector::require_wgpu_30`、`RenderingNotifier` 零拷贝桥接、焦点/快捷键/IME 与 `render_snapshot()` 统一提交 | `slint`、`slint-build`、`rfd`、`tracing`、`tracing-subscriber` | 任何图像算法/业务逻辑/磁盘解码/直接依赖 `nokt-ai` |

---

## 3. 16-bit 线性显存闭环管线

```mermaid
flowchart LR
    SRC["Linear Source Texture<br/>(Rgba16Float, Scene-Linear)"]
    DEV["Pass 1: develop.wgsl<br/>场景线性 16-bit 调色（WB/光影/曲线/三向分级/HSL/局部蒙版/3D LUT/暗角）"]
    GRADED["Linear Graded Texture<br/>(Rgba16Float, Scene-Linear)"]
    HIST["Compute Pass: histogram.wgsl<br/>256-bin R/G/B/Luma (VRAM 闭环)"]
    HISTDRAW["Pass 3: histogram_draw.wgsl<br/>GPU 直方图纹理 (256x112)"]
    CURVEDRAW["Pass 4: curve_draw.wgsl<br/>GPU 曲线与直方图叠加纹理 (600x404)"]
    ODT["Pass 2: display_transform.wgsl<br/>显影风格与显示器出口转换 (机内 JPEG 匹配 / sRGB / 前后分屏 / 蒙版红罩与溢出提示)"]
    DISP["Display Texture<br/>(Rgba8Unorm)"]
    SLINT["slint::Image::try_from(Texture)<br/>画布 + 直方图 + 曲线全零拷贝上屏"]
    EXPORT["全分辨率离屏导出<br/>(共享不可变 DevelopPipeline)"]

    SRC --> DEV --> GRADED
    GRADED --> HIST --> HISTDRAW --> SLINT
    HIST --> CURVEDRAW --> SLINT
    GRADED --> ODT --> DISP --> SLINT
    GRADED -. 仅导出 / 回归测试 .-> EXPORT
```

### 关键不变量

1. **同一设备零拷贝**：`nokt-app` 启动时通过 `slint::BackendSelector::new().require_wgpu_30(...)` 强制 Slint 使用纯 Rust `femtovg-wgpu` 渲染器；在 `RenderingState::RenderingSetup` 回调中拿到 Slint 创建的 `wgpu::Device` 和 `wgpu::Queue` 克隆句柄并注入 `nokt-gpu::GpuContext::from_shared(...)`。
2. **显存闭环**：当用户拖动「曝光 / 色温 / 对比度」滑块时，`nokt-app` 仅更新 `EditParams` 并触发一次 `request_redraw()`；在 `RenderingState::BeforeRendering` 阶段，`nokt-gpu` 在 GPU 上提交 `develop.wgsl` → `histogram.wgsl` → `display_transform.wgsl`，随后通过 `slint::Image::try_from(texture)` 零拷贝更新 Slint 纹理属性，全程零 CPU 回读。
3. **预览导出一致**：离屏全分辨率导出直接复用 `DevelopPipeline::render_frame(...)`，确保所见即所得，并通过 `nokt-gpu` headless 回归测试锁死数值一致性。

---

## 4. 数据流与非破坏性存储

- **只读扫描**：`nokt-state::scan_directory` 仅枚举目录中支持扩展名（`.nef`, `.dng`, `.jpg`, `.jpeg`, `.png`, `.tif`, `.tiff`）的文件并按稳定字典序排序，不建索引库。
- **两阶段加载（秒切策略）**：
  1. 快速阶段：优先调用 `RawDecoder::decode_embedded_preview` 抽取 RAW 内嵌 JPEG 预览并放入 `lru` 缓存，毫秒级呈现。
  2. 完整阶段：后台任务队列解码完整线性 16-bit 图像；若用户在解码完成前切换下一张，`GenerationId` 递增且旧任务 `CancellationToken` 立即置位，解码线程尽早退出并丢弃陈旧结果。
- **本地工作空间与原子 Sidecar v14（兼容 v1 至 v13）**，见 [ADR 0035](docs/adr/0035-local-workspaces.md) 与 [ADR 0046](docs/adr/0046-compatibility-and-color-management.md)。
  - 本机 Nokt 数据目录的 `workspaces.json` 记录最近打开的文件夹及浏览状态。单张照片的调整与标记按原始目录和照片标识分组存入 `edits/`。
  - 旧版 `<original_filename>.nokt.json` 仅作为无本地记录时的只读输入。
  - 写入协议：在目标同目录创建临时文件 → 写入序列化 JSON → `file.sync_all()` 落盘 → 原子重命名替换目标文件。

---

## 5. v0.2 兼容性与色彩管理

| 扩展能力 | 实现位置 | 说明 |
| :--- | :--- | :--- |
| **RAW 与现代格式** | `nokt-raw::RawDecoder` + `DecoderRegistry` | rawler 优先，默认启用 `libraw` 后备。HEIC / AVIF / JPEG XL 使用独立工具进程。 |
| **ICC 与软打样** | `nokt-color` + `nokt-state::display` + `display_transform.wgsl` | 输入按内嵌 ICC 转为线性 RGB。显示器转换和打样仅作用于最终预览出口。 |
| **Lensfun** | `nokt-raw::LensCorrectionProvider` | 从 EXIF 和内置标定数据得到畸变、横向色差与暗角系数，由预览和导出共用。 |

部署方式、适用范围与待验收项目见 [ADR 0046](docs/adr/0046-compatibility-and-color-management.md)。

RAW 校准、逐片匹配、显示出口和旧版兼容细节见 [ADR 0006](docs/adr/0006-camera-rendering-and-sidecar-v4.md)。

当前版本的传感器高光重建、机内匹配验证、空间滤波、显示器 ICC 和 Display P3 导出见 [ADR 0009](docs/adr/0009-detail-monitor-and-sidecar-v7.md)。

图库标记、快照、预设、独立通道曲线、画笔与取色见 [ADR 0011](docs/adr/0011-library-and-channel-tools.md)。

三向调色、自由主曲线、`.cube` 3D LUT、清晰度/纹理/去雾、溢出提示与 Sidecar v9 见 [ADR 0012](docs/adr/0012-color-grading-custom-curve-lut-clipping.md)。
