//! Isolated codecs for HEIF, AVIF and JPEG XL. Select a decoder explicitly and
//! pass the source through a read-only handle, never through a filename expression.
use crate::{LinearImageF16, RawDecoder, RawError, ThumbnailRgba8, codec, standard};
use nokt_types::{CameraCalibration, ExportFormat, ImageFormat};
use std::{fs::File, io, path::Path};

pub(super) struct ModernDecoder;

fn decode(
    path: &Path,
    edge: Option<u32>,
    cancel: &dyn Fn() -> bool,
) -> Result<LinearImageF16, RawError> {
    let source = match ImageFormat::from_path(path) {
        Some(ImageFormat::Heic) => "heic:-[0]",
        Some(ImageFormat::Avif) => "avif:-[0]",
        Some(ImageFormat::Jxl) => "jxl:-[0]",
        _ => return Err(RawError::UnsupportedFormat(path.display().to_string())),
    };
    let mut cmd = codec::tool("magick")?;
    cmd.stdin(File::open(path)?).args([
        "-limit",
        "thread",
        "4",
        "-limit",
        "width",
        "32768",
        "-limit",
        "height",
        "32768",
        source,
        "-auto-orient",
    ]);
    if let Some(max) = edge {
        cmd.arg("-resize").arg(format!("{max}x{max}>"));
    }
    cmd.args([
        "-define",
        "png:preserve-iCCP=true",
        "-define",
        "png:compression-level=0",
        "-depth",
        "16",
        "png64:-",
    ]);
    let frame = codec::frame(&mut cmd, cancel)?;
    let (dynamic, icc) = standard::read_frame(frame)?;
    standard::source_pixels(dynamic, icc, 1)
}

impl RawDecoder for ModernDecoder {
    fn name(&self) -> &'static str {
        "modern-image"
    }
    fn supports(&self, f: ImageFormat) -> bool {
        matches!(f, ImageFormat::Heic | ImageFormat::Avif | ImageFormat::Jxl)
    }
    fn decode_embedded_preview(&self, _: &Path) -> Result<Option<LinearImageF16>, RawError> {
        Ok(None)
    }
    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        decode(path, None, &|| false)
    }
    fn decode_cancellable(
        &self,
        path: &Path,
        _: CameraCalibration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<LinearImageF16, RawError> {
        decode(path, None, cancel)
    }
    fn decode_thumbnail(&self, path: &Path, edge: u32) -> Result<Option<ThumbnailRgba8>, RawError> {
        self.thumbnail_cancellable(path, edge, &|| false)
    }
    fn thumbnail_cancellable(
        &self,
        path: &Path,
        edge: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        Ok(Some(
            decode(path, Some(edge.max(32)), cancel)?.thumbnail_srgb(),
        ))
    }
}

/// Only accept a sanitized encoded frame. Publication remains atomic in the L4 writer.
pub fn encode_modern(
    format: ExportFormat,
    png: &Path,
    output: &mut File,
    cancel: &dyn Fn() -> bool,
) -> Result<(), RawError> {
    let scratch = tempfile::tempdir()?;
    let mut data = match format {
        ExportFormat::Heic | ExportFormat::Avif => {
            let mut cmd = codec::tool("heif-enc")?;
            let dest = scratch.path().join(format!("frame.{}", format.extension()));
            if format == ExportFormat::Avif {
                cmd.arg("-A");
            }
            cmd.args(["-q", "92", "-o"]).arg(&dest).arg(png);
            codec::run(&mut cmd, cancel)?;
            File::open(dest)?
        }
        ExportFormat::Jxl => {
            let mut cmd = codec::tool("magick")?;
            cmd.stdin(File::open(png)?)
                .args(["png:-", "-quality", "100", "jxl:-"]);
            codec::frame(&mut cmd, cancel)?
        }
        _ => return Err(RawError::UnsupportedFormat(format.extension().into())),
    };
    if io::copy(&mut data, output)? == 0 {
        return Err(RawError::Codec("empty encoded photo".into()));
    }
    Ok(())
}
