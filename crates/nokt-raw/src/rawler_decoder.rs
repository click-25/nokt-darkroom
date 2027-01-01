//! Pure-Rust RAW decoder backed by `rawler` for standard lossless Nikon NEF & DNG.
//!
//! Engineering guarantees (v0.1):
//! - Decodes Nikon NEF / DNG into upright, unclipped scene-linear 16-bit floating-point RGBA.
//! - Deliberately bypasses `rawler`'s built-in `ProcessingStep::Calibrate` (which calls
//!   `clip_euclidean_norm_avg` and crushes > 1.0 HDR highlight headroom) and applies our own
//!   unclipped camera-to-Linear-sRGB D65 matrix + normalized As-Shot WB so 14-bit highlight
//!   headroom above `1.0` reaches Nokt's `Rgba16Float` GPU pipeline intact.
//! - Estimates the photo's As-Shot white balance temperature (Kelvin) from camera `wb_coeffs`
//!   + `cam_to_xyz` so the UI Temperature slider initializes directly to the true shot Kelvin.
//! - Applies EXIF Orientation on both full linear decode and embedded previews.
//! - Rejects Nikon HE / HE* high-efficiency compressed NEF cleanly with
//!   [`RawError::UnsupportedCompression`] for the optional LibRaw fallback.

mod calibration;

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use half::f16;
use nokt_types::{CameraCalibration, ImageDimensions, ImageFormat, WorkingColorSpace};
use rawler::RawlerError;
use rawler::decoders::RawDecodeParams;
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::rawsource::RawSource;

use crate::{
    LinearImageF16, RawDecoder, RawError, ThumbnailRgba8, apply_orientation, read_exif_metadata,
};

/// Pure-Rust `rawler`-backed decoder for v0.1 Nikon NEF and DNG files.
#[derive(Debug, Default, Clone, Copy)]
pub struct RawlerDecoder;

impl RawlerDecoder {
    fn map_rawler_error(err: RawlerError) -> RawError {
        match err {
            RawlerError::Unsupported {
                what,
                model,
                make,
                mode,
            } => RawError::UnsupportedCompression {
                detail: format!("{what} (make={make}, model={model}, mode={mode})"),
            },
            RawlerError::DecoderFailed(msg) => {
                let lower = msg.to_ascii_lowercase();
                if lower.contains("he*")
                    || lower.contains("high efficiency")
                    || lower.contains("highefficency")
                    || lower.contains("highefficiency")
                    || lower.contains("intopix")
                    || lower.contains("unsupported compression")
                {
                    RawError::UnsupportedCompression { detail: msg }
                } else {
                    RawError::DecodeFailed(msg)
                }
            }
        }
    }

    /// Builds a camera-linear pipeline omitting both `Calibrate` (which clips >1.0 highlights in
    /// `rawler`) and `SRgb` gamma.
    fn uncalibrated_linear_pipeline() -> RawDevelop {
        RawDevelop::new_with(&[
            ProcessingStep::Rescale,
            ProcessingStep::Demosaic,
            ProcessingStep::FujiRotate,
            ProcessingStep::CropActiveArea,
            ProcessingStep::CropDefault,
        ])
    }

    fn resolve_orientation(raw_orientation: u16, path: &Path) -> u16 {
        if matches!(raw_orientation, 2..=8) {
            raw_orientation
        } else {
            read_exif_metadata(path)
                .ok()
                .map(|m| m.orientation)
                .filter(|o| matches!(o, 1..=8))
                .unwrap_or(1)
        }
    }

    /// Fast Photo-Mechanic-style header scan: reads ONLY the first 512 KiB of a RAW file to
    /// extract its embedded JPEG thumbnail + EXIF orientation without pulling a 25–50 MB RAW off
    /// an SD card. Returns `None` cleanly if the thumbnail lies beyond the header window.
    fn extract_fast_header_thumbnail(path: &Path, max_edge: u32) -> Option<ThumbnailRgba8> {
        const HEADER_BUDGET: usize = 512 * 1024;
        let mut file = File::open(path).ok()?;
        let mut buf = vec![0_u8; HEADER_BUDGET];
        let mut read_total = 0_usize;
        while read_total < HEADER_BUDGET {
            match file.read(&mut buf[read_total..]) {
                Ok(0) => break,
                Ok(n) => read_total += n,
                Err(_) => break,
            }
        }
        buf.truncate(read_total);
        if buf.len() < 16 {
            return None;
        }

        let orientation = exif::Reader::new()
            .read_from_container(&mut Cursor::new(crate::exif::preview_header(&buf)))
            .ok()
            .and_then(|e| {
                e.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                    .cloned()
            })
            .and_then(|f| f.value.get_uint(0))
            .and_then(|v| u16::try_from(v).ok())
            .filter(|o| matches!(o, 1..=8))
            .unwrap_or(1);

        let mut i = 0_usize;
        while i + 4 < buf.len() {
            if buf[i] == 0xFF
                && buf[i + 1] == 0xD8
                && buf[i + 2] == 0xFF
                && matches!(buf[i + 3], 0xC0..=0xCF | 0xDB | 0xE0..=0xEF)
                && let Some(jpeg) = complete_jpeg(&buf[i..])
                && let Ok(dyn_img) =
                    image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
                && dyn_img.width().max(dyn_img.height()) >= 96
            {
                return Some(ThumbnailRgba8::from_dynamic(dyn_img, max_edge, orientation));
            }
            i += 1;
        }
        None
    }
}

// JPEG decoders may fill a truncated scan with grey pixels. Skip length-delimited
// metadata (which may itself contain a thumbnail) before trusting an EOI marker.
fn complete_jpeg(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
    let mut in_scan = false;
    loop {
        if in_scan {
            rest = rest.get(rest.iter().position(|&b| b == 0xff)?..)?;
        }
        rest = rest.strip_prefix(&[0xff])?;
        while rest.first() == Some(&0xff) {
            rest = &rest[1..];
        }
        let (&marker, tail) = rest.split_first()?;
        match marker {
            0xd9 if in_scan => return bytes.get(..bytes.len() - tail.len()),
            0 | 0xd0..=0xd7 if in_scan => rest = tail,
            0 | 0xd0..=0xd9 => return None,
            _ => {
                let len = usize::from(u16::from_be_bytes(*tail.first_chunk()?));
                if len < 2 {
                    return None;
                }
                rest = tail.get(len..)?;
                in_scan = marker == 0xda;
            }
        }
    }
}

impl RawDecoder for RawlerDecoder {
    fn name(&self) -> &'static str {
        "rawler-pure-rust"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format.is_raw()
    }

    fn decode_embedded_preview(&self, path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        let source = RawSource::new(path)?;
        let decoder = rawler::get_decoder(&source).map_err(Self::map_rawler_error)?;
        let params = RawDecodeParams::default();

        // Prefer full/preview embedded JPEG for crisp instant switching; fallback to thumbnail.
        let maybe_image = decoder
            .preview_image(&source, &params)
            .ok()
            .flatten()
            .or_else(|| decoder.full_image(&source, &params).ok().flatten())
            .or_else(|| decoder.thumbnail_image(&source, &params).ok().flatten());

        let orientation = read_exif_metadata(path).map(|m| m.orientation).unwrap_or(1);

        match maybe_image {
            Some(dynamic) => {
                // Resize oversized embedded JPEGs (e.g. full 21MP Nikon previews) in u8 space
                // BEFORE linear f16 conversion and orientation transform for millisecond switching.
                const FAST_PREVIEW_EDGE: u32 = 1600;
                let sized = if dynamic.width().max(dynamic.height()) > FAST_PREVIEW_EDGE {
                    dynamic.resize(
                        FAST_PREVIEW_EDGE,
                        FAST_PREVIEW_EDGE,
                        image::imageops::FilterType::Triangle,
                    )
                } else {
                    dynamic
                };
                let rgba = sized.to_rgba8();
                let linear =
                    LinearImageF16::from_srgb_rgba8(rgba.width(), rgba.height(), rgba.as_raw())?;
                Ok(Some(apply_orientation(linear, orientation)))
            }
            None => Ok(None),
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
        let adaptive = calibration != CameraCalibration::Legacy;
        let source = RawSource::new(path)?;
        let decoder = rawler::get_decoder(&source).map_err(Self::map_rawler_error)?;
        let params = RawDecodeParams::default();
        let raw_image = decoder
            .raw_image(&source, &params, false)
            .map_err(Self::map_rawler_error)?;

        let orientation = Self::resolve_orientation(raw_image.orientation.to_u16(), path);
        let xyz2cam = calibration::resolve_d65_xyz2cam(&raw_image);
        let wb_norm = calibration::normalize_wb_coeffs(raw_image.wb_coeffs);
        let xyz2cam = if adaptive {
            calibration::adaptive_matrix(&raw_image, wb_norm, xyz2cam)
        } else {
            xyz2cam
        };
        let as_shot_k = calibration::estimate_as_shot_kelvin(wb_norm, xyz2cam);

        let develop = Self::uncalibrated_linear_pipeline();
        let intermediate = develop
            .develop_intermediate(&raw_image)
            .map_err(Self::map_rawler_error)?;

        let linear = match intermediate {
            Intermediate::ThreeColor(rgb) => {
                let width = u32::try_from(rgb.width).map_err(|_| RawError::InvalidDimensions {
                    width: u32::MAX,
                    height: 0,
                })?;
                let height =
                    u32::try_from(rgb.height).map_err(|_| RawError::InvalidDimensions {
                        width,
                        height: u32::MAX,
                    })?;
                let dims = ImageDimensions::new(width, height);
                let pixels = calibration::calibrate_rgb_unclipped(
                    &rgb.data,
                    rgb.width,
                    wb_norm,
                    xyz2cam,
                    calibration,
                );
                LinearImageF16::new_with_as_shot(
                    dims,
                    WorkingColorSpace::LinearSrgb,
                    Some(as_shot_k),
                    pixels,
                )?
            }
            Intermediate::FourColor(rgba) => {
                let width = u32::try_from(rgba.width).map_err(|_| RawError::InvalidDimensions {
                    width: u32::MAX,
                    height: 0,
                })?;
                let height =
                    u32::try_from(rgba.height).map_err(|_| RawError::InvalidDimensions {
                        width,
                        height: u32::MAX,
                    })?;
                let dims = ImageDimensions::new(width, height);
                let pixels =
                    calibration::calibrate_4ch_unclipped(&rgba.data, wb_norm, xyz2cam, calibration);
                LinearImageF16::new_with_as_shot(
                    dims,
                    WorkingColorSpace::LinearSrgb,
                    Some(as_shot_k),
                    pixels,
                )?
            }
            Intermediate::Monochrome(gray) => {
                let width = u32::try_from(gray.width).map_err(|_| RawError::InvalidDimensions {
                    width: u32::MAX,
                    height: 0,
                })?;
                let height =
                    u32::try_from(gray.height).map_err(|_| RawError::InvalidDimensions {
                        width,
                        height: u32::MAX,
                    })?;
                let dims = ImageDimensions::new(width, height);
                let mut pixels = Vec::with_capacity(gray.data.len());
                for &v in &gray.data {
                    let lv = f16::from_f32(v.max(0.0));
                    pixels.push([lv, lv, lv, f16::ONE]);
                }
                LinearImageF16::new_with_as_shot(
                    dims,
                    WorkingColorSpace::LinearSrgb,
                    Some(as_shot_k),
                    pixels,
                )?
            }
        };

        Ok(apply_orientation(linear, orientation))
    }

    fn decode_thumbnail(
        &self,
        path: &Path,
        max_edge: u32,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        if let Some(fast_thumb) = Self::extract_fast_header_thumbnail(path, max_edge) {
            return Ok(Some(fast_thumb));
        }

        let source = RawSource::new(path)?;
        let decoder = rawler::get_decoder(&source).map_err(Self::map_rawler_error)?;
        let params = RawDecodeParams::default();

        let maybe_image = decoder
            .thumbnail_image(&source, &params)
            .ok()
            .flatten()
            .or_else(|| decoder.preview_image(&source, &params).ok().flatten())
            .or_else(|| decoder.full_image(&source, &params).ok().flatten());

        let orientation = read_exif_metadata(path).map(|m| m.orientation).unwrap_or(1);
        Ok(maybe_image.map(|dyn_img| ThumbnailRgba8::from_dynamic(dyn_img, max_edge, orientation)))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "rawler_decoder_tests.rs"]
mod extra_tests;
