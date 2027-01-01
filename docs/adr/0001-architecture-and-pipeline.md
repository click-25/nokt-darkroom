# ADR-0001：Nokt 基础架构、零拷贝渲染与 16-bit 线性管线决策

- **状态**：已采纳（Accepted）
- **日期**：2026-12-18
- **决策者**：Nokt Core Architecture

---

## 1. 背景（Context）

传统桌面 RAW 暗房软件普遍存在两大痛点：
1. **架构臃肿**：强绑定重型 Catalog 数据库、庞大跨平台 UI 框架或 C++/WebView 混合栈，导致启动慢、内存占用高、切图卡顿。
2. **管线分裂**：实时预览与最终导出各自维护一套 CPU/GPU 调色代码，或在 8-bit 非线性 sRGB 空间里直接调色导致高光断层与色彩偏移，长期积累沉重技术债。

Nokt 从第 0 天启动，目标是在 Windows 与 macOS 上构建一款极简、原生、高性能、长期可维护的 RAW 暗房工具。

---

## 2. 核心决策（Decisions）

### D1：UI 与图形栈 — 纯 Rust + Slint + wgpu（零拷贝共享设备）
- 选择 **Slint**（桌面端 Royalty-Free 免费许可，编译期声明式 UI，极低运行时开销）配合 `renderer-femtovg-wgpu` 与 `unstable-wgpu-30` 特性。
- 通过 `slint::BackendSelector::new().require_wgpu_30(...)` 强制 Slint 走 `wgpu` 后端（Windows 自动走 DX12/Vulkan，macOS 自动走 Metal），并通过 `RenderingNotifier` 获取共享的 `wgpu::Device` 与 `wgpu::Queue`。
- 渲染结果通过 `slint::Image::try_from(wgpu::Texture)` 直接绑定到 Slint `Image` 组件，主预览画布与 Compute 直方图全程显存闭环，禁止 CPU 回读。

### D2：16-bit 线性工作空间与单一 Shader 真相
- 所有图像进入 GPU 后统一表示为场景线性（Scene-Linear）`wgpu::TextureFormat::Rgba16Float`。
- 渲染管线严格划分为：
  1. **Pass 1 (`develop.wgsl`)**：在 `Rgba16Float` 线性空间内完成曝光（$2^{\text{EV}}$）、白平衡增益、以中灰 0.18 为轴的线性对比度及高光软滚降，输出线性 `Rgba16Float` 结果纹理。
  2. **Compute Pass (`histogram.wgsl`)**：直接在显存中消费 `Rgba16Float` 线性结果，计算 256-bin R/G/B/Luma 直方图。
  3. **Pass 2 (`display_transform.wgsl`)**：作为管线唯一出口，将线性 `Rgba16Float` 转换为显示器编码格式（v0.1 为精确 IEC 61966-2-1 sRGB EOTF；v0.2 扩展为 ICC / Display P3 LUT）。
- 预览与全分辨率离屏导出强制共用同一 `DevelopPipeline` 与 WGSL Shader。

### D3：严格 6 层单向 Cargo Workspace
- 划分 `nokt-types` (L0) → `nokt-color` (L1) → `nokt-raw` (L2) → `nokt-gpu` (L3) → `nokt-state` (L4) → `nokt-app` (L5)。
- 依靠 Cargo 依赖图在编译期杜绝反向依赖与跨层耦合：`L0 ~ L4` 绝不引入 `slint`，`L4` 不引入 `wgpu`，`L5` 不含任何业务逻辑或图像算法。

### D4：RAW 解码隔离与非破坏性存储
- 通过 `nokt-raw::RawDecoder` Trait 隔离底层解码器：v0.1 提供纯 Rust `StandardImageDecoder`（JPG/PNG/TIFF）与 `RawlerDecoder`（标准无损 Nikon NEF / DNG，不支持的 HE/HE* 显式返回结构化错误，同时支持内嵌预览快速提取）；v0.2 通过同一 Trait 接入 `LibRaw`，并通过预留 Trait 接入 `LittleCMS2` 与 `Lensfun`。
- 零 Catalog 导入，原图永久只读；修图参数存为带 `schema_version = 1` 的 JSON Sidecar，严格执行「临时文件 + `sync_all()` + 原子 `rename`」。

### D5：编译器级工程纪律
- 根 `Cargo.toml` 启用 workspace lints：`unsafe_code = "forbid"`，生产代码禁止 `clippy::unwrap_used`、`clippy::expect_used`、`clippy::todo`、`clippy::unimplemented`、`clippy::dbg_macro`。
- GitHub Actions 配置 Windows + macOS 双端矩阵，强制通过 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。

---

## 3. 权衡与后果（Consequences）

### 正面影响
- **无 C++ 工具链强依赖（v0.1）**：`renderer-femtovg-wgpu` + `wgpu` + `rawler` 全链路纯 Rust，Windows 与 macOS 开箱即编译，CI 构建快速稳定。
- **高可测试性**：`nokt-color`、`nokt-raw`、`nokt-state`、`nokt-gpu` 全部可脱离 UI 进行确定性单测与 headless GPU 回归测试。
- **零技术债演进**：16-bit 线性工作空间、原子 Sidecar 版本化、Trait 解码抽象从第 0 天就位，后续增加高光/阴影、曲线、HSL、LibRaw、ICC 色彩管理无需推倒重来。

### 风险与缓解
- **风险**：Slint 的 `unstable-wgpu-30` 属于版本耦合特性，未来升级 `wgpu` 需与 Slint 版本同步。
  - **缓解**：将所有 `wgpu` 版本锁死在根 `Cargo.toml` 的 `[workspace.dependencies]`，并把 Slint 与 `wgpu` 的桥接代码严格收敛在 `nokt-app` 单一模块内。
- **风险**：部分 CI 无独立显卡环境运行 headless `wgpu` 测试可能无法枚举硬件适配器。
  - **缓解**：`nokt-gpu::GpuContext::new_headless` 优先选择高性能硬件适配器，失败时自动回退至软件适配器（Windows WARP / macOS 虚拟 GPU），保证双端 CI 稳定运行真实 GPU 回归测试。
