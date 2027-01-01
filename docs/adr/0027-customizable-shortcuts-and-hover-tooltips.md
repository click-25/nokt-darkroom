# ADR 0027 — 可自定义快捷键、配置持久化与按钮悬停提示

## 背景

Nokt 早期仅在 `crates/nokt-app/ui/shortcuts.slint` 中硬编码了少量固定按键，缺少摄影师高频暗房快捷键（如前后对比、分屏、1:1 原图、裁剪、蒙版与红罩、白平衡吸管、收藏/废片、复制/粘贴全局调色、画笔半径调节、导出、设置等），且用户无法在设置界面改键，按钮悬停时也无法动态展示对应快捷键。

## 架构决策

### 1. 严格遵循 6 层单向依赖
- **L0 (`nokt-types::shortcuts`)**：定义纯数据结构 `KeyCode`、`KeyChord`、`ShortcutCategory`、`ShortcutAction`、`ShortcutBindings`、`ShortcutsFile` 与 `SHORTCUTS_SCHEMA_VERSION = 1`。保留 `Escape` 及纯修饰键不可作为用户绑定目标，避免阻塞弹窗取消或锁死交互。
- **L4 (`nokt-state::shortcuts`)**：
  - 负责默认键位表、按键匹配、冲突检测（绑定至已占用键位时自动解除旧动作绑定并向 UI 返回冲突说明）、单项与全局恢复默认、跨平台键帽文案格式化（Windows/Linux 显示 `Ctrl+`、macOS 显示 `⌘`）。
  - 遵循与 `ai.json` 相同的平台配置目录（Windows `%APPDATA%/Nokt/shortcuts.json`、macOS `~/Library/Application Support/Nokt/shortcuts.json`、其他 `$XDG_CONFIG_HOME/Nokt/shortcuts.json`），采用**同目录临时文件 → `sync_all()` → 原子重命名**写入。
  - 加载与保存均通过后台线程异步完成，UI 主线程零阻塞；首次启动缺省文件时使用默认表。
  - 同时在 `AppState` 补齐快捷键直接触发的领域操作：`copy_grade()` / `paste_grade()`（复用 `global_grade`，单步可撤销）与 `nudge_active_brush_radius()`（画笔半径快捷键微调）。
- **L5 (`nokt-app`)**：
  - `WindowShortcuts` 仅做按键采集与上下文门控（弹窗、文本输入、裁剪确认等），通过回调交由 L4 解析动作并执行对应 UI/状态动作。
  - `SettingsOverlay` 新增「快捷键 / Shortcuts」分页（`settings-shortcuts.slint`），支持分组浏览、点击录制新键位（`Esc` 取消录制、`Backspace/Delete` 可清除，或点击独立清除/重置按钮）、冲突提示与一键全部重置。

### 2. 窗口级 Hover Tooltip（无裁切、动态同步）
- 新增窗口级 `HoverTooltip` 全局状态与 `TooltipHost` 浮层（位于 `DarkroomWindow` 顶层 `z: 20`），避免位于 `ScrollPage`（`Flickable`）或 `clip: true` 容器内的按钮提示被裁切或遮挡。
- `Tool`、`GhostButton`、`ModeButton`、`TabButton` 及 `FoldSection` 头部动作按钮统一支持可选 `shortcut` 属性；按钮文案本身不再硬编码按键字母（如旧版 `溢出 (J)`、`专注模式 (Tab)`），改由悬停提示动态展示最新绑定键位，改键后即时生效。

## 兼容性与验证
- `shortcuts.json` 为独立应用配置，不影响照片 Sidecar v10 与只读原图不变量。
- 无 `unsafe`，无 `unwrap/expect`，不新增 GPU 回读与新第三方依赖。
- 通过 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 验证。
