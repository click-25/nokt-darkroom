# ADR-0005：零 Catalog 原生文件/文件夹打开、后台扫描与底部胶片条浏览

- **状态**：已采纳（Accepted）
- **日期**：2026-12-18
- **关联**：[ADR-0001](0001-architecture-and-pipeline.md), [ADR-0002](0002-gpu-zero-alloc-raw-headroom-and-dual-lane-decode.md)

---

## 1. 背景（Context）

Nokt 需要支持直接打开本地单张 RAW/照片或整个照片文件夹，以便摄影师直接在真实 Nikon NEF / DNG / JPG / PNG / TIFF 素材上使用 16-bit 线性调色与局部蒙版，同时严格恪守以下红线：
- **零 Catalog**：不建数据库、不复制原图、原图永久只读；
- **UI 主线程零阻塞**：文件选择器与目录枚举绝不能阻塞 Slint 事件循环；
- **严格层级隔离**：桌面原生对话框依赖严格限制在 L5 `nokt-app`，`L0 ~ L4` 保持 100% 无 UI/无窗口依赖。

---

## 2. 核心决策（Decisions）

### D1：仅在 L5 引入轻量原生对话框库 `rfd`（`0.18`）
- 仅在 `crates/nokt-app/Cargo.toml` 引入 `rfd`，调用 Windows 原生 `IFileOpenDialog` 与 macOS 原生 `NSOpenPanel`，零重型 GUI 框架膨胀。
- 通过 `slint::spawn_local` + `rfd::AsyncFileDialog` 异步弹出「打开照片 / 打开文件夹」对话框，在 Windows 与 macOS 上均不阻塞 Slint 主线程，并用原子标记防止重复弹出。

### D2：目录扫描严格离主线程，状态机区分阶段一预览与阶段二线性缓存
- 在 `nokt-state::scanner` 新增 `scan_path` 并在独立后台线程执行目录枚举，扫描完成后经 `slint::invoke_from_event_loop` 注入 `AppState::load_scanned_entries`；打开单张照片时自动加载同目录全部支持照片并精准定位到该图。
- 在 `AppState` 维护 `linear_ready_ids` 并提供 `active_cached_preview` / `is_active_linear_ready`：
  - 切回已命中 Stage-2 16-bit 线性缓存的照片时，直接取消旧解码并 **0ms 上传显存渲染**；
  - 仅命中 Stage-1 内嵌预览时，立即显示预览并继续在慢通道补齐完整 16-bit 线性解码与 As-Shot 色温锚定；
  - 解码失败（如暂不支持的 Nikon HE / HE* 高效压缩 NEF）通过画布顶部可关闭提示条清晰告知用户，不静默吞错。

### D3：极简自适应底部胶片条与跨平台暗房快捷键
- 仅当打开真实照片/文件夹（`photo-count > 0`）时，在画布下方呈现 44px 极简胶片条（支持格式徽章 `NEF / DNG / JPG / PNG / TIF`、点击秒切、上一张/下一张按钮），未打开磁盘照片时保持无干扰校准视图。
- 支持 `Ctrl/Cmd+O`（打开照片）、`Ctrl/Cmd+Shift+O`（打开文件夹）、`← / →`（切图）、`Ctrl/Cmd+S`（原子保存侧车）、`Ctrl/Cmd+Z` / `Ctrl/Cmd+Y`（撤销/重做）。
