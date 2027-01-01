# ADR 0013 — Slint 外观与交互边界

## 背景

暗房面板与设置弹窗各自维护灰阶、字号与状态色。明度曲线还曾同时展示两个效果相同的复位按钮。

## 决策

L5 的主题只依赖 Slint 基础类型。数据模型保留在 models.slint。主题不参与图像处理、显示变换或文件写入。

| 用途 | 主题属性 |
| --- | --- |
| 画布、面板、工具栏 | Palette.mat、panel、bar |
| 标题、正文、辅助说明、禁用 | Palette.ink、body、muted、disabled |
| 悬停、按下、已选、强调文字 | Palette.hover、pressed、selected、accent-text |
| 提示、数值、正文、分组、窗口重点 | TypeScale.caption、control、body、heading、title |
| 紧凑间隙、关联项、常规间隙、调节行 | Metrics.compact、related、gap、row-gap |
| 分组、区块、弹窗内边距 | Metrics.group、section、inset |

工具图形与图像坐标独立于控件密度。通道色、色相样本和叠加在照片上的编辑标记按工具语义定义。普通界面不得借此引入另一套面板色板。

## 影响

公共控件负责视觉反馈和动作分发。WindowShortcuts 负责窗口快捷键及弹窗优先级，保留 Tab 切换专注模式。蒙版几何、导出选项和对比标签分别封装。状态、历史和曲线求值仍由原有层负责。

工作区测试检查字号与普通界面颜色的来源。窗口核验仍需覆盖翻译后的实际宽度、可读性和键盘行为。
