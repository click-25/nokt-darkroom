//! Fresh sRGB JPEG snapshot encoding for vision requests.
//!
//! Every snapshot is encoded from scratch at quality 82 with no inherited EXIF, ICC profile,
//! filename, or UI overlay.

use half::f16;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use nokt_color::blend::blend_edit_params;
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::{PreviewError, PreviewRequest, render_preview_cancellable};
use nokt_types::{EditParams, ImageDimensions, WorkingColorSpace};

use crate::error::AiError;

/// Default fresh-JPEG quality for vision snapshots.
pub const SNAPSHOT_JPEG_QUALITY: u8 = 82;

/// Freshly encoded vision snapshot (bytes contain only the JPEG image).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionSnapshot {
    pub dimensions: ImageDimensions,
    pub long_edge: u32,
    pub jpeg: Vec<u8>,
}

impl VisionSnapshot {
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.jpeg.len()
    }
}

/// Encodes packed RGB8 pixels as a fresh baseline JPEG with the given quality.
pub fn encode_jpeg(
    dimensions: ImageDimensions,
    rgb8: &[u8],
    quality: u8,
) -> Result<Vec<u8>, AiError> {
    if dimensions.is_empty() || rgb8.len() != dimensions.pixel_count().saturating_mul(3) {
        return Err(AiError::Io(
            "snapshot pixel buffer does not match dimensions".into(),
        ));
    }
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder
        .write_image(
            rgb8,
            dimensions.width,
            dimensions.height,
            ExtendedColorType::Rgb8,
        )
        .map_err(|err| AiError::Io(format!("JPEG encode failed: {err}")))?;
    Ok(out)
}

/// Renders a CPU analysis preview of the full composition and encodes it as a fresh JPEG.
pub fn render_vision_snapshot(
    dimensions: ImageDimensions,
    working_space: WorkingColorSpace,
    pixels: &[[f16; 4]],
    params: &EditParams,
    lut: Option<&CubeLut>,
    long_edge: u32,
    quality: u8,
) -> Result<VisionSnapshot, AiError> {
    render_snapshot_cancellable(
        &PreviewRequest {
            dimensions,
            working_space,
            pixels,
            params,
            lut,
            max_long_edge: long_edge.max(1),
        },
        quality,
        &|| false,
    )
}

pub fn render_snapshot_cancellable(
    input: &PreviewRequest<'_>,
    quality: u8,
    cancel: &dyn Fn() -> bool,
) -> Result<VisionSnapshot, AiError> {
    let preview = render_preview_cancellable(input, cancel).map_err(|err| match err {
        PreviewError::Cancelled => AiError::Cancelled,
        PreviewError::EmptyImage => AiError::Io("image dimensions are empty".into()),
        PreviewError::BufferSizeMismatch { actual, expected } => {
            AiError::Io(format!("pixel buffer mismatch: {actual} vs {expected}"))
        }
        PreviewError::InvalidLongEdge => AiError::Config("invalid snapshot long edge".into()),
    })?;
    let jpeg = encode_jpeg(preview.dimensions, &preview.rgb8, quality)?;
    Ok(VisionSnapshot {
        dimensions: preview.dimensions,
        long_edge: preview.dimensions.width.max(preview.dimensions.height),
        jpeg,
    })
}

/// Renders a small result snapshot from the source for optional refinement review.
#[allow(clippy::too_many_arguments)]
pub fn render_result_snapshot(
    dimensions: ImageDimensions,
    working_space: WorkingColorSpace,
    pixels: &[[f16; 4]],
    base: &EditParams,
    target: &EditParams,
    strength: f32,
    lut: Option<&CubeLut>,
    long_edge: u32,
) -> Result<VisionSnapshot, AiError> {
    let effective = blend_edit_params(base, target, strength);
    render_vision_snapshot(
        dimensions,
        working_space,
        pixels,
        &effective,
        lut,
        long_edge,
        SNAPSHOT_JPEG_QUALITY,
    )
}

/// Deterministic pseudo-random local color-block image (no user data) for capability tests.
#[must_use]
pub fn color_block_test_pixels(seed: u64) -> (ImageDimensions, Vec<[f16; 4]>) {
    let dims = ImageDimensions::new(192, 144);
    let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const BLOCKS_X: u32 = 4;
    const BLOCKS_Y: u32 = 3;
    let mut colors = [[0.0_f32; 3]; 12];
    for color in &mut colors {
        for channel in color.iter_mut() {
            *channel = ((next() % 256) as f32) / 255.0;
        }
    }
    // Make each block reasonably saturated so vision understanding is observable.
    for color in &mut colors {
        let max = color[0].max(color[1]).max(color[2]);
        let min = color[0].min(color[1]).min(color[2]);
        if max - min < 0.25 {
            color[0] = (color[0] + 0.45).min(1.0);
            color[2] = (color[2] * 0.4).max(0.05);
        }
    }
    let mut pixels = Vec::with_capacity(dims.pixel_count());
    for y in 0..dims.height {
        for x in 0..dims.width {
            let bx = (x * BLOCKS_X / dims.width).min(BLOCKS_X - 1) as usize;
            let by = (y * BLOCKS_Y / dims.height).min(BLOCKS_Y - 1) as usize;
            let srgb = colors[by * BLOCKS_X as usize + bx];
            let linear = nokt_color::srgb_to_linear_rgb(srgb);
            pixels.push([
                f16::from_f32(linear[0]),
                f16::from_f32(linear[1]),
                f16::from_f32(linear[2]),
                f16::from_f32(1.0),
            ]);
        }
    }
    (dims, pixels)
}

/// Encodes a local color-block test image as a fresh JPEG.
pub fn color_block_test_jpeg(seed: u64) -> Result<VisionSnapshot, AiError> {
    let (dims, pixels) = color_block_test_pixels(seed);
    render_vision_snapshot(
        dims,
        WorkingColorSpace::LinearSrgb,
        &pixels,
        &EditParams::neutral(),
        None,
        768,
        SNAPSHOT_JPEG_QUALITY,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_fresh_jpeg_without_exif_and_never_upscales() -> Result<(), AiError> {
        let dims = ImageDimensions::new(64, 32);
        let pixels: Vec<[f16; 4]> = (0..dims.pixel_count())
            .map(|i| {
                let v = f16::from_f32((i % 7) as f32 / 8.0);
                [v, v, v, f16::from_f32(1.0)]
            })
            .collect();
        let snapshot = render_vision_snapshot(
            dims,
            WorkingColorSpace::LinearSrgb,
            &pixels,
            &EditParams::neutral(),
            None,
            768,
            SNAPSHOT_JPEG_QUALITY,
        )?;
        assert_eq!(snapshot.dimensions, dims);
        assert!(snapshot.jpeg.starts_with(&[0xFF, 0xD8]));
        assert!(!snapshot.jpeg.starts_with(b"Exif"));
        // Ensure no textual filename/path markers are embedded.
        let bytes = String::from_utf8_lossy(&snapshot.jpeg);
        assert!(!bytes.contains("Exif"));
        assert!(!bytes.contains("Nokt"));
        Ok(())
    }

    #[test]
    fn color_block_test_image_is_deterministic_and_nonuniform() -> Result<(), AiError> {
        let (dims_a, pixels_a) = color_block_test_pixels(42);
        let (dims_b, pixels_b) = color_block_test_pixels(42);
        assert_eq!(dims_a, dims_b);
        assert_eq!(pixels_a, pixels_b);
        assert!(
            pixels_a
                .iter()
                .any(|p| p[0] != pixels_a[0][0] || p[2] != pixels_a[0][2])
        );
        let jpeg = color_block_test_jpeg(42)?;
        assert!(jpeg.jpeg.len() > 500);
        Ok(())
    }

    #[test]
    fn jpeg_ignores_cropped_markers_and_preview_stops_between_rows() -> Result<(), AiError> {
        let params = EditParams {
            crop: [0.25, 0., 0.25, 0.],
            ..EditParams::neutral()
        };
        let snap = |marker: f32| {
            let dimensions = ImageDimensions::new(80, 40);
            let pixels: Vec<_> = (0..dimensions.pixel_count())
                .map(|i| {
                    let value = if (20..60).contains(&(i % 80)) {
                        0.18
                    } else {
                        marker
                    };
                    [f16::from_f32(value); 4]
                })
                .collect();
            let request = PreviewRequest {
                dimensions,
                working_space: WorkingColorSpace::LinearSrgb,
                pixels: &pixels,
                params: &params,
                lut: None,
                max_long_edge: 24,
            };
            let rows = std::cell::Cell::new(0);
            let stop = || {
                rows.set(rows.get() + 1);
                rows.get() > 2
            };
            assert!(matches!(
                render_snapshot_cancellable(&request, 82, &stop),
                Err(AiError::Cancelled)
            ));
            render_snapshot_cancellable(&request, 82, &|| false)
        };
        assert_eq!(snap(0.)?.jpeg, snap(40.)?.jpeg);
        Ok(())
    }
}
