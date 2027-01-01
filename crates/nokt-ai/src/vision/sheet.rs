//! Bounded 2x2 comparison for a single-image vision endpoint.
use super::{SNAPSHOT_JPEG_QUALITY, VisionSnapshot, encode_jpeg};
use crate::AiError;
use nokt_color::preview_transform::{PreviewError, PreviewRequest, render_preview_cancellable};
use nokt_types::{EditParams, ImageDimensions};

/// Measurements of the actual tile before compression. Fixed luma intervals
/// make missing color evidence explicit instead of treating it as neutral.
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct TileStats {
    luma_p10_p50_p90: [u8; 3],
    mean_red_minus_blue: [Option<i16>; 3],
    mean_chroma_rgb_range: [Option<u8>; 3],
    any_high_clip_percent: f32,
    black_clip_percent: f32,
}

impl TileStats {
    pub(super) fn measure(rgb: &[u8]) -> Self {
        let mut hist = [0usize; 256];
        let mut count = [0i64; 3];
        let mut chroma = [0i64; 3];
        let mut sums = [0i64; 3];
        let mut high = 0;
        let mut low = 0;
        for px in rgb.as_chunks::<3>().0 {
            let (r, g, b) = (usize::from(px[0]), usize::from(px[1]), usize::from(px[2]));
            let y = (2126 * r + 7152 * g + 722 * b + 5000) / 10000;
            hist[y] += 1;
            let max = r.max(g).max(b);
            high += usize::from(max >= 254);
            low += usize::from(max <= 1);
            if (8..=247).contains(&y) {
                let band = usize::from(y >= 85) + usize::from(y >= 170);
                count[band] += 1;
                chroma[band] += (max - r.min(g).min(b)) as i64;
                sums[band] += r as i64 - b as i64;
            }
        }
        let n = (rgb.len() / 3).max(1);
        let pct = |v: usize| (v as f32 * 10000.0 / n as f32).round() / 100.0;
        let luma_p10_p50_p90 = [1, 5, 9].map(|q| {
            let mut seen = 0;
            hist.iter()
                .position(|v| {
                    seen += v;
                    seen * 10 >= n * q
                })
                .unwrap_or(255) as u8
        });
        Self {
            luma_p10_p50_p90,
            mean_red_minus_blue: std::array::from_fn(|i| {
                (count[i] > 0).then(|| (sums[i] as f64 / count[i] as f64).round() as i16)
            }),
            mean_chroma_rgb_range: std::array::from_fn(|i| {
                (count[i] > 0).then(|| (chroma[i] as f64 / count[i] as f64).round() as u8)
            }),
            any_high_clip_percent: pct(high),
            black_clip_percent: pct(low),
        }
    }
}

pub fn render_sheet(
    input: &PreviewRequest<'_>,
    looks: [&EditParams; 3],
    reference: Option<&super::StyleReference>,
    cancel: &dyn Fn() -> bool,
) -> Result<(VisionSnapshot, [TileStats; 4]), AiError> {
    let edge = input.max_long_edge.min(2048) / 2;
    if edge == 0 {
        return Err(AiError::Config(
            "comparison needs at least two pixels".into(),
        ));
    }
    let mut stats = [TileStats::default(); 4];
    let mut rgb = Vec::new();
    let mut dims = ImageDimensions::new(0, 0);
    for (index, params) in [input.params, looks[0], looks[1], looks[2]]
        .into_iter()
        .enumerate()
    {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        let tile = render_preview_cancellable(
            &PreviewRequest {
                params,
                max_long_edge: edge,
                ..*input
            },
            cancel,
        )
        .map_err(|err| match err {
            PreviewError::Cancelled => AiError::Cancelled,
            _ => AiError::Io(err.to_string()),
        })?;
        let size = ImageDimensions::new(tile.dimensions.width * 2, tile.dimensions.height * 2);
        if index == 0 {
            dims = size;
            rgb.resize(dims.pixel_count() * 3, 0);
        }
        if size != dims {
            return Err(AiError::InvalidPatch("comparison framing changed".into()));
        }
        if index == 0
            && let Some(reference) = reference
        {
            stats[0] = reference.stats;
            reference.place(&mut rgb, dims, tile.dimensions, 0);
            continue;
        }
        stats[index] = TileStats::measure(&tile.rgb8);
        let width = tile.dimensions.width as usize * 3;
        let top = index / 2 * tile.dimensions.height as usize;
        for (y, row) in tile.rgb8.chunks_exact(width).enumerate() {
            let start = ((top + y) * 2 + index % 2) * width;
            rgb[start..start + width].copy_from_slice(row);
        }
    }
    Ok((
        VisionSnapshot {
            dimensions: dims,
            long_edge: dims.width.max(dims.height),
            jpeg: encode_jpeg(dims, &rgb, SNAPSHOT_JPEG_QUALITY)?,
        },
        stats,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;
    use nokt_types::WorkingColorSpace;
    #[test]
    fn tonal_bands_do_not_infer_cast_from_clipped_black_or_white() {
        let stats = TileStats::measure(&[0, 0, 0, 255, 255, 255, 20, 30, 50, 218, 200, 180]);
        assert_eq!(stats.mean_red_minus_blue, [Some(-30), None, Some(38)]);
        assert_eq!(stats.mean_chroma_rgb_range, [Some(30), None, Some(38)]);
        assert_eq!(stats.black_clip_percent, 25.0);
        assert_eq!(stats.any_high_clip_percent, 25.0);
    }

    #[test]
    fn one_bounded_jpeg_contains_input_and_looks_in_reading_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let pixels = vec![[f16::from_f32(0.08); 4]; 96 * 64];
        let p = EditParams::neutral();
        let looks = [1.0, 2.0, 3.0].map(|exposure| EditParams {
            exposure,
            ..p.clone()
        });
        let req = PreviewRequest {
            dimensions: ImageDimensions::new(96, 64),
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &p,
            lut: None,
            max_long_edge: 129,
        };
        let refs = looks.each_ref();
        assert!(matches!(
            render_sheet(&req, refs, None, &|| true),
            Err(AiError::Cancelled)
        ));
        let (sheet, stats) = render_sheet(&req, refs, None, &|| false)?;
        assert!(
            stats
                .windows(2)
                .all(|w| w[0].luma_p10_p50_p90[1] < w[1].luma_p10_p50_p90[1])
        );
        assert_eq!(sheet.long_edge, 128);
        let img = image::load_from_memory(&sheet.jpeg)?.to_rgb8();
        let samples = [(1, 1), (3, 1), (1, 3), (3, 3)]
            .map(|(x, y)| img.get_pixel(x * img.width() / 4, y * img.height() / 4)[0]);
        assert!(samples.windows(2).all(|pair| pair[0] < pair[1]));
        Ok(())
    }

    #[test]
    fn portrait_reference_is_centered_and_only_replaces_input_in_review()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::vision::{StyleReference, render_pair};
        let pixels = vec![[f16::from_f32(0.12); 4]; 96 * 64];
        let p = EditParams::neutral();
        let req = PreviewRequest {
            dimensions: ImageDimensions::new(96, 64),
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &p,
            lut: None,
            max_long_edge: 192,
        };
        let bright = EditParams {
            exposure: 2.,
            ..p.clone()
        };
        let portrait = PreviewRequest {
            dimensions: ImageDimensions::new(64, 96),
            params: &bright,
            ..req
        };
        let pin = StyleReference::render(&portrait, &|| false)?;
        assert!(matches!(
            render_pair(&req, &pin, &|| true),
            Err(AiError::Cancelled)
        ));
        let pair = render_pair(&req, &pin, &|| false)?;
        let img = image::load_from_memory(&pair.jpeg)?.to_rgb8();
        assert_eq!(img.dimensions(), (192, 64));
        assert!(img[(144, 32)][0] > img[(48, 32)][0]);
        assert!(img[(104, 32)][0] < 5);
        let (sheet, stats) = render_sheet(&req, [&p; 3], Some(&pin), &|| false)?;
        let img = image::load_from_memory(&sheet.jpeg)?.to_rgb8();
        assert!(img[(48, 32)][0] > img[(144, 32)][0]);
        assert_eq!(stats[0].luma_p10_p50_p90, pin.stats().luma_p10_p50_p90);
        assert_eq!(stats[1].luma_p10_p50_p90, stats[3].luma_p10_p50_p90);
        Ok(())
    }
}
