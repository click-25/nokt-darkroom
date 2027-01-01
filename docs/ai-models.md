# Nokt AI 模型管理、离线运行库与隐私边界说明

Nokt 坚持**核心暗房 100% 离线可用、AI 能力完全可选、默认发行包零捆绑**的设计原则。本文档集中说明各 AI 功能的联网范围、外发给第三方的数据边界、离线 ONNX 模型与运行库的安装校验方式、故障恢复机制，以及模型来源、授权与训练数据说明。

---

## 1. 哪些功能离线，哪些功能需要联网

| 功能模块 | 是否需要联网 | 推理位置 | 备注 |
| :--- | :--- | :--- | :--- |
| **传统暗房、图库、色彩管理与批量导出** | **否（100% 离线）** | 本机 CPU / GPU | 无需任何 AI 模型或网络 |
| 本机研究调色（仅限已配置的 Nokt Grade） | 否 | 本机 ONNX Runtime | 项目不提供权重，缺少可用模型时隐藏此入口 |
| **语义选区蒙版**（主体 / 天空 / 背景） | **否（100% 离线）** | 本机进程内 ONNX Runtime | 可选安装；保存蒙版后重开与导出不再依赖模型 |
| **AI 对话助手（连接本机 Ollama / LM Studio 等）** | **否（仅本机回环）** | `127.0.0.1` / `localhost` / `[::1]` | 仅走本机环回地址，不访问公网 |
| **AI 对话助手（连接云端第三方 LLM 端点）** | **是（按需联网）** | 用户自行配置的远程 HTTPS 端点 | 仅在用户主动发送对话、诊断、测试连接或刷新模型列表时发起请求 |

---

## 2. 哪些照片信息会发送给第三方（严格隐私边界）

只有在「AI 对话」中**主动配置并向云端远程端点发送请求**时，Nokt 才会通过 HTTPS 向第三方发送数据；本机离线模型与本机回环 LLM 不向任何外部服务器传输数据。

### 会发送的数据（仅限当前对话请求）

1. **缩放后的 sRGB JPEG 预览图（仅视觉模式）**：由当前最终裁剪构图后的画面缩放生成，长边默认为 **768 px**（可在「设置 → AI 引擎 → 全局隐私与默认值」中调整为 `512` / `768` / `1024` px）。切换为「仅遥测」模式时**不发送任何图像像素**。
2. **亮度与色彩统计摘要（Telemetry）及当前开放调色参数**：包含分位亮度、高光/阴影溢出估计、8 色相占比，以及当前非破坏性调色开放字段（曝光、白平衡数值、曲线、HSL、三向色轮、开放蒙版描述等）。
3. **用户输入指令与受限纯文本历史**：历史轮次仅保留纯文本摘要，**不会重复发送之前轮次的图片**。
4. **4 项曝光 EXIF（可选，默认关闭）**：仅包含 `ISO`、快门速度、光圈值、焦距 4 项数值；默认**不发送**，需用户在「设置 → AI 引擎」中主动开启。

### 永不发送给第三方的数据

- **原始 RAW 文件**（`.nef` / `.dng` / `.arw` / `.cr3` 等）与**全分辨率原图**；
- **GPS 坐标、拍摄地点、摄影师/作者名、机身序列号、相机厂商私有 MakerNotes**；
- **本机目录路径、照片文件名、其它照片内容或历史侧车快照**；
- **受保护参数与裁剪外画面**：裁剪框外的隐藏像素、用户既有蒙版、`.cube` LUT 原文件、相机标定与 As-Shot 锚点。

### 传输与凭据安全（ADR 0018 / 0019）

- **首次发送确认**：向云端远程端点发送照片前需确认，且确认上下文严格绑定当前照片、端点地址、模型、隐私开关与预览尺寸；隐私开关变更会自动取消待确认请求。
- **HTTPS 与同源约束**：非回环端点强制 HTTPS 并使用系统根证书校验；需鉴权的模型列表 URL 必须与端点同源。
- **系统凭据库**：API 密钥默认保存在系统凭据库（Windows Credential Manager / macOS Keychain），配置文件中不写明文密钥，复制配置时自动剥离密钥。

---

## 3. 应用内 AI 模型管理与安装（`设置 → 模型`）

普通修图和导出无需模型。语义选区需要单独安装对应的模型和运行库。Nokt Grade 是独立的本机研究功能，项目不提供权重或下载链接。

在 **「设置 → 模型」** 页面中支持：

1. **选择模型目录**。指定空目录后，安装就写到该目录。环境变量优先，如需改用设置页目录，请先清除相应环境变量并重启。
2. **安装模型文件**。多选文件先暂存并校验，全部通过再替换。替换失败会尝试恢复旧文件。如恢复失败，错误信息会列出保留原文件的目录。安装期间请勿手动修改文件或从另一进程安装。
3. **指定 ONNX Runtime 动态库**：点击「选择运行库文件…」直接选中本机 `onnxruntime.dll` / `libonnxruntime.dylib`。
4. **一键 SHA-256 完整性校验**：后台线程以纯安全 Rust 流式计算 SHA-256，不阻塞界面。
5. **一键引擎重载与 CPU 安全恢复**：加载或加速推理异常时可直接恢复，无需手动删缓存。

### 路径探测优先级

- **模型目录**（从高到低）：
  1. 环境变量：`NOKT_GRADE_MODEL_DIR` / `NOKT_SEMANTIC_MODEL_DIR`
  2. 应用内配置（`models.json` 中通过「设置 → 模型」指定的目录）
  3. 可执行文件同目录 `models/nokt-grade-v08` 或 `models/semantic`（macOS `.app` 同时检查 `Contents/Resources/models/...`）
  4. 用户数据目录：
     - Windows：`%APPDATA%\Nokt\models\nokt-grade-v08` 与 `%APPDATA%\Nokt\models\semantic`
     - macOS：`~/Library/Application Support/Nokt/models/nokt-grade-v08` 与 `~/Library/Application Support/Nokt/models/semantic`
- **ONNX Runtime 动态库**（从高到低）：
  1. 环境变量：`ORT_DYLIB_PATH`
  2. 应用内配置（`models.json` 中选择的运行库文件路径）
  3. 当前模型目录内同级动态库
  4. 可执行文件同目录或 `<exe>/models/`
  5. 用户数据目录 `<config_dir>/models/`
- **安全约束**：Nokt **绝不会**从用户打开的照片目录加载任何动态库。

---

## 4. ONNX Runtime 安装引导

所有离线 ONNX 功能共用 `ort` (`load-dynamic`) 动态加载的 **ONNX Runtime（需 API 24+，例如 1.24.x 及兼容版本）**，许可为 **MIT**。

1. 前往官方发布页：[Microsoft ONNX Runtime Releases](https://github.com/microsoft/onnxruntime/releases)。
2. 下载与系统及 CPU 架构匹配的预编译包：
   - **Windows x64**：推荐 DirectML 发行包（含 `onnxruntime.dll` 及配套 `DirectML.dll`，支持 GPU 加速）或标准 CPU `onnxruntime-win-x64-*.zip`。
   - **macOS Apple Silicon (`arm64`) / Intel (`x86_64`)**：下载对应架构的 `onnxruntime-osx-arm64-*.tgz` 或 `onnxruntime-osx-x86_64-*.tgz`，提取 `libonnxruntime.dylib`（macOS 自动尝试 CoreML 加速并支持无缝回落 CPU）。
3. 将动态库与配套依赖解压至稳定目录，然后打开 **「设置 → 模型 → 选择运行库文件…」** 指向该文件，或直接放入模型目录 / 设置 `ORT_DYLIB_PATH` 环境变量。
4. **运行库热切换提示**：受操作系统动态库加载机制限制，若当前进程已初始化过旧版 ONNX Runtime，更换新路径后界面会提示**重启 Nokt** 以加载新动态库。

---

## 5. 完整性校验（SHA-256）

- **内置固定校验（语义选区）**：
  - `u2netp.onnx`：`309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8`
  - `skyseg.onnx`：`ab9c34c64c3d821220a2886a4a06da4642ffa14d5b30e8d5339056a089aa1d39`
  在「安装模型文件…」落盘前与「完整性校验」中均强制比对，发现篡改或下载截断立即报错拦截。
- **已配置的研究模型**。支持导出时生成的 `manifest.json`、`SHA256SUMS.txt` 及 `<filename>.sha256`。
  - 后台扫描与创建推理会话时均核对已知摘要。摘要冲突或不匹配会阻止加载。安装时会保留来自源目录的对应摘要。
  - 缺少摘要时只能检查文件是否存在、非空，并在手动校验时计算哈希供人工核对。本地清单无法证明文件来源。研究权重目录可通过 `NOKT_GRADE_MODEL_DIR` 指定。

---

## 6. 模型加载与推理失败后的恢复机制

1. **会话创建自动降级**：Windows 默认优先 DirectML、macOS 默认优先 CoreML；若驱动或设备不支持硬件加速，自动回落至 CPU 创建会话，无需用户干预。
2. **推理期错误自动恢复**：若硬件加速会话在推理执行过程中发生非用户取消的异常，工作线程会自动销毁故障会话、递增模型代次并切换为 **CPU 安全回落模式**，下一次重试自动在纯 CPU 下执行。
3. **手动恢复控制**：在「设置 → 模型」底部随时可点击：
   - **「重载引擎（Reload Engine）」**：清空已缓存的所有本地 ONNX 会话、重新按最新路径探测并恢复默认硬件加速尝试。
   - **「CPU 安全恢复（CPU Recovery）」**：清空故障会话并强制启用纯 CPU 推理，规避不稳定显卡驱动导致的反复失败。
   - **「完整性校验（Verify SHA-256）」**：排查权重文件是否下载损坏或被篡改，并可通过「安装模型文件…」重新安装修复。

---

## 7. 模型来源、授权与训练数据说明

Nokt 源码仓库（`MIT OR Apache-2.0`）仅包含纯 Rust 推理封装、参数解码与管理 UI，**不包含也不随默认发行包分发任何模型权重或 ONNX Runtime 二进制**。

| 模型 / 运行库 | 文件名 | 来源 | 独立授权 | 训练数据与合规说明 |
| :--- | :--- | :--- | :--- | :--- |
| **Nokt Grade** | 本机研究包 | [ADR 0050](adr/0050-private-grade-and-model-integrity.md) | 未授予公开权重许可 | 训练数据与上游授权范围仍待逐项确认。项目不提供权重下载，源码与发行包均不含权重。 |
| **U²-Netp**（主体 / 背景选区） | `u2netp.onnx` | [rembg v0.0.0 release](https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx)（上游 [xuebinqin/U-2-Net](https://github.com/xuebinqin/U-2-Net)） | **Apache-2.0**（U²-Net） / **MIT**（rembg） | 上游基于公开学术显著性检测数据集 **DUTS-TR** 训练；Nokt 仅实现推理预处理与后处理接口并校验固定 SHA-256（见 [ADR 0034](adr/0034-offline-semantic-selections.md)）。 |
| **SkySeg**（天空选区） | `skyseg.onnx` | [JianyuanWang/skyseg](https://huggingface.co/JianyuanWang/skyseg/blob/main/skyseg.onnx)（接口参照 [Sky-Segmentation-and-Post-processing](https://github.com/xiongzhu666/Sky-Segmentation-and-Post-processing)） | **MIT** | 上游基于公开天空分割数据集训练；Nokt 仅实现推理接口并校验固定 SHA-256（见 [ADR 0034](adr/0034-offline-semantic-selections.md)）。 |
| **ONNX Runtime** | `onnxruntime.dll` / `libonnxruntime.dylib` | [microsoft/onnxruntime](https://github.com/microsoft/onnxruntime/releases) | **MIT** | 微软开源推理引擎；用户按需下载安装，Nokt 通过 `ort` (`load-dynamic`, API 24+) 动态加载。 |
