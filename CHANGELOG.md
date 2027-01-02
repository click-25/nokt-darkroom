# Changelog

All notable changes to **Nokt** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [0.1.1]

### Fixed
- Windows installer and portable builds statically link the Visual C++ runtime. Packaging checks the executable imports before distribution.
- On an initial DX12 surface configuration failure, Nokt retries once with HWND presentation. Compatible systems retain the default transparent window. Startup failures show an error and attempt to write a local diagnostic log.
- macOS packaging reserves extra filesystem space for the DMG. The release workflow checks the version in the tag and artifact names.

Windows 安装版与便携版内置运行库。部分虚拟桌面首次创建显示窗口失败时，程序会自动重试一次，窗口可能显示为直角。

## [0.1.0] — First public release

### Added
- **In-App Offline AI Model Manager (`Settings → Models`, ADR 0049)**:
  - Manage optional semantic masks and ONNX Runtime. The local Grade tab requires an existing research bundle and runtime.
  - Custom model directory & ONNX Runtime path selection persisted atomically to `<config_dir>/models.json`.
  - Stage all selected files, check known digests and roll back replacements on installation errors. Recheck integrity before creating inference sessions.
  - Automatic CPU fallback on DirectML / CoreML runtime errors plus manual **Reload Engine** and **CPU Recovery** actions.
  - One-click **Manage Models & Setup** deep links from missing-model and semantic selection error states.
  - Explicit offline vs. online network & third-party outbound photo privacy disclosures in UI and [docs/ai-models.md](docs/ai-models.md).
- **Desktop Preferences, Drag-and-Drop & Crop Presets (ADR 0048)**:
  - Persisted theme, language, window position/size, and maximize state in `desktop.json` with safe multi-monitor fallback.
  - Native drag-and-drop opening for photos and folders with modal interception protection.
  - Added `5:7` / `7:5` aspect-ratio crop preset.
- **Release Packaging, Licensing & Stability Hardening (ADR 0047)**:
  - Windows portable ZIP + Inno Setup installer (`package-windows.ps1`) and macOS `.app` / `.dmg` signing & notarization script (`package-macos.sh`) with automated assertions guaranteeing clean default packages (zero bundled models or external GPL codecs).
  - Include Slint attribution, the LGPL-2.1 text for rawler and [third-party notices](THIRD_PARTY_NOTICES.md). No Nokt Grade weights are distributed.
  - Hardened CI 6-layer dependency checks (including `nokt-ai`), downlevel GPU limit safety, VRAM release prior to export readback, preview downscale fallback for oversized images, and stability regression suites.
- **Documentation & Community Standards**:
  - Redesigned bilingual `README.md` (EN) and `README.zh-CN.md` (ZH-CN) with dark/light adaptive brand banners and Nokt-GPU rendered Before/After comparison.
  - Added [PRIVACY.md](PRIVACY.md), [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [docs/QUICKSTART.md](docs/QUICKSTART.md), [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md), [docs/SHORTCUTS.md](docs/SHORTCUTS.md), [docs/FAQ.md](docs/FAQ.md), and GitHub Issue / PR templates.

### Changed
- Renamed 4 built-in `Nokt Grade v0.8 MAX` film style slots to neutral, trademark-free photographic descriptions (`Soft Natural`, `Muted Doc`, `Warm Negative`, `Vivid Slide`).
- Simplified appearance mode toggle labels in **Settings → General** to `Dark` / `Light` (`暗色` / `浅色`).

---

### Initial feature milestone

### Highlights
- **6-Layer Pure-Rust Darkroom Architecture (`#![forbid(unsafe_code)]`)**: `nokt-types` (L0) → `nokt-color` (L1) → `nokt-raw` / `nokt-ai` (L2) → `nokt-gpu` (L3) → `nokt-state` (L4) → `nokt-app` (L5), enforced by CI and `code_size_guard`.
- **Zero-Copy 16-bit Scene-Linear GPU Pipeline**: Shared Slint + `wgpu` device/queue, `Rgba16Float` working space, compute 256-bin histogram & curve overlays, shared WGSL preview & full-resolution striped export.
- **Zero-Catalog & Non-Destructive Sidecar v14**: Read-only originals, local workspaces (`workspaces.json`), offline SD-card proxy editing & verified relink, atomic temp-file + `fsync` + rename persistence backward-compatible with Sidecar v1–v13.
- **Complete Color & Local Editing Toolset**: White Balance (As-Shot anchor + dropper), Light/Tone, Master & RGB Channel Curves, 3-Way Color Grading Wheels, 8-Band HSL, `.cube` 3D LUTs, Clarity/Texture/Dehaze, Denoise, Film Grain, Fringe Removal, Vignette, Crop/Geometry, 32-layer composite Masks (Linear, Radial, Luma, Brush/Eraser, Offline Semantic Subject/Sky/Background), and 64-point linear Spot Heal/Clone.
- **Format, Color Management & Optics**: Pure-Rust `rawler` RAW + optional LibRaw (`dcraw_emu`) fallback, optional HEIC/AVIF/JXL external codecs, embedded input ICC via `moxcms`, Windows WCS / macOS ColorSync monitor ICC & RGB/CMYK soft proofing, and 37 embedded Lensfun XML databases (579 cameras, 1,170 lenses).
- **Library Culling, Workflow & Export**: RAW+JPEG pair collapse, multi-filter & sort, dual-photo linked compare, safe recycle bin confirmation, 8-group selective batch sync, preset library with 0–100% strength, named snapshots, 34 customizable shortcuts, and bounded 3-stage batch export (JPEG, PNG 8/16-bit, TIFF 16-bit, WebP, HEIC/AVIF/JXL with ICC & privacy-safe EXIF).
- **Optional AI tools** include offline semantic selections and a multi-protocol assistant with validated JSON edits, OS credential storage and split comparison.
