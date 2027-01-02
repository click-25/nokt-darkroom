# Quick Start & Installation Guide / 快速安装与使用指南

> **English** | [中文](#中文快速上手)

---

## English

### 1. System Requirements

| Platform | Minimum OS | Graphics Backend |
| :--- | :--- | :--- |
| **Windows** | Windows 10 / 11 (x64) | DirectX 12 or Vulkan (`wgpu`) |
| **macOS** | macOS 12 Monterey+ (Apple Silicon `arm64` / Intel `x86_64`) | Metal (`wgpu`) |

### 2. Install Nokt

Download from [GitHub Releases](https://github.com/click-25/nokt-darkroom/releases). The macOS package requires Apple Silicon. For Intel Macs, see section 3.

1. Choose an archive or installer for your platform.
   - **Windows**: `Nokt-<version>-windows-x64-portable.zip` (portable) or `Nokt-<version>-windows-x64-setup.exe` (Inno Setup installer with optional *Open with Nokt* context menu & RAW associations).
   - **macOS**: `Nokt-<version>-macos-<arch>.dmg` — open the disk image and drag `Nokt.app` into `/Applications`.
2. Verify the download against the release `SHA256SUMS.txt`.
3. Launch Nokt. No account, no license key, and no catalog import are required.

### 3. Build from Source

Requires **Rust 1.95+** (Edition 2024):

```powershell
# Run in development mode (RAW/image decoders already compile with opt-level = 3)
cargo run -p nokt-app

# Launch directly on a folder or single photo
cargo run -p nokt-app -- "path/to/photos"

# Build an optimized release binary
cargo build --release -p nokt-app
```

### 4. First 5 Minutes in Nokt

1. **Open photos with zero import**: Click **Open Folder** (`Ctrl+Shift+O` / `⇧⌘O`), **Open Photo** (`Ctrl+O` / `⌘O`), or drag and drop any folder or photo onto the window. Your original files are opened strictly read-only.
2. **Cull in Library (`G`)**: Rate (`1`–`5`, `0` to clear), favorite (`P`), reject (`X`), filter by format/camera/lens/color label, collapse RAW+JPEG pairs, or use side-by-side comparison.
3. **Develop in 16-bit scene-linear (`G`)**:
   - Adjust White Balance (with As-Shot anchor & dropper `W`), Exposure/Tone, Master & RGB Curves, Color Grading wheels, 8-band HSL, `.cube` 3D LUTs, Clarity/Texture/Dehaze, Noise Reduction, Film Grain, Lensfun optics, and Crop (`C`).
   - Add up to 32 non-destructive local masks (`M`): linear, radial, luminance range, brush/eraser (`[` / `]`), or offline semantic selections, toggled with mask overlay (`O`).
   - Compare anytime with Before/After (`\`) or Split View (`Y`), zoom 1:1 (`Z`), and check highlight/shadow clipping (`J`).
4. **Non-destructive save & batch export**: Edits persist atomically in Nokt's local edit store (`Ctrl+S` / `⌘S`). Press `Ctrl+E` / `⌘E` to batch-export JPEG, PNG (8/16-bit), TIFF 16-bit, WebP, or modern HDR/SDR formats with ICC embedding and privacy-safe EXIF defaults (GPS stripped by default).

### 5. Optional Add-Ons (Installed On Demand)

Default packages ship clean with **zero bundled AI weights, ONNX Runtime, or external GPL codecs**.

- **External Codecs (LibRaw fallback + HEIC / AVIF / JPEG XL)**:
  - Windows x64: run `.\tools\setup-codecs.ps1` (or `-Profile release`) in an x64 Developer PowerShell.
  - macOS: `brew install imagemagick libheif libraw`.
  - Details: [COMPATIBILITY.md](COMPATIBILITY.md).
- **Offline semantic masks**:
  - Open **Settings → Models** (`Ctrl+,` / `⌘,`) to select model folders, install `.onnx` files, locate `onnxruntime.dll` / `libonnxruntime.dylib`, and verify SHA-256 checksums.
  - Details: [ai-models.md](ai-models.md).

---

## 中文快速上手

### 1. 系统要求

- **Windows**：Windows 10 / 11 x64（DirectX 12 或 Vulkan）
- **macOS**：macOS 12+（Apple Silicon 或 Intel，Metal 后端）

### 2. 下载发行版或源码构建

- **发行版**  从 [GitHub Releases](https://github.com/click-25/nokt-darkroom/releases) 下载 Windows 便携版 ZIP / 安装包（Setup）或 Apple 芯片 Mac 的 `.dmg`，核对 `SHA256SUMS.txt` 后直接运行，无需注册账号或导入图库。
- **源码构建**（需 Rust `1.95+`）：
  ```powershell
  cargo run -p nokt-app                    # 开发模式运行
  cargo run -p nokt-app -- "照片路径"       # 直接打开指定文件夹或单图
  cargo build --release -p nokt-app        # 发布版构建
  ```

### 3. 核心暗房流程

1. **零导入打开**：点击「打开文件夹」（`Ctrl+Shift+O` / `⇧⌘O`）、「打开照片」（`Ctrl+O` / `⌘O`），或直接将照片/目录拖入窗口。原片始终只读。
2. **图库选片（`G`）**：支持 `1–5` 星级、`P` 收藏、`X` 废片、RAW+JPEG 折叠、双图联动对比、以及安全二次确认回收站。
3. **16-bit 线性调色（`G`）**：
   - 白平衡（含 As-Shot 锚点与 `W` 吸管）、曝光与光影、主曲线/RGB 曲线、三向色轮、8 通道 HSL、`.cube` 3D LUT、细节降噪与胶片颗粒、Lensfun 镜头校正及裁剪（`C`）。
   - `M` 打开蒙版面板，最多 32 层非破坏性蒙版（线性/径向/亮度/画笔橡皮擦/离线主体天空背景选区），`O` 切换红罩，`[` / `]` 调画笔大小。
   - `\` 原图/修后切换、`Y` 分屏对比、`Z` 1:1 原图、`J` 溢出提示、`Tab` 专注模式。
4. **原子保存与批量导出**：调整自动原子保存至本机数据目录（`Ctrl+S` / `⌘S`）；`Ctrl+E` / `⌘E` 批量导出，默认嵌入 ICC 并去除 GPS 隐私信息。

### 4. 按需配置可选组件

默认发行包**不含** AI 模型权重、ONNX Runtime 或外部 GPL 编解码器：
- **外部编解码器（LibRaw 后备 + HEIC / AVIF / JPEG XL）**：Windows 运行 `.\tools\setup-codecs.ps1`，macOS 通过 Homebrew 安装 `imagemagick`、`libheif`、`libraw`。详见 [COMPATIBILITY.md](COMPATIBILITY.md)。
- **离线 ONNX 模型与运行库**：在应用内打开 **「设置 → 模型」** 选择目录、校验并安装 `.onnx` 文件并一键执行 SHA-256 校验。详见 [ai-models.md](ai-models.md)。
