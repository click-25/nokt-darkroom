//! Deterministic 196-dim photometric, zonal, and 8-band HSL style descriptor.
//!
//! 1:1 pure-Rust port of `RichStyleDescriptor` from `model_v05.py` so `Nokt Grade v0.8 MAX`
//! executes identically in Rust without requiring PyTorch or custom ONNX quantile operators.

use nokt_color::LUMA_WEIGHTS_REC709;

const HSL_BAND_CENTERS: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 225.0, 275.0, 320.0];
const Q_PROBS: [f32; 9] = [0.01, 0.05, 0.15, 0.30, 0.50, 0.70, 0.85, 0.95, 0.99];

/// Exact sRGB -> linear sRGB transfer function matching `nokt_differentiable.py`.
#[inline]
#[must_use]
pub(crate) fn srgb_to_linear_f32(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact smoothstep supporting both ascending (`e0 < e1`) and descending (`e0 > e1`) edges.
#[inline]
#[must_use]
pub(crate) fn safe_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let diff = e1 - e0;
    if diff.abs() <= 1e-6 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / diff).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed cube root preserving finite derivative at zero.
#[inline]
fn signed_cbrt(x: f32) -> f32 {
    x.signum() * x.abs().max(1e-10).cbrt()
}

/// Linear sRGB (D65) -> Oklab `(L, a, b)` matching `nokt_differentiable_v2.py`.
#[inline]
#[must_use]
pub(crate) fn linear_srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let l_c = signed_cbrt(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b);
    let m_c = signed_cbrt(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b);
    let s_c = signed_cbrt(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b);
    [
        0.210_454_26 * l_c + 0.793_617_8 * m_c - 0.004_072_047 * s_c,
        1.977_998_5 * l_c - 2.428_592_2 * m_c + 0.450_593_7 * s_c,
        0.025_904_037 * l_c + 0.782_771_77 * m_c - 0.808_675_77 * s_c,
    ]
}

/// Exposure-invariant HSV hue `[0, 360)` and saturation `[0, 1]` matching `nokt_differentiable.py`.
#[inline]
fn rgb_hue_deg_and_sat(rgb: [f32; 3]) -> (f32, f32) {
    let [r, g, b] = rgb;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let delta = max_c - min_c;
    if max_c <= 1e-6 || delta <= 1e-6 {
        return (0.0, 0.0);
    }
    let sat = (delta / max_c).clamp(0.0, 1.0);
    let seg = if (max_c - r).abs() <= 1e-7 {
        ((g - b) / delta).rem_euclid(6.0)
    } else if (max_c - g).abs() <= 1e-7 {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let mut hue = seg * 60.0;
    if hue < 0.0 {
        hue += 360.0;
    }
    (hue, sat)
}

/// Linear-interpolated quantile matching `torch.quantile(..., interpolation="linear")`.
#[must_use]
pub(crate) fn quantile_linear(values: &[f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(f32::total_cmp);
    quantile_from_sorted(&sorted, q)
}

#[must_use]
fn quantile_from_sorted(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f32;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - lo as f32;
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

/// Bilinearly resizes packed sRGB8 (`src_w × src_h × 3`) to NCHW float32 `[0, 1]` (`3 × dst_h × dst_w`),
/// matching PyTorch `F.interpolate(..., mode="bilinear", align_corners=False)`.
#[must_use]
pub(crate) fn resize_rgb8_bilinear_nchw(
    rgb8: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<f32> {
    let plane = dst_w * dst_h;
    let mut out = vec![0.0_f32; 3 * plane];
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || rgb8.len() < src_w * src_h * 3 {
        return out;
    }
    let sx_scale = src_w as f32 / dst_w as f32;
    let sy_scale = src_h as f32 / dst_h as f32;
    let max_x = (src_w - 1) as f32;
    let max_y = (src_h - 1) as f32;

    for dy in 0..dst_h {
        let fy = ((dy as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, max_y);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = fy - y0 as f32;
        for dx in 0..dst_w {
            let fx = ((dx as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, max_x);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = fx - x0 as f32;

            let i00 = (y0 * src_w + x0) * 3;
            let i10 = (y0 * src_w + x1) * 3;
            let i01 = (y1 * src_w + x0) * 3;
            let i11 = (y1 * src_w + x1) * 3;
            let dst_idx = dy * dst_w + dx;

            for c in 0..3 {
                let p00 = f32::from(rgb8[i00 + c]) / 255.0;
                let p10 = f32::from(rgb8[i10 + c]) / 255.0;
                let p01 = f32::from(rgb8[i01 + c]) / 255.0;
                let p11 = f32::from(rgb8[i11 + c]) / 255.0;
                let top = p00 + (p10 - p00) * wx;
                let bot = p01 + (p11 - p01) * wx;
                out[c * plane + dst_idx] = (top + (bot - top) * wy).clamp(0.0, 1.0);
            }
        }
    }
    out
}

/// Area-downsamples an NCHW `[0, 1]` sRGB buffer to `64 × 64` `[R, G, B]` pixels,
/// matching PyTorch `F.interpolate(..., size=(64, 64), mode="area")`.
#[must_use]
pub(crate) fn area_downsample_nchw_to_64(nchw: &[f32], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0_f32; 3]; 64 * 64];
    let plane = w * h;
    if w == 0 || h == 0 || nchw.len() < 3 * plane {
        return out;
    }
    for oy in 0..64 {
        let y_start = (oy * h) / 64;
        let y_end = ((oy + 1) * h).div_ceil(64).max(y_start + 1).min(h);
        for ox in 0..64 {
            let x_start = (ox * w) / 64;
            let x_end = ((ox + 1) * w).div_ceil(64).max(x_start + 1).min(w);
            let mut sum = [0.0_f32; 3];
            let mut count = 0usize;
            for y in y_start..y_end {
                let row = y * w;
                for x in x_start..x_end {
                    let idx = row + x;
                    sum[0] += nchw[idx];
                    sum[1] += nchw[plane + idx];
                    sum[2] += nchw[2 * plane + idx];
                    count += 1;
                }
            }
            let inv = 1.0 / (count.max(1) as f32);
            out[oy * 64 + ox] = [
                (sum[0] * inv).clamp(0.0, 1.0),
                (sum[1] * inv).clamp(0.0, 1.0),
                (sum[2] * inv).clamp(0.0, 1.0),
            ];
        }
    }
    out
}

#[inline]
fn channel4(rgb: [f32; 3], luma: f32, c: usize) -> f32 {
    match c {
        0 => rgb[0],
        1 => rgb[1],
        2 => rgb[2],
        _ => luma,
    }
}

/// Computes the exact 196-dim `RichStyleDescriptor` from a `64 × 64` sRGB `[0, 1]` grid.
#[must_use]
pub fn compute_rich_style_descriptor(rgb64: &[[f32; 3]]) -> [f32; 196] {
    let n = rgb64.len();
    if n != 4096 {
        return [0.0; 196];
    }

    let mut oklab = Vec::with_capacity(n);
    let mut luma = Vec::with_capacity(n);
    let mut chroma = Vec::with_capacity(n);
    for &rgb in rgb64 {
        let lin = [
            srgb_to_linear_f32(rgb[0]),
            srgb_to_linear_f32(rgb[1]),
            srgb_to_linear_f32(rgb[2]),
        ];
        let y = (lin[0] * LUMA_WEIGHTS_REC709[0]
            + lin[1] * LUMA_WEIGHTS_REC709[1]
            + lin[2] * LUMA_WEIGHTS_REC709[2])
            .clamp(0.0, 1.0)
            .powf(1.0 / 2.2);
        let ok = linear_srgb_to_oklab(lin);
        let c = (ok[1] * ok[1] + ok[2] * ok[2] + 1e-10).sqrt();
        oklab.push(ok);
        luma.push(y);
        chroma.push(c);
    }

    let mut feat = [0.0_f32; 196];
    let mut pos = 0usize;

    // A. Oklab 9-quantile distribution for (L, a, b) -> 27 dims
    for c in 0..3 {
        let mut vals: Vec<f32> = oklab.iter().map(|p| p[c]).collect();
        vals.sort_by(f32::total_cmp);
        for q in Q_PROBS {
            feat[pos] = quantile_from_sorted(&vals, q);
            pos += 1;
        }
    }

    // B. 3-Zone Color Grading Signature (Shadows / Midtones / Highlights) -> 36 dims
    let mut w_shd = Vec::with_capacity(n);
    let mut w_mid = Vec::with_capacity(n);
    let mut w_hgh = Vec::with_capacity(n);
    for ok in &oklab {
        let ws = safe_smoothstep(0.38, 0.08, ok[0]);
        let wh = safe_smoothstep(0.62, 0.92, ok[0]);
        let wm = (1.0 - ws - wh).clamp(0.0, 1.0);
        w_shd.push(ws);
        w_mid.push(wm);
        w_hgh.push(wh);
    }
    for weights in [&w_shd, &w_mid, &w_hgh] {
        let w_sum = weights.iter().copied().sum::<f32>().max(1e-4);
        let inv_w = 1.0 / w_sum;
        let mut mu = [0.0_f32; 6];
        for i in 0..n {
            let wn = weights[i] * inv_w;
            mu[0] += rgb64[i][0] * wn;
            mu[1] += rgb64[i][1] * wn;
            mu[2] += rgb64[i][2] * wn;
            mu[3] += oklab[i][0] * wn;
            mu[4] += oklab[i][1] * wn;
            mu[5] += oklab[i][2] * wn;
        }
        let mut var = [0.0_f32; 6];
        for i in 0..n {
            let wn = weights[i] * inv_w;
            let vals = [
                rgb64[i][0],
                rgb64[i][1],
                rgb64[i][2],
                oklab[i][0],
                oklab[i][1],
                oklab[i][2],
            ];
            for k in 0..6 {
                let d = vals[k] - mu[k];
                var[k] += d * d * wn;
            }
        }
        for v in mu {
            feat[pos] = v;
            pos += 1;
        }
        for v in var {
            feat[pos] = v.max(1e-6).sqrt();
            pos += 1;
        }
    }

    // C. 8-Band HSL Chromatic Signature -> 32 dims
    let mut hues = Vec::with_capacity(n);
    let mut sats = Vec::with_capacity(n);
    for &rgb in rgb64 {
        let (h, s) = rgb_hue_deg_and_sat(rgb);
        hues.push(h);
        sats.push(s);
    }
    for &center in &HSL_BAND_CENTERS {
        let mut w_sum = 0.0_f32;
        let mut h_acc = 0.0_f32;
        let mut s_acc = 0.0_f32;
        let mut l_acc = 0.0_f32;
        for i in 0..n {
            let diff = (hues[i] - center + 180.0).rem_euclid(360.0) - 180.0;
            let hw0 = (1.0 - diff.abs() / 45.0).max(0.0);
            let hw = hw0 * hw0 * (3.0 - 2.0 * hw0) * sats[i];
            w_sum += hw;
            h_acc += hw * (diff / 45.0);
            s_acc += hw * sats[i];
            l_acc += hw * luma[i];
        }
        let denom = w_sum.max(1e-4);
        feat[pos] = w_sum / n as f32;
        feat[pos + 1] = h_acc / denom;
        feat[pos + 2] = s_acc / denom;
        feat[pos + 3] = l_acc / denom;
        pos += 4;
    }

    // D. 16-bin soft histograms for (R, G, B, Luma) -> 64 dims
    let sigma = 1.0_f32 / 15.0;
    let inv_2s2 = -0.5 / (sigma * sigma);
    let centers: [f32; 16] = std::array::from_fn(|i| i as f32 / 15.0);
    for c in 0..4 {
        let mut bin_acc = [0.0_f32; 16];
        for i in 0..n {
            let v = channel4(rgb64[i], luma[i], c);
            let mut w_arr = [0.0_f32; 16];
            let mut row_sum = 0.0_f32;
            for (b, &center) in centers.iter().enumerate() {
                let d = v - center;
                let w = (d * d * inv_2s2).exp();
                w_arr[b] = w;
                row_sum += w;
            }
            let inv = 1.0 / row_sum.max(1e-6);
            for (acc, &w) in bin_acc.iter_mut().zip(&w_arr) {
                *acc += w * inv;
            }
        }
        let inv_n = 1.0 / n as f32;
        for v in bin_acc {
            feat[pos] = v * inv_n;
            pos += 1;
        }
    }

    // E. 2x2 Spatial Quadrant Mean & Std -> 32 dims (flattened [c, qy, qx] mean then std)
    let mut q_mean = [0.0_f32; 16];
    let mut q_sq = [0.0_f32; 16];
    for c in 0..4 {
        for qy in 0..2 {
            for qx in 0..2 {
                let mut s = 0.0_f32;
                let mut sq = 0.0_f32;
                for y in (qy * 32)..((qy + 1) * 32) {
                    for x in (qx * 32)..((qx + 1) * 32) {
                        let i = y * 64 + x;
                        let v = channel4(rgb64[i], luma[i], c);
                        s += v;
                        sq += v * v;
                    }
                }
                let q_idx = c * 4 + qy * 2 + qx;
                q_mean[q_idx] = s / 1024.0;
                q_sq[q_idx] = sq / 1024.0;
            }
        }
    }
    for m in q_mean {
        feat[pos] = m;
        pos += 1;
    }
    for i in 0..16 {
        let var = (q_sq[i] - q_mean[i] * q_mean[i]).max(1e-6);
        feat[pos] = var.sqrt();
        pos += 1;
    }

    // F. Global clip & chroma stats -> 5 dims
    let lo_clip = luma.iter().filter(|&&v| v < 0.04).count() as f32 / n as f32;
    let hi_clip = luma.iter().filter(|&&v| v > 0.94).count() as f32 / n as f32;
    let ch_mean = chroma.iter().copied().sum::<f32>() / n as f32;
    let ch_var = chroma
        .iter()
        .map(|&v| {
            let d = v - ch_mean;
            d * d
        })
        .sum::<f32>()
        / (n.saturating_sub(1).max(1) as f32);
    let ch_std = ch_var.max(0.0).sqrt();
    let ch_p90 = quantile_linear(&chroma, 0.90);
    feat[pos] = lo_clip;
    feat[pos + 1] = hi_clip;
    feat[pos + 2] = ch_mean;
    feat[pos + 3] = ch_std;
    feat[pos + 4] = ch_p90;

    feat
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_descriptor_matches_pytorch_golden_values() {
        let mut rgb64 = Vec::with_capacity(64 * 64);
        for y in 0..64 {
            let ys = y as f32 / 63.0;
            for x in 0..64 {
                let xs = x as f32 / 63.0;
                let r = (0.15 + 0.70 * xs).clamp(0.0, 1.0);
                let g = (0.20 + 0.55 * ys + 0.15 * (xs * 6.0).sin()).clamp(0.0, 1.0);
                let b = (0.80 - 0.60 * xs * ys).clamp(0.0, 1.0);
                rgb64.push([r, g, b]);
            }
        }
        let d = compute_rich_style_descriptor(&rgb64);
        // Spot-check golden indices from PyTorch export (`golden_parity.json`)
        let checks: &[(usize, f32)] = &[
            (0, 0.475388),
            (4, 0.616429),
            (8, 0.809939),
            (9, -0.137552),
            (26, 0.118241),
            (39, 0.508159),
            (51, 0.419161),
            (63, 0.038656),
            (95, 0.001411),
            (159, 0.322222),
            (175, 0.102588),
            (191, 0.0),
            (193, 0.129639),
            (194, 0.055911),
            (195, 0.21432),
        ];
        // PyTorch's FP16 checkpoint stores `q_probs` in half precision (`0.99 -> 0.990234`),
        // which shifts the 99th percentile by ~1 sample out of 4096 (~6e-4).
        for &(idx, expected) in checks {
            assert!(
                (d[idx] - expected).abs() < 1e-3,
                "idx={idx}: rust={} pytorch={expected}",
                d[idx]
            );
        }
    }
}
