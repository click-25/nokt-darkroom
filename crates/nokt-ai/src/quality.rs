//! Local quality assessment for an adjusted result.
//!
//! The assessment simulates the adjusted result locally and compares it with the pre-AI
//! baseline. Warnings are relative to the baseline so intentionally dark, silhouette, or
//! high-key photographs are not pushed toward a uniform brightness target.

use half::f16;
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::{PreviewError, PreviewRequest, render_preview_cancellable};
use nokt_types::{EditParams, ImageDimensions, WorkingColorSpace};

use crate::error::AiError;

const ASSESSMENT_LONG_EDGE: u32 = 96;

/// Severity of a local quality hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityHintSeverity {
    Info,
    Warning,
}

/// Stable hint category; L4 localizes the human-readable message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityHintKind {
    HighlightClipping,
    ShadowCrush,
    ChannelClipping,
    ColorCast,
    ParamsAtLimit,
    LargeExposureShift,
}

/// One structured quality hint.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityHint {
    pub severity: QualityHintSeverity,
    pub kind: QualityHintKind,
    /// Primary ratio/value associated with the hint (e.g. clipped fraction or EV delta).
    pub value: f32,
    /// Optional color channel index (0=R, 1=G, 2=B) for channel-clipping hints.
    pub channel: Option<u8>,
}

/// Local quality assessment output.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QualityAssessment {
    pub hints: Vec<QualityHint>,
    pub highlight_clip_ratio: f32,
    pub shadow_clip_ratio: f32,
    pub channel_clip_ratio: [f32; 3],
}

impl QualityAssessment {
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.hints
            .iter()
            .any(|hint| hint.severity == QualityHintSeverity::Warning)
    }
}

/// Borrowed inputs for a local quality simulation.
pub struct QualityInput<'a> {
    pub dimensions: ImageDimensions,
    pub working_space: WorkingColorSpace,
    pub pixels: &'a [[f16; 4]],
    pub base: &'a EditParams,
    pub effective: &'a EditParams,
    pub lut: Option<&'a CubeLut>,
    /// Field keys that were clamped while applying the patch.
    pub clamped_fields: &'a [String],
}

#[derive(Debug, Clone, Copy, Default)]
struct Metrics {
    highlight_any: f32,
    shadow_all: f32,
    channel_high: [f32; 3],
    cast: f32,
}

fn metrics(
    dimensions: ImageDimensions,
    working_space: WorkingColorSpace,
    pixels: &[[f16; 4]],
    params: &EditParams,
    lut: Option<&CubeLut>,
    cancel: &dyn Fn() -> bool,
) -> Result<Metrics, AiError> {
    let preview = render_preview_cancellable(
        &PreviewRequest {
            dimensions,
            working_space,
            pixels,
            params,
            lut,
            max_long_edge: ASSESSMENT_LONG_EDGE,
        },
        cancel,
    )
    .map_err(|err| match err {
        PreviewError::Cancelled => AiError::Cancelled,
        _ => AiError::Io(format!("quality preview failed: {err}")),
    })?;
    let count = preview.pixel_count().max(1);
    let mut highlight_any = 0_u64;
    let mut shadow_all = 0_u64;
    let mut channel_high = [0_u64; 3];
    let mut cast_sum = [0.0_f64; 2];
    let mut cast_count = 0_u64;
    for index in 0..count {
        let Some([r, g, b]) = preview.pixel_rgb(index) else {
            continue;
        };
        let (r, g, b) = (
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        );
        if r >= 0.995 || g >= 0.995 || b >= 0.995 {
            highlight_any += 1;
        }
        if r <= 0.005 && g <= 0.005 && b <= 0.005 {
            shadow_all += 1;
        }
        for (channel, value) in [r, g, b].into_iter().enumerate() {
            if value >= 0.995 {
                channel_high[channel] += 1;
            }
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if (0.05..=0.95).contains(&luma) && max_c - min_c <= 0.08 {
            cast_sum[0] += f64::from(r - g);
            cast_sum[1] += f64::from(g - b);
            cast_count += 1;
        }
    }
    let denom = count as f64;
    Ok(Metrics {
        highlight_any: (highlight_any as f64 / denom) as f32,
        shadow_all: (shadow_all as f64 / denom) as f32,
        channel_high: channel_high.map(|n| (n as f64 / denom) as f32),
        cast: if cast_count == 0 {
            0.0
        } else {
            ((cast_sum[0] / cast_count as f64).powi(2) + (cast_sum[1] / cast_count as f64).powi(2))
                .sqrt() as f32
        },
    })
}

fn at_limit_count(params: &EditParams) -> usize {
    let near = |v: f32, min: f32, max: f32| (v - min).abs() <= 1e-4 || (v - max).abs() <= 1e-4;
    let mut count = 0;
    count += usize::from(near(
        params.exposure,
        nokt_types::EXPOSURE_MIN,
        nokt_types::EXPOSURE_MAX,
    ));
    count += usize::from(near(
        params.temperature,
        nokt_types::TEMPERATURE_MIN,
        nokt_types::TEMPERATURE_MAX,
    ));
    for value in [
        params.tint,
        params.contrast,
        params.highlights,
        params.shadows,
        params.whites,
        params.blacks,
        params.vibrance,
        params.saturation,
        params.vignette,
    ] {
        count += usize::from(near(value, nokt_types::SLIDER_MIN, nokt_types::SLIDER_MAX));
    }
    count
}

/// Simulates both baseline and adjusted previews and produces localized-neutral hints.
pub fn assess_quality(input: &QualityInput<'_>) -> Result<QualityAssessment, AiError> {
    assess_with_baseline(input, &mut None, &|| false)
}

/// Reused only within one turn, whose source, LUT and committed baseline are immutable.
pub struct QualityBaseline(Metrics);

pub fn assess_with_baseline(
    input: &QualityInput<'_>,
    cache: &mut Option<QualityBaseline>,
    cancel: &dyn Fn() -> bool,
) -> Result<QualityAssessment, AiError> {
    let base = if let Some(saved) = cache {
        saved.0
    } else {
        let baseline = metrics(
            input.dimensions,
            input.working_space,
            input.pixels,
            input.base,
            input.lut,
            cancel,
        )?;
        *cache = Some(QualityBaseline(baseline));
        baseline
    };
    let adjusted = metrics(
        input.dimensions,
        input.working_space,
        input.pixels,
        input.effective,
        input.lut,
        cancel,
    )?;
    let mut hints = Vec::new();

    if adjusted.highlight_any > 0.08 && adjusted.highlight_any - base.highlight_any > 0.02 {
        hints.push(QualityHint {
            severity: QualityHintSeverity::Warning,
            kind: QualityHintKind::HighlightClipping,
            value: adjusted.highlight_any,
            channel: None,
        });
    }
    if adjusted.shadow_all > 0.25 && adjusted.shadow_all - base.shadow_all > 0.05 {
        hints.push(QualityHint {
            severity: QualityHintSeverity::Warning,
            kind: QualityHintKind::ShadowCrush,
            value: adjusted.shadow_all,
            channel: None,
        });
    }
    for channel in 0..3 {
        let eff = adjusted.channel_high[channel];
        let delta = eff - base.channel_high[channel];
        if eff > 0.15 && delta > 0.08 {
            hints.push(QualityHint {
                severity: QualityHintSeverity::Warning,
                kind: QualityHintKind::ChannelClipping,
                value: eff,
                channel: Some(channel as u8),
            });
            break;
        }
    }
    if adjusted.cast > 0.035 && adjusted.cast - base.cast > 0.02 {
        hints.push(QualityHint {
            severity: QualityHintSeverity::Info,
            kind: QualityHintKind::ColorCast,
            value: adjusted.cast,
            channel: None,
        });
    }
    let limit_count = at_limit_count(input.effective);
    if limit_count > at_limit_count(input.base) || !input.clamped_fields.is_empty() {
        hints.push(QualityHint {
            severity: QualityHintSeverity::Info,
            kind: QualityHintKind::ParamsAtLimit,
            value: limit_count.max(input.clamped_fields.len()) as f32,
            channel: None,
        });
    }
    let ev_delta = input.effective.exposure - input.base.exposure;
    if ev_delta.abs() >= 1.5 {
        hints.push(QualityHint {
            severity: QualityHintSeverity::Info,
            kind: QualityHintKind::LargeExposureShift,
            value: ev_delta,
            channel: None,
        });
    }
    Ok(QualityAssessment {
        hints,
        highlight_clip_ratio: adjusted.highlight_any,
        shadow_clip_ratio: adjusted.shadow_all,
        channel_clip_ratio: adjusted.channel_high,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_pixels(value: f32, w: u32, h: u32) -> Vec<[f16; 4]> {
        (0..w * h)
            .map(|_| {
                [
                    f16::from_f32(value),
                    f16::from_f32(value),
                    f16::from_f32(value),
                    f16::from_f32(1.0),
                ]
            })
            .collect()
    }

    #[test]
    fn warns_when_highlights_clip_beyond_baseline() -> Result<(), AiError> {
        let dims = ImageDimensions::new(32, 32);
        let pixels = flat_pixels(0.6, 32, 32);
        let base = EditParams::neutral();
        let hot = EditParams {
            exposure: 2.5,
            ..EditParams::neutral()
        };
        let assessment = assess_quality(&QualityInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            base: &base,
            effective: &hot,
            lut: None,
            clamped_fields: &[],
        })?;
        assert!(assessment.has_warnings());
        assert!(
            assessment
                .hints
                .iter()
                .any(|h| h.kind == QualityHintKind::HighlightClipping)
        );
        assert!(
            assessment
                .hints
                .iter()
                .any(|h| h.kind == QualityHintKind::LargeExposureShift)
        );
        Ok(())
    }

    #[test]
    fn dark_baseline_is_not_warned_just_for_being_dark() -> Result<(), AiError> {
        let dims = ImageDimensions::new(24, 24);
        let pixels = flat_pixels(0.01, 24, 24);
        let base = EditParams::neutral();
        let gentle = EditParams {
            exposure: 0.2,
            ..EditParams::neutral()
        };
        let assessment = assess_quality(&QualityInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            base: &base,
            effective: &gentle,
            lut: None,
            clamped_fields: &[],
        })?;
        assert!(!assessment.has_warnings());
        Ok(())
    }

    #[test]
    fn params_at_limit_and_clamped_fields_emit_info_hint() -> Result<(), AiError> {
        let dims = ImageDimensions::new(16, 16);
        let pixels = flat_pixels(0.18, 16, 16);
        let base = EditParams::neutral();
        let limited = EditParams {
            exposure: nokt_types::EXPOSURE_MAX,
            ..EditParams::neutral()
        };
        let assessment = assess_quality(&QualityInput {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            base: &base,
            effective: &limited,
            lut: None,
            clamped_fields: &["exposure".into()],
        })?;
        assert!(
            assessment
                .hints
                .iter()
                .any(|h| h.kind == QualityHintKind::ParamsAtLimit)
        );
        Ok(())
    }
}
