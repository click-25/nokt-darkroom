# 0034 离线主体、背景和天空选区

## 决策

暗房的「蒙版」面板提供主体、天空、背景三个按钮。只有当前照片的线性解码已就绪、没有编辑手势且还有蒙版名额时才能发起。推理期间可取消。缺模型、运行库不可用、未识别出可靠选区时，面板提示原因，不创建空图层。整个过程无需联网、账户或 API 密钥。

- L2 的 `nokt-ai::onnx` 统一管理与 [Nokt Grade 共用的运行时](0025-local-nokt-grade-v08.md)。延用 `ort 2.0.0-rc.15` 的 `load-dynamic` 和 `api-24`，不增加 Cargo 依赖。Windows 尝试 DirectML，macOS 尝试 CoreML，会话创建失败时回落 CPU。每种权重在第一次需要时加载。主体和背景共用同一会话。
- L4 的 `nokt-state::ai` 为选区和调色各保留一个独立的惰性工作线程。各队列最多一个执行中任务和一个最新待处理任务。切图、切目录、源图更新、修改参数、手动取消和关闭窗口都会使旧结果失效。运行中的 ORT 调用通过 `RunOptions::terminate` 请求终止。回传时还会检查任务编号、照片 ID、工作区代次、源图与编辑版本。L5 只使用 L4 命令和事件。
- 工作线程借用已解码的线性图像，使用相机标定与中性参数，生成最长边 640 像素的 CPU 参考图。输入保留完整原图构图，避免重复应用几何变换与裁剪。无需从 GPU 回读。
- 模型读取 RGB、NCHW、float32 的 320×320 输入，第一路输出为同尺寸单通道。按模型约定分别归一化。保留软边，背景覆盖率取主体的补集。空白、低置信度和异常输出不会进入历史。
- 成功后单步添加并选中原图 UV 坐标系中的 `SemanticMask`，打开红罩。蒙版的局部调节、反相、组合、撤销和持久化复用现有路径。Sidecar v13 保存 8 位覆盖率。重开、同步与导出均使用已存结果，无需重新推理。跨照片同步会按相对位置复制，若目标主体位置不同，需在目标照片上重新选区。

## 本机部署

1. 按需安装下表中的权重，保留文件名。先查 `NOKT_SEMANTIC_MODEL_DIR` 指向的目录，再查可执行文件旁的 `models/semantic`，最后查 Windows 的 `%APPDATA%\Nokt\models\semantic` 或 macOS 的 `~/Library/Application Support/Nokt/models/semantic`。两个文件可以独立安装。
2. 使用与进程架构匹配、支持 API 24 的 [ONNX Runtime](https://github.com/microsoft/onnxruntime/releases)。在权重旁放置 `onnxruntime.dll` 或 `libonnxruntime.dylib` 及配套依赖，也可将 `ORT_DYLIB_PATH` 指向动态库文件。如果前两处都没有，自动复用已安装的 Nokt Grade 完整包中的运行库。进程内共享首次成功初始化的运行时，替换已加载的文件后应重启应用。
3. 从可信来源取得模型，核对下表 SHA-256。应用不自动下载或分发模型，也不会从打开的照片目录加载动态库。

| 文件与来源 | 用途 | SHA-256 |
| --- | --- | --- |
| [u2netp.onnx](https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx) | 主体显著性及其背景补集 | `309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8` |
| [skyseg.onnx](https://huggingface.co/JianyuanWang/skyseg/blob/main/skyseg.onnx) | 天空 | `ab9c34c64c3d821220a2886a4a06da4642ffa14d5b30e8d5339056a089aa1d39` |

预处理和输出接口分别参照 [rembg U²-Netp](https://github.com/danielgatis/rembg/blob/main/rembg/sessions/u2netp.py) 与 [SkySeg 的 ONNX 示例](https://github.com/xiongzhu666/Sky-Segmentation-and-Post-processing/blob/main/onnx_interence.py)。上游的 [U²-Net 项目](https://github.com/xuebinqin/U-2-Net/blob/master/LICENSE) 采用 Apache-2.0，[rembg](https://github.com/danielgatis/rembg/blob/main/LICENSE.txt)、[SkySeg](https://github.com/xiongzhu666/Sky-Segmentation-and-Post-processing/blob/main/LICENSE) 与 [ONNX Runtime](https://github.com/microsoft/onnxruntime/blob/main/LICENSE) 采用 MIT。此决策只集成接口。若将来随产品分发，需另核对具体权重及运行时配套依赖的许可，保留版权、许可证及适用的 NOTICE 和修改说明。

## 验证与边界

常规测试覆盖模型独立发现、归一化、软边、异常输出、取消、过时事件和单步撤销。手动集成测试需一张同时包含主体与天空且无既有编辑的照片，可用 [上游测试图](https://github.com/xiongzhu666/Sky-Segmentation-and-Post-processing/blob/main/eval/233129.jpg)。测试不开启自动写盘。

```powershell
$env:NOKT_TEST_SEGMENTATION_PHOTO = "<path-to-photo>\233129.jpg"
cargo test -p nokt-state --lib ai::semantic::tests::real_models_select_subject_background_and_sky -- --ignored --nocapture
```

主体按显著性识别，多个显著对象可能一同入选。320×320 软蒙版在树枝、发丝或低对比度边缘可能需要用画笔修正。候选模型包下载、应用内路径管理与自动完整性校验仍属于路线图 P3。
