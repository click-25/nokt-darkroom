use super::{MIDDLE_GRAY_PIVOT, MaskUniforms, linear_luma, luma_contrast, mix, smoothstep};
/// Packed brush stroke geometry and per-stroke radii for a single mask layer.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BrushStrokes<'a> {
    pub segments: &'a [[f32; 4]],
    pub packed_radii: &'a [[f32; 4]],
}

/// Evaluate legacy gradient and luminance masks from normalized pixel coordinates and
/// scene-linear luminance `luma`. Semantic masks require the full packed develop buffer.
#[must_use]
pub fn eval_mask_alpha(uv: [f32; 2], luma: f32, mask: &MaskUniforms, aspect: f32) -> f32 {
    coverage(uv, luma, mask, aspect, [luma; 3], &[])
}
pub fn coverage(
    uv: [f32; 2],
    luma: f32,
    mask: &MaskUniforms,
    aspect: f32,
    source: [f32; 3],
    segments: &[[f32; 4]],
) -> f32 {
    coverage_with_radii(uv, luma, mask, aspect, source, segments, &[])
}

pub fn coverage_with_radii(
    uv: [f32; 2],
    luma: f32,
    mask: &MaskUniforms,
    aspect: f32,
    source: [f32; 3],
    segments: &[[f32; 4]],
    packed_radii: &[[f32; 4]],
) -> f32 {
    if mask.header[0] >= 4.5 || mask.header[1] < 0.5 || mask.header[3] <= 1e-5 {
        return 0.0;
    }

    let kind = mask.header[0];
    let mut raw = if kind < 0.5 {
        // Linear Gradient from geom_a.xy (full effect) to geom_a.zw (zero effect)
        let ax = mask.geom_a[0];
        let ay = mask.geom_a[1];
        let abx = mask.geom_a[2] - ax;
        let aby = mask.geom_a[3] - ay;
        let len_sq = abx * abx + aby * aby;
        if len_sq <= 1e-6 {
            1.0
        } else {
            let proj = (((uv[0] - ax) * abx + (uv[1] - ay) * aby) / len_sq).clamp(0.0, 1.0);
            1.0 - (proj * proj * (3.0 - 2.0 * proj))
        }
    } else if kind < 1.5 {
        // Isotropic Rotated Elliptical Radial Gradient (true Euclidean rotation in pixel space)
        let a = aspect.max(0.01);
        let px = (uv[0] - mask.geom_a[0]) * a;
        let py = uv[1] - mask.geom_a[1];
        let cos_t = mask.geom_b[1];
        let sin_t = mask.geom_b[2];
        let lx = px * cos_t + py * sin_t;
        let ly = -px * sin_t + py * cos_t;
        let rx = (mask.geom_a[2] * a).max(1e-4);
        let ry = mask.geom_a[3].max(1e-4);
        let dx = lx / rx;
        let dy = ly / ry;
        let d = (dx * dx + dy * dy).sqrt();
        let feather = mask.geom_b[0].clamp(0.02, 1.0);
        let inner = 1.0 - feather;
        1.0 - smoothstep(inner, 1.0, d)
    } else if kind > 2.5 {
        let distance = if kind < 3.5 {
            let fallback_r = mask.geom_a[0].max(1e-4);
            let mut nearest = 1e6_f32;
            for (i, &[x, y, u, v]) in segments.iter().take(mask.geom_a[1] as usize).enumerate() {
                let (dx, dy) = ((u - x) * aspect, v - y);
                let (px, py) = ((uv[0] - x) * aspect, uv[1] - y);
                let f = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0., 1.);
                let stored_r = packed_radii.get(i / 4).map_or(0.0, |v| v[i % 4]);
                let r = if stored_r > 0.0 { stored_r } else { fallback_r }.max(1e-4);
                nearest = nearest.min((px - f * dx).hypot(py - f * dy) / r);
            }
            nearest
        } else {
            let [r, g, b, t] = mask.geom_a;
            let picked = [r.max(0.0), g.max(0.0), b.max(0.0)];
            let picked_sum = picked[0] + picked[1] + picked[2];
            let src = source.map(|c| c.max(0.0));
            let src_sum = src[0] + src[1] + src[2];
            if picked_sum <= 1e-6 || src_sum <= 1e-6 {
                1e6
            } else {
                src.into_iter()
                    .zip(picked)
                    .map(|(a, b)| (a / src_sum - b / picked_sum).powi(2))
                    .sum::<f32>()
                    .sqrt()
                    / t.max(1e-4)
            }
        };
        1. - smoothstep(1. - mask.geom_b[0].max(0.02), 1., distance)
    } else {
        // Perceptual Luminance Range Mask
        let l = luma.max(0.0);
        let t = (l / (l + 0.18)).clamp(0.0, 1.0);
        let lo = mask.geom_a[0];
        let hi = mask.geom_a[1];
        let f = (mask.geom_b[0] * 0.35).max(0.01);
        let in_lo = if lo <= 0.001 {
            1.0
        } else {
            smoothstep(lo - f, lo + f, t)
        };
        let in_hi = if hi >= 0.999 {
            1.0
        } else {
            1.0 - smoothstep(hi - f, hi + f, t)
        };
        (in_lo * in_hi).clamp(0.0, 1.0)
    };

    if mask.header[2] > 0.5 {
        raw = 1.0 - raw;
    }

    (raw * mask.header[3]).clamp(0.0, 1.0)
}

#[cfg(test)]
fn apply_local_mask_layer(
    rgb: [f32; 3],
    uv: [f32; 2],
    mask: &MaskUniforms,
    aspect: f32,
    source: [f32; 3],
    brush: BrushStrokes<'_>,
    wide: bool,
) -> [f32; 3] {
    let alpha = coverage_with_radii(
        uv,
        linear_luma(rgb),
        mask,
        aspect,
        source,
        brush.segments,
        brush.packed_radii,
    );
    adjust(rgb, mask, alpha, wide, 0.)
}

pub(super) fn adjust(
    rgb: [f32; 3],
    mask: &MaskUniforms,
    alpha: f32,
    wide: bool,
    detail_delta: f32,
) -> [f32; 3] {
    if alpha <= 1e-5 {
        return rgb;
    }

    let exp_gain = mask.adj_tone[0];
    let slope = mask.adj_tone[1];
    let highlights = mask.adj_tone[2];
    let shadows = mask.adj_tone[3];
    let wb = [mask.adj_color[0], mask.adj_color[1], mask.adj_color[2]];
    let sat = mask.adj_color[3];

    let floor = if wide { -65504.0 } else { 0.0 };
    let input = rgb.map(|v| v + detail_delta);
    let mut local = [
        (input[0] * wb[0] * exp_gain).max(floor),
        (input[1] * wb[1] * exp_gain).max(floor),
        (input[2] * wb[2] * exp_gain).max(floor),
    ];

    let [whites, blacks, hue, _] = mask.adj_range;
    if highlights.abs() > 1e-6 || shadows.abs() > 1e-6 || whites.abs() > 1e-6 || blacks.abs() > 1e-6
    {
        let luma = linear_luma(local).max(0.0);
        let t = (luma / (luma + 0.18)).clamp(0.0, 1.0);
        let w_shd = smoothstep(0.58, 0.05, t);
        let w_hgh = smoothstep(0.42, 0.92, t);
        let w_blk = smoothstep(0.38, 0., t);
        let w_wht = smoothstep(0.25, 0.98, t);
        let gain = (shadows * 1.6 * w_shd
            + highlights * 1.8 * w_hgh
            + whites * 1.2 * w_wht
            + blacks * 1.6 * w_blk)
            .exp2();
        let toe = blacks.max(0.) * 0.012 * w_blk * w_blk;
        for c in &mut local {
            *c = (*c * gain + toe).max(floor);
        }
    }

    if (slope - 1.0).abs() > 1e-6 {
        if wide {
            local = luma_contrast(local, MIDDLE_GRAY_PIVOT, slope);
        } else {
            for c in &mut local {
                *c = if *c <= 0.0 {
                    0.0
                } else {
                    MIDDLE_GRAY_PIVOT * (*c / MIDDLE_GRAY_PIVOT).powf(slope)
                };
            }
        }
    }
    if hue.abs() > 1e-6 {
        local = super::perceptual_mix(local, hue, 1.).map(|v| v.max(floor));
    }
    if sat.abs() > 1e-6 {
        let luma = linear_luma(local);
        let scale = (1.0 + sat).max(0.0);
        for c in &mut local {
            *c = mix(luma, *c, scale).max(floor);
        }
    }

    [
        mix(rgb[0], local[0], alpha).max(floor),
        mix(rgb[1], local[1], alpha).max(floor),
        mix(rgb[2], local[2], alpha).max(floor),
    ]
}

#[cfg(test)]
mod tests;
