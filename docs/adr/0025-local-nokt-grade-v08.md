# 0025 本机离线神经调色引擎（Nokt Grade v0.8 MAX / ONNX Runtime）

## 背景与目标

Nokt 已有面向自然语言云端与本机 HTTP 服务的 AI 暗房助手（ADR 0018–0024），但摄影师在无网、零 API 密钥环境下，仍需要毫秒级离线自动调色、多大师流派秒切、参考图跨图仿色以及可编辑局部塑光蒙版。与此同时，离线训练完成的 **`Nokt Grade v0.8 MAX`** 统一模型已通过全部零遗忘与真实 16-bit RAW 五路空间消融验收。

本 ADR 定义将其以**原生进程内 ONNX Runtime 推理**形式接入 Nokt 工作空间的架构边界，严格遵守 6 层单向依赖、零拷贝显存闭环、`#![forbid(unsafe_code)]` 与非破坏性 Sidecar v10 规范。

## 架构决策

### 1. 层级与依赖边界（严格遵循 `AGENTS.md` §1 & §6）
- **L2 (`nokt-ai::grade`)**：新增独立模块 `descriptor` / `decode` / `smart_light` / `engine`，仅依赖 `nokt-color`、`nokt-types` 与 `ort`（`2.0.0-rc.15`，`default-features = false`，`features = ["std", "load-dynamic", "api-24"]`，Windows 启用 `directml`，macOS 启用 `coreml`）。
  - 采用 `load-dynamic` 惰性动态加载 `onnxruntime.dll` / `libonnxruntime.dylib`：编译期零 C++ 静态链接膨胀、workspace 根 `unsafe_code = "forbid"` 100% 保持、未安装权重包时 `cargo test --workspace` 零依赖全绿。
  - `RichStyleDescriptor`（196 维统计）、`NoktParamDecoder`（62/136 维参数解码与 Planckian 等效色温反解）、`analyze_anatomy_and_discretion`（酌情门控与 64×64 焦平面/语义/光源剖析）全部以纯安全 Rust 实现并附带与 PyTorch 对齐的确定性单元测试。
  - `NoktGradeEngine` 持有 4 个解耦 ONNX 会话（`backbone_v08.onnx`、`auto_heads_v08.onnx`、`transfer_head_v08.onnx`、`light_pilot_v02.onnx`）及 4 图特征缓存，同一照片切换 12 个风格槽位仅执行轻量 Head（`~2 ms`）。
- **L4 (`nokt-state::ai::local_grade`)**：
  - 新增惰性单线程 `LocalGradeQueue`（首次触发前不建线程、不加载 DLL/权重），支持最新任务抢占取消与 RAW 16-bit 线性解码等待自动续跑。
  - 借用 `Arc<LinearImageF16>` 在后台线程通过 `nokt_color::preview_transform` 渲染 384px 中性与全局后参考图（交互路径零 GPU 回读），结果作为标准 `ProposalState` 复用既有非破坏性预览、强度滑杆、`AI 分屏`、参数差异、`存快照` 及单步可撤销 `EditOrigin::AiGrade` 提交路径。
  - 全部 DTO（`AiPanelMode`、`GradeSlot`、`GradeLightMode`、`LocalGradeRequest`、`LocalGradeView`）由 `nokt_state::ai` 对外暴露，L5 不直接依赖 `nokt-ai`。
- **L5 (`nokt-app`)**：
  - 在 AI 面板顶部新增「本机 v0.8 / AI 对话」两段切换，拆分独立组件 `ui/inspector/ai-grade.slint` 与薄回调层 `shell/ai/local_grade_actions.rs`；检测到本机权重且未配置 LLM 时默认进入离线 `v0.8` 模式。
  - 提供 12 个流派槽位一键切换、4 种局部塑光模式（自动酌情 / 主体聚光 / 金色侧光 / 关闭蒙版）+ `0%–150%` 塑光力度滑杆、以及离线参考仿色入口；应用后所有局部蒙版直接写入原生蒙版层并可在画布自由编辑。

### 2. 权重包发现策略与独立授权（模型资产不入 Git）
- 按顺序自动探测：`NOKT_GRADE_MODEL_DIR` 环境变量 → 可执行文件同目录 `models/nokt-grade-v08`（macOS `.app` 同时检查 `Contents/Resources/models/nokt-grade-v08`）→ 平台配置目录（Windows `%APPDATA%/Nokt/models/nokt-grade-v08`，macOS `~/Library/Application Support/Nokt/models/nokt-grade-v08`）。不再保留开发期本地硬编码路径。
- 缺失权重包时在面板内清晰提示目录与缺失文件，不崩溃、不影响传统暗房及 LLM 助手功能。
- **分发边界**。推理封装、参数解码与界面代码采用项目双许可。模型权重仅供本机研究，不进入 Git 或发行包，不提供下载。当前入口与校验规则见 [ADR 0050](0050-private-grade-and-model-integrity.md)。

## 验证
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`（含 `nokt-ai::grade` 数值对齐与端到端 ONNX 推理测试、`nokt-state::ai::local_grade` 无 GPU 状态机/撤销测试、以及原有全部回归测试）
