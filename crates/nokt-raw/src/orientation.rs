//! EXIF TIFF Orientation (values 1..=8) geometric transforms for scene-linear `Rgba16Float` buffers.
//!
//! Ensures portrait photos from Nikon NEF, DNG, JPEG, PNG, and TIFF render upright
//! rather than lying sideways.

use half::f16;
use nokt_types::ImageDimensions;

use crate::LinearImageF16;

/// Applies an EXIF TIFF Orientation tag (`1..=8`) to a scene-linear `LinearImageF16` buffer.
///
/// Orientation values follow the EXIF 2.32 / TIFF 6.0 specification:
/// - `1` (or unknown): Normal (identity, zero copy)
/// - `2`: Mirror horizontal
/// - `3`: Rotate 180°
/// - `4`: Mirror vertical
/// - `5`: Transpose (mirror horizontal + rotate 270° CW)
/// - `6`: Rotate 90° CW (standard portrait right-hand grip)
/// - `7`: Transverse (mirror horizontal + rotate 90° CW)
/// - `8`: Rotate 270° CW / 90° CCW (portrait left-hand grip)
#[must_use]
pub fn apply_orientation(image: LinearImageF16, orientation: u16) -> LinearImageF16 {
    let w = image.dimensions.width as usize;
    let h = image.dimensions.height as usize;
    if w == 0 || h == 0 || !matches!(orientation, 2..=8) {
        return image;
    }

    let (out_w, out_h) = match orientation {
        5..=8 => (h, w),
        _ => (w, h),
    };

    let mut dst = vec![[f16::ZERO; 4]; out_w.saturating_mul(out_h)];
    let src = &image.pixels;

    for y in 0..h {
        let row_offset = y * w;
        for x in 0..w {
            let (nx, ny) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            dst[ny * out_w + nx] = src[row_offset + x];
        }
    }

    LinearImageF16 {
        dimensions: ImageDimensions::new(out_w as u32, out_h as u32),
        working_space: image.working_space,
        as_shot_temperature_k: image.as_shot_temperature_k,
        pixels: dst,
    }
}

/// Applies an EXIF TIFF Orientation tag (`1..=8`) to a packed 8-bit RGBA thumbnail buffer.
#[must_use]
pub fn apply_orientation_rgba8(
    dimensions: ImageDimensions,
    rgba8: Vec<u8>,
    orientation: u16,
) -> (ImageDimensions, Vec<u8>) {
    let w = dimensions.width as usize;
    let h = dimensions.height as usize;
    if w == 0
        || h == 0
        || rgba8.len() != w.saturating_mul(h).saturating_mul(4)
        || !matches!(orientation, 2..=8)
    {
        return (dimensions, rgba8);
    }

    let (out_w, out_h) = match orientation {
        5..=8 => (h, w),
        _ => (w, h),
    };

    let mut dst = vec![0_u8; out_w.saturating_mul(out_h).saturating_mul(4)];
    for y in 0..h {
        let row_offset = y * w;
        for x in 0..w {
            let (nx, ny) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            let src_i = (row_offset + x) * 4;
            let dst_i = (ny * out_w + nx) * 4;
            dst[dst_i..dst_i + 4].copy_from_slice(&rgba8[src_i..src_i + 4]);
        }
    }

    (ImageDimensions::new(out_w as u32, out_h as u32), dst)
}

#[cfg(test)]
mod tests {
    use nokt_types::WorkingColorSpace;

    use super::*;

    fn sample_3x2() -> Result<LinearImageF16, Box<dyn std::error::Error>> {
        // Row 0: [1, 2, 3]
        // Row 1: [4, 5, 6]
        let vals = [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        let pixels: Vec<[f16; 4]> = vals
            .into_iter()
            .map(|v| [f16::from_f32(v), f16::ZERO, f16::ZERO, f16::ONE])
            .collect();
        Ok(LinearImageF16::new(
            ImageDimensions::new(3, 2),
            WorkingColorSpace::LinearSrgb,
            pixels,
        )?)
    }

    fn red_values(img: &LinearImageF16) -> Vec<u32> {
        img.pixels
            .iter()
            .map(|p| p[0].to_f32().round() as u32)
            .collect()
    }

    #[test]
    fn orientation_6_rotates_90_cw_and_swaps_dimensions() -> Result<(), Box<dyn std::error::Error>>
    {
        // Input (3x2):
        // 1 2 3
        // 4 5 6
        // 90 deg CW -> (2x3):
        // 4 1
        // 5 2
        // 6 3
        let rotated = apply_orientation(sample_3x2()?, 6);
        assert_eq!(rotated.dimensions, ImageDimensions::new(2, 3));
        assert_eq!(red_values(&rotated), vec![4, 1, 5, 2, 6, 3]);
        Ok(())
    }

    #[test]
    fn orientation_8_rotates_270_cw_and_swaps_dimensions() -> Result<(), Box<dyn std::error::Error>>
    {
        // 270 deg CW (90 deg CCW) -> (2x3):
        // 3 6
        // 2 5
        // 1 4
        let rotated = apply_orientation(sample_3x2()?, 8);
        assert_eq!(rotated.dimensions, ImageDimensions::new(2, 3));
        assert_eq!(red_values(&rotated), vec![3, 6, 2, 5, 1, 4]);
        Ok(())
    }

    #[test]
    fn orientation_3_rotates_180_degrees() -> Result<(), Box<dyn std::error::Error>> {
        let rotated = apply_orientation(sample_3x2()?, 3);
        assert_eq!(rotated.dimensions, ImageDimensions::new(3, 2));
        assert_eq!(red_values(&rotated), vec![6, 5, 4, 3, 2, 1]);
        Ok(())
    }

    #[test]
    fn orientation_1_is_identity() -> Result<(), Box<dyn std::error::Error>> {
        let img = sample_3x2()?;
        let rotated = apply_orientation(img, 1);
        assert_eq!(rotated.dimensions, ImageDimensions::new(3, 2));
        assert_eq!(red_values(&rotated), vec![1, 2, 3, 4, 5, 6]);
        Ok(())
    }

    #[test]
    fn every_exif_orientation_matches_packed_rgba8_transform()
    -> Result<(), Box<dyn std::error::Error>> {
        let expected: [(u16, (u32, u32), [u32; 6]); 7] = [
            (2, (3, 2), [3, 2, 1, 6, 5, 4]),
            (3, (3, 2), [6, 5, 4, 3, 2, 1]),
            (4, (3, 2), [4, 5, 6, 1, 2, 3]),
            (5, (2, 3), [1, 4, 2, 5, 3, 6]),
            (6, (2, 3), [4, 1, 5, 2, 6, 3]),
            (7, (2, 3), [6, 3, 5, 2, 4, 1]),
            (8, (2, 3), [3, 6, 2, 5, 1, 4]),
        ];
        let source_rgba: Vec<u8> = (1_u8..=6)
            .flat_map(|v| [v, v.saturating_mul(10), 255 - v, 200])
            .collect();

        for (orientation, dims, values) in expected {
            let src = sample_3x2()?;
            let transformed = apply_orientation(
                LinearImageF16 {
                    as_shot_temperature_k: Some(4200.0),
                    ..src
                },
                orientation,
            );
            assert_eq!(transformed.dimensions, ImageDimensions::new(dims.0, dims.1));
            assert_eq!(red_values(&transformed), values);
            assert_eq!(transformed.as_shot_temperature_k, Some(4200.0));

            let (rgba_dims, rgba) = apply_orientation_rgba8(
                ImageDimensions::new(3, 2),
                source_rgba.clone(),
                orientation,
            );
            assert_eq!(rgba_dims, ImageDimensions::new(dims.0, dims.1));
            let reds: Vec<u32> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from(p[0]))
                .collect();
            assert_eq!(reds, values.to_vec());
            assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 200));
        }
        Ok(())
    }

    #[test]
    fn invalid_orientation_inputs_are_left_untouched() -> Result<(), Box<dyn std::error::Error>> {
        let linear = apply_orientation(sample_3x2()?, 9);
        assert_eq!(linear.dimensions, ImageDimensions::new(3, 2));
        assert_eq!(red_values(&linear), vec![1, 2, 3, 4, 5, 6]);

        let rgba = vec![10_u8, 20, 30, 40];
        for orientation in [1, 9, 0, u16::MAX] {
            let (dims, bytes) =
                apply_orientation_rgba8(ImageDimensions::new(1, 1), rgba.clone(), orientation);
            assert_eq!(dims, ImageDimensions::new(1, 1));
            assert_eq!(bytes, rgba);
        }
        let (dims, bytes) = apply_orientation_rgba8(ImageDimensions::new(2, 2), rgba.clone(), 6);
        assert_eq!(dims, ImageDimensions::new(2, 2));
        assert_eq!(bytes, rgba);
        Ok(())
    }
}
