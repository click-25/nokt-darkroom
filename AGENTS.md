# AGENTS.md — Nokt 工程宪法与开发纪律

本项目是 **Nokt**：面向 Windows + macOS 的极简、高性能原生 RAW 暗房软件（纯 Rust + Slint + wgpu）。
所有协作者与 AI Agent 在修改任何代码前，必须严格遵守以下不可妥协的工程红线。

---

## 1. 严格 6 层单向架构（编译器级防耦合）

依赖方向**只允许向下，严禁反向依赖、跨层跳跃或引入循环依赖**：

```text
L5: nokt-app    ──▶ L4 (nokt-state), L3 (nokt-gpu), L1 (nokt-color), L0 (nokt-types), slint
L4: nokt-state  ──▶ L2 (nokt-raw),   L2 (nokt-ai), L1 (nokt-color), L0 (nokt-types)
L3: nokt-gpu    ──▶ L1 (nokt-color), L0 (nokt-types), wgpu
L2: nokt-raw    ──▶ L1 (nokt-color), L0 (nokt-types)
L2: nokt-ai     ──▶ L1 (nokt-color), L0 (nokt-types)
L1: nokt-color  ──▶ L0 (nokt-types)
L0: nokt-types  ──▶ 仅轻量化数据序列化依赖（serde），严禁重依赖
```

`nokt-ai`（L2）严禁依赖 `nokt-raw`、`nokt-gpu`、`nokt-state`、`wgpu`、`slint`。`nokt-app`（L5）不直接依赖 `nokt-ai`，AI 所需的全部 DTO、枚举、命令与事件由 `nokt-state::ai` 对外暴露。

- **硬红线 1**：`L0 ~ L4`（`nokt-types`、`nokt-color`、`nokt-raw`、`nokt-gpu`、`nokt-state`）**严禁依赖 `slint`**。
- **硬红线 2**：`nokt-app`（L5）是纯 UI 外壳，**严禁在其中编写业务逻辑、文件扫描、解码算法、色彩公式或像素处理**。
- **硬红线 3**：`nokt-state`（L4）不依赖 `wgpu` 与 `slint`，必须可在无窗口、无 GPU 环境下 100% 单元测试。
- **硬红线 4**：`nokt-gpu`（L3）不依赖 `slint`，必须支持外部共享 `(wgpu::Device, wgpu::Queue)` 与独立 headless 渲染/回归测试两种模式。

---

## 2. 零拷贝画布与显存闭环

- **共享上下文**：Slint 与 `nokt-gpu` 必须共享同一个 `wgpu::Device` 和 `wgpu::Queue`（通过 `slint::BackendSelector::require_wgpu_30` + `RenderingNotifier` 获取）。
- **零拷贝上屏**：渲染结果通过 `slint::Image::try_from(wgpu::Texture)` 直接交给 Slint 合成显示。
- **禁止 CPU 回读**：实时预览画布与 Compute 直方图必须全程停留在显存（VRAM）闭环中，**严禁在交互预览路径中调用 `map_async` 或将纹理拷贝回 CPU**。CPU 回读仅允许出现在「全分辨率文件导出」与「headless GPU 回归测试」路径。

---

## 3. 色彩与精度红线

- **工作空间**：所有图像解码上载后进入管线内部，从第 0 天起统一为 **线性工作空间（Scene-Linear RGB）+ `wgpu::TextureFormat::Rgba16Float`（16-bit 浮点纹理）**。
- **单一真相（Single Source of Truth）**：预览与全分辨率导出**必须共用同一套 WGSL Shader**（`crates/nokt-gpu/shaders/develop.wgsl` 与 `display_transform.wgsl`），严禁维护「预览一套逻辑、导出一套逻辑」。
- **显示器转换隔离**：显示器色彩转换（sRGB EOTF / 未来 ICC/Display P3）**只允许作为管线的最后出口 Pass**，不得污染线性调色中间结果或直方图。
- **确定性数学**：色彩数学与曲线采样沉淀在 `nokt-color`，提供与 WGSL 对齐的 CPU 参考实现和 100% 确定性单元测试。

---

## 4. RAW 解码与非破坏性数据哲学

- **零 Catalog**：直接读取磁盘文件夹，不强制导入数据库，不复制用户素材。
- **原图永久只读**：所有打开原图的路径严格使用只读句柄，绝不修改、覆盖或写入原始照片文件。
- **版本化原子 Sidecar**：修图参数写入同目录 sidecar（`<filename>.nokt.json`），必须包含显式 `schema_version`，并严格采用 **同目录临时文件 -> `sync_all()`（fsync）-> 原子 `rename`** 流程防止断电/崩溃损坏。
- **解码器 Trait 隔离**：解码实现统一封装在 `nokt-raw::RawDecoder` Trait 后：
  - v0.1：常规图（JPG/PNG/TIFF）+ 纯 Rust `rawler` 解标准无损 Nikon NEF / DNG（明确拒绝不支持的 HE/HE* 压缩并返回结构化错误）+ 提取内嵌预览实现秒切。
  - v0.2 预留口子：通过 Trait 边界无痛接入 `LibRaw`、`LittleCMS2`、`Lensfun`，禁止在当前核心层硬编码某一家解码器私有类型。

---

## 5. 性能与线程红线

- **UI 主线程零阻塞**：主线程（Slint 事件循环）严禁执行磁盘目录遍历、大文件读写、图片/RAW 解码、同步 GPU 回读。
- **可取消任务队列**：所有目录扫描、预览提取、全分辨率解码与导出必须运行在可取消的后台任务队列中；用户快速切图时通过单调递增 `GenerationId` + 取消令牌立即作废旧任务，避免队列雪崩。

---

## 6. 代码质量与静态检查红线

- **零 `unsafe`**：Workspace 根 `Cargo.toml` 全局强制 `unsafe_code = "forbid"`，所有 `L0 ~ L4` 与 `nokt-app` 手写代码模块（`mod shell`）严格 `#![forbid(unsafe_code)]`（仅隔离 `slint::include_modules!()` 自动生成代码模块以兼容 Slint 内部宏）。
- **生产代码禁止 panic 捷径**：全局 `clippy::unwrap_used = "deny"`、`clippy::expect_used = "deny"`、`clippy::todo = "deny"`、`clippy::unimplemented = "deny"`、`clippy::dbg_macro = "deny"`。所有可恢复错误必须通过 `thiserror` 强类型错误向上传播。
- **测试豁免范围**：仅在 `#[cfg(test)]` 测试模块中，如确有需要才允许极少量局部断言；优先让测试函数返回 `Result`。
- **提交前必须全绿**（本地与 CI 强制门禁一致）：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

任何新增架构决策（依赖选型、管线变更、Sidecar Schema 升级）必须同步追加 `docs/adr/NNNN-*.md` 记录。

---

## 7. 禁止巨型文件、巨型组件与巨型函数（自动化门禁强制执行）

- **硬上限与自动化拦截**：由 `crates/nokt-app/tests/code_size_guard.rs` 在 `cargo test --workspace` 与 CI 中强制门禁：
  - **手写生产源码文件**（`crates/` 下 `.rs` / `.slint` / `.wgsl`，不含 `tests` 与 `#[cfg(test)]` 块）**硬上限 500 行**；
  - **单个 Slint 组件**（`component` / `export component`）**硬上限 300 行**；
  - **单个函数参考上限 100 行**，新增或重构函数超过 100 行时先检查是否可按阶段拆出私有辅助函数；
  - **禁止编号切片文件**（如 `*_1.rs`、`*_part2.rs`），守卫直接报错拦截。
- **修改前先核对，禁止先堆后拆**：向已有文件追加代码前，先确认是否会突破上述上限或混入无关职责。会突破或出现多组无关职责时，**必须在本次修改中先按职责拆出子模块或子组件**，禁止把互相独立的功能持续堆入 `main.rs`、`lib.rs`、`app.slint`、根窗口或单个初始化函数。
- **唯一豁免通道（只收紧不放松）**：仅当确属职责单一且无法无损拆分（例如共用着色器 `develop.wgsl` 或根窗口装配 `app.slint`）时，才允许在 `code_size_guard.rs` 的 `ALLOWLIST` 中显式登记路径、锁定上限与理由。严禁为塞入新功能而随意调高既有豁免上限，或新增无理由豁免。
- **入口负责组装和生命周期**：Rust 按功能组织回调与状态同步，Slint 按独立交互区域拆组件。子组件只暴露必要的属性和事件，业务规则留在所属层。
- **禁止机械切片**：不得用编号文件、无边界的公共工具模块、文本拼接或压缩排版规避检查。自动生成代码和外部数据不计入上述上限。
- 拆分必须保持依赖方向、资源所有权、任务取消与交互行为，并运行第 6 节的检查。涉及 UI 时还要核验受影响的交互。

## 8. Slint 界面规范

- 窗口、面板和弹窗共用 `crates/nokt-app/ui/theme.slint`。文字、背景、状态色取自 `Palette`，字号取自 `TypeScale`，常用间距、圆角和控件尺寸取自 `Metrics`。新语义先在主题中定义。色相样本、通道曲线、滑轨渐变和照片上的编辑辅助线可以保留表达工具含义的专用颜色。
- 复用 `controls.slint` 的按钮、标签和分组标题，以及 `slider.slint` 的调节行。按钮提供可访问名称与默认操作，禁用时所有入口均不可触发。选中状态需在移开鼠标后仍可辨认。键盘可聚焦的控件要有可见焦点。
- 同一作用域同一动作只提供一个面板入口。弹窗打开时优先处理弹窗按键，禁止穿透到画布。修改滑杆必须核验拖动提交、复位与撤销。
- 布局变更检查中英文、最小窗口 960×640 和常用窗口，确认无截字、溢出及交互遮挡。记录未覆盖的平台和状态。规范与例外见 ADR 0013。
