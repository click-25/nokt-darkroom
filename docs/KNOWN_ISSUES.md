# Known issues and verification limits

These notes apply to the development build. See [camera and format support](COMPATIBILITY.md) for the decoder and export matrix.

| What you might see | What to do |
| --- | --- |
| On Windows, the window briefly restarts and may have square corners. | Nokt retried presentation through HWND after the first surface failed. Check `%TEMP%\Nokt-startup-*.log` locally and redact personal paths before sharing. |
| An embedded camera preview appears, then the photo changes color. | Wait for the 16-bit linear preview before judging exposure or color. The first image may be the camera's own JPEG rendering. |
| A thumbnail opens but the full RAW fails to decode. | Check the exact camera and compression setting. Nikon HE and HE* may require a compatible LibRaw build. A file extension alone cannot establish support. |
| A large photo looks softer at high zoom, or full-size export fails. | The viewport may use a smaller preview to fit the GPU's texture limit. Export still needs the source and sufficient device memory. Try a smaller output if possible. |
| Reconnecting a card is required for export. | Cached previews support offline editing. Reconnect the original media for a full-resolution export. Back up the local Nokt data folder along with the photos. |
| HEIC, AVIF or JPEG XL is unavailable. | Check the [optional codec tools](COMPATIBILITY.md). Format support depends on the installed build. |
| An AI tool is unavailable. | Semantic selections need compatible weights and ONNX Runtime. A runtime path change may require a restart. Nokt Grade weights are private. [Model setup](ai-models.md) covers installation and recovery. |

## Verification still needed

- Check macOS window behavior, Light and Dark appearance, and ColorSync on real hardware. Automated builds and tests do not cover these visual checks.
- Test moving the window between monitors with different ICC profiles. For critical work, compare an exported file in a color-managed viewer on the target display.
- Verify production signing and notarization on the actual distribution packages.

## Reporting a problem

Include the OS, GPU, Nokt revision, camera model, compression mode and the shortest steps that reproduce it. Distinguish a grid thumbnail, a Develop preview and a full export. Remove private file paths, GPS data and serial numbers before sharing logs or sample photos. Use [private reporting](../SECURITY.md) for security concerns.

## 已知问题与验证范围

- 部分 RAW 会先显示相机内嵌的 JPEG。请等 16 位线性预览加载完再判断色彩。缩略图可见也不保证能完整解码，尼康 HE / HE* 依赖支持对应压缩格式的 LibRaw。
- 超大预览会根据显卡纹理上限缩小。全尺寸导出仍需要原片和足够的显存。离线编辑后请先重新连接原始存储卡。
- HEIC、AVIF、JPEG XL 和语义选区需要相应的可选组件。切换已加载的 ONNX Runtime 可能需要重启。Nokt Grade 权重未公开。
- macOS 实机界面、不同 ICC 配置的跨屏显示和正式签名公证仍需单独验证。
