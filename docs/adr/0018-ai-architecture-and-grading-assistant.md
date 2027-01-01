# 0018 AI 调色助手架构、传输、凭据与双纹理分屏

## 背景与目标

Nokt 需要在不破坏 6 层单向架构、零拷贝显存闭环、`forbid(unsafe_code)` 与非破坏性 Sidecar v10 哲学的条件下，接入自然语言 AI 暗房调色助手。核心要求包括：默认零网络与惰性启动、支持多协议/云路由/兼容网关与本机模型、全程在 CPU 侧借用已有线性预览构建低分辨率视觉快照与遥测统计（交互路径零 GPU 回读）、提案可调强度与真实 AI 前后分屏对比、单步应用可一步撤销、原片与隐私边界受程序级保护。

## 架构决策

### 1. 层级与依赖边界
- 在 L2 层新增独立 crate `nokt-ai`，仅依赖 `nokt-color`（L1）与 `nokt-types`（L0），严禁依赖 `nokt-raw`、`nokt-gpu`、`nokt-state`、`wgpu`、`slint`。
- `nokt-state`（L4）通过 `nokt_state::ai` 协调会话、版本冲突、提案状态机与可取消后台队列，并向 L5 暴露全部只读视图 DTO、枚举、命令与事件。
- `nokt-app`（L5）**严禁直接依赖 `nokt-ai`**，仅通过 `nokt-state` 与 `nokt-gpu` 完成纯 UI 绑定与展示。

### 2. 网络传输与凭据存储
- 传输层隔离在 `nokt-ai`，采用轻量直接 HTTP/1.1 + `rustls`（`ring` + `tls12`）+ `rustls-platform-verifier`（系统可信证书验证）+ `url` + `base64`，不引入重型异步运行时，支持短读超时轮询 `CancellationToken` 实现请求级及时中断、SSE/NDJSON 增量解析、解压后响应上限保护与禁用自动重定向。
- 回环地址（经解析校验的 `localhost` / `127.0.0.1` / `::1`）仅允许显式本地明文 HTTP 并绕过环境代理；远程端点强制 HTTPS。
- 非秘密配置采用原子写入（同目录临时文件 → `sync_all()` → 原子 `rename`），带 `schema_version`，路径遵循 Windows `%APPDATA%/Nokt/ai.json`、macOS `~/Library/Application Support/Nokt/ai.json`。
- 凭据存储支持仅会话内存（默认）、系统凭据库（`keyring 3.6`，Windows 显式启用 `windows-native`、macOS 显式启用 `apple-native`）和显式绑定环境变量三种方式；按 `(profile_id, normalized_endpoint, protocol, auth_kind)` 隔离，永不回显给 UI、永不落明文、永不进日志或 URL。

### 3. 零回读 CPU 视觉分析与 GPU 双纹理分屏
- CPU 侧在 `nokt-color` 提供确定性参数插值（`blend.rs`）与真实几何/裁剪/显影/LUT/sRGB 预览转换（`preview_transform.rs`），在后台线程借用 `Arc<LinearImageF16>` 像素切片生成 512/768/1024 长边无 EXIF JPEG 及线性遥测统计，交互预览路径零 `map_async`。
- GPU 侧在 `nokt-gpu` 保留 `@binding(1) before_texture` 专供原图对比及 `ColorRange` 蒙版源像素采样，新增独立 `@binding(5) ai_base_texture` 实现“AI 调整前 / 当前方案”双纹理分屏。未启用 AI 分屏时绑定 1×1 占位纹理（零全尺寸显存占用）；按需缓存并在退出对比、切图或替换源图时释放；分配失败时返回 `ai_baseline_fallback = true` 由 UI 降级为“按住看基准”。

### 4. 状态机、历史与统一画布
- `nokt-state` 提供 `AppState::render_snapshot() -> RenderStateSnapshot` 作为 L5 所有上屏路径的唯一真相；普通面板保持显示手动已提交值并提示处于 AI 临时预览，首次手动编辑自动退出旧提案并推进版本。
- `EditHistory` 记录内存态 `EditOrigin::AiGrade` 来源标签（随 Undo/Redo/seek/截断/容量淘汰移动，不写入 Sidecar），Sidecar 维持 Schema v10。
- 保存、导出、复制参数与批量同步始终读取已提交参数；“存快照”显式持久化当前 `effective` 参数而不改变当前历史。

## 约束与验证

- 所有新增代码启用 workspace `unsafe_code = "forbid"` 及 `clippy::{unwrap_used, expect_used, todo, unimplemented, dbg_macro} = "deny"`。
- 未启用 AI 时不创建后台队列线程、不读取 `ai.json`、不访问系统凭据库、不建立网络连接、不分配 AI 基准纹理；所有配置与凭据操作在后台线程执行，窗口关闭调用 `shutdown_ai()` 立即取消令牌而不阻塞 UI 线程。
