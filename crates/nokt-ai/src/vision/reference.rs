//! Style matching uses a bounded, metadata-free pair for single-image endpoints.
use super::{SNAPSHOT_JPEG_QUALITY, TileStats, VisionSnapshot, encode_jpeg};
use crate::AiError;
use image::{RgbImage, imageops};
use nokt_color::preview_transform::{PreviewError, PreviewRequest, render_preview_cancellable};
use nokt_types::ImageDimensions;

pub struct StyleReference {
    image: RgbImage,
    pub(super) stats: TileStats,
}

fn tile(input: &PreviewRequest<'_>, cancel: &dyn Fn() -> bool) -> Result<RgbImage, AiError> {
    let preview = render_preview_cancellable(
        &PreviewRequest {
            max_long_edge: input.max_long_edge.min(2048) / 2,
            ..*input
        },
        cancel,
    )
    .map_err(|err| match err {
        PreviewError::Cancelled => AiError::Cancelled,
        _ => AiError::Io(err.to_string()),
    })?;
    RgbImage::from_raw(
        preview.dimensions.width,
        preview.dimensions.height,
        preview.rgb8,
    )
    .ok_or_else(|| AiError::Io("invalid analysis buffer".into()))
}

impl StyleReference {
    pub fn render(input: &PreviewRequest<'_>, cancel: &dyn Fn() -> bool) -> Result<Self, AiError> {
        let image = tile(input, cancel)?;
        Ok(Self {
            stats: TileStats::measure(image.as_raw()),
            image,
        })
    }
    pub fn stats(&self) -> TileStats {
        self.stats
    }
    // Fit the reference inside its cell without distorting it or discarding content.
    pub(super) fn place(
        &self,
        rgb: &mut [u8],
        canvas: ImageDimensions,
        cell: ImageDimensions,
        left: u32,
    ) {
        let scale = (cell.width as f64 / self.image.width() as f64)
            .min(cell.height as f64 / self.image.height() as f64)
            .min(1.);
        let reduced;
        let img = if scale < 1. {
            let w = ((self.image.width() as f64 * scale).round() as u32).clamp(1, cell.width);
            let h = ((self.image.height() as f64 * scale).round() as u32).clamp(1, cell.height);
            reduced = imageops::thumbnail(&self.image, w, h);
            &reduced
        } else {
            &self.image
        };
        let x = left + (cell.width - img.width()) / 2;
        let y = (cell.height - img.height()) / 2;
        for (i, row) in img
            .as_raw()
            .chunks_exact(img.width() as usize * 3)
            .enumerate()
        {
            let start = ((y as usize + i) * canvas.width as usize + x as usize) * 3;
            rgb[start..start + row.len()].copy_from_slice(row);
        }
    }
}

pub fn render_pair(
    input: &PreviewRequest<'_>,
    reference: &StyleReference,
    cancel: &dyn Fn() -> bool,
) -> Result<VisionSnapshot, AiError> {
    let target = tile(input, cancel)?;
    let cell = ImageDimensions::new(target.width(), target.height());
    let dims = ImageDimensions::new(cell.width * 2, cell.height);
    let mut rgb = vec![0; dims.pixel_count() * 3];
    let stride = cell.width as usize * 3;
    for (out, row) in rgb
        .chunks_exact_mut(2 * stride)
        .zip(target.as_raw().chunks_exact(stride))
    {
        out[..stride].copy_from_slice(row);
    }
    reference.place(&mut rgb, dims, cell, cell.width);
    if cancel() {
        return Err(AiError::Cancelled);
    }
    Ok(VisionSnapshot {
        dimensions: dims,
        long_edge: dims.width.max(dims.height),
        jpeg: encode_jpeg(dims, &rgb, SNAPSHOT_JPEG_QUALITY)?,
    })
}
