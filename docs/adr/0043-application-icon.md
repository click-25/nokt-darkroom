# 0043 应用图标

窗口使用 L5 的 `assets/Nokt.png`。Windows 资源管理器从可执行文件读取图标，构建脚本通过仅用于构建的 `embed-resource` 编译 `nokt.rc`，将 16 至 256 像素的多尺寸 `Nokt.ico` 链接到程序。macOS 的 bundle 元数据指定 `Nokt.icns`，包含最高 1024 像素的图像。

应用内标题栏使用透明的 `ui/icons/Nokt.svg`，通过主题切换黑白。系统图标使用相同镜组，增加黑色圆角底板。替换时应一起更新三份系统图标。欢迎页布局保持不变。
