//! Standard raster image decoder (JPEG, PNG, TIFF) -> upright Scene-linear `f16` RGBA.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use half::f16;
use image::ImageReader;
use nokt_color::srgb_to_linear;
use nokt_types::{ImageDimensions, ImageFormat, WorkingColorSpace};

use crate::{
    LinearImageF16, RawDecoder, RawError, ThumbnailRgba8, apply_orientation, read_exif_metadata,
};

/// Decodes standard raster formats (JPEG, PNG, TIFF) strictly read-only into upright scene-linear `f16`.
#[derive(Debug, Default, Clone, Copy)]
pub struct StandardImageDecoder;

impl RawDecoder for StandardImageDecoder {
    fn name(&self) -> &'static str {
        "standard-image"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        matches!(
            format,
            ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Tiff | ImageFormat::WebP
        )
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        // Standard raster files do not carry separate RAW embedded previews.
        Ok(None)
    }

    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        let orientation = read_exif_metadata(path).map(|m| m.orientation).unwrap_or(1);

        let (dynamic, icc) = read_raster(path)?;
        source_pixels(dynamic, icc, orientation)
    }

    fn decode_thumbnail(
        &self,
        path: &Path,
        max_edge: u32,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        let orientation = read_exif_metadata(path).map(|m| m.orientation).unwrap_or(1);
        let (dynamic, icc) = read_raster(path)?;
        if let Some(icc) = icc {
            let edge = max_edge.max(32);
            let thumb = if dynamic.width().max(dynamic.height()) > edge {
                dynamic.thumbnail(edge, edge)
            } else {
                dynamic
            };
            let linear = apply_orientation(profiled(thumb, &icc)?, orientation);
            return Ok(Some(linear.thumbnail_srgb()));
        }
        Ok(Some(ThumbnailRgba8::from_dynamic(
            dynamic,
            max_edge,
            orientation,
        )))
    }
}

pub(super) fn source_pixels(
    dynamic: image::DynamicImage,
    icc: Option<Vec<u8>>,
    orientation: u16,
) -> Result<LinearImageF16, RawError> {
    if let Some(icc) = icc {
        return Ok(apply_orientation(profiled(dynamic, &icc)?, orientation));
    }
    // Preserve 16-bit precision for 16-bit PNG/TIFF sources; convert 8-bit via exact sRGB LUT.
    let linear = match dynamic {
        image::DynamicImage::ImageRgb16(_)
        | image::DynamicImage::ImageRgba16(_)
        | image::DynamicImage::ImageLuma16(_)
        | image::DynamicImage::ImageLumaA16(_) => {
            let rgba16 = dynamic.into_rgba16();
            let dims = ImageDimensions::new(rgba16.width(), rgba16.height());
            let inv_u16 = 1.0 / f32::from(u16::MAX);
            let mut pixels = Vec::with_capacity(dims.pixel_count());
            for px in rgba16.pixels() {
                let r = srgb_to_linear(f32::from(px[0]) * inv_u16);
                let g = srgb_to_linear(f32::from(px[1]) * inv_u16);
                let b = srgb_to_linear(f32::from(px[2]) * inv_u16);
                let a = f32::from(px[3]) * inv_u16;
                pixels.push([
                    f16::from_f32(r),
                    f16::from_f32(g),
                    f16::from_f32(b),
                    f16::from_f32(a),
                ]);
            }
            LinearImageF16::new(dims, WorkingColorSpace::LinearSrgb, pixels)?
        }
        other => {
            let rgba8 = other.into_rgba8();
            LinearImageF16::from_srgb_rgba8(rgba8.width(), rgba8.height(), rgba8.as_raw())?
        }
    };

    Ok(apply_orientation(linear, orientation))
}

fn read_raster(path: &Path) -> Result<(image::DynamicImage, Option<Vec<u8>>), RawError> {
    read_frame(File::open(path)?)
}

pub(super) fn read_frame(file: File) -> Result<(image::DynamicImage, Option<Vec<u8>>), RawError> {
    use image::ImageDecoder;
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| RawError::DecodeFailed(e.to_string()))?;
    let icc = decoder
        .icc_profile()
        .map_err(|e| RawError::DecodeFailed(e.to_string()))?;
    let dynamic = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| RawError::DecodeFailed(e.to_string()))?;
    Ok((dynamic, icc))
}

fn profiled(dynamic: image::DynamicImage, icc: &[u8]) -> Result<LinearImageF16, RawError> {
    let rgba = dynamic.into_rgba16();
    let dims = ImageDimensions::new(rgba.width(), rgba.height());
    let pixels = nokt_color::input::linearize(icc, bytemuck::cast_slice(rgba.as_raw()))?;
    LinearImageF16::new(dims, WorkingColorSpace::LinearSrgb, pixels)
}

impl LinearImageF16 {
    pub(crate) fn thumbnail_srgb(&self) -> ThumbnailRgba8 {
        let rgba8 = self
            .pixels
            .iter()
            .flat_map(|px| {
                let [r, g, b, a] = px.map(f16::to_f32);
                let [r, g, b] = nokt_color::linear_to_srgb_rgb([r, g, b]);
                [r, g, b, a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8)
            })
            .collect();
        ThumbnailRgba8 {
            dimensions: self.dimensions,
            rgba8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_png_to_scene_linear_f16() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("gray_patch.png");

        // sRGB 128/255 (~0.502) -> scene-linear ~0.2158
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([128, 128, 128, 255]));
        img.save(&path)?;

        let decoder = StandardImageDecoder;
        assert!(decoder.supports(ImageFormat::Png));
        assert!(!decoder.supports(ImageFormat::NikonNef));

        let linear = decoder.decode_linear(&path)?;
        assert_eq!(linear.dimensions, ImageDimensions::new(4, 4));
        assert_eq!(linear.as_bytes().len(), 4 * 4 * 8);

        let expected = srgb_to_linear(128.0 / 255.0);
        let first = linear.pixels[0];
        assert!((first[0].to_f32() - expected).abs() < 1e-3);
        assert!((first[1].to_f32() - expected).abs() < 1e-3);
        assert!((first[2].to_f32() - expected).abs() < 1e-3);
        assert!((first[3].to_f32() - 1.0).abs() < 1e-3);
        Ok(())
    }

    #[test]
    fn preserves_sixteen_bit_png_precision_in_scene_linear()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("deep.png");
        let pixels = [
            [0_u16, 32768, 65535, 65535],
            [65535, 1000, 0, 32768],
            [12345, 23456, 34567, 1234],
            [0, 0, 0, 0],
        ];
        let image: image::ImageBuffer<image::Rgba<u16>, Vec<u16>> =
            image::ImageBuffer::from_fn(2, 2, |x, y| {
                let p = pixels[(y * 2 + x) as usize];
                image::Rgba([p[0], p[1], p[2], p[3]])
            });
        image.save(&path)?;

        let linear = StandardImageDecoder.decode_linear(&path)?;
        assert_eq!(linear.dimensions, ImageDimensions::new(2, 2));
        assert_eq!(linear.as_shot_temperature_k, None);
        assert_eq!(linear.working_space, WorkingColorSpace::LinearSrgb);
        let half = 32768.0 / 65535.0;
        assert!((linear.pixels[0][1].to_f32() - srgb_to_linear(half)).abs() < 1e-3);
        assert!((linear.pixels[0][2].to_f32() - 1.0).abs() < 1e-3);
        assert!((linear.pixels[1][3].to_f32() - half).abs() < 1e-3);
        assert_eq!(linear.pixels[3][3], f16::ZERO);
        Ok(())
    }

    #[test]
    fn applies_exif_orientation_to_linear_decode_and_thumbnail()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("portrait.jpg");
        let spec = crate::test_fixtures::ExifSpec {
            orientation: 6,
            ..Default::default()
        };
        std::fs::write(&path, crate::test_fixtures::jpeg_with_exif(12, 8, &spec)?)?;

        let linear = StandardImageDecoder.decode_linear(&path)?;
        assert_eq!(linear.dimensions, ImageDimensions::new(8, 12));

        let thumb = StandardImageDecoder
            .decode_thumbnail(&path, 240)?
            .ok_or("missing thumbnail")?;
        assert_eq!(thumb.dimensions, ImageDimensions::new(8, 12));
        assert_eq!(thumb.rgba8.len(), 8 * 12 * 4);
        Ok(())
    }

    #[test]
    fn thumbnail_respects_max_edge_and_rejects_corrupt_images()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("wide.png");
        image::RgbImage::new(300, 200).save(&path)?;
        let thumb = StandardImageDecoder
            .decode_thumbnail(&path, 64)?
            .ok_or("missing thumbnail")?;
        assert_eq!(thumb.dimensions.width.max(thumb.dimensions.height), 64);
        assert_eq!(thumb.dimensions.width, 64);
        assert_eq!(thumb.rgba8.len(), 64 * 43 * 4);

        let corrupt = dir.path().join("corrupt.png");
        std::fs::write(&corrupt, b"not an image")?;
        assert!(matches!(
            StandardImageDecoder.decode_linear(&corrupt),
            Err(RawError::DecodeFailed(_))
        ));
        assert!(matches!(
            StandardImageDecoder.decode_thumbnail(&corrupt, 64),
            Err(RawError::DecodeFailed(_))
        ));
        assert!(matches!(
            StandardImageDecoder.decode_linear(&dir.path().join("missing.png")),
            Err(RawError::Io(_))
        ));
        assert!(
            StandardImageDecoder
                .decode_embedded_preview(&path)?
                .is_none()
        );
        assert_eq!(StandardImageDecoder.name(), "standard-image");
        assert!(StandardImageDecoder.supports(ImageFormat::Tiff));
        assert!(StandardImageDecoder.supports(ImageFormat::WebP));
        assert!(!StandardImageDecoder.supports(ImageFormat::SonyArw));
        Ok(())
    }
}
