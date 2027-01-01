//! L2 (`nokt-raw`): Pluggable RAW/image decoding, embedded preview extraction,
//! read-only EXIF parsing, EXIF orientation normalization, atomic versioned sidecar I/O,
//! and v0.2 extension hooks.
//!
//! Invariants:
//! - Source photos are strictly opened read-only and never modified.
//! - Decoded pixel buffers are always scene-linear 16-bit floating-point RGBA (`Rgba16Float`),
//!   oriented upright according to EXIF Orientation.
//! - RAW highlight headroom above `1.0` is preserved unclipped into `Rgba16Float`.
//! - Zero UI (`slint`) and zero GPU (`wgpu`) dependencies.

mod codec;
#[cfg(feature = "libraw")]
mod libraw;
mod modern;
pub use modern::encode_modern;
pub mod exif;
pub mod export_exif;
pub mod extensions;
mod lensfun;
pub mod media;
pub mod smart_preview;
pub use lensfun::{lens_calibration, lens_profile};
pub mod orientation;
pub mod rawler_decoder;
pub mod sidecar;
pub mod standard;
#[cfg(test)]
pub(crate) mod test_fixtures;

#[cfg(test)]
mod decoder_tests;

use std::path::Path;

use half::f16;
use nokt_color::srgb_to_linear;
use nokt_types::{ImageDimensions, ImageFormat, PhotoMetadata, WorkingColorSpace};
use thiserror::Error;

pub use exif::read_exif_metadata;
pub use export_exif::{ExportExifData, ExportGpsData, encode_exif_tiff_bytes, read_export_exif};
pub use extensions::{ColorProfileTransform, LensCorrectionParams, LensCorrectionProvider};
pub use orientation::{apply_orientation, apply_orientation_rgba8};
pub use rawler_decoder::RawlerDecoder;
pub use sidecar::{read_sidecar, sidecar_path_for, write_sidecar_atomic};
pub use standard::StandardImageDecoder;

/// Errors produced by decoding, metadata extraction, or sidecar persistence.
#[derive(Debug, Error)]
pub enum RawError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("unsupported image format for path: {0}")]
    UnsupportedFormat(String),

    #[error("{0}")]
    Profile(#[from] nokt_color::input::InputError),

    #[error("unsupported RAW compression ({detail})")]
    UnsupportedCompression { detail: String },

    #[error("Missing codec {0}. Install Nokt codecs or set NOKT_CODEC_DIR.")]
    CodecMissing(&'static str),
    #[error("Codec failed: {0}")]
    Codec(String),
    #[error("Codec cancelled")]
    Cancelled,

    #[error("failed to decode image: {0}")]
    DecodeFailed(String),

    #[error("Cannot parse EXIF: {0}")]
    Exif(String),

    #[error("unsupported sidecar schema_version {found} (expected {expected})")]
    InvalidSidecarSchema { found: u32, expected: u32 },

    #[error("sidecar JSON serialization error: {0}")]
    SidecarJson(#[from] serde_json::Error),

    #[error("image dimensions ({width}x{height}) are invalid or exceed limits")]
    InvalidDimensions { width: u32, height: u32 },
}

/// Scene-linear 16-bit floating-point RGBA image buffer ready for direct `Rgba16Float` GPU upload.
#[derive(Debug, Clone)]
pub struct LinearImageF16 {
    pub dimensions: ImageDimensions,
    pub working_space: WorkingColorSpace,
    /// Estimated As-Shot camera white balance temperature in Kelvin (populated for RAW files).
    pub as_shot_temperature_k: Option<f32>,
    /// Interleaved `[R, G, B, A]` half-precision linear radiance pixels in row-major order.
    pub pixels: Vec<[f16; 4]>,
}

impl LinearImageF16 {
    /// Creates a validated `LinearImageF16` buffer.
    pub fn new(
        dimensions: ImageDimensions,
        working_space: WorkingColorSpace,
        pixels: Vec<[f16; 4]>,
    ) -> Result<Self, RawError> {
        Self::new_with_as_shot(dimensions, working_space, None, pixels)
    }

    /// Creates a validated `LinearImageF16` buffer carrying an optional As-Shot Kelvin anchor.
    pub fn new_with_as_shot(
        dimensions: ImageDimensions,
        working_space: WorkingColorSpace,
        as_shot_temperature_k: Option<f32>,
        pixels: Vec<[f16; 4]>,
    ) -> Result<Self, RawError> {
        if dimensions.is_empty() || pixels.len() != dimensions.pixel_count() {
            return Err(RawError::InvalidDimensions {
                width: dimensions.width,
                height: dimensions.height,
            });
        }
        Ok(Self {
            dimensions,
            working_space,
            as_shot_temperature_k,
            pixels,
        })
    }

    /// Converts an sRGB-encoded 8-bit RGBA buffer into scene-linear `f16` RGBA.
    pub fn from_srgb_rgba8(width: u32, height: u32, rgba8: &[u8]) -> Result<Self, RawError> {
        let dims = ImageDimensions::new(width, height);
        let expected_bytes = dims.pixel_count().saturating_mul(4);
        if dims.is_empty() || rgba8.len() != expected_bytes {
            return Err(RawError::InvalidDimensions { width, height });
        }

        let mut lut = [f16::ZERO; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let srgb = i as f32 / 255.0;
            *slot = f16::from_f32(srgb_to_linear(srgb));
        }

        let mut pixels = Vec::with_capacity(dims.pixel_count());
        for px in rgba8.as_chunks::<4>().0 {
            let alpha = f16::from_f32(f32::from(px[3]) / 255.0);
            pixels.push([
                lut[usize::from(px[0])],
                lut[usize::from(px[1])],
                lut[usize::from(px[2])],
                alpha,
            ]);
        }

        Ok(Self {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            as_shot_temperature_k: None,
            pixels,
        })
    }

    /// Compare sparse corresponding patches before resizing the RAW. No JPEG
    /// pixels are blended into the photo or retained by the fitted transform.
    #[must_use]
    pub fn match_camera_preview(&self, jpeg: &Self) -> Option<nokt_types::CameraMatch> {
        let aspect = |im: &Self| im.dimensions.width as f32 / im.dimensions.height as f32;
        if (aspect(self) / aspect(jpeg) - 1.).abs() > 0.025
            || jpeg.dimensions.width.min(jpeg.dimensions.height) < 128
            || self.dimensions.width.min(self.dimensions.height) < 128
        {
            return None;
        }
        let patch = |im: &Self, x: usize, y: usize| {
            let mut sum = [0_f32; 3];
            let w = im.dimensions.width as usize;
            let h = im.dimensions.height as usize;
            for j in 1..=5 {
                for i in 1..=5 {
                    let px =
                        im.pixels[((y * 6 + j) * h / (36 * 6)) * w + (x * 6 + i) * w / (48 * 6)];
                    for c in 0..3 {
                        sum[c] += px[c].to_f32();
                    }
                }
            }
            sum.map(|v| v / 25.)
        };
        let mut pairs = Vec::with_capacity(46 * 34);
        for y in 1..35 {
            for x in 1..47 {
                pairs.push((patch(self, x, y), patch(jpeg, x, y)));
            }
        }
        nokt_color::camera_match::fit(&pairs)
    }

    /// Downscales the image in pure scene-linear space so its longest edge does not exceed `max_edge`.
    ///
    /// Keeps screen-level interactive previews (~25-35 MiB at 2560px long edge) compact enough to
    /// cache ~8-10 photos simultaneously inside a 256 MiB LRU budget, instead of letting a single
    /// 45MP full-resolution RAW (~360 MiB) evict the entire cache.
    #[must_use]
    pub fn downsample_max_edge(&self, max_edge: u32) -> Self {
        self.downsample_cancellable(max_edge, || false)
            .unwrap_or_else(|| self.clone())
    }

    /// Check cancellation between output rows so superseded viewport jobs release the source.
    pub fn downsample_cancellable(
        &self,
        max_edge: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        if cancelled() {
            return None;
        }
        let src_w = self.dimensions.width;
        let src_h = self.dimensions.height;
        let longest = src_w.max(src_h);
        if max_edge == 0 || longest <= max_edge {
            return Some(self.clone());
        }

        let scale = f64::from(max_edge) / f64::from(longest);
        let dst_w = ((f64::from(src_w) * scale).round() as u32).max(1);
        let dst_h = ((f64::from(src_h) * scale).round() as u32).max(1);

        let x_ratio = f64::from(src_w) / f64::from(dst_w);
        let y_ratio = f64::from(src_h) / f64::from(dst_h);

        let mut out = Vec::with_capacity((dst_w as usize).saturating_mul(dst_h as usize));
        let sw = src_w as usize;

        for dy in 0..dst_h {
            if cancelled() {
                return None;
            }
            let y0 = ((f64::from(dy) * y_ratio).floor() as usize).min(src_h as usize - 1);
            let y1 =
                (((f64::from(dy + 1) * y_ratio).ceil() as usize).max(y0 + 1)).min(src_h as usize);

            for dx in 0..dst_w {
                let x0 = ((f64::from(dx) * x_ratio).floor() as usize).min(sw - 1);
                let x1 = (((f64::from(dx + 1) * x_ratio).ceil() as usize).max(x0 + 1)).min(sw);

                let mut acc = [0.0_f32; 4];
                let mut count = 0_u32;
                for sy in y0..y1 {
                    let row = sy * sw;
                    for sx in x0..x1 {
                        let px = self.pixels[row + sx];
                        acc[0] += px[0].to_f32();
                        acc[1] += px[1].to_f32();
                        acc[2] += px[2].to_f32();
                        acc[3] += px[3].to_f32();
                        count += 1;
                    }
                }
                let inv = if count > 0 { 1.0 / count as f32 } else { 1.0 };
                out.push([
                    f16::from_f32(acc[0] * inv),
                    f16::from_f32(acc[1] * inv),
                    f16::from_f32(acc[2] * inv),
                    f16::from_f32(acc[3] * inv),
                ]);
            }
        }

        Some(Self {
            dimensions: ImageDimensions::new(dst_w, dst_h),
            working_space: self.working_space,
            as_shot_temperature_k: self.as_shot_temperature_k,
            pixels: out,
        })
    }

    /// Returns the raw byte slice (`8 bytes per pixel`) matching `wgpu::TextureFormat::Rgba16Float`.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.pixels)
    }

    /// Returns bytes per pixel for `Rgba16Float` (always 8).
    #[must_use]
    pub const fn bytes_per_pixel() -> u32 {
        8
    }
}

/// Lightweight upright display-referred sRGB `Rgba8` thumbnail for filmstrip & contact sheet grid.
#[derive(Debug, Clone)]
pub struct ThumbnailRgba8 {
    pub dimensions: ImageDimensions,
    /// Interleaved `[R, G, B, A]` sRGB bytes (`width * height * 4`).
    pub rgba8: Vec<u8>,
}

impl ThumbnailRgba8 {
    /// Downscales a decoded `DynamicImage` to fit `max_edge` and applies EXIF orientation.
    #[must_use]
    pub fn from_dynamic(dynamic: image::DynamicImage, max_edge: u32, orientation: u16) -> Self {
        let edge = max_edge.max(32);
        let resized = if dynamic.width().max(dynamic.height()) > edge {
            dynamic.thumbnail(edge, edge)
        } else {
            dynamic
        };
        let rgba = resized.to_rgba8();
        let dims = ImageDimensions::new(rgba.width(), rgba.height());
        let (oriented_dims, oriented_bytes) =
            apply_orientation_rgba8(dims, rgba.into_raw(), orientation);
        Self {
            dimensions: oriented_dims,
            rgba8: oriented_bytes,
        }
    }
}

/// Pluggable RAW and standard image decoder interface.
///
/// v0.1 ships with [`StandardImageDecoder`] and [`RawlerDecoder`].
/// An optional backend can register a `LibRawDecoder` implementing this exact trait with zero upper-layer changes.
pub trait RawDecoder: Send + Sync {
    /// Human-readable decoder backend name for diagnostics.
    fn name(&self) -> &'static str;

    /// Returns `true` if this decoder handles the given container format.
    fn supports(&self, format: ImageFormat) -> bool;

    /// Fast-path extraction of an embedded JPEG/thumbnail preview for instant photo switching.
    ///
    /// Returns `Ok(None)` when the format does not carry an embedded preview.
    fn decode_embedded_preview(&self, path: &Path) -> Result<Option<LinearImageF16>, RawError>;

    /// Full scene-linear 16-bit floating-point image decode (upright, unclipped HDR headroom).
    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError>;

    /// Non-camera decoders need no special processing for legacy edits.
    fn decode_calibrated(
        &self,
        path: &Path,
        _calibration: nokt_types::CameraCalibration,
    ) -> Result<LinearImageF16, RawError> {
        self.decode_linear(path)
    }

    fn decode_cancellable(
        &self,
        path: &Path,
        calibration: nokt_types::CameraCalibration,
        _cancel: &dyn Fn() -> bool,
    ) -> Result<LinearImageF16, RawError> {
        self.decode_calibrated(path, calibration)
    }

    fn thumbnail_cancellable(
        &self,
        path: &Path,
        max_edge: u32,
        _cancel: &dyn Fn() -> bool,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        self.decode_thumbnail(path, max_edge)
    }

    /// Fast extraction of a tiny upright `Rgba8` thumbnail for filmstrip & contact sheet grid.
    fn decode_thumbnail(
        &self,
        _path: &Path,
        _max_edge: u32,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        Ok(None)
    }

    /// Extracts read-only EXIF metadata when available.
    fn read_metadata(&self, path: &Path) -> Result<PhotoMetadata, RawError> {
        read_exif_metadata(path)
    }
}

/// Ordered registry of pluggable [`RawDecoder`] implementations.
pub struct DecoderRegistry {
    decoders: Vec<Box<dyn RawDecoder>>,
}

impl std::fmt::Debug for DecoderRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.decoders.iter().map(|d| d.name()).collect();
        f.debug_struct("DecoderRegistry")
            .field("decoders", &names)
            .finish()
    }
}

impl Default for DecoderRegistry {
    fn default() -> Self {
        Self::default_v01()
    }
}

impl DecoderRegistry {
    /// Use the calibrated rawler path first, including when the optional fallback is enabled.
    #[must_use]
    pub fn default_v01() -> Self {
        Self {
            decoders: vec![
                Box::new(StandardImageDecoder),
                Box::new(modern::ModernDecoder),
                #[cfg(feature = "libraw")]
                Box::new(libraw::LibRawDecoder),
                #[cfg(not(feature = "libraw"))]
                Box::new(RawlerDecoder),
            ],
        }
    }

    /// Prepends a higher-priority decoder.
    pub fn register_front(&mut self, decoder: Box<dyn RawDecoder>) {
        self.decoders.insert(0, decoder);
    }

    /// Resolves the first decoder supporting `path`'s format.
    pub fn decoder_for(&self, path: &Path) -> Result<&dyn RawDecoder, RawError> {
        let format = ImageFormat::from_path(path)
            .ok_or_else(|| RawError::UnsupportedFormat(path.display().to_string()))?;
        self.decoders
            .iter()
            .find(|d| d.supports(format))
            .map(|d| d.as_ref())
            .ok_or_else(|| RawError::UnsupportedFormat(path.display().to_string()))
    }

    /// Extracts an embedded preview if supported, otherwise returns `Ok(None)`.
    pub fn decode_embedded_preview(&self, path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        self.decoder_for(path)?.decode_embedded_preview(path)
    }

    /// Decodes a photo into a full-resolution scene-linear `Rgba16Float` buffer.
    pub fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        self.decoder_for(path)?.decode_linear(path)
    }

    /// Extracts a fast upright `Rgba8` thumbnail (<= `max_edge` px) for filmstrip & grid views.
    pub fn decode_thumbnail(
        &self,
        path: &Path,
        max_edge: u32,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        self.decoder_for(path)?.decode_thumbnail(path, max_edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_downsample_preserves_hdr_and_aspect_ratio() -> Result<(), Box<dyn std::error::Error>>
    {
        // Simulate a 400x200 HDR image with radiance = 2.0 (> 1.0)
        let dims = ImageDimensions::new(400, 200);
        let pixels =
            vec![[f16::from_f32(2.0), f16::from_f32(0.5), f16::ZERO, f16::ONE]; dims.pixel_count()];
        let img = LinearImageF16::new_with_as_shot(
            dims,
            WorkingColorSpace::LinearSrgb,
            Some(3400.0),
            pixels,
        )?;

        let scaled = img.downsample_max_edge(100);
        assert_eq!(scaled.dimensions, ImageDimensions::new(100, 50));
        assert_eq!(scaled.as_shot_temperature_k, Some(3400.0));
        assert!((scaled.pixels[0][0].to_f32() - 2.0).abs() < 1e-2);
        assert!((scaled.pixels[0][1].to_f32() - 0.5).abs() < 1e-2);
        Ok(())
    }
}
