<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/nokt-banner-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/nokt-banner-light.svg" />
  <img alt="Nokt — Native RAW darkroom for Windows and macOS" src="docs/assets/nokt-banner-dark.svg" width="100%" />
</picture>

<br />

**English** &nbsp;·&nbsp; [简体中文](README.zh-CN.md)

<br />

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-1f7a4f.svg?style=flat-square)](LICENSE-MIT)
[![Rust 1.95+](https://img.shields.io/badge/Rust-1.95%2B%20(Edition%202024)-c23b25.svg?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Platforms: Windows & macOS](https://img.shields.io/badge/Platforms-Windows%20DX12%2FVulkan%20%7C%20macOS%20Metal-2b2b29.svg?style=flat-square)](#quick-start)
[![Architecture: 6-Layer Pure Rust](https://img.shields.io/badge/Pipeline-16--bit%20Scene--Linear%20Rgba16Float-44322c.svg?style=flat-square)](ARCHITECTURE.md)
[![Privacy: Offline-First & Zero Telemetry](https://img.shields.io/badge/Privacy-Offline--First%20%C2%B7%20Zero%20Telemetry-182b20.svg?style=flat-square)](PRIVACY.md)

<p>
  <a href="docs/QUICKSTART.md">Quick Start</a> &nbsp;·&nbsp;
  <a href="docs/COMPATIBILITY.md">Camera &amp; RAW Support</a> &nbsp;·&nbsp;
  <a href="docs/SHORTCUTS.md">Shortcuts</a> &nbsp;·&nbsp;
  <a href="docs/ai-models.md">AI &amp; Privacy</a> &nbsp;·&nbsp;
  <a href="ARCHITECTURE.md">Architecture</a> &nbsp;·&nbsp;
  <a href="docs/FAQ.md">FAQ</a>
</p>

</div>

**Early development build.** Review the [known issues](docs/KNOWN_ISSUES.md) and try it on copies of your photos first.

**Nokt is a native RAW photo editor for Windows and macOS.** Open a folder or an SD card, mark your keepers, and start editing. Nokt keeps your edits on this computer and leaves your originals untouched. The core darkroom works offline without an account, a catalog import, or a model download.

![Nokt Develop view with a Sony α7 IV RAW file and the tone controls](docs/assets/nokt-darkroom.png)

[Watch the 57-second Windows walkthrough (MP4)](docs/assets/nokt-demo.mp4) · [Known issues](docs/KNOWN_ISSUES.md) · [Sample credits](docs/GITHUB_METADATA.md#sample-credits)

## From contact sheet to final image

| Choose a frame | Shape the color |
| --- | --- |
| [![Library view with camera RAW thumbnails](docs/assets/nokt-library.png)](docs/assets/nokt-library.png) | [![Color mixer and grading wheel](docs/assets/nokt-color.png)](docs/assets/nokt-color.png) |
| Rate, flag, and filter photos directly in a folder. | Adjust white balance, tone curves, eight HSL bands, and color wheels. |
| [![Radial mask with feathered overlay](docs/assets/nokt-mask.png)](docs/assets/nokt-mask.png) | [![The same RAW in the light theme](docs/assets/nokt-light.png)](docs/assets/nokt-light.png) |
| Target an area with a gradient, brush, or color or luminance range. | Switch between Light and Dark in Settings while keeping the same edit. |

## Compare a RAW edit

![Split comparison of a Sony α7 IV ARW file in Nokt](docs/assets/nokt-compare.png)

Press **Y** to compare the original rendering on the left with the current edit on the right. The example uses a Sony α7 IV ARW file, adjusted in Nokt after the linear RAW preview finished loading. [Open the original rendering](docs/assets/nokt-original.png) or [inspect the edit](docs/assets/nokt-darkroom.png).

## Quick start

This is a development build. Use Rust 1.95 or later and a GPU with DirectX 12 or Vulkan on Windows, or Metal on macOS. From the repository root, run

```sh
cargo run --locked -p nokt-app
```

1. Drop a photo or folder on the window. Press **G** to switch between Library and Develop.
2. Set white balance and exposure, then press **M** to add a local mask. Press **O** to toggle its overlay.
3. Save with **Ctrl+S** or **⌘S**. Export a separate file with **Ctrl+E** or **⌘E**.

Nokt stores versioned edits under `%LOCALAPPDATA%\Nokt` on Windows and `~/Library/Application Support/Nokt` on macOS. Back up this folder with your photos. Reconnect the original media for full-resolution exports.

See the [setup guide](docs/QUICKSTART.md), [format matrix](docs/COMPATIBILITY.md), and [keyboard shortcuts](docs/SHORTCUTS.md). RAW support depends on the camera and compression mode. Some formats require optional local codecs.

## Optional AI tools

Semantic selections run locally with user-installed ONNX models and a compatible runtime. **Settings → Models** lets you check files, select a runtime, and switch to CPU inference. Nokt Grade weights remain private.

The cloud assistant is optional. Sending a prompt can transmit a resized preview, adjustment settings, and tone statistics to your configured provider. Review the [privacy guide](PRIVACY.md) and [model setup](docs/ai-models.md) before enabling it.

## Development

Nokt uses Rust, Slint, and wgpu. Preview and export share WGSL shaders and a 16-bit floating-point, scene-linear pipeline. The interactive canvas and histogram stay on the GPU. See the [architecture](ARCHITECTURE.md), [design decisions](docs/adr/), and [contribution guide](CONTRIBUTING.md).

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

[Roadmap](docs/ROADMAP.md) · [Changelog](CHANGELOG.md) · [Packaging](tools/packaging/) · [Security](SECURITY.md) · [FAQ](docs/FAQ.md)

## Licensing and attribution

Nokt source code is available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Binary distributions include third-party components with separate terms, including [Slint](licenses/Slint-Royalty-free-2.0.md) and [rawler](licenses/LGPL-2.1.txt). See the [third-party notices](THIRD_PARTY_NOTICES.md) for library, data, artwork, and relinking details. Model weights are separate from the source license.

<p>
  <a href="https://slint.dev">
    <img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" width="180" />
  </a>
</p>
