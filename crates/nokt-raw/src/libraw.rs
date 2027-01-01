//! Keep rawler calibration for existing images. Only attempt LibRaw on decode failure.
use crate::{LinearImageF16, RawDecoder, RawError, RawlerDecoder, ThumbnailRgba8, codec};
use half::f16;
use nokt_types::{CameraCalibration, ImageDimensions, ImageFormat, WorkingColorSpace};
use std::{io::BufReader, path::Path};

pub(super) struct LibRawDecoder;

fn fallback(path: &Path, cancel: &dyn Fn() -> bool) -> Result<LinearImageF16, RawError> {
    let mut cmd = codec::tool("dcraw_emu")?;
    // -4 = linear 16-bit, no auto bright. -Z - forbids adjacent output.
    cmd.args(["-4", "-w", "-o", "1", "-T", "-Z", "-"])
        .arg(std::path::absolute(path)?);
    let tmp = codec::frame(&mut cmd, cancel)?;
    let reader = image::ImageReader::with_format(BufReader::new(tmp), image::ImageFormat::Tiff);
    let data = reader
        .decode()
        .map_err(|e| RawError::Codec(e.to_string()))?;
    let rgb = data
        .as_rgb16()
        .ok_or_else(|| RawError::Codec("expected linear RGB16".into()))?;
    let dims = ImageDimensions::new(rgb.width(), rgb.height());
    let pixels = rgb
        .pixels()
        .map(|v| {
            let [r, g, b] = v.0.map(|c| f16::from_f32(f32::from(c) / 65535.));
            [r, g, b, f16::ONE]
        })
        .collect();
    LinearImageF16::new(dims, WorkingColorSpace::LinearSrgb, pixels)
}

impl RawDecoder for LibRawDecoder {
    fn name(&self) -> &'static str {
        "rawler-with-libraw-fallback"
    }
    fn supports(&self, format: ImageFormat) -> bool {
        format.is_raw()
    }
    fn decode_embedded_preview(&self, path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        RawlerDecoder.decode_embedded_preview(path)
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
        match RawlerDecoder.decode_thumbnail(path, edge) {
            Ok(Some(thumb)) => Ok(Some(thumb)),
            Err(RawError::Io(e)) => Err(RawError::Io(e)),
            _ => Ok(Some(
                fallback(path, cancel)?
                    .downsample_max_edge(edge.max(32))
                    .thumbnail_srgb(),
            )),
        }
    }
    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        self.decode_calibrated(path, CameraCalibration::Reconstruct)
    }
    fn decode_calibrated(
        &self,
        path: &Path,
        calibration: CameraCalibration,
    ) -> Result<LinearImageF16, RawError> {
        self.decode_cancellable(path, calibration, &|| false)
    }
    fn decode_cancellable(
        &self,
        path: &Path,
        calibration: CameraCalibration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<LinearImageF16, RawError> {
        match RawlerDecoder.decode_calibrated(path, calibration) {
            Err(
                primary @ (RawError::UnsupportedCompression { .. } | RawError::DecodeFailed(_)),
            ) => match fallback(path, cancel) {
                Err(RawError::Cancelled) => Err(RawError::Cancelled),
                Err(e) => match primary {
                    RawError::UnsupportedCompression { detail } => {
                        Err(RawError::UnsupportedCompression {
                            detail: format!("{detail}. LibRaw: {e}"),
                        })
                    }
                    _ => Err(RawError::DecodeFailed(format!("{primary}. LibRaw: {e}"))),
                },
                ok => ok,
            },
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a real RAW and local LibRaw codec"]
    fn libraw_real_file() -> Result<(), Box<dyn std::error::Error>> {
        let file = std::env::var("NOKT_TEST_RAW")?;
        let image = fallback(Path::new(&file), &|| false)?;
        assert!(image.pixels.iter().any(|p| p[1] > f16::ZERO));
        eprintln!("LibRaw {:?}", image.dimensions);
        Ok(())
    }
}
