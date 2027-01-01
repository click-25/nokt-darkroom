//! Reference for source-space optical corrections and detail filters in develop.wgsl.
use crate::{DevelopUniforms, linear_luma};

// Trained by tools/train_detail.rs. Shared directly with WGSL in the develop buffer.
pub(crate) const DENOISER: [[f32; 4]; 6] = [
    [1.1175709, -0.1876774, -2.4895353, -0.1237886],
    [-0.6157035, -0.1067506, -0.4806799, -0.2726255],
    [2.3923761, -1.1256188, -3.6305383, 0.4178705],
    [-0.5322343, 1.727895, -2.1861867, -0.2852478],
    [-0.9742487, -0.1939433, -4.4243786, -1.947565],
    [1.8762456, 0., 0., 0.],
];

fn learned_luma(u: &DevelopUniforms, center: f32, base: f32, scale: f32, stats: [f32; 3]) -> f32 {
    let [sum, square, count] = stats;
    let mean = sum / count;
    let features = [
        (mean.abs() / scale).min(4.),
        ((square / count).sqrt() / scale).min(4.),
        (base - center).abs() / scale,
        1.,
    ];
    let mut z = u.denoiser[5][0];
    for (row, weight) in u.denoiser[..4].iter().zip(u.denoiser[4]) {
        let activation = row.iter().zip(features).map(|(a, b)| a * b).sum::<f32>();
        z += activation.max(0.) * weight;
    }
    base + (center + mean - base) / (1. + (-z).exp())
}

fn ramp(v: f32) -> f32 {
    let t = v.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Linear RGBA taps, before white balance. The caller supplies the source sampler.
#[must_use]
pub fn filter_at(
    u: &DevelopUniforms,
    dims: [i32; 2],
    coord: [i32; 2],
    sample: impl Fn([i32; 2]) -> [f32; 4],
) -> [f32; 3] {
    let [w, h] = dims.map(|v| v.max(1));
    let optical = |x: i32, y: i32| {
        let x = x.clamp(0, w - 1);
        let y = y.clamp(0, h - 1);
        let mut px = sample([x, y]);
        for c in [0, 2] {
            let [v, l, q, scale] = u.lens_profile[c / 2];
            let radius = (2. * x as f32 + 1. - w as f32).hypot(2. * y as f32 + 1. - h as f32)
                * scale
                / w.min(h) as f32;
            let a = u.optics[c / 2] + v + radius * (l + q * radius);
            if a == 0. {
                continue;
            }
            let shift = |p: i32, n: i32| {
                let offset = (p as f32 + 0.5 - n as f32 * 0.5) * a;
                (p as f32 + (offset * 256.).round_ties_even() / 256.).clamp(0., (n - 1) as f32)
            };
            let i = shift(x, w);
            let j = shift(y, h);
            let row = |k| {
                sample([i.floor() as i32, k])[c] * (1. - i.fract())
                    + sample([i.ceil() as i32, k])[c] * i.fract()
            };
            px[c] = row(j.floor() as i32) * (1. - j.fract()) + row(j.ceil() as i32) * j.fract();
        }
        ([px[0], px[1], px[2]], px[3].clamp(0., 1.))
    };
    let tap = |x: i32, y: i32| {
        let pos = [x.clamp(0, w - 1), y.clamp(0, h - 1)];
        let (rgb, alpha) = optical(pos[0], pos[1]);
        let repaired = crate::retouch::source_at(u, [w, h], pos, rgb, |[i, j]| optical(i, j).0);
        (repaired, alpha)
    };
    let [x, y] = coord;
    let (center, _) = tap(x, y);
    let l = linear_luma(center);
    let scale = 0.012 + 0.14 * l.max(0.).sqrt();
    let [amount, radius, detail, masking] = u.sharpen;
    let [lum, col, _, _] = u.noise;
    let reach = if amount > 0. { 3 } else { 2 };
    let (mut low, mut high, mut blur, mut denoised) = (l, l, l, l);
    let (mut bw, mut lw, mut cw) = (1., 1., 1.);
    let mut stats = [0., 0., 1.];
    let mut chroma = center.map(|v| v - l);
    for j in -reach..=reach {
        for i in -reach..=reach {
            if i == 0 && j == 0 {
                continue;
            }
            let (v, alpha) = tap(x + i, y + j);
            let t = linear_luma(v);
            let r2 = (i * i + j * j) as f32;
            if i.abs().max(j.abs()) <= 2 {
                stats[0] += alpha * (t - l);
                stats[1] += alpha * (t - l) * (t - l);
                stats[2] += alpha;
            }
            let weight = |n: f32, factor: f32| {
                if i.abs().max(j.abs()) > 2 {
                    return 0.;
                }
                (-0.45 * r2).exp2() * alpha
                    / (1. + factor * ((t - l) / (scale * n.max(0.12))).powi(2))
            };
            lw += weight(lum, 4.);
            cw += weight(col, 1.);
            denoised += t * weight(lum, 4.);
            for c in 0..3 {
                chroma[c] += (v[c] - t) * weight(col, 1.);
            }
            low = low.min(t);
            high = high.max(t);
            let g = (-0.7213475 * r2 / (radius * radius)).exp2() * alpha;
            blur += g * t;
            bw += g;
        }
    }
    let estimate = learned_luma(u, l, denoised / lw, scale * lum.max(0.12), stats);
    let clean = l + lum * (estimate - l);
    let residual = clean - blur / bw;
    let edge = 1. - masking * (1. - ramp(((high - low) / scale - 0.4) / 2.2));
    let texture = detail + (1. - detail) * ramp(residual.abs() / scale / 0.45);
    let result = (clean + amount * edge * texture * residual)
        .clamp(low - 0.2 * (high - low), high + 0.2 * (high - low));
    let result = finishing_luma(
        [u.finishing[0], u.finishing[1], u.finishing[2]],
        [x, y],
        [w, h],
        result,
        &tap,
    );
    let r2 = ((2. * x as f32 + 1. - w as f32).powi(2) + (2. * y as f32 + 1. - h as f32).powi(2))
        / ((w as f32).powi(2) + (h as f32).powi(2));
    let [k1, k2, k3, scale2] = u.lens_profile[2];
    let t = r2 * scale2;
    let illumination = 1. + t * (k1 + t * (k2 + t * k3));
    let gain = (u.optics[2] * r2 * r2).exp2() / illumination.clamp(0.125, 2.);
    std::array::from_fn(|c| (result + (center[c] - l) * (1. - col) + chroma[c] / cw * col) * gain)
}

fn tap_luma(tap: &impl Fn(i32, i32) -> ([f32; 3], f32), x: i32, y: i32) -> f32 {
    linear_luma(tap(x, y).0)
}

pub(crate) fn finishing_luma(
    [clarity, texture, dehaze]: [f32; 3],
    coord: [i32; 2],
    dims: [i32; 2],
    center_luma: f32,
    tap: &impl Fn(i32, i32) -> ([f32; 3], f32),
) -> f32 {
    if clarity.abs() <= 1e-6 && texture.abs() <= 1e-6 && dehaze.abs() <= 1e-6 {
        return center_luma;
    }
    let [x, y] = coord;
    let mut result = center_luma;
    if texture.abs() > 1e-6 {
        let sum = [
            (2, 0),
            (0, 2),
            (-2, 0),
            (0, -2),
            (2, 2),
            (-2, 2),
            (2, -2),
            (-2, -2),
        ]
        .into_iter()
        .map(|(dx, dy)| tap_luma(tap, x + dx, y + dy))
        .sum::<f32>();
        result += (result - sum / 8.0) * texture * 0.8;
    }
    if clarity.abs() > 1e-6 || dehaze.abs() > 1e-6 {
        let radius = (dims[0].min(dims[1]) / 64).clamp(4, 64);
        let mut sum = 0.0_f32;
        let mut dark = result.max(0.0);
        for (dx, dy) in [
            (radius, 0),
            (0, radius),
            (-radius, 0),
            (0, -radius),
            (radius, radius),
            (-radius, radius),
            (radius, -radius),
            (-radius, -radius),
        ] {
            let value = tap_luma(tap, x + dx, y + dy);
            sum += value;
            dark = dark.min(value);
        }
        let blur = sum / 8.0;
        if clarity.abs() > 1e-6 {
            let positive = result.max(0.0);
            let t = (positive / (positive + 0.18)).clamp(0.0, 1.0);
            let mid = 4.0 * t * (1.0 - t);
            result += (result - blur) * clarity * 1.5 * mid;
        }
        if dehaze.abs() > 1e-6 {
            let veil = (0.04 + 0.25 * dark.clamp(0.0, 1.0)) * dehaze.max(0.0);
            let gain = (1.0 + 0.3 * dehaze).max(0.1);
            result = (result - veil) * gain + (-dehaze).max(0.0) * 0.08;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_types::{Detail, EditParams};

    #[test]
    fn separates_luminance_noise_chroma_and_sharpening() {
        let pixel = [0.237, 0.211, 0.195];
        let input = |[x, y]: [i32; 2]| {
            if x == 4 && y == 4 {
                [pixel[0], pixel[1], pixel[2], 1.]
            } else {
                [0.20, 0.20, 0.20, 1.]
            }
        };
        let filter = |detail| {
            filter_at(
                &DevelopUniforms::from_edit_params(&EditParams {
                    detail,
                    ..Default::default()
                }),
                [9, 9],
                [4, 4],
                input,
            )
        };
        let y = linear_luma(pixel);
        let clean = filter(Detail {
            luma_noise: 100.,
            ..Default::default()
        });
        assert!(linear_luma(clean) < y - 0.01);
        assert!(((clean[0] - clean[2]) - (pixel[0] - pixel[2])).abs() < 1e-6);
        let colour = filter(Detail {
            color_noise: 100.,
            ..Default::default()
        });
        assert!((linear_luma(colour) - y).abs() < 1e-6);
        assert!((colour[0] - colour[2]).abs() < 0.01);
        let sharp = Detail {
            amount: 20.,
            detail: 100.,
            ..Default::default()
        };
        let boosted = linear_luma(filter(sharp));
        assert!(boosted > y);
        assert!(
            linear_luma(filter(Detail {
                masking: 100.,
                ..sharp
            })) < boosted
        );
        assert!(
            linear_luma(filter(Detail {
                detail: 0.,
                ..sharp
            })) < boosted
        );
        let weak = Detail {
            amount: 10.,
            ..sharp
        };
        assert!(
            linear_luma(filter(Detail { radius: 2., ..weak }))
                > linear_luma(filter(Detail {
                    radius: 0.5,
                    ..weak
                }))
        );
    }

    #[test]
    fn clarity_texture_and_dehaze_change_local_contrast() {
        let sample = |detail: Detail, input: &dyn Fn([i32; 2]) -> [f32; 4]| {
            linear_luma(filter_at(
                &DevelopUniforms::from_edit_params(&EditParams {
                    detail,
                    ..Default::default()
                }),
                [17, 17],
                [8, 8],
                input,
            ))
        };
        let edge = |[x, y]: [i32; 2]| {
            if x == 8 && y == 8 {
                [0.5, 0.5, 0.5, 1.]
            } else {
                [0.1, 0.1, 0.1, 1.]
            }
        };
        let flat = |_: [i32; 2]| [0.05, 0.05, 0.05, 1.];
        let base = sample(Detail::default(), &edge);
        assert!(
            sample(
                Detail {
                    clarity: 100.,
                    ..Default::default()
                },
                &edge
            ) > base
        );
        assert!(
            sample(
                Detail {
                    clarity: -100.,
                    ..Default::default()
                },
                &edge
            ) < base
        );
        assert!(
            sample(
                Detail {
                    texture: 100.,
                    ..Default::default()
                },
                &edge
            ) > base
        );
        assert!(
            sample(
                Detail {
                    texture: -100.,
                    ..Default::default()
                },
                &edge
            ) < base
        );
        let flat_base = sample(Detail::default(), &flat);
        assert!(
            sample(
                Detail {
                    dehaze: 100.,
                    ..Default::default()
                },
                &flat
            ) < flat_base
        );
        assert!(
            sample(
                Detail {
                    dehaze: -100.,
                    ..Default::default()
                },
                &flat
            ) > flat_base
        );
    }
}
