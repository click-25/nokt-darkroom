<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/nokt-banner-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/nokt-banner-light.svg" />
  <img alt="Nokt — 面向 Windows 与 macOS 的极简 16-bit 场景线性原生 RAW 暗房软件" src="docs/assets/nokt-banner-dark.svg" width="100%" />
</picture>

<br />

[English](README.md) &nbsp;·&nbsp; **简体中文**

<br />

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-1f7a4f.svg?style=flat-square)](LICENSE-MIT)
[![Rust 1.95+](https://img.shields.io/badge/Rust-1.95%2B%20(Edition%202024)-c23b25.svg?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Platforms: Windows & macOS](https://img.shields.io/badge/Platforms-Windows%20DX12%2FVulkan%20%7C%20macOS%20Metal-2b2b29.svg?style=flat-square)](#快速开始)
[![Architecture: 6-Layer Pure Rust](https://img.shields.io/badge/Pipeline-16--bit%20Scene--Linear%20Rgba16Float-44322c.svg?style=flat-square)](ARCHITECTURE.md)
[![Privacy: Offline-First & Zero Telemetry](https://img.shields.io/badge/Privacy-100%25%20离线优先%20%C2%B7%20零遥测-182b20.svg?style=flat-square)](PRIVACY.md)

<p>
  <a href="docs/QUICKSTART.md#中文快速上手">快速上手</a> &nbsp;·&nbsp;
  <a href="docs/COMPATIBILITY.md">相机与格式兼容</a> &nbsp;·&nbsp;
  <a href="docs/SHORTCUTS.md">快捷键</a> &nbsp;·&nbsp;
  <a href="docs/ai-models.md">AI 与隐私边界</a> &nbsp;·&nbsp;
  <a href="ARCHITECTURE.md">系统架构</a> &nbsp;·&nbsp;
  <a href="docs/FAQ.md#中文常见问题">常见问题</a>
</p>

</div>

**当前为早期开发版。** 请先阅读[已知问题](docs/KNOWN_ISSUES.md#已知问题与验证范围)，首次试用建议使用照片副本。

**Nokt 是一款面向 Windows 和 macOS 的原生 RAW 照片编辑器。** 直接打开文件夹或相机存储卡，选片、调色，再导出一份新文件。原片始终只读，编辑记录保存在本机。基础暗房无需账号、网络或模型。

![Nokt 暗房主界面与 Sony α7 IV 的 RAW 实拍样片](docs/assets/nokt-darkroom.png)

[观看 57 秒实机演示（MP4）](docs/assets/nokt-demo.mp4) · [已知问题](docs/KNOWN_ISSUES.md#已知问题与验证范围) · [样片来源](docs/GITHUB_METADATA.md#sample-credits)

| 图库选片 | 色彩分级 |
| --- | --- |
| [![图库与星级标记](docs/assets/nokt-library.png)](docs/assets/nokt-library.png) | [![HSL 混色与调色色轮](docs/assets/nokt-color.png)](docs/assets/nokt-color.png) |
| **径向蒙版** | **浅色主题** |
| [![局部蒙版与羽化范围](docs/assets/nokt-mask.png)](docs/assets/nokt-mask.png) | [![浅色主题下的同一张照片](docs/assets/nokt-light.png)](docs/assets/nokt-light.png) |

## RAW 调色前后

![同一张 Sony α7 IV 的 ARW 样片在 Nokt 中分屏对比](docs/assets/nokt-compare.png)

按 **Y** 开启分屏。左侧是[初始显影](docs/assets/nokt-original.png)，右侧是[调整后](docs/assets/nokt-darkroom.png)。这张照片在 16 位线性预览就绪后调整了白平衡、曝光、对比度、高光、阴影与自然饱和度，并用径向蒙版局部提亮。

## 核心特性一览

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>色彩与影调</h3>
      <ul>
        <li>白平衡（保留 RAW As-Shot 锚点与吸管 <code>W</code>）</li>
        <li>场景线性曝光（±4 EV）、对比度、高光/阴影、白/黑色阶</li>
        <li>主曲线与独立 R/G/B 通道曲线</li>
        <li>三向色彩分级色轮、8 通道 HSL 混色器、<code>.cube</code> 3D LUT</li>
        <li>清晰度、纹理、去雾、降噪、胶片颗粒、紫/绿边抑制与暗角</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <h3>局部蒙版与修复</h3>
      <ul>
        <li>最多 <strong>32 层非破坏性蒙版</strong>，支持添加 / 减去 / 相交组合</li>
        <li>线性渐变、径向渐变、亮度范围、画笔与橡皮擦（每层最多 4096 段）</li>
        <li>可选离线<strong>主体 / 天空 / 背景</strong>语义选区（<code>U²-Netp</code> / <code>SkySeg</code>）</li>
        <li>最多 <strong>64 点线性污点修复 / 仿制</strong>，在线性管线前置处理</li>
        <li>显存零拷贝蒙版红罩（<code>O</code>）与裁剪 / 几何校正</li>
      </ul>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>全链路色彩管理与导出</h3>
      <ul>
        <li>常规图内嵌 ICC 经 <code>moxcms</code> 自动转入线性工作空间</li>
        <li>显示器支持跟随系统（Windows WCS / macOS ColorSync）、sRGB 或自选 ICC，严格隔离在显示出口</li>
        <li>RGB / CMYK 软打样与超色域提示（仅影响预览）</li>
        <li>内置 37 份 <strong>Lensfun</strong> 数据库（<strong>579 款机身、1,170 支镜头</strong>），自动匹配畸变、色差与暗角</li>
        <li>可取消三级流水线批量导出：JPEG、PNG（8/16-bit）、TIFF 16-bit、WebP 及 HEIC/AVIF/JXL，默认嵌入 ICC 并去除 GPS</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <h3>选片效率与可选 AI</h3>
      <ul>
        <li>内嵌预览秒切 + 可取消后台 16-bit RAW 全分辨率解码</li>
        <li>RAW+JPEG 同名折叠、多条件筛选排序、双图联动对比、二次确认安全回收站</li>
        <li>8 组选择性批量同步、预设库（含 0–100% 强度）、命名快照与 <strong>34 项可自定义快捷键</strong></li>
        <li>相机存储卡离线代理编辑与重新插卡校验重连</li>
        <li>按需安装本机主体、天空与背景选区模型，或连接 AI 对话助手，预览调色建议后再应用</li>
      </ul>
    </td>
  </tr>
</table>

---

## 支持格式

| 类别 | 扩展名 | 解码器与说明 |
| :--- | :--- | :--- |
| **常规图像** | `.jpg`, `.jpeg`, `.png`, `.tif`, `.tiff`, `.webp` | 内置纯 Rust 解码，内嵌 ICC 经 `moxcms` 自动转入线性工作空间 |
| **相机 RAW** | `.nef`, `.nrw`, `.dng`, `.arw`, `.sr2`, `.srf`, `.cr2`, `.crw`, `.cr3`, `.raf`, `.orf`, `.rw2`, `.pef`, `.srw`, `.iiq`, `.3fr`, `.mrw`, `.mos`, `.x3f` | 优先内置纯 Rust **`rawler` 0.8.0**（保留 >1.0 高光余量与原始白平衡锚点），遇到不支持的压缩（如 Nikon HE / HE*）时自动回落本机 **`dcraw_emu`（LibRaw）** |
| **现代格式** | `.heic`, `.heif`, `.avif`, `.jxl` | 通过受控隔离的本机外部工具进程（`magick` / `heif-enc`）单帧解码与 SDR 导出 |

各相机品牌兼容说明与 Lensfun 覆盖清单见 [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)。

---

## 快速开始

### 环境要求
- **Windows 10 / 11 (x64)**：DirectX 12 或 Vulkan
- **macOS 12+ (`arm64` / `x86_64`)**：Metal
- **源码构建**：Rust `1.95+`（Edition 2024）

### 构建与运行

```powershell
# 开发模式运行（Cargo.toml 已为 RAW/图像解码依赖开启 opt-level = 3）
cargo run -p nokt-app

# 直接打开指定文件夹或单张照片
cargo run -p nokt-app -- "path/to/photos"

# 发布版构建
cargo build --release -p nokt-app
```

### 质量门禁（与 CI 一致）

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

完整安装、首 5 分钟上手教程与打包命令见 [docs/QUICKSTART.md](docs/QUICKSTART.md#中文快速上手)。

---

## 可选组件与隐私边界

默认发行包经打包脚本自动化断言校验，**绝不包含任何 AI 模型权重、ONNX Runtime 或外部 GPL 编解码器**：

- **离线 ONNX 模型与运行库**：在应用内打开 **「设置 → 模型」**（`Ctrl+,` / `⌘,`）即可选择目录、多选 `.onnx` 文件校验并安装、配置 `onnxruntime.dll` / `libonnxruntime.dylib`、执行纯 Rust 后台 SHA-256 完整性校验，或在加速失败时一键「重载引擎 / CPU 安全恢复」。`U²-Netp / SkySeg` 均为 **100% 本地离线（零联网）**。
- **可选云端 AI 对话助手**：仅当用户在「AI 对话」中主动向远程 HTTPS 端点发送指令时才联网，且仅外发缩放后 JPEG 预览（默认 `768px`，遥测模式不发图）、亮度/色彩统计、开放参数与文字指令；4 项曝光 EXIF 默认关闭，**原片 RAW、全分辨率图、GPS、机身序列号与本地路径永不外发**。
- **外部编解码工具**（`dcraw_emu`、`magick`、`heif-enc`）：Windows 运行 `.\tools\setup-codecs.ps1`，macOS 通过 Homebrew 安装 `imagemagick libheif libraw`。

详细数据与安全边界见 [PRIVACY.md](PRIVACY.md) 与 [docs/ai-models.md](docs/ai-models.md)。

---

## 架构与文档导航

Nokt 严格执行编译期 **6 层单向依赖**（`L0 nokt-types` → `L1 nokt-color` → `L2 nokt-raw / nokt-ai` → `L3 nokt-gpu` → `L4 nokt-state` → `L5 nokt-app`）、全仓手写代码 `#![forbid(unsafe_code)]` 与自动化代码体积守卫。

| 文档 | 说明 |
| :--- | :--- |
| [docs/QUICKSTART.md](docs/QUICKSTART.md#中文快速上手) | 安装部署、源码构建与 5 分钟暗房入门 |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | 相机 RAW 品牌支持、LibRaw 后备、Lensfun 数据库与导出格式 |
| [docs/SHORTCUTS.md](docs/SHORTCUTS.md) | 全部 34 项可自定义 Windows / macOS 快捷键一览 |
| [docs/ai-models.md](docs/ai-models.md) | 离线模型管理、ONNX Runtime 引导、SHA-256 校验、恢复与隐私边界 |
| [docs/FAQ.md](docs/FAQ.md#中文常见问题) | 原片保护、RAW 压缩、无模型离线使用等常见问题 |
| [PRIVACY.md](PRIVACY.md) | 离线优先隐私承诺与第三方外发数据明细 |
| [ARCHITECTURE.md](ARCHITECTURE.md) | 六层单向架构、零拷贝显存管线与 Sidecar v14 说明 |
| [AGENTS.md](AGENTS.md) · [CONTRIBUTING.md](CONTRIBUTING.md) | 工程宪法、代码体积守卫与贡献指南 |
| [docs/ROADMAP.md](docs/ROADMAP.md) · [CHANGELOG.md](CHANGELOG.md) | 功能路线图、验证范围与版本更新日志 |
| [docs/adr/](docs/adr/) | 架构决策记录 |
| [SECURITY.md](SECURITY.md) | 安全不变量与私密漏洞报告渠道 |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | 全部 666 项依赖审计、内置资源与分发合规声明 |

---

## 打包与发布

打包脚本位于 `tools/packaging/`，默认输出至 `dist/`，自动附带许可全文、[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 及 `.sha256` 校验文件：

- **Windows x64**（便携版 ZIP + 可选 Inno Setup 安装包）：`.\tools\packaging\package-windows.ps1 [-BuildInstaller]`
- **macOS**（`Nokt.app` + `.dmg`，支持 `--target universal` 与 `--notarize`）：`./tools/packaging/package-macos.sh`
- **CI 自动发布**：推送 `v*` 标签触发 [`.github/workflows/release.yml`](.github/workflows/release.yml) 全量验证、双平台打包并生成 `SHA256SUMS.txt`。

---

## 许可证与署名

- **Nokt 源代码**：采用 **[MIT](LICENSE-MIT)** 或 **[Apache-2.0](LICENSE-APACHE)** 双许可。
- **官方二进制发行包**：
  - **Slint**：采用 **Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0**（[licenses/Slint-Royalty-free-2.0.md](licenses/Slint-Royalty-free-2.0.md)），应用内「设置 → 通用 → 关于与开源许可」已集成 `AboutSlint` 组件，并在下方提供官方署名徽章；下游开源分支亦可另行按 `GPL-3.0-only` 或商业许可使用。
  - **`rawler` (`0.8.0`)**：静态链接，受 **LGPL-2.1**（[licenses/LGPL-2.1.txt](licenses/LGPL-2.1.txt)）约束；官方发行包随包附带许可全文，并在同发布站点提供完整对应源码与 `Cargo.lock` 以满足 LGPL-2.1 §6 重新链接要求。
  - **内置数据与图标**：Lensfun 镜头数据库采用 `CC BY-SA 3.0 Unported`，17 个 Lucide/Feather 图标采用 `ISC / MIT`；应用图标、色轮及基础几何 UI 图标为项目自有资源（`MIT OR Apache-2.0`）。
- **模型权重**不在源码许可范围内。语义选区模型由用户从上游自行获取。Nokt Grade 仅供本机研究，项目不提供权重下载。

打包与二次分发前请完整阅读 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

<p>
  <a href="https://slint.dev">
    <img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" width="180" />
  </a>
</p>
