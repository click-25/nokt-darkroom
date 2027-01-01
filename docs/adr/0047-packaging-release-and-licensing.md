# 0047 打包发布、模型路径清理与许可证对齐

已采用。对应路线图 P3 的产品化与分发基线。

## 背景

P0–P2 已完成暗房核心链路、本地工作空间、格式兼容与全链路色彩管理，但在面向最终用户与开源协作者交付前存在四项阻塞：

1. `crates/nokt-ai/src/grade/mod.rs` 曾残留本机开发目录硬编码路径，且缺失权重时的推荐目录回落到可能只读的可执行文件目录而非用户配置目录。
2. 仓库缺少根 `README.md`、`LICENSE-MIT`、`LICENSE-APACHE` 以及汇总所有内置资产、Rust 依赖和可选外部编解码器的第三方合规声明。
3. 缺少可复现的 Windows（便携版 ZIP / Inno Setup 安装包）与 macOS（`.app` / `.dmg`）打包脚本及自动发布工作流。
4. 可选外部编解码清单（`tools/windows-codecs.json`）拉取了 `x265`、`x264`、`jbigkit`（GPL-2.0-or-later）与 `LibRaw`/`libheif`/`libde265`（LGPL）组件，若默认打入核心发布包会在未准备源码/书面要约时引发合规风险。

## 决策

### 1. 移除开发期硬编码路径并收紧平台模型探测
- 删除 `nokt-ai::grade` 中的本机开发目录回退，仅保留标准探测顺序：`NOKT_GRADE_MODEL_DIR` → 可执行文件旁 `models/nokt-grade-v08`（macOS `.app` 同时检查 `Contents/Resources/models/nokt-grade-v08`）→ 平台用户配置目录（Windows `%APPDATA%\Nokt\models\nokt-grade-v08`，macOS `~/Library/Application Support/Nokt/models/nokt-grade-v08`，其他平台 XDG 配置目录）。
- `nokt-ai::onnx::model_dirs` 按编译目标平台收紧 `APPDATA` / `Library/Application Support` / XDG 分支，避免 Windows 下存在 `HOME` 环境变量时拼出无效的 macOS 路径。
- 缺失权重包时，若存在部分安装的目录则提示该目录及精确缺失文件（含 `onnxruntime` 动态库）；否则优先展示用户可写的平台配置目录（或显式设置的环境变量目录）。

### 2. 默认打包策略：核心产物与 GPL 外部编解码器解耦
- **Windows**（`tools/packaging/package-windows.ps1` + `tools/packaging/nokt-windows.iss`）：
  - 从根 `Cargo.toml` 读取单一真相版本号，输出 `Nokt.exe`、文档、许可证及 `licenses/`（Lensfun CC BY-SA 3.0 与 Lucide/Feather 许可）到 `dist/`，生成便携版 `.zip`、可选 Inno Setup 6 安装包（支持 per-user 默认安装、`SupportedTypes`“用 Nokt 打开”注册与可选 RAW 关联）以及 `.sha256` 校验文件。
  - 支持 `-SignCertThumbprint` 调用 `signtool.exe` 进行 Authenticode SHA-256 签名。
- **macOS**（`tools/packaging/package-macos.sh`）：
  - 组装 `Nokt.app`（`CFBundleIdentifier = app.nokt.darkroom`、`Nokt.icns`、`Info.plist` 声明 29 种受支持照片格式的 `Alternate` 编辑关联、`Contents/Resources/licenses/`）与压缩 UDZO `.dmg`，支持 `aarch64-apple-darwin` / `x86_64-apple-darwin` / `universal`（`lipo`），并预留 Hardened Runtime 签名（`codesign`）与 Apple 公证（`xcrun notarytool` + `stapler`）钩子。
- **外部编解码器显式选择（Opt-in）**：两端打包脚本默认**不打包 `codecs/`**。仅当维护者显式传入 `-IncludeCodecs` / `--include-codecs` 时才随包附带外部工具与 `windows-codecs.json` 清单，并输出 GPL/LGPL 合规提示。
- **CI 发布**（`.github/workflows/release.yml`）：推送 `v*` 标签或手动触发时先运行全量 `fmt`/`clippy`/`test` 门禁，再分别构建 Windows 与 macOS 产物并汇总 `SHA256SUMS.txt`；未配置签名密钥时自动降级为未签名 / ad-hoc 产物。

### 3. 许可证、署名与合规自动化对齐
- 在仓库根补齐与 `Cargo.toml` 一致的 `LICENSE-MIT`、`LICENSE-APACHE`、`README.md` 及 `licenses/` 第三方原文目录（`licenses/LGPL-2.1.txt` 与 `licenses/Slint-Royalty-free-2.0.md`）。
- **Slint 授权选型与双重署名**：官方桌面发行包采用 **Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0**；同时在应用内「设置 → 通用 → 关于与开源许可」（`ui/settings-about.slint`）嵌入官方 `AboutSlint` 组件（联动深浅主题）与第三方许可摘要，并在 `README.md` 展示官方 `Made with Slint` 徽章。Nokt 自有代码保持 `MIT OR Apache-2.0`。
- **`rawler` LGPL-2.1 §6 闭环**：两端打包脚本将 `rawler-LGPL-2.1.txt` 与 `Slint-Royalty-free-2.0.md` 随 Lensfun/Lucide 许可一同打入发行包 `licenses/`，应用内同步列出 `rawler` 版权与许可指引，并通过同发布站公开完整对应源码与 `Cargo.lock` 满足重新链接义务。
- **默认发行包纯净性断言**：`package-windows.ps1` 与 `package-macos.sh` 在归档前自动校验所有必带许可文件存在，且默认发行包中不包含 `models/`、`*.onnx`/`*.ort`/`onnxruntime*` 及外部 `codecs/` 二进制。
- 第三方声明记录依赖与素材来源。Nokt Grade 仅供本机研究，源码许可不授予权重使用或再分发权利。

## 验证与未覆盖项

- 自动化检查：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（含 `nokt-ai::grade::tests` 新增的目录发现与无硬编码路径守卫测试）。
- Windows 侧验证：`package-windows.ps1` 语法解析与本地便携包试打包校验（产物目录结构、许可证清单与 `.sha256`）。
- 尚未在本机覆盖：Inno Setup `ISCC.exe` 实际安装器编译、Authenticode 实签、以及 macOS 实机 `hdiutil` / `codesign` / `notarytool` 运行（留待 CI 与 macOS 实机验收）。
