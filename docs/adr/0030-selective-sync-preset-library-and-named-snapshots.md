# ADR-0030：选择性分组同步、预设库与强度滑杆、Sidecar v12 命名快照

- **状态**：已采纳（Accepted）
- **日期**：2026-12-26
- **关联**：[ADR-0011](0011-library-and-channel-tools.md), [ADR-0027](0027-customizable-shortcuts-and-hover-tooltips.md), [ADR-0029](0029-brush-stroke-radii-and-mask-viewport-tools.md)

---

## 1. 背景（Context）

Nokt 早期具备基础的跨图同步、单文件预设导入/另存与无名编辑快照，但在日常批量修图与风格复用中存在明显短板：

1. **跨图复制/粘贴/批量同步粒度不可选**：`global_grade` 写死了“同步光影/曲线/色彩/细节、跳过白平衡/镜头/裁剪/蒙版”，无法按需只同步白平衡或把镜头校正、裁剪框、局部蒙版同步到同组连拍照片。
2. **预设缺少内置库、用户目录管理与强度调节**：旧面板每次应用预设都需手动打开系统文件框，没有内置摄影预设、用户目录列表浏览、重命名/删除以及非破坏性预设强度滑杆。
3. **编辑快照无自定义命名**：`PhotoLibrary.snapshots` 为裸 `Vec<EditParams>`，界面只能按序号展示“恢复快照 1/2/3”，版本增多后难以辨识各快照意图。

---

## 2. 核心决策（Decisions）

### D1：8 组选择性同步与 `apply_sync_groups`（L0 `nokt-types::sync`）
- 在 `nokt-types` 定义 `SyncGroups`（8 个独立分组：`white_balance`、`tone`、`curves`、`color`、`detail`、`optics`、`crop`、`masks`）及纯函数 `apply_sync_groups(source, target, groups)`：
  - `white_balance` 同步色温与色调，始终保留目标图自身的 `reference_temperature` 与 `pending_reference`。
  - `optics` 与 `crop` 精细拆分 `Geometry` 字段：色差/暗角补偿/径向畸变/Lensfun 参数归属 `optics`，裁剪边距/旋转/翻转/拉直/透视归属 `crop`。
  - `masks` 深拷贝蒙版图层并规范重编号 `1..=N`，应用后由 L4 同步 `next_mask_id` 与选中索引。
  - 始终保护目标图的 `calibration`、`profile`、`camera_match` 等 RAW 底层标定字段。
  - `SyncGroups::default_grade()` 精确等价于原有 `global_grade`，确保既有 `Ctrl+C` / `Ctrl+V` 与批量同步测试零回归。
- 在 L5 提供统一模态弹窗 `SyncOverlay`（`ui/sync-dialog.slint`），服务图库多选「批量同步」与暗房「选择性复制… / 选择性粘贴…」，提供「默认调色 / 仅已调整 / 全选 / 清空」快捷按钮并拦截全部弹窗按键不穿透至画布。

### D2：内置 + 用户目录预设库与确定性预设强度混合（L1 + L4 + L5）
- 在 `nokt-color::blend` 新增 `blend_preset_params(base, target, strength)`（不改动 AI 专用 `blend_edit_params`）：在 `0.0..=1.0` 之间确定性插值光影、五区/自由曲线、RGB 三通道曲线、HSL、分离色调、细节（清晰度/纹理/去雾/锐化/降噪）及 3D LUT 强度，同时严格保护 `base` 的白平衡、裁剪、几何、光学校正、蒙版与 RAW 标定。
- 在 `nokt-state::presets` 新增：
  - 8 套双语内置摄影预设（`builtin_grading_presets(zh)`）。
  - 目录级原子持久化存储 `PresetStore`（默认 `<config_dir>/presets/*.preset.json`，schema v2 且向后兼容 v1 单文件预设导入），限制单文件 512 KiB 与 512 条上限，校验预设 ID 防路径穿越，所有目录扫描与文件写删仅在后台线程执行。
  - `AppState` 内置 `ActivePresetSession`：连续切换不同预设自动复用最初 `base_params` 避免叠加污染；拖动预设强度滑杆实时走零拷贝 GPU 渲染、松手单步提交历史、双击复位 100%、任何后续手动调整/撤销/切图自动失效会话。

### D3：命名快照 `PhotoSnapshot` 与 Sidecar Schema v12（L0 + L2 + L4 + L5）
- `nokt-types` 新增 `PhotoSnapshot { name: String, params: EditParams }`（名称上限 48 字符，空名按当前语言回退展示“快照 N / Snapshot N”），自定义反序列化同时无损读取 v1–v11 裸 `EditParams` 快照数组与 v12 `{ name, params }` 对象。
- `SIDECAR_SCHEMA_VERSION` 升级至 `12`，`nokt-raw::read_sidecar` 无损迁移 v1–v11 至 v12 并对快照名称与参数做清洗裁剪。
- `HistoryPanel` 支持新建快照时输入自定义名称（留空则使用默认序号名）以及内联重命名/删除/恢复；输入框获焦时联动 `text-input-focused` 阻断单键暗房快捷键误触发。

---

## 3. 验证（Verification）

- `nokt-types` 验证 8 组选择性合并、`Geometry` 拆分、RAW 锚定保护、来源修改检测及 `PhotoSnapshot` 名称规范化。
- `nokt-color` 验证 `blend_preset_params` 端点精确性、通道曲线/细节/双 LUT 交叉淡化与保护字段不变性。
- `nokt-raw` 验证 v11 裸快照侧车无损迁移至 v12 及命名快照原子往返持久化。
- `nokt-state` 验证 `PresetStore` 原子保存/重命名/删除/v1 导入/损坏文件容错/防路径穿越，以及预设连续试看、强度拖动提交复位撤销、命名快照和选择性复制/粘贴/批量同步。
- `nokt-app` 主题与接线守护测试验证 `SyncOverlay`、`PresetsPanel`、`Studio` 命名快照回调与 `Palette` / `TypeScale` 规范。
