# ADR 0049　离线 AI 模型管理、SHA-256 完整性校验、故障恢复与隐私透明化

安装、发现与研究权重入口的后续调整见 [ADR 0050](0050-private-grade-and-model-integrity.md)。

已采用，对应路线图 P3 离线模型管理与公开前 AI 合规透明化目标。

## 背景

此前 Nokt 已接入本机离线 `Nokt Grade v0.8 MAX`（ADR 0025）、离线语义选区（ADR 0034）与可选 LLM 调色助手（ADR 0018–0024），但缺少统一的应用内模型管理页面、路径持久化、文件完整性校验、推理失败后的自动/手动恢复机制，以及集中说明联网与外发数据边界的界面与文档。

## 架构决策

### 1. L2 (`nokt-ai::onnx`)：纯安全 Rust 校验、配置持久化与恢复状态机
- 拆分 `crates/nokt-ai/src/onnx/` 为 `mod.rs`、`config.rs`、`models.rs`、`sha256.rs`，保持 `#![forbid(unsafe_code)]` 且**零新增 Cargo 依赖**：
  - `sha256.rs` 实现流式 FIPS 180-4 SHA-256（经 NIST 测试向量验证）。
  - `config.rs` 定义 `LocalModelsConfig`（`schema_version = 1`）与原子存储 `LocalModelsConfigStore`（同目录临时文件 → `sync_all` → 原子 `persist`），配置落在 `<config_dir>/models.json`，不触碰用户原片目录。
  - `models.rs` 提供 `inspect_local_models`（目录扫描、大小检查、语义权重内置固定 SHA-256 比对、以及 `Nokt Grade v0.8 MAX` 目录 `SHA256SUMS.txt` / `*.sha256` 清单比对）与 `install_model_files`（文件名白名单 + 非空校验 + 固定 SHA-256 拦截 + 原子落盘）。
  - `mod.rs` 维护全局 `MODEL_EPOCH` 与 `FORCE_CPU_FALLBACK` 原子状态，并提供 `reset_local_engines(force_cpu)`、`activate_cpu_fallback()` 与 `loaded_ort_path()`。探测优先级统一为：环境变量 → `models.json` 用户路径 → 同目录/可执行文件旁 → 用户数据目录；始终禁止从照片目录加载动态库。
- `SemanticEngine` 与 `LocalGradeJob` 均绑定 `model_epoch()`：当目录更新、用户点击重载/CPU 恢复，或硬件加速（DirectML / CoreML）推理期发生非取消异常时，自动销毁旧会话并切换至 CPU 回落模式，下次执行自动恢复。

### 2. L4 (`nokt-state::ai::models`)：无阻塞后台管理命令与统一 DTO
- 在 `AppState` 新增后台线程（`nokt-ai-models`）命令：`refresh_local_models_async`、`set_local_model_dir_async`、`set_ort_dylib_path_async`、`install_local_model_files_async`、`reload_local_model_engines_async`，确保所有磁盘 IO 与大文件 SHA-256 哈希均在 UI 线程之外执行。
- 所有类型（`LocalModelPack`、`LocalModelsSnapshot`、`ModelPackAudit`、`ModelFileAudit`、`ModelIntegrityState`、`OrtRuntimeAudit`、`AiUiEvent::LocalModelsUpdated`）经 `nokt_state::ai` 对外暴露，维持 `nokt-app` 绝不直接依赖 `nokt-ai` 的六层单向依赖红线。

### 3. L5 (`nokt-app`)：设置页「模型」分页与缺失引导
- 新增 `ui/settings-models.slint` 与薄回调绑定 `shell/ai/models.rs`，在 `settings.slint` 集成第 4 分页 **「模型 / Models」**：展示联网与照片隐私边界、ONNX Runtime 状态与安装引导（含已加载运行库切换需重启提示）、`Nokt Grade v0.8 MAX` 与 `语义选区` 逐文件状态与 SHA-256 摘要、路径选择/原子安装/恢复默认、以及底部「重载引擎」「CPU 安全恢复」「完整性校验」动作栏。
- 在 `ui/inspector/ai-grade.slint` 与 `ui/inspector/semantic.slint` 的缺失/错误提示区提供一键跳转「设置 → 模型」入口；在 `ui/settings-ai.slint`「全局隐私与默认值」卡片补充明确的第三方外发数据边界声明。
- 编写用户文档 [docs/ai-models.md](../ai-models.md)，汇总离线/联网功能矩阵、第三方外发数据明细、ONNX Runtime 指南、恢复机制及模型来源/授权/训练数据说明。

## 验证范围
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（含 `code_size_guard`、SHA-256 NIST 测试、`models.json` 原子读写测试、语义权重篡改拦截测试、`SHA256SUMS.txt` 清单校验测试与 `AppState` 后台重载事件测试）。
- 实机窗口 960×640 / 1320×860 中英文深浅主题视觉巡检及 macOS 实机验证暂未执行，已记录为后续手工验收项。
