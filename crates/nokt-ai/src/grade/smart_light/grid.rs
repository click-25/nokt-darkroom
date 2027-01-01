//! 64×64 scalar spatial filters and resampling utilities for scene anatomy analysis.

use crate::grade::descriptor::quantile_linear;

pub(super) const N64: usize = 64;
pub(super) const P64: usize = N64 * N64;

pub(super) fn gaussian_blur_64(src: &[f32], sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).round().max(2.0) as isize;
    let mut k = Vec::with_capacity((2 * r + 1) as usize);
    let mut sum = 0.0_f32;
    for d in -r..=r {
        let v = (-0.5 * (d as f32 / sigma).powi(2)).exp();
        k.push(v);
        sum += v;
    }
    for v in &mut k {
        *v /= sum.max(1e-8);
    }

    let reflect = |idx: isize| -> usize {
        let n = N64 as isize;
        let mut i = idx;
        while i < 0 || i >= n {
            if i < 0 {
                i = -i;
            }
            if i >= n {
                i = 2 * n - 2 - i;
            }
        }
        i as usize
    };

    let mut tmp = vec![0.0_f32; P64];
    for y in 0..N64 {
        let row = y * N64;
        for x in 0..N64 {
            let mut acc = 0.0_f32;
            for (ki, d) in (-r..=r).enumerate() {
                acc += src[row + reflect(x as isize + d)] * k[ki];
            }
            tmp[row + x] = acc;
        }
    }
    let mut out = vec![0.0_f32; P64];
    for y in 0..N64 {
        for x in 0..N64 {
            let mut acc = 0.0_f32;
            for (ki, d) in (-r..=r).enumerate() {
                acc += tmp[reflect(y as isize + d) * N64 + x] * k[ki];
            }
            out[y * N64 + x] = acc;
        }
    }
    out
}

pub(super) fn robust_norm01(vals: &[f32]) -> Vec<f32> {
    let lo = quantile_linear(vals, 0.08);
    let hi = quantile_linear(vals, 0.96);
    let inv = 1.0 / (hi - lo).max(1e-5);
    vals.iter()
        .map(|&v| ((v - lo) * inv).clamp(0.0, 1.0))
        .collect()
}

pub(super) fn area_downsample_scalar_to_64(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; P64];
    if w == 0 || h == 0 || src.len() < w * h {
        return out;
    }
    for oy in 0..N64 {
        let ys = (oy * h) / N64;
        let ye = ((oy + 1) * h).div_ceil(N64).max(ys + 1).min(h);
        for ox in 0..N64 {
            let xs = (ox * w) / N64;
            let xe = ((ox + 1) * w).div_ceil(N64).max(xs + 1).min(w);
            let mut s = 0.0_f32;
            let mut cnt = 0usize;
            for y in ys..ye {
                let row = y * w;
                for x in xs..xe {
                    s += src[row + x];
                    cnt += 1;
                }
            }
            out[oy * N64 + ox] = s / cnt.max(1) as f32;
        }
    }
    out
}

pub(super) fn bilinear_upsample_16_to_64(src: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0_f32; P64];
    if src.len() < 256 {
        return out;
    }
    let scale = 16.0_f32 / 64.0;
    for y in 0..N64 {
        let fy = ((y as f32 + 0.5) * scale - 0.5).clamp(0.0, 15.0);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(15);
        let wy = fy - y0 as f32;
        for x in 0..N64 {
            let fx = ((x as f32 + 0.5) * scale - 0.5).clamp(0.0, 15.0);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(15);
            let wx = fx - x0 as f32;
            let p00 = src[y0 * 16 + x0];
            let p10 = src[y0 * 16 + x1];
            let p01 = src[y1 * 16 + x0];
            let p11 = src[y1 * 16 + x1];
            let top = p00 + (p10 - p00) * wx;
            let bot = p01 + (p11 - p01) * wx;
            out[y * N64 + x] = top + (bot - top) * wy;
        }
    }
    out
}
