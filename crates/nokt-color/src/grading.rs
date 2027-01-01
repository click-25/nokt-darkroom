//! Complete 9-stage scene-linear 16-bit color grading & parametric local mask mathematics.
//!
//! Every formula here is mirrored 1:1 by `crates/nokt-gpu/shaders/develop.wgsl` and
//! `display_transform.wgsl` so headless GPU regression tests verify exact pixel parity.

use nokt_types::ToneCurveParams;

use crate::{
    ControlPoint, DevelopUniforms, MIDDLE_GRAY_PIVOT, MaskUniforms, ToneCurve, linear_luma,
    srgb_to_linear_rgb,
};

mod hsl;
pub use hsl::HSL_BAND_CENTERS_DEG;
use hsl::hsl_adjustment;

/// Curated Tone Curve presets for rapid darkroom workflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurvePreset {
    Linear,
    MediumContrast,
    StrongContrast,
    FadedMatte,
}

impl CurvePreset {
    /// Returns the 5-zone [`ToneCurveParams`] for this preset.
    #[must_use]
    pub const fn params(self) -> ToneCurveParams {
        match self {
            Self::Linear => ToneCurveParams::identity(),
            Self::MediumContrast => ToneCurveParams {
                blacks: 0.0,
                shadows: -22.0,
                midtones: 0.0,
                highlights: 20.0,
                whites: 0.0,
            },
            Self::StrongContrast => ToneCurveParams {
                blacks: 0.0,
                shadows: -48.0,
                midtones: 0.0,
                highlights: 44.0,
                whites: 0.0,
            },
            Self::FadedMatte => ToneCurveParams {
                blacks: 38.0,
                shadows: -12.0,
                midtones: 6.0,
                highlights: 14.0,
                whites: -24.0,
            },
        }
    }
}

/// Converts 5-zone [`ToneCurveParams`] into the 5 monotone `[0, 1]` Y control coordinates
/// anchored at `x = [0.0, 0.25, 0.50, 0.75, 1.0]`.
#[must_use]
pub fn tone_curve_knot_ys(params: ToneCurveParams) -> [f32; 5] {
    let p = params.clamped();
    let y0 = (p.blacks * 0.0020).clamp(0.0, 0.22);
    let y1 = (0.25 + p.shadows * 0.0018).clamp(y0 + 0.02, 0.48);
    let y2 = (0.50 + p.midtones * 0.0020).clamp(y1 + 0.02, 0.84);
    let y3 = (0.75 + p.highlights * 0.0018).clamp(y2 + 0.02, 0.98);
    let y4 = (1.0 + p.whites * 0.0020).clamp(y3 + 0.01, 1.0);
    [y0, y1, y2, y3, y4]
}

/// Converts a normalized vertical drag coordinate `y_norm` (`0.0` bottom .. `1.0` top) on the
/// tone curve graph back into the corresponding `[-100.0, 100.0]` slider offset for `knot_index`
/// (`0=Blacks, 1=Shadows, 2=Midtones, 3=Highlights, 4=Whites`).
#[must_use]
pub fn curve_offset_from_knot_y(knot_index: usize, y_norm: f32) -> f32 {
    let y = if y_norm.is_finite() {
        y_norm.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let raw = match knot_index {
        0 => y / 0.0020,
        1 => (y - 0.25) / 0.0018,
        2 => (y - 0.50) / 0.0020,
        3 => (y - 0.75) / 0.0018,
        4 => (y - 1.00) / 0.0020,
        _ => 0.0,
    };
    raw.clamp(-100.0, 100.0)
}

/// Builds a monotone Fritsch-Carlson [`ToneCurve`] from 5-zone [`ToneCurveParams`].
#[must_use]
pub fn build_tone_curve(params: ToneCurveParams) -> ToneCurve {
    if params.is_identity() {
        return ToneCurve::identity();
    }
    let ys = tone_curve_knot_ys(params);
    ToneCurve::from_points(vec![
        ControlPoint::new(0.00, ys[0]),
        ControlPoint::new(0.25, ys[1]),
        ControlPoint::new(0.50, ys[2]),
        ControlPoint::new(0.75, ys[3]),
        ControlPoint::new(1.00, ys[4]),
    ])
}

/// Converts a hue angle in degrees `[0, 360]` into a luminance-normalized linear sRGB tint
/// multiplier suitable for exposure-neutral Split Toning.
#[must_use]
pub fn split_toning_tint_rgb(hue_deg: f32) -> [f32; 3] {
    let h = hue_deg.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let srgb = if h < 1.0 {
        [1.0, x, 0.0]
    } else if h < 2.0 {
        [x, 1.0, 0.0]
    } else if h < 3.0 {
        [0.0, 1.0, x]
    } else if h < 4.0 {
        [0.0, x, 1.0]
    } else if h < 5.0 {
        [x, 0.0, 1.0]
    } else {
        [1.0, 0.0, x]
    };

    let lin = srgb_to_linear_rgb(srgb);
    let soft = [
        0.45 + 0.55 * lin[0],
        0.45 + 0.55 * lin[1],
        0.45 + 0.55 * lin[2],
    ];
    let luma = linear_luma(soft).max(1e-5);
    [soft[0] / luma, soft[1] / luma, soft[2] / luma]
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() <= 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Computes exposure-invariant HSV hue in degrees `[0, 360)` and normalized saturation `[0, 1]`.
#[must_use]
pub fn rgb_hue_deg_and_sat(rgb: [f32; 3]) -> (f32, f32) {
    let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
    let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
    let delta = max_c - min_c;
    if max_c <= 1e-6 || delta <= 1e-6 {
        return (0.0, 0.0);
    }

    let sat = (delta / max_c).clamp(0.0, 1.0);
    let mut hue = if (max_c - rgb[0]).abs() <= 1e-7 {
        ((rgb[1] - rgb[2]) / delta).rem_euclid(6.0)
    } else if (max_c - rgb[1]).abs() <= 1e-7 {
        (rgb[2] - rgb[0]) / delta + 2.0
    } else {
        (rgb[0] - rgb[1]) / delta + 4.0
    };
    hue *= 60.0;
    if hue < 0.0 {
        hue += 360.0;
    }
    (hue, sat)
}

/// Rotates linear RGB around the achromatic `(1, 1, 1)` axis using Rodrigues' rotation formula.
#[must_use]
fn rotate_hue_linear(rgb: [f32; 3], angle_rad: f32) -> [f32; 3] {
    if angle_rad.abs() <= 1e-6 {
        return rgb;
    }
    let c = angle_rad.cos();
    let s = angle_rad.sin();
    let k = 0.577_350_27_f32;
    let dot_kv = k * (rgb[0] + rgb[1] + rgb[2]);
    let cross = [
        k * (rgb[2] - rgb[1]),
        k * (rgb[0] - rgb[2]),
        k * (rgb[1] - rgb[0]),
    ];
    let one_minus_c = 1.0 - c;
    [
        (rgb[0] * c + cross[0] * s + k * dot_kv * one_minus_c).max(0.0),
        (rgb[1] * c + cross[1] * s + k * dot_kv * one_minus_c).max(0.0),
        (rgb[2] * c + cross[2] * s + k * dot_kv * one_minus_c).max(0.0),
    ]
}

#[inline]
fn sample_curve_lut(uniforms: &DevelopUniforms, x: f32) -> f32 {
    let clamped = x.clamp(0.0, 1.0);
    let scaled = clamped * 255.0;
    let i0 = (scaled.floor() as usize).min(255);
    let i1 = (i0 + 1).min(255);
    let frac = scaled - i0 as f32;
    let v0 = uniforms.curve_lut[i0 / 4][i0 % 4];
    let v1 = uniforms.curve_lut[i1 / 4][i1 % 4];
    v0 + (v1 - v0) * frac
}

#[inline]
fn apply_tone_curve_channel(linear_val: f32, uniforms: &DevelopUniforms) -> f32 {
    let v = linear_val.max(0.0);
    let top_slope = uniforms.grading_flags[3];
    let white_linear = uniforms.split_meta[2];
    if v > 1.0 {
        return (white_linear + (v - 1.0) * top_slope).max(0.0);
    }
    let perceptual = v.powf(1.0 / 2.2);
    let mapped = sample_curve_lut(uniforms, perceptual);
    mapped.max(0.0).powf(2.2)
}

mod groups;
mod local;
pub use local::{coverage, eval_mask_alpha};
// Oklab D65. Signed cube roots allow extended linear RGB outside the display gamut.
fn perceptual_mix(rgb: [f32; 3], angle: f32, scale: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171885 * g + 0.6299787 * b).cbrt();
    let light = 0.21045426 * l + 0.7936178 * m - 0.004072047 * s;
    let a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let b = 0.025904037 * l + 0.78277177 * m - 0.80867577 * s;
    let (sin, cos) = angle.sin_cos();
    let (a, b) = ((a * cos - b * sin) * scale, (a * sin + b * cos) * scale);
    let l = (light + 0.39633778 * a + 0.21580376 * b).powi(3);
    let m = (light - 0.105561346 * a - 0.06385417 * b).powi(3);
    let s = (light - 0.08948418 * a - 1.2914855 * b).powi(3);
    [
        4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
        -1.268438 * l + 2.6097574 * m - 0.3413194 * s,
        -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
    ]
}

fn luma_contrast(rgb: [f32; 3], pivot: f32, slope: f32) -> [f32; 3] {
    let y = linear_luma(rgb).max(1e-6);
    let gain = (y / pivot).powf(slope - 1.);
    rgb.map(|c| c * gain)
}

/// Evaluates the full 9-stage 16-bit scene-linear grading pipeline at center UV `(0.5, 0.5)`.
#[must_use]
pub fn evaluate_develop_linear(linear_rgb: [f32; 3], uniforms: &DevelopUniforms) -> [f32; 3] {
    evaluate_develop_linear_at_uv(linear_rgb, [0.5, 0.5], uniforms)
}

/// Evaluates the full 9-stage 16-bit scene-linear grading pipeline at normalized pixel `uv` in
/// `[0.0, 1.0]^2`. Mirrors `develop.wgsl` pixel-for-pixel.
#[must_use]
pub fn evaluate_develop_linear_at_uv(
    linear_rgb: [f32; 3],
    uv: [f32; 2],
    uniforms: &DevelopUniforms,
) -> [f32; 3] {
    crate::retouch::finish(
        before_lut(linear_rgb, linear_rgb, uv, uniforms, |settings| {
            let luma = linear_luma(linear_rgb);
            crate::detail::finishing_luma(settings, [0, 0], [1, 1], luma, &|_, _| (linear_rgb, 1.))
                - luma
        }),
        uv,
        uniforms,
    )
}

pub(crate) fn before_lut(
    linear_rgb: [f32; 3],
    original: [f32; 3],
    uv: [f32; 2],
    uniforms: &DevelopUniforms,
    local_detail: impl Fn([f32; 3]) -> f32,
) -> [f32; 3] {
    // Stage 1: White Balance & Exposure (Scene-Linear)
    let wb = [
        uniforms.wb_and_exposure[0],
        uniforms.wb_and_exposure[1],
        uniforms.wb_and_exposure[2],
    ];
    let exp_gain = uniforms.wb_and_exposure[3];
    let wide = uniforms.mask_meta[2] > 0.5;
    let floor = if wide { -65504.0 } else { 0.0 };
    let mut rgb = [
        (linear_rgb[0] * wb[0] * exp_gain).max(floor),
        (linear_rgb[1] * wb[1] * exp_gain).max(floor),
        (linear_rgb[2] * wb[2] * exp_gain).max(floor),
    ];

    // Stage 2: HDR Tone Recovery (Highlights, Shadows, Whites, Blacks)
    let highlights = uniforms.tone_basic[2];
    let shadows = uniforms.tone_basic[3];
    let whites = uniforms.tone_range[0];
    let blacks = uniforms.tone_range[1];
    if highlights.abs() > 1e-6 || shadows.abs() > 1e-6 || whites.abs() > 1e-6 || blacks.abs() > 1e-6
    {
        let luma = linear_luma(rgb).max(0.0);
        let t = (luma / (luma + 0.18)).clamp(0.0, 1.0);
        let w_shd = smoothstep(0.58, 0.05, t);
        let w_hgh = smoothstep(0.42, 0.92, t);
        let w_wht = smoothstep(0.25, 0.98, t);
        let w_blk = smoothstep(0.38, 0.0, t);

        let total_ev = shadows * 1.8 * w_shd
            + highlights * 2.0 * w_hgh
            + whites * 1.2 * w_wht
            + blacks * 1.6 * w_blk;
        let gain = 2.0_f32.powf(total_ev);
        let toe_lift = if blacks > 0.0 {
            blacks * 0.012 * w_blk * w_blk
        } else {
            0.0
        };
        for c in &mut rgb {
            *c = (*c * gain + toe_lift).max(floor);
        }
    }

    // Stage 3: Scene-Linear Contrast around 18% Middle Gray
    let slope = uniforms.tone_basic[0];
    let pivot = uniforms.tone_basic[1];
    if (slope - 1.0).abs() > 1e-6 {
        if wide {
            rgb = luma_contrast(rgb, pivot, slope);
        } else {
            for c in &mut rgb {
                *c = if *c <= 0.0 {
                    0.0
                } else {
                    pivot * (*c / pivot).powf(slope)
                };
            }
        }
    }
    // Stage 4: Monotone Cubic Tone Curve (256-entry LUT + HDR extrapolation)
    if uniforms.grading_flags[2] > 0.5 {
        if wide {
            let y = linear_luma(rgb).max(0.);
            let black = apply_tone_curve_channel(0., uniforms);
            let gain = (apply_tone_curve_channel(y, uniforms) - black) / y.max(1e-6);
            rgb = rgb.map(|c| black + c * gain);
        } else {
            for c in &mut rgb {
                *c = apply_tone_curve_channel(*c, uniforms);
            }
        }
    }

    rgb = crate::channel::apply(rgb, &uniforms.channels);
    // Stage 5: 8-Band HSL Color Mixer
    if uniforms.split_meta[1] > 0.5 {
        let (hue_deg, sat) = rgb_hue_deg_and_sat(rgb);
        let chroma_mask = smoothstep(0.02, 0.14, sat);
        if sat > 0. {
            let [hue, saturation, luminance] = hsl_adjustment(hue_deg, &uniforms.hsl_bands);
            let hue_rad = hue * chroma_mask;
            let sat_delta = saturation * chroma_mask;
            let lum_delta = luminance * hsl::luminance_weight(rgb);

            if wide {
                if hue_rad.abs() > 1e-6 || sat_delta.abs() > 1e-6 {
                    rgb = perceptual_mix(rgb, hue_rad, (1. + sat_delta).max(0.));
                }
            } else {
                if hue_rad.abs() > 1e-6 {
                    rgb = rotate_hue_linear(rgb, hue_rad);
                }
                if sat_delta.abs() > 1e-6 {
                    let luma = linear_luma(rgb);
                    let scale = (1.0 + sat_delta).max(0.0);
                    for c in &mut rgb {
                        *c = mix(luma, *c, scale).max(floor);
                    }
                }
            }
            if lum_delta.abs() > 1e-6 {
                let lum_gain = 2.0_f32.powf(lum_delta * 1.2);
                for c in &mut rgb {
                    *c = (*c * lum_gain).max(floor);
                }
            }
        }
    }

    // Stage 6: Smart Vibrance, Global Saturation & Monochrome (B&W)
    let vibrance = uniforms.tone_range[2];
    let saturation = uniforms.tone_range[3];
    if vibrance.abs() > 1e-6 || saturation.abs() > 1e-6 {
        let (hue_deg, sat) = rgb_hue_deg_and_sat(rgb);
        let skin_dist = ((hue_deg - 28.0).abs()).min(360.0 - (hue_deg - 28.0).abs());
        let skin_weight = smoothstep(26.0, 6.0, skin_dist);
        let skin_protect = 1.0 - 0.55 * skin_weight;
        let vib_scale = (1.0 + vibrance * (1.0 - sat) * skin_protect).max(0.0);
        let total_sat = ((1.0 + saturation) * vib_scale).max(0.0);
        if wide {
            rgb = perceptual_mix(rgb, 0., total_sat);
        } else {
            let luma = linear_luma(rgb);
            for c in &mut rgb {
                *c = mix(luma, *c, total_sat).max(floor);
            }
        }
    }
    if uniforms.grading_flags[0] > 0.5 {
        let bw = linear_luma(rgb).max(0.0);
        rgb = [bw, bw, bw];
    }

    // Stage 7: Three-Way Split Toning / Color Grading
    let shd_strength = uniforms.split_shadows[3];
    let hgh_strength = uniforms.split_highlights[3];
    let mid_strength = uniforms.split_midtones[3];
    let shd_lum = uniforms.split_luminance[0];
    let mid_lum = uniforms.split_luminance[1];
    let hgh_lum = uniforms.split_luminance[2];
    if shd_strength > 1e-5
        || mid_strength > 1e-5
        || hgh_strength > 1e-5
        || shd_lum.abs() > 1e-6
        || mid_lum.abs() > 1e-6
        || hgh_lum.abs() > 1e-6
    {
        let luma = linear_luma(rgb).max(0.0);
        let t = (luma / (luma + 0.18)).clamp(0.0, 1.0);
        let pivot = uniforms.split_meta[0];
        let shd_w = smoothstep((pivot + 0.25).min(1.0), (pivot - 0.25).max(0.0), t);
        let hgh_w = smoothstep((pivot - 0.25).max(0.0), (pivot + 0.25).min(1.0), t);
        let mid_w = 1.0 - (shd_w - hgh_w).abs();
        let lum_gain = 2.0_f32.powf(shd_lum * shd_w + mid_lum * mid_w + hgh_lum * hgh_w);

        for (i, ch) in rgb.iter_mut().enumerate() {
            let s_mult = mix(1.0, uniforms.split_shadows[i], shd_w * shd_strength);
            let m_mult = mix(1.0, uniforms.split_midtones[i], mid_w * mid_strength);
            let h_mult = mix(1.0, uniforms.split_highlights[i], hgh_w * hgh_strength);
            *ch = (*ch * s_mult * m_mult * h_mult * lum_gain).max(floor);
        }
    }

    // Stage 8: Each group applies its adjustment just once.
    groups::apply(uniforms, rgb, original, uv, &local_detail)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "grading_tests.rs"]
mod extra_tests;
