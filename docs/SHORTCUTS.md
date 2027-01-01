# Keyboard Shortcuts Reference / 快捷键一览表

All **34 built-in shortcuts** are customizable in **Settings → Shortcuts** (`Ctrl+,` / `⌘,`), with live key recording, collision resolution, single-action or full reset, and atomic persistence to `shortcuts.json`. Hovering over any bound toolbar button displays its current active shortcut dynamically.

> **Secondary Redo Alias**: When Redo remains on its default binding (`Ctrl+Shift+Z` / `⇧⌘Z`) and `Ctrl+Y` / `⌘Y` is not bound to another action, `Ctrl+Y` / `⌘Y` also triggers Redo.

---

## File & Export / 文件与导出

| Action (EN) | 操作（中文） | Windows | macOS |
| :--- | :--- | :--- | :--- |
| Open Photo | 打开照片 | `Ctrl+O` | `⌘O` |
| Open Folder | 打开文件夹 | `Ctrl+Shift+O` | `⇧⌘O` |
| Save Sidecar | 保存侧车 | `Ctrl+S` | `⌘S` |
| Export Photo | 导出照片 | `Ctrl+E` | `⌘E` |
| Open Settings | 打开设置 | `Ctrl+,` | `⌘,` |

## Edit & Grading / 编辑与调色

| Action (EN) | 操作（中文） | Windows | macOS |
| :--- | :--- | :--- | :--- |
| Undo | 撤销 | `Ctrl+Z` | `⌘Z` |
| Redo | 重做 | `Ctrl+Shift+Z` (or `Ctrl+Y`) | `⇧⌘Z` (or `⌘Y`) |
| Reset All Edits | 重置全部调色 | `Ctrl+Shift+R` | `⇧⌘R` |
| Copy Global Grade | 复制全局调色 | `Ctrl+C` | `⌘C` |
| Paste Global Grade | 粘贴全局调色 | `Ctrl+V` | `⌘V` |

## View & Compare / 视图与对比

| Action (EN) | 操作（中文） | Windows | macOS |
| :--- | :--- | :--- | :--- |
| Toggle Library / Develop | 切换图库 / 暗房 | `G` | `G` |
| Previous Photo | 上一张照片 | `←` | `←` |
| Next Photo | 下一张照片 | `→` | `→` |
| Before / After Toggle | 原图 / 修后对比 | `\` | `\` |
| Split Compare | 分屏对比 | `Y` | `Y` |
| Toggle Fit / 1:1 Zoom | 切换适合 / 1:1 原图 | `Z` | `Z` |
| Focus View | 专注模式 | `Tab` | `Tab` |
| Toggle Filmstrip | 显示 / 隐藏胶片条 | `F` | `F` |
| Toggle Inspector | 显示 / 隐藏调节面板 | `I` | `I` |
| Clipping Warnings | 高光 / 暗部溢出提示 | `J` | `J` |

## Tools & Masks / 工具与蒙版

| Action (EN) | 操作（中文） | Windows | macOS |
| :--- | :--- | :--- | :--- |
| Crop & Geometry | 裁剪与几何校正 | `C` | `C` |
| White Balance Picker | 白平衡吸管 | `W` | `W` |
| Open Masks Panel | 打开蒙版面板 | `M` | `M` |
| Toggle Mask Overlay | 蒙版红罩叠加显示 | `O` | `O` |
| Decrease Brush Radius | 减小画笔半径 | `[` | `[` |
| Increase Brush Radius | 增大画笔半径 | `]` | `]` |

## Library & Rating / 图库与评星

| Action (EN) | 操作（中文） | Windows | macOS |
| :--- | :--- | :--- | :--- |
| Clear Rating | 清除星级 | `0` | `0` |
| Rate 1 Star | 评定 1 星 | `1` | `1` |
| Rate 2 Stars | 评定 2 星 | `2` | `2` |
| Rate 3 Stars | 评定 3 星 | `3` | `3` |
| Rate 4 Stars | 评定 4 星 | `4` | `4` |
| Rate 5 Stars | 评定 5 星 | `5` | `5` |
| Toggle Favorite | 收藏 / 取消收藏 | `P` | `P` |
| Toggle Rejected | 标记 / 取消废片 | `X` | `X` |

## Mouse & Modal Interactions / 鼠标与弹窗交互

| Interaction | Behavior |
| :--- | :--- |
| **Double-click any slider** | Resets that slider cleanly to its neutral value (undoable) |
| **Drag photo / folder onto window** | Opens the dropped photo or scans the folder immediately (blocked safely while Settings/Export/Sync modals are open) |
| **`Esc` in modals / Crop / Dropper** | Cancels recording, exits active modal/tool, and never leaks keypresses to the canvas |
