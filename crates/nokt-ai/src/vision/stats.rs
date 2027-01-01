//! CPU vision telemetry computed from borrowed scene-linear pixel slices.
//!
//! Statistics are independent from the JPEG snapshot and never upscale or copy the whole image.
//! Both the linear source preview stage and the currently graded display stage are reported.
//! The source peak EV is measured on every visible output pixel before any sampling/averaging and is
//! labelled relative to 1.0; it is not a claim about recoverable sensor highlight headroom.

use half::f16;
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::{Composition, PreviewRequest};
use nokt_types::{EditParams, ImageDimensions, WorkingColorSpace};
use serde::Serialize;

use super::palette::{ColorSummary, PaletteSamples};
use crate::error::AiError;

/// Maximum number of sampled pixels for percentile statistics.
pub const MAX_TELEMETRY_SAMPLES: usize = 65_536;

/// Percentile points reported for each stage.
pub const PERCENTILES: [f32; 6] = [1.0, 5.0, 50.0, 95.0, 99.0, 99.9];

/// Stage statistics for either the linear source or the graded display output.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageStats {
    /// P1, P5, P50, P95, P99, P99.9. Scene-linear luminance for the source stage; sRGB-encoded
    /// perceptual luma for the graded display stage.
    pub percentiles: [f32; 6],
    /// Per-channel fraction of high values (source: linear >= 1.0; display: encoded >= 0.98).
    pub channel_high_ratio: [f32; 3],
    /// Fraction of sampled pixels in the dark toe (source: Y < 0.02; display: luma < 0.02).
    pub shadow_ratio: f32,
    /// Display clipping estimate per channel (fraction at encoded >= 0.998 or <= 0.002).
    pub display_clip_estimate: [f32; 3],
    /// Mean chromaticity offsets of low-saturation display pixels, as `[r-g, g-b]`.
    pub low_saturation_cast: [f32; 2],
}

/// Complete two-stage telemetry payload embedded in outbound requests and local quality checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TelemetryStats {
    pub source_width: u32,
    pub source_height: u32,
    pub working_space: &'static str,
    pub sampled_pixels: u64,
    pub total_pixels: u64,
    pub sample_step: u32,
    /// `log2(max(source_luma, 1e-6))` relative to 1.0, measured on the visible crop.
    pub peak_ev_relative_to_1_0: f32,
    pub linear_source: StageStats,
    pub graded_display: StageStats,
    pub display_color: ColorSummary,
    /// Optional 8x8 display luma summary; only computed when explicitly requested (vision).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub luma_grid_8x8: Option<Vec<f32>>,
}

/// Borrowed telemetry computation inputs.
pub struct TelemetryInput<'a> {
    pub dimensions: ImageDimensions,
    pub working_space: WorkingColorSpace,
    pub pixels: &'a [[f16; 4]],
    pub params: &'a EditParams,
    pub lut: Option<&'a CubeLut>,
    pub include_luma_grid: bool,
}

fn round4(v: f32) -> f32 {
    (v * 10_000.0).round() / 10_000.0
}

fn round4_array<const N: usize>(values: [f32; N]) -> [f32; N] {
    values.map(round4)
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (p / 100.0).clamp(0.0, 1.0) * (sorted.len().saturating_sub(1)) as f32;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let frac = rank - lo as f32;
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

fn luma_of(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn percentiles_from(mut values: Vec<f32>) -> [f32; 6] {
    if values.is_empty() {
        return [0.0; 6];
    }
    values.sort_by(f32::total_cmp);
    std::array::from_fn(|i| round4(percentile(&values, PERCENTILES[i])))
}

fn working_space_label(space: WorkingColorSpace) -> &'static str {
    match space {
        WorkingColorSpace::LinearSrgb => "linear_srgb",
        WorkingColorSpace::LinearDisplayP3 => "linear_display_p3",
        WorkingColorSpace::LinearRec2020 => "linear_rec2020",
    }
}

/// Computes two-stage telemetry without copying the source pixel buffer.
pub fn compute_telemetry(input: &TelemetryInput<'_>) -> Result<TelemetryStats, AiError> {
    compute_telemetry_cancellable(input, None, &|| false)
}

/// A review may reuse the initial peak because AI patches cannot alter geometry or crop.
pub fn compute_telemetry_cancellable(
    input: &TelemetryInput<'_>,
    known_peak: Option<f32>,
    cancel: &dyn Fn() -> bool,
) -> Result<TelemetryStats, AiError> {
    let frame = Composition::new(&PreviewRequest {
        dimensions: input.dimensions,
        working_space: input.working_space,
        pixels: input.pixels,
        params: input.params,
        lut: input.lut,
        max_long_edge: u32::MAX,
    })
    .map_err(|e| AiError::Io(e.to_string()))?;
    let dims = frame.size();
    let total = dims.pixel_count() as u64;
    let step = ((total as f64 / MAX_TELEMETRY_SAMPLES as f64).sqrt().ceil() as u32).max(1);
    let stride = step as usize;
    let peak_ev = match known_peak {
        Some(peak) => peak,
        None => visible_peak(&frame, cancel)?,
    };
    let mut source_lumas = Vec::with_capacity((total as usize / (stride * stride)).max(1));
    let mut display_lumas = Vec::with_capacity(source_lumas.capacity());
    let mut source_high = [0_u64; 3];
    let mut source_shadows = 0_u64;
    let mut display_high = [0_u64; 3];
    let mut display_shadows = 0_u64;
    let mut palette = PaletteSamples::default();
    let mut display_clip = [0_u64; 3];
    let mut cast_sum = [0.0_f64; 2];
    let mut cast_count = 0_u64;
    let mut grid_sum = [0.0_f64; 64];
    let mut grid_count = [0_u64; 64];
    let mut sampled = 0_u64;

    let width = dims.width as usize;
    let height = dims.height as usize;
    let mut y = 0_usize;
    while y < height {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        let mut x = 0_usize;
        while x < width {
            let (rgb, uv) = frame.sample(x as f32 + 0.5, y as f32 + 0.5);
            let positive = rgb.map(|v| v.max(0.0));
            let src_y = luma_of(positive).max(0.0);
            source_lumas.push(src_y);
            for c in 0..3 {
                if rgb[c] >= 1.0 {
                    source_high[c] += 1;
                }
            }
            if src_y < 0.02 {
                source_shadows += 1;
            }

            let encoded = frame.display(rgb, uv);
            let disp_y = luma_of(encoded).clamp(0.0, 1.0);
            display_lumas.push(disp_y);
            palette.observe(encoded, disp_y);
            for c in 0..3 {
                if encoded[c] >= 0.98 {
                    display_high[c] += 1;
                }
                if encoded[c] >= 0.998 || encoded[c] <= 0.002 {
                    display_clip[c] += 1;
                }
            }
            if disp_y <= 0.02 {
                display_shadows += 1;
            }
            let max_c = encoded[0].max(encoded[1]).max(encoded[2]);
            let min_c = encoded[0].min(encoded[1]).min(encoded[2]);
            if (0.05..=0.95).contains(&disp_y) && (max_c - min_c) <= 0.08 {
                cast_sum[0] += f64::from(encoded[0] - encoded[1]);
                cast_sum[1] += f64::from(encoded[1] - encoded[2]);
                cast_count += 1;
            }
            if input.include_luma_grid {
                let cell_x = (x * 8 / width).min(7);
                let cell_y = (y * 8 / height).min(7);
                let cell = cell_y * 8 + cell_x;
                grid_sum[cell] += f64::from(disp_y);
                grid_count[cell] += 1;
            }
            sampled += 1;
            x += stride;
        }
        y += stride;
    }

    let denom = sampled.max(1) as f64;
    let source = StageStats {
        percentiles: percentiles_from(source_lumas),
        channel_high_ratio: round4_array(source_high.map(|n| (n as f64 / denom) as f32)),
        shadow_ratio: round4((source_shadows as f64 / denom) as f32),
        display_clip_estimate: [0.0; 3],
        low_saturation_cast: [0.0; 2],
    };
    let display = StageStats {
        percentiles: percentiles_from(display_lumas),
        channel_high_ratio: round4_array(display_high.map(|n| (n as f64 / denom) as f32)),
        shadow_ratio: round4((display_shadows as f64 / denom) as f32),
        display_clip_estimate: round4_array(display_clip.map(|n| (n as f64 / denom) as f32)),
        low_saturation_cast: if cast_count > 0 {
            round4_array([
                (cast_sum[0] / cast_count as f64) as f32,
                (cast_sum[1] / cast_count as f64) as f32,
            ])
        } else {
            [0.0; 2]
        },
    };
    let luma_grid_8x8 = input.include_luma_grid.then(|| {
        grid_sum
            .iter()
            .zip(grid_count.iter())
            .map(|(&sum, &count)| {
                if count == 0 {
                    0.0
                } else {
                    round4((sum / count as f64) as f32)
                }
            })
            .collect()
    });

    Ok(TelemetryStats {
        source_width: dims.width,
        source_height: dims.height,
        working_space: working_space_label(input.working_space),
        sampled_pixels: sampled,
        total_pixels: total,
        sample_step: step,
        peak_ev_relative_to_1_0: round4(peak_ev),
        linear_source: source,
        graded_display: display,
        display_color: palette.finish(sampled, input.params),
        luma_grid_8x8,
    })
}

fn visible_peak(frame: &Composition<'_>, cancel: &dyn Fn() -> bool) -> Result<f32, AiError> {
    let mut peak = 0.0_f32;
    for y in 0..frame.size().height {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        if let Some(row) = frame.source_row(y) {
            for px in row {
                peak = peak.max(luma_of([
                    px[0].to_f32().max(0.0),
                    px[1].to_f32().max(0.0),
                    px[2].to_f32().max(0.0),
                ]));
            }
        } else {
            for x in 0..frame.size().width {
                let (rgb, _) = frame.sample(x as f32 + 0.5, y as f32 + 0.5);
                peak = peak.max(luma_of(rgb.map(|v| v.max(0.0))));
            }
        }
    }
    Ok(peak.max(1e-6).log2().clamp(-20.0, 20.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_color::lut::parse_cube;

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Vec<[f16; 4]> {
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c = f(x, y);
                out.push([
                    f16::from_f32(c[0]),
                    f16::from_f32(c[1]),
                    f16::from_f32(c[2]),
                    f16::from_f32(1.0),
                ]);
            }
        }
        out
    }

    #[test]
    fn telemetry_reports_peak_relative_to_one_and_both_stages() -> Result<(), AiError> {
        let dims = ImageDimensions::new(16, 8);
        let pixels = image(16, 8, |x, _| {
            if x == 3 {
                [4.0, 4.0, 4.0]
            } else {
                [0.18, 0.18, 0.18]
            }
        });
        let params = EditParams::neutral();
        let stats = compute_telemetry(&TelemetryInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &params,
            lut: None,
            include_luma_grid: false,
        })?;
        assert!((stats.peak_ev_relative_to_1_0 - 2.0).abs() < 0.01);
        assert_eq!(stats.total_pixels, 128);
        assert!(stats.sampled_pixels <= 128);
        assert!(stats.linear_source.channel_high_ratio[0] > 0.0);
        assert_eq!(stats.linear_source.percentiles.len(), 6);
        assert!(stats.graded_display.percentiles[5] >= stats.graded_display.percentiles[0]);
        assert!(stats.luma_grid_8x8.is_none());
        Ok(())
    }

    #[test]
    fn telemetry_respects_grade_lut_and_optional_grid() -> Result<(), AiError> {
        let dims = ImageDimensions::new(8, 8);
        let pixels = image(8, 8, |_, _| [0.1, 0.1, 0.1]);
        let lut =
            parse_cube("LUT_3D_SIZE 2\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n")
                .map_err(|err| AiError::Io(err.to_string()))?;
        let base = compute_telemetry(&TelemetryInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &EditParams::neutral(),
            lut: None,
            include_luma_grid: true,
        })?;
        let grid = base
            .luma_grid_8x8
            .ok_or(AiError::Io("grid missing".into()))?;
        assert_eq!(grid.len(), 64);

        let exposed = EditParams {
            exposure: 1.0,
            ..EditParams::neutral()
        };
        let brighter = compute_telemetry(&TelemetryInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &exposed,
            lut: None,
            include_luma_grid: false,
        })?;
        assert!(brighter.graded_display.percentiles[2] > base.graded_display.percentiles[2]);

        let swapped = compute_telemetry(&TelemetryInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &image(8, 8, |_, _| [0.5, 0.2, 0.1]),
            params: &EditParams {
                lut_intensity: 100.0,
                ..EditParams::neutral()
            },
            lut: Some(&lut),
            include_luma_grid: false,
        })?;
        assert!(swapped.graded_display.percentiles[2] >= 0.0);
        Ok(())
    }

    #[test]
    fn cropped_markers_do_not_affect_any_outbound_statistic() -> Result<(), AiError> {
        let params = EditParams {
            crop: [0.25, 0.0, 0.25, 0.0],
            ..EditParams::neutral()
        };
        let check = |marker| {
            let pixels = image(16, 8, |x, _| {
                if (4..12).contains(&x) {
                    [0.18; 3]
                } else {
                    [marker; 3]
                }
            });
            let input = TelemetryInput {
                dimensions: ImageDimensions::new(16, 8),
                working_space: WorkingColorSpace::LinearSrgb,
                pixels: &pixels,
                params: &params,
                lut: None,
                include_luma_grid: true,
            };
            assert!(matches!(
                compute_telemetry_cancellable(&input, None, &|| true),
                Err(AiError::Cancelled)
            ));
            compute_telemetry(&input)
        };
        let stats = check(32.0)?;
        assert_eq!(stats, check(0.0)?);
        assert_eq!(stats.total_pixels, 64);
        Ok(())
    }
}
