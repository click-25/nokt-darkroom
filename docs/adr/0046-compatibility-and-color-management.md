# ADR 0046　格式兼容、色彩管理与镜头标定

已采用。适用范围为 P2，编辑记录升级到 v14。

## 动机

旧路径把带线性 ICC 的 TIFF 当作 sRGB。写入 0.5 的灰色，重新打开时会变成约 0.214。不同的打开入口还使用了不同的扩展名清单。RAW 依赖单个解码器，显示器只支持手工载入矩阵配置，内置镜头匹配只覆盖部分尼康机型。

## 格式与进程边界

- L0 的 `ImageFormat` 统一声明扩展名。扫描、文件选择和解码器注册共用这份定义。扩展名只说明可以尝试打开，机身和压缩方式仍由解码器判定。
- L2 的 `RawDecoder` 保留 rawler 优先级。默认启用的 `nokt-raw/libraw` 在压缩不受支持或解码失败时调用 `dcraw_emu -4 -w -o 1 -T -Z -`。图像从标准输出进入临时文件，原片只读。后备结果为相机白平衡下的线性 16 位 sRGB，无法恢复超过 1 的高光余量，也没有 rawler 的原始白平衡锚点。失败时保留原压缩类别及后备错误。
- 选择进程隔离以免将原生 FFI 和各平台编解码库引入核心。只从应用旁的 `codecs` 目录或 macOS 的 Homebrew 目录寻找工具。设置绝对路径 `NOKT_CODEC_DIR` 可以覆盖搜索目录。无需运行时联网，工具缺失返回明确错误。可取消的后台任务每 20 ms 检查进程状态，单次上限 180 秒。
- HEIC/HEIF、AVIF、JPEG XL 由 ImageMagick 读取首帧，经带 ICC 的 16 位 PNG 传至常规图路径。现代格式导出为 8 位 SDR，可选 sRGB 或 Display P3。HEIC 和 AVIF 使用 `heif-enc` 品质 92，JPEG XL 使用 `magick` 品质 100。复用原有导出任务、元数据策略与原子发布。JPEG XL 的 EXIF 解析限于未压缩的 Exif box。暂不处理动画、HDR 色调映射或多帧合成。

### 本机安装

Windows x64 在仓库根目录打开 x64 Developer PowerShell，需有 MSVC、nmake、curl 和支持 7z、zstd 的 tar。

```powershell
.\tools\setup-codecs.ps1
.\tools\setup-codecs.ps1 -Profile release
```

脚本按 [清单](../../tools/windows-codecs.json) 下载、校验 SHA-256、构建 LibRaw 并放到相应的 `target/<profile>/codecs`。可通过 `-Cache` 复用下载。二进制不进 Git。打包分发前需逐项核查第三方组件（包括 x265）的许可，配齐声明及所需源码。

macOS 在应用可执行文件旁的 `codecs`、`/opt/homebrew/bin` 或 `/usr/local/bin` 提供支持 HEIC、AVIF、JXL 的 `magick`、具备 HEVC 和 AV1 编码器的 `heif-enc` 以及 `dcraw_emu`。Nikon HE/HE* 需要包含对应解码能力的版本，Windows 清单锁定 [LibRaw 202611 开发版本](https://www.libraw.org/node/2882)的[源码提交](https://github.com/LibRaw/LibRaw/commit/b2065d21f2fa40c732d7b2eccb04ddf097366659)。

## 色彩与显示

1. L2 读取内嵌 ICC，L1 用 moxcms 转线性 RGB。RGB 矩阵/TRC 路径保留负值和大于 1 的值。灰度、查表配置限于库可转换的类型。无 ICC 时按 sRGB 处理，无法转换的配置显式报错。暂不支持 CMYK 原图输入。缩略图也走输入转换。旧离线代理仍可读，重新连上原图后刷新。
2. L5 每 450 ms 比对窗口所在屏幕的标识，变化后交给 L4 后台任务。Windows 通过系统 PowerShell 查询 [WCS 默认配置](https://learn.microsoft.com/en-us/windows/win32/api/icm/nf-icm-wcsgetdefaultcolorprofile)，区分用户与系统范围。macOS 通过系统 osascript 以 [NSScreenNumber](https://developer.apple.com/documentation/appkit/nsscreen/devicedescription?language=data) 匹配屏幕并读取 ColorSync 数据。无配置时回退 sRGB。系统、sRGB、手动 ICC 选择原子保存至本机 `monitor.json`。打样和警告仅在本次会话生效。
3. 矩阵/TRC 显示器走曲线快速路径。LUT 型显示器需要可用的输出变换。RGB 或 CMYK 打样配置需要双向变换。L1 以相对色度意图对 Display P3 网格做设备往返，再变换到显示器，生成 33³ 表。L3 在 `display_transform.wgsl` 最后一步三线性插值，表格和画布留在显存。导出与直方图不经过打样或显示器转换。
4. 超色域警告用洋红标出超出 P3 网格或往返后编码通道最大偏差超过 0.035 的像素。这是近似提示，不能作为印刷验收依据。

## 镜头与编辑记录

L2 延迟加载 37 份 [Lensfun 数据](../../crates/nokt-raw/data/README.md)，遵循 CC BY-SA 3.0。在裁剪面板执行自动匹配时要求机身、镜头、卡口和裁切比例兼容，拒绝歧义、非直线投影及标定范围外的焦距。以 ptlens/poly3 畸变为基础，按焦距插值 linear/poly3 横向色差，按焦距和光圈插值 PA 暗角。缺少对焦距离时优先取远焦标定，缺少光圈或相应标定时保留中性系数。手动色差与暗角补偿仍可叠加。

v14 增加 `geometry.lens_tca` 和 `geometry.lens_falloff`。v1 至 v13 缺失的字段按零处理，沿用现有原子写入、撤销和同步。校正系数随编辑保存，后续镜头库更新不重新解释旧编辑。CPU 参考与预览、导出共用的 WGSL 使用相同模型。

## 验证范围

Windows 实测覆盖带 ICC 的线性 TIFF 回读、三种现代格式的 P3 导出和重开、EXIF 与 GPS 策略、真实 DNG 经 rawler 和 LibRaw 分别解码、WCS 无自定义配置的回退、手动 ICC、RSWOP CMYK 软打样，以及带佳能 EXIF 测试图的匹配、保存和撤销。GPU 回归检查显示与导出隔离。两个窗口尺寸为 960×640 和 1320×860，覆盖中文和英文。

同一张测试 DNG 的 rawler 输出为 2048×3072，最大线性值 3.803。直接调用 LibRaw 后备输出为 2056×3088，16 位整数归一化后最大可表示值为 1。两条路径的有效像素边界和高光余量有差异，因此保留 rawler 优先级。

真实 Nikon HE、HE* 压缩样片、macOS 实机以及不同 ICC 屏幕间移动仍待验收。可将 `NOKT_TEST_RAW` 指向只读样片，将 `NOKT_TEST_DISPLAY` 指向 Windows 显示设备名，再运行专项检查。

```powershell
cargo test -p nokt-state -p nokt-raw --lib -- --ignored --nocapture windows_cmyk_proof modern_roundtrip active_display_profile libraw_real_file manual_real_raw_decode_diagnostic
```
