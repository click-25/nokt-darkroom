# Frequently Asked Questions (FAQ) / 常见问题

> **English** | [中文 FAQ](#中文常见问题)

---

## English

### Does Nokt ever modify my original RAW or JPEG files?
**No — never.** Every photo-opening path opens source files strictly read-only. Non-destructive edits, ratings, and snapshots are written atomically to Nokt's local edit store (`edits/` inside your platform app data folder, Sidecar v14), and export explicitly refuses to overwrite source files.

### Why is there no Catalog import?
Nokt follows a **zero-catalog** philosophy: point it at any folder, single photo, or SD card and start culling and editing immediately. When you reopen a folder or re-insert a memory card, Nokt automatically restores your edits, filters, and view state from local workspace records (`workspaces.json`).

### Why don't my Nikon Z8 / Z9 / Z6III `HE` or `HE*` NEF files open out of the box?
Nikon High Efficiency (`HE` / `HE*`) uses proprietary TicoRAW compression not currently decoded by the pure-Rust `rawler` crate. Nokt automatically falls back to a local **`dcraw_emu` (LibRaw)** tool when installed. See [COMPATIBILITY.md](COMPATIBILITY.md) for one-command setup instructions.

### Does Nokt require an internet connection or AI models to work?
**No.** All core darkroom tools, RAW decoding, color management, 32-layer masking, retouching, Lensfun optics, library culling, and batch export work **100% offline with zero AI models installed**.

### Are AI features offline or cloud-based? What gets sent to third parties?
- **Offline**: Subject, sky and background masks run on your computer using optional ONNX models.
- **Loopback only**: Connecting AI Assistant to local Ollama / LM Studio communicates solely over `127.0.0.1` / `localhost`.
- **Online on demand**: Only when you explicitly send a prompt to a remote cloud LLM endpoint in AI Assistant. Even then, Nokt sends only a resized JPEG preview (default 768px, or no pixels in telemetry-only mode), tone statistics, open grading parameters, and your text prompt. Exposure EXIF (ISO/shutter/aperture/focal length) is **off by default**. RAW originals, full-res images, GPS, camera serials, and local paths are **never** sent. See [PRIVACY.md](../PRIVACY.md) and [ai-models.md](ai-models.md).

### How do I install offline subject and sky masks?
Open **Settings → Models** (`Ctrl+,` / `⌘,`). From there you can pick a custom model folder, install `.onnx` files, point Nokt to `onnxruntime.dll` / `libonnxruntime.dylib`, and run built-in SHA-256 integrity verification. Full instructions: [ai-models.md](ai-models.md).

### What if DirectML / CoreML GPU inference fails when running an offline ONNX model?
Nokt automatically drops the broken session and arms **CPU Fallback Mode** on runtime failure so your next retry succeeds cleanly. You can also click **Reload Engine** or **CPU Recovery** at any time in **Settings → Models**.

### Can I download Nokt Grade?
No. Nokt Grade weights are private research artifacts. The local grading tab appears only when a compatible bundle and runtime are detected. The assistant and semantic masks work independently.

### Where does Nokt store preferences, edits, and caches?
- **Windows**: `%APPDATA%\Nokt\` (`desktop.json`, `workspaces.json`, `shortcuts.json`, `monitor.json`, `export.json`, `models.json`, `edits/`, `presets/`)
- **macOS**: `~/Library/Application Support/Nokt/`

---

## 中文常见问题

### Nokt 会修改我的原片吗？
**绝对不会。** 所有原片打开路径均严格只读，导出也会拦截覆盖原片路径。全部调色参数、评星与快照均通过「临时文件 → `fsync` → 原子重命名」保存在本机数据目录（Sidecar v14），原片目录保持干净。

### 为什么不需要导入 Catalog 数据库？
Nokt 坚持**零 Catalog** 哲学：直接打开磁盘文件夹、单张照片或相机存储卡即可修图。重新打开同一目录或重新插卡时，会通过本机工作空间记录自动恢复筛选条件与编辑记录。

### 为什么 Nikon `HE` / `HE*` 压缩 RAW 或 HEIC / AVIF / JXL 需要额外配置？
默认发行包仅包含纯 Rust 核心解码器（`rawler` + 常规图），不捆绑外部 GPL/LGPL 编解码器。遇到 `rawler` 不支持的压缩格式或 HEIC/AVIF/JXL 时，安装本机 `dcraw_emu`（LibRaw）、`magick` 与 `heif-enc` 即可自动接管。安装方式见 [COMPATIBILITY.md](COMPATIBILITY.md)。

### 不装 AI 模型、断网状态下能正常修图吗？
**完全可以。** 全部暗房调色、曲线、蒙版、修复、镜头校正、色彩管理与批量导出均 100% 离线原生运行，不依赖网络、账号或任何 AI 权重。

### 哪些 AI 功能会联网？会发送什么数据？
- 主体、天空和背景选区在本机离线运行。Nokt Grade 为本机研究模型，项目不提供权重下载，不影响 AI 对话与语义选区。
- 仅当你在「AI 对话」中主动连接远程云端 LLM 服务时才会联网，且仅发送缩放后 JPEG 预览（默认 768px；纯遥测模式不发图）、亮度色彩统计与开放参数、你的指令；4 项曝光 EXIF 默认关闭；**原片 RAW、全分辨率图、GPS、机身序列号与本地路径永不外发**。详情见 [PRIVACY.md](../PRIVACY.md) 与 [ai-models.md](ai-models.md)。

### 离线模型加载或显卡加速推理失败怎么办？
Nokt 在硬件加速（DirectML / CoreML）会话创建或推理异常时会自动降级至 CPU 安全模式；你也可以随时在 **「设置 → 模型」** 中点击 **「完整性校验」**、**「重载引擎」** 或 **「CPU 安全恢复」** 排查与恢复。
