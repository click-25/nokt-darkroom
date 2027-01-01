# ADR 0028 — 可配置导出工作流、EXIF/ICC 保留与三级流水线批量导出

## 背景

Nokt 早期导出仅支持 5 档写死预设（JPEG 质量固定 95、无尺寸缩放与输出锐化、无命名模板与预设保存），且除 TIFF 写入 ICC 外，JPEG/PNG 缺失 ICC 配置文件，所有格式导出均丢失源图 EXIF 拍摄元数据，批量导出也完全串行执行。

## 架构决策

### 1. 零新增第三方依赖的 6 层分工
- **L0 (`nokt-types::export`, `nokt-types::OutputDepth`)**：
  - 新增 `OutputDepth::DisplayP3_8`，使 8-bit JPEG / PNG / WebP 与 16-bit TIFF / PNG 共用同一套 `display_transform.wgsl` 广色域显示转换。
  - 定义 `ExportFormat`（JPEG / PNG / TIFF / WebP 无损）、`ExportColorSpace`（sRGB / Display P3 / Linear sRGB）、`ExportBitDepth`（8/16-bit）、`ExportResizeMode`（原尺寸 / 长边 / 短边 / 百分比）、`ExportSharpening`、`ExportMetadataPolicy`（默认去 GPS 保留 EXIF / 全部保留 / 剥离全部）、`ExportConflictPolicy`（自动编号 / 跳过 / 覆盖）、`ExportOptions`、`ExportPreset` 与 `ExportSettingsFile`（Schema v1）。
- **L2 (`nokt-raw::export_exif`)**：
  - 基于工作区已有 `kamadak-exif` 只读读取源图 EXIF 原始 ASCII 字节与无损有理数分数（避免 `display_value()` 格式化失真）。
  - 实现纯安全 Rust（`#![forbid(unsafe_code)]`）小端 TIFF EXIF 序列化器，强制写入 `Orientation = 1`（像素已在几何阶段扶正）、`Software = "Nokt"` 与对应 `ColorSpace`（sRGB = `1`，Display P3 / Linear = `0xFFFF`），按策略剥离或保留 GPS IFD。
- **L3 (`nokt-gpu`)**：
  - 扩展 `OutputDepth` 判断辅助方法，将 `DisplayP3_8` 路由至 `display_pipeline`（`Rgba8Unorm` + `output_mode.y = 1.0`），预览与导出继续保持单一 WGSL 真相。
- **L4 (`nokt-state::workflow`)**：
  - `export_encoder.rs`：裁剪后使用 `Lanczos3` 滤波缩放，按需执行亮度保色 3×3 输出锐化，经 `image 0.25` 与 `tiff 0.11`（含 `extra_directory()` 写入 `ExifDirectory` 与可选 `GpsDirectory`）为 JPEG / PNG（8 & 16-bit）/ TIFF 16-bit / WebP 无损统一写入 ICC 与 EXIF。
  - 原图只读保护：即使选择 `Overwrite` 冲突策略，若目标路径与源照片一致也强制返回 `WorkflowError::SourceProtected`。
  - `export_settings.rs`：支持 `{name} {index} {date} {format} {space}` 模板展开与非法文件名清洗、4 个内置导出预设及 `export.json` 原子持久化（临时文件 → `sync_all()` → 重命名）。
  - `export_queue.rs`：批量多图导出使用两个有界 `sync_channel(1)` 构建 **预解码（CPU/IO）→ GPU 渲染 → 缩放锐化编码写盘（CPU/IO）** 三级流水线，并将目标路径预留集（`reserved`）锁定在协调线程，避免并发重名竞态同时将峰值额外内存控制在 1 帧解码 + 1 帧渲染缓冲内。
- **L5 (`nokt-app`)**：
  - 新增 `export-models.slint`、`export-form.slint` 与 `shell/export_config.rs`，在导出弹窗内提供预设切换/保存/删除、全参数配置、命名实时预览与导出摘要，配置读写全部异步离主线程执行。

## 验证
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`（覆盖 JPEG/PNG 8&16-bit/TIFF 16-bit/WebP 全格式 EXIF+ICC 回读校验、GPS 剥离与保留、质量档位、缩放锐化、模板清洗、原图覆盖防护与三级流水线重名去重）。
