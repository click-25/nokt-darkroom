//! Deterministic decoding of `Nokt Grade v0.8 MAX` raw logits & `Light Pilot v0.2` outputs
//! into native `nokt_types::EditParams` and editable `MaskLayer`s.

use nokt_color::white_balance_multipliers_relative;
use nokt_types::{
    EditParams, HslChannel, MAX_MASKS, MaskAdjustments, MaskKind, MaskLayer, TEMPERATURE_MAX,
    TEMPERATURE_MIN, TEMPERATURE_NEUTRAL,
};

use crate::patch::{FinalMaskGeometry, NewMaskDescriptor};

const LIN_ANCHORS: [(f32, f32, f32, f32); 2] = [(0.08, 0.10, 0.72, 0.68), (0.92, 0.12, 0.28, 0.68)];
const RAD_ANCHORS: [(f32, f32, f32, f32, f32); 2] = [
    (0.28, 0.30, 0.42, 0.38, -15.0),
    (0.65, 0.68, 0.46, 0.40, 15.0),
];
const LUMA_ANCHORS: [(f32, f32); 2] = [(58.0, 100.0), (0.0, 36.0)];

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[inline]
fn uv_to_hue_sat(u: f32, v: f32, max_sat: f32) -> (f32, f32) {
    let r = (u * u + v * v + 1e-10).sqrt();
    let sat = r.tanh() * max_sat;
    let hue = (v.atan2(u) * (180.0 / std::f32::consts::PI)).rem_euclid(360.0);
    (hue, sat)
}

/// Exact inverse Planckian white-balance re-anchoring from 5500K to `ref_k`.
///
/// Finds `k` in `[2000K, 10000K]` such that `wb(k, ref_k)` produces the same R/B ratio as
/// `wb(pred_k, 5500K)`, matching `solve_equivalent_kelvin_diff` in `nokt_differentiable_v2.py`.
#[must_use]
pub fn solve_equivalent_kelvin(pred_k: f32, ref_k: f32) -> f32 {
    let pk = pred_k.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX);
    let rk = ref_k.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX);
    if (rk - TEMPERATURE_NEUTRAL).abs() <= 0.5 {
        return pk;
    }
    let wb_pred = white_balance_multipliers_relative(pk, TEMPERATURE_NEUTRAL, 0.0);
    let target_rb = wb_pred[0] / wb_pred[2].max(1e-7);

    let mut lo = TEMPERATURE_MIN;
    let mut hi = TEMPERATURE_MAX;
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        let wb = white_balance_multipliers_relative(mid, rk, 0.0);
        let rb = wb[0] / wb[2].max(1e-7);
        if rb < target_rb {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi)).clamp(TEMPERATURE_MIN, TEMPERATURE_MAX)
}

fn descriptor_for(layer: &MaskLayer, alias: String) -> NewMaskDescriptor {
    NewMaskDescriptor {
        alias,
        id: layer.id,
        kind: layer.kind,
        inverted: layer.inverted,
        opacity: layer.opacity,
        final_geometry: FinalMaskGeometry {
            start_x: layer.start_x,
            start_y: layer.start_y,
            end_x: layer.end_x,
            end_y: layer.end_y,
            center_x: layer.center_x,
            center_y: layer.center_y,
            radius_x: layer.radius_x,
            radius_y: layer.radius_y,
            rotation: layer.rotation,
            feather: layer.feather,
            luma_min: layer.luma_min,
            luma_max: layer.luma_max,
        },
        adjustments: layer.adjustments,
    }
}

/// Decodes 62-dim (pure global) or 136-dim (global + 6 legacy masks) logits into `EditParams`.
///
/// Always preserves protected fields (`crop`, `geometry`, `optics`, `detail`, `calibration`,
/// `profile`, `camera_match`, `reference_temperature`, `lut_path`, `lut_intensity`) and
/// existing user masks from `base`.
#[must_use]
pub fn decode_global_logits(
    raw: &[f32],
    base: &EditParams,
    include_legacy_masks: bool,
    next_mask_id: &mut u32,
    zh: bool,
) -> (EditParams, Vec<NewMaskDescriptor>) {
    let mut out = base.clone();
    if raw.len() < 62 {
        return (out.clamped(), Vec::new());
    }

    let pred_k = TEMPERATURE_NEUTRAL * (0.55 * raw[0].tanh()).exp();
    out.temperature = solve_equivalent_kelvin(pred_k, base.reference_temperature);
    out.tint = 60.0 * raw[1].tanh();
    out.exposure = 2.4 * raw[2].tanh();
    out.contrast = 85.0 * raw[3].tanh();
    out.highlights = 95.0 * raw[4].tanh();
    out.shadows = 95.0 * raw[5].tanh();
    out.whites = 85.0 * raw[6].tanh();
    out.blacks = 85.0 * raw[7].tanh();
    out.vibrance = 85.0 * raw[8].tanh();
    out.saturation = 75.0 * raw[9].tanh();
    out.monochrome = false;

    out.tone_curve.blacks = 85.0 * raw[10].tanh();
    out.tone_curve.shadows = 85.0 * raw[11].tanh();
    out.tone_curve.midtones = 85.0 * raw[12].tanh();
    out.tone_curve.highlights = 85.0 * raw[13].tanh();
    out.tone_curve.whites = 85.0 * raw[14].tanh();
    out.master_curve.clear();

    for (idx, channel) in HslChannel::ALL.into_iter().enumerate() {
        let base_i = 15 + idx * 3;
        let band = out.hsl.get_mut(channel);
        band.hue = 85.0 * raw[base_i].tanh();
        band.saturation = 85.0 * raw[base_i + 1].tanh();
        band.luminance = 85.0 * raw[base_i + 2].tanh();
    }

    let (shd_h, shd_s) = uv_to_hue_sat(raw[39], raw[40], 75.0);
    let (mid_h, mid_s) = uv_to_hue_sat(raw[41], raw[42], 60.0);
    let (hgh_h, hgh_s) = uv_to_hue_sat(raw[43], raw[44], 75.0);
    out.split_toning.shadows_hue = shd_h;
    out.split_toning.shadows_saturation = shd_s;
    out.split_toning.midtones_hue = mid_h;
    out.split_toning.midtones_saturation = mid_s;
    out.split_toning.highlights_hue = hgh_h;
    out.split_toning.highlights_saturation = hgh_s;
    out.split_toning.shadows_luminance = 45.0 * raw[45].tanh();
    out.split_toning.midtones_luminance = 45.0 * raw[46].tanh();
    out.split_toning.highlights_luminance = 45.0 * raw[47].tanh();
    out.split_toning.balance = 75.0 * raw[48].tanh();
    out.vignette = 70.0 * raw[49].tanh();

    // 3-channel RGB curves (`raw[50..62]` -> 3 x 4 softmax cumulative interior knots at [0.25, 0.5, 0.75])
    const XS: [f32; 3] = [0.25, 0.50, 0.75];
    for c in 0..3 {
        let slice = &raw[50 + c * 4..50 + (c + 1) * 4];
        let max_v = slice.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut exps = [0.0_f32; 4];
        let mut sum = 0.0_f32;
        for k in 0..4 {
            exps[k] = (slice[k] - max_v).exp();
            sum += exps[k];
        }
        let inv = 1.0 / sum.max(1e-8);
        let mut ys = [0.0_f32; 3];
        let mut acc = 0.0_f32;
        for k in 0..3 {
            acc += exps[k] * inv;
            ys[k] = acc;
        }
        let max_dev = (0..3)
            .map(|k| (ys[k] - XS[k]).abs())
            .fold(0.0_f32, f32::max);
        if max_dev > 1e-3 {
            out.channels[c] = vec![[XS[0], ys[0]], [XS[1], ys[1]], [XS[2], ys[2]]];
        } else {
            out.channels[c].clear();
        }
    }

    let mut descriptors = Vec::new();
    if include_legacy_masks && raw.len() >= 136 {
        decode_legacy_masks(
            &raw[62..136],
            &mut out.masks,
            &mut descriptors,
            next_mask_id,
            zh,
        );
    }

    (out.clamped(), descriptors)
}

fn decode_legacy_masks(
    tail: &[f32],
    masks: &mut Vec<MaskLayer>,
    descriptors: &mut Vec<NewMaskDescriptor>,
    next_mask_id: &mut u32,
    zh: bool,
) {
    // 2 Linear (24) + 2 Radial (28) + 2 Luminance (22) = 74
    if tail.len() < 74 {
        return;
    }
    for (idx, &(ax, ay, bx, by)) in LIN_ANCHORS.iter().enumerate() {
        if masks.len() >= MAX_MASKS {
            break;
        }
        let m = &tail[idx * 12..(idx + 1) * 12];
        let opacity = sigmoid(m[4] - 1.5) * 100.0;
        if opacity < 2.0 {
            continue;
        }
        let id = *next_mask_id;
        *next_mask_id = next_mask_id.saturating_add(1);
        let mut layer = MaskLayer::new_default(id, MaskKind::LinearGradient);
        layer.opacity = opacity;
        layer.start_x = (ax + 0.55 * m[0].tanh()).clamp(-0.30, 1.30);
        layer.start_y = (ay + 0.55 * m[1].tanh()).clamp(-0.30, 1.30);
        layer.end_x = (bx + 0.55 * m[2].tanh()).clamp(-0.30, 1.30);
        layer.end_y = (by + 0.55 * m[3].tanh()).clamp(-0.30, 1.30);
        layer.adjustments = MaskAdjustments {
            exposure: 1.6 * m[5].tanh(),
            contrast: 55.0 * m[6].tanh(),
            highlights: 70.0 * m[7].tanh(),
            shadows: 70.0 * m[8].tanh(),
            temp_shift: 55.0 * m[9].tanh(),
            tint_shift: 40.0 * m[10].tanh(),
            saturation: 55.0 * m[11].tanh(),
            ..MaskAdjustments::neutral()
        };
        let layer = layer.clamped();
        let alias = if zh {
            format!("渐变 {}", idx + 1)
        } else {
            format!("Linear {}", idx + 1)
        };
        descriptors.push(descriptor_for(&layer, alias));
        masks.push(layer);
    }

    for (idx, &(cx0, cy0, rx0, ry0, rot0)) in RAD_ANCHORS.iter().enumerate() {
        if masks.len() >= MAX_MASKS {
            break;
        }
        let m = &tail[24 + idx * 14..24 + (idx + 1) * 14];
        let opacity = sigmoid(m[6] - 1.5) * 100.0;
        if opacity < 2.0 {
            continue;
        }
        let id = *next_mask_id;
        *next_mask_id = next_mask_id.saturating_add(1);
        let mut layer = MaskLayer::new_default(id, MaskKind::RadialGradient);
        layer.opacity = opacity;
        layer.center_x = (cx0 + 0.45 * m[0].tanh()).clamp(0.0, 1.0);
        layer.center_y = (cy0 + 0.45 * m[1].tanh()).clamp(0.0, 1.0);
        layer.radius_x = (rx0 * (0.85 * m[2].tanh()).exp()).clamp(0.08, 1.15);
        layer.radius_y = (ry0 * (0.85 * m[3].tanh()).exp()).clamp(0.08, 1.15);
        layer.rotation = (rot0 + 150.0 * m[4].tanh()).clamp(-180.0, 180.0);
        layer.feather = (15.0 + 85.0 * sigmoid(m[5] + 0.6)).clamp(10.0, 100.0);
        layer.adjustments = MaskAdjustments {
            exposure: 1.5 * m[7].tanh(),
            contrast: 55.0 * m[8].tanh(),
            highlights: 70.0 * m[9].tanh(),
            shadows: 70.0 * m[10].tanh(),
            temp_shift: 55.0 * m[11].tanh(),
            tint_shift: 40.0 * m[12].tanh(),
            saturation: 55.0 * m[13].tanh(),
            ..MaskAdjustments::neutral()
        };
        let layer = layer.clamped();
        let alias = if zh {
            format!("径向 {}", idx + 1)
        } else {
            format!("Radial {}", idx + 1)
        };
        descriptors.push(descriptor_for(&layer, alias));
        masks.push(layer);
    }

    for (idx, &(lo0, hi0)) in LUMA_ANCHORS.iter().enumerate() {
        if masks.len() >= MAX_MASKS {
            break;
        }
        let m = &tail[52 + idx * 11..52 + (idx + 1) * 11];
        let opacity = sigmoid(m[3] - 1.5) * 100.0;
        if opacity < 2.0 {
            continue;
        }
        let id = *next_mask_id;
        *next_mask_id = next_mask_id.saturating_add(1);
        let mut layer = MaskLayer::new_default(id, MaskKind::LuminanceRange);
        layer.opacity = opacity;
        if lo0 <= 1.0 {
            layer.luma_min = 0.0;
            layer.luma_max = (hi0 + 25.0 * m[1].tanh()).clamp(12.0, 72.0);
        } else {
            layer.luma_min = (lo0 + 25.0 * m[0].tanh()).clamp(28.0, 88.0);
            layer.luma_max = 100.0;
        }
        layer.feather = (15.0 + 75.0 * sigmoid(m[2] + 0.4)).clamp(10.0, 95.0);
        layer.adjustments = MaskAdjustments {
            exposure: 1.3 * m[4].tanh(),
            contrast: 55.0 * m[5].tanh(),
            highlights: 65.0 * m[6].tanh(),
            shadows: 65.0 * m[7].tanh(),
            temp_shift: 50.0 * m[8].tanh(),
            tint_shift: 40.0 * m[9].tanh(),
            saturation: 50.0 * m[10].tanh(),
            ..MaskAdjustments::neutral()
        };
        let layer = layer.clamped();
        let alias = if zh {
            format!("亮度 {}", idx + 1)
        } else {
            format!("Luma {}", idx + 1)
        };
        descriptors.push(descriptor_for(&layer, alias));
        masks.push(layer);
    }
}

/// Unpacks the `(8, 18)` flat float32 output of `light_pilot_v02.onnx` into editable `MaskLayer`s.
#[must_use]
pub fn decode_light_pilot_packed(
    packed: &[f32],
    next_mask_id: &mut u32,
    zh: bool,
) -> (Vec<MaskLayer>, Vec<NewMaskDescriptor>) {
    let mut layers = Vec::new();
    let mut descriptors = Vec::new();
    if packed.len() < 8 * 18 {
        return (layers, descriptors);
    }
    let mut counts = [0u32; 3];
    for row_idx in 0..8 {
        let r = &packed[row_idx * 18..(row_idx + 1) * 18];
        let opacity = r[1];
        if !opacity.is_finite() || opacity < 8.0 {
            continue;
        }
        let kind_id = r[0].round() as i32;
        let kind = match kind_id {
            0 => MaskKind::RadialGradient,
            1 => MaskKind::LinearGradient,
            _ => MaskKind::LuminanceRange,
        };
        let id = *next_mask_id;
        *next_mask_id = next_mask_id.saturating_add(1);
        let mut layer = MaskLayer::new_default(id, kind);
        layer.opacity = opacity;
        match kind {
            MaskKind::RadialGradient => {
                layer.center_x = r[2];
                layer.center_y = r[3];
                layer.radius_x = r[4];
                layer.radius_y = r[5];
                layer.rotation = r[6];
                layer.feather = r[7];
            }
            MaskKind::LinearGradient => {
                layer.start_x = r[2];
                layer.start_y = r[3];
                layer.end_x = r[4];
                layer.end_y = r[5];
            }
            _ => {
                layer.luma_min = r[2];
                layer.luma_max = r[3];
                layer.feather = r[4];
            }
        }
        layer.adjustments = MaskAdjustments {
            exposure: r[10],
            contrast: r[11],
            highlights: r[12],
            shadows: r[13],
            temp_shift: r[14],
            tint_shift: r[15],
            saturation: r[16],
            ..MaskAdjustments::neutral()
        };
        let layer = layer.clamped();
        let slot_i = usize::try_from(kind_id).unwrap_or(2).min(2);
        counts[slot_i] += 1;
        let alias = match (zh, kind) {
            (true, MaskKind::RadialGradient) => format!("塑光径向 {}", counts[0]),
            (true, MaskKind::LinearGradient) => format!("塑光渐变 {}", counts[1]),
            (true, _) => format!("塑光亮度 {}", counts[2]),
            (false, MaskKind::RadialGradient) => format!("Light Radial {}", counts[0]),
            (false, MaskKind::LinearGradient) => format!("Light Linear {}", counts[1]),
            (false, _) => format!("Light Luma {}", counts[2]),
        };
        descriptors.push(descriptor_for(&layer, alias));
        layers.push(layer);
    }
    (layers, descriptors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_decoder_matches_pytorch_golden_sample() {
        let raw: Vec<f32> = (0..136).map(|i| -0.8 + 1.6 * (i as f32 / 135.0)).collect();
        let mut next_id = 1;
        let (p, _) = decode_global_logits(&raw, &EditParams::neutral(), false, &mut next_id, false);
        assert!(
            (p.temperature - 3817.241).abs() < 0.5,
            "k={}",
            p.temperature
        );
        assert!((p.tint - (-39.4415)).abs() < 1e-3);
        assert!((p.exposure - (-1.5614)).abs() < 1e-3);
        assert!((p.contrast - (-54.7134)).abs() < 1e-3);
        assert!((p.tone_curve.blacks - (-50.3609)).abs() < 1e-3);
        assert!((p.tone_curve.whites - (-47.6723)).abs() < 1e-3);
        assert!((p.split_toning.shadows_hue - 223.977).abs() < 1e-2);
        assert!((p.split_toning.shadows_saturation - 32.8276).abs() < 1e-2);
        assert_eq!(p.channels[0].len(), 3);
        assert!((p.channels[0][0][1] - 0.245573).abs() < 1e-4);
    }

    #[test]
    fn equivalent_kelvin_preserves_wb_ratio_across_as_shot_anchors() {
        for &ref_k in &[3200.0_f32, 4800.0, 5500.0, 7200.0] {
            let eq = solve_equivalent_kelvin(6400.0, ref_k);
            let wb_src = white_balance_multipliers_relative(6400.0, 5500.0, 0.0);
            let wb_dst = white_balance_multipliers_relative(eq, ref_k, 0.0);
            let r_src = wb_src[0] / wb_src[2];
            let r_dst = wb_dst[0] / wb_dst[2];
            assert!(
                (r_src - r_dst).abs() < 1e-3,
                "ref_k={ref_k} eq={eq} r_src={r_src} r_dst={r_dst}"
            );
        }
    }
}
