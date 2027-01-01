//! Adaptive Photographic Discretion Gate (`酌情门控`) and 64×64 Anatomy/Light-Source Analyzer.
//!
//! 1:1 pure-Rust port of `nokt_smart_light_v08.py`: analyzes optical focus plane, frozen
//! `ConvNeXt-Base` `f3` (`512 × 16 × 16`) semantic foreground, Oklab border distinctiveness,
//! sky mask, natural light-source direction, and existing spatial contrast so `Light Pilot v0.2`
//! only sculpts when the photograph benefits and stays silent on already-dramatic shots.

mod grid;
mod light_map;

pub use light_map::build_discreet_light_map_12;

use grid::{
    N64, P64, area_downsample_scalar_to_64, bilinear_upsample_16_to_64, gaussian_blur_64,
    robust_norm01,
};

use super::descriptor::{
    area_downsample_nchw_to_64, linear_srgb_to_oklab, safe_smoothstep, srgb_to_linear_f32,
};

/// Scene anatomy & discretion telemetry computed from a photo and its `ConvNeXt-Base` `f3` map.
#[derive(Debug, Clone)]
pub struct AnatomyAnalysis {
    pub base_ok_64: Vec<[f32; 3]>,
    pub subject: Vec<f32>,
    pub sky: Vec<f32>,
    pub sky_frac: f32,
    pub lx: f32,
    pub ly: f32,
    pub natural_dir: bool,
    pub l_mean: f32,
    pub deep_dark_frac: f32,
    pub spatial_luma_std: f32,
    pub existing_subj_sep: f32,
    pub subj_hi_damper: f32,
    pub discretion: f32,
}

fn focus_plane_map(img_nchw: &[f32], w: usize, h: usize) -> Vec<f32> {
    let plane = w * h;
    let mut l_full = vec![0.0_f32; plane];
    for i in 0..plane {
        let ok = linear_srgb_to_oklab([
            srgb_to_linear_f32(img_nchw[i]),
            srgb_to_linear_f32(img_nchw[plane + i]),
            srgb_to_linear_f32(img_nchw[2 * plane + i]),
        ]);
        l_full[i] = ok[0];
    }
    let mut focus_full = vec![0.0_f32; plane];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let l0 = l_full[row + x];
            let gx = if x + 1 < w {
                l_full[row + x + 1] - l0
            } else {
                0.0
            };
            let gy = if y + 1 < h {
                l_full[(y + 1) * w + x] - l0
            } else {
                0.0
            };
            let grad = (gx * gx + gy * gy + 1e-8).sqrt();
            focus_full[row + x] = grad * (1.0 - 0.65 * safe_smoothstep(0.72, 0.95, l0));
        }
    }
    robust_norm01(&gaussian_blur_64(
        &area_downsample_scalar_to_64(&focus_full, w, h),
        4.2,
    ))
}

fn semantic_foreground_map(f3_512x16x16: &[f32]) -> Vec<f32> {
    let mut sem16 = vec![0.0_f32; 256];
    if f3_512x16x16.len() >= 512 * 256 {
        let mut bg_proto = [0.0_f32; 512];
        let mut border_cnt = 0.0_f32;
        for y in 0..16 {
            for x in 0..16 {
                if !(2..14).contains(&y) || !(2..14).contains(&x) {
                    border_cnt += 1.0;
                    let idx = y * 16 + x;
                    for c in 0..512 {
                        bg_proto[c] += f3_512x16x16[c * 256 + idx];
                    }
                }
            }
        }
        let inv_b = 1.0 / border_cnt.max(1.0);
        for v in &mut bg_proto {
            *v *= inv_b;
        }
        let mut dist_border = vec![0.0_f32; 256];
        let mut norm_abs = vec![0.0_f32; 256];
        for idx in 0..256 {
            let mut s_diff = 0.0_f32;
            let mut s_abs = 0.0_f32;
            for c in 0..512 {
                let v = f3_512x16x16[c * 256 + idx];
                let d = v - bg_proto[c];
                s_diff += d * d;
                s_abs += v * v;
            }
            dist_border[idx] = s_diff.sqrt();
            norm_abs[idx] = s_abs.sqrt();
        }
        let dn = robust_norm01(&dist_border);
        let an = robust_norm01(&norm_abs);
        for i in 0..256 {
            sem16[i] = 0.65 * dn[i] + 0.35 * an[i];
        }
    }
    robust_norm01(&gaussian_blur_64(&bilinear_upsample_16_to_64(&sem16), 3.8))
}

fn border_salience_map(base_ok_64: &[[f32; 3]]) -> Vec<f32> {
    let mut bg_ok = [0.0_f32; 3];
    let mut b64_cnt = 0.0_f32;
    for y in 0..N64 {
        for x in 0..N64 {
            if !(6..58).contains(&y) || !(6..58).contains(&x) {
                let p = base_ok_64[y * N64 + x];
                bg_ok[0] += p[0];
                bg_ok[1] += p[1];
                bg_ok[2] += p[2];
                b64_cnt += 1.0;
            }
        }
    }
    let inv_b64 = 1.0 / b64_cnt.max(1.0);
    for v in &mut bg_ok {
        *v *= inv_b64;
    }
    let sal_raw: Vec<f32> = base_ok_64
        .iter()
        .map(|p| {
            let dl = p[0] - bg_ok[0];
            let da = p[1] - bg_ok[1];
            let db = p[2] - bg_ok[2];
            (dl * dl + 4.0 * (da * da + db * db) + 1e-8).sqrt()
        })
        .collect();
    robust_norm01(&gaussian_blur_64(&sal_raw, 4.0))
}

fn detect_light_entry(base_ok_64: &[[f32; 3]]) -> (f32, f32, bool) {
    let mut w_sum = 0.0_f32;
    let mut wx_sum = 0.0_f32;
    let mut wy_sum = 0.0_f32;
    for y in 0..N64 {
        let gy = (y as f32 + 0.5) / N64 as f32;
        for x in 0..N64 {
            let gx = (x as f32 + 0.5) / N64 as f32;
            let l = base_ok_64[y * N64 + x][0];
            let w_hi = safe_smoothstep(0.45, 0.85, l) * (1.0 - 0.3 * gy);
            w_sum += w_hi;
            wx_sum += gx * w_hi;
            wy_sum += gy * w_hi;
        }
    }
    let (cx_hi, cy_hi) = if w_sum > 20.0 {
        (wx_sum / w_sum, wy_sum / w_sum)
    } else {
        (0.5, 0.5)
    };
    let dist_center = (cx_hi - 0.5).hypot(cy_hi - 0.5);
    if dist_center > 0.09 {
        let ang = (cy_hi - 0.5).atan2(cx_hi - 0.5);
        (
            (0.5 + 0.42 * ang.cos()).clamp(0.06, 0.94),
            (0.5 + 0.42 * ang.sin()).clamp(0.06, 0.42),
            true,
        )
    } else {
        (0.12, 0.14, false)
    }
}

/// Analyzes `img_nchw` (`3 × h × w` sRGB `[0, 1]`) and `f3_512x16x16` (`512 × 16 × 16`) to
/// produce subject/sky envelopes, light-source direction, and the Adaptive Discretion score.
#[must_use]
pub fn analyze_anatomy_and_discretion(
    img_nchw: &[f32],
    w: usize,
    h: usize,
    f3_512x16x16: &[f32],
) -> AnatomyAnalysis {
    let rgb64 = area_downsample_nchw_to_64(img_nchw, w, h);
    let base_ok_64: Vec<[f32; 3]> = rgb64
        .iter()
        .map(|&rgb| {
            linear_srgb_to_oklab([
                srgb_to_linear_f32(rgb[0]),
                srgb_to_linear_f32(rgb[1]),
                srgb_to_linear_f32(rgb[2]),
            ])
        })
        .collect();

    let focus_n = focus_plane_map(img_nchw, w, h);
    let sem_n = semantic_foreground_map(f3_512x16x16);
    let sal_n = border_salience_map(&base_ok_64);

    // Sky / Backlight Mask
    let sky_raw: Vec<f32> = base_ok_64
        .iter()
        .map(|p| {
            let c = (p[1] * p[1] + p[2] * p[2] + 1e-8).sqrt();
            safe_smoothstep(0.60, 0.86, p[0]) * safe_smoothstep(0.14, 0.04, c)
        })
        .collect();
    let sky: Vec<f32> = gaussian_blur_64(&sky_raw, 2.5)
        .into_iter()
        .map(|v| v.clamp(0.0, 1.0))
        .collect();
    let sky_frac = sky.iter().filter(|&&v| v > 0.35).count() as f32 / P64 as f32;

    // Subject Envelope
    let subj_comb: Vec<f32> = (0..P64)
        .map(|i| (0.45 * focus_n[i] + 0.30 * sem_n[i] + 0.25 * sal_n[i]) * (1.0 - 0.85 * sky[i]))
        .collect();
    let subj_norm = robust_norm01(&gaussian_blur_64(&subj_comb, 2.6));
    let subject: Vec<f32> = subj_norm
        .into_iter()
        .map(|v| safe_smoothstep(0.22, 0.84, v))
        .collect();

    let (lx, ly, natural_dir) = detect_light_entry(&base_ok_64);

    // Adaptive Photographic Discretion Gate
    let mut g4 = [0.0_f32; 16];
    for by in 0..4 {
        for bx in 0..4 {
            let mut s = 0.0_f32;
            for y in (by * 16)..((by + 1) * 16) {
                for x in (bx * 16)..((bx + 1) * 16) {
                    s += base_ok_64[y * N64 + x][0];
                }
            }
            g4[by * 4 + bx] = s / 256.0;
        }
    }
    let g4_mean = g4.iter().copied().sum::<f32>() / 16.0;
    let spatial_luma_std = (g4
        .iter()
        .map(|&v| {
            let d = v - g4_mean;
            d * d
        })
        .sum::<f32>()
        / 15.0)
        .max(0.0)
        .sqrt();

    let l_mean = base_ok_64.iter().map(|p| p[0]).sum::<f32>() / P64 as f32;
    let deep_dark_frac = base_ok_64.iter().filter(|p| p[0] < 0.28).count() as f32 / P64 as f32;

    let mut subj_l_sum = 0.0_f32;
    let mut subj_w_sum = 0.0_f32;
    let mut surr_l_sum = 0.0_f32;
    let mut surr_w_sum = 0.0_f32;
    for i in 0..P64 {
        let sw = subject[i].max(0.0);
        let uw = ((1.0 - subject[i]) * (1.0 - sky[i])).max(0.0);
        subj_l_sum += base_ok_64[i][0] * sw;
        subj_w_sum += sw;
        surr_l_sum += base_ok_64[i][0] * uw;
        surr_w_sum += uw;
    }
    let l_subj = subj_l_sum / subj_w_sum.max(1.0);
    let l_surr = surr_l_sum / surr_w_sum.max(1.0);
    let existing_subj_sep = l_subj - l_surr;

    let drama_need = safe_smoothstep(0.20, 0.11, spatial_luma_std);
    let sep_need = safe_smoothstep(0.28, 0.08, existing_subj_sep);
    let moody_done = safe_smoothstep(0.75, 0.42, deep_dark_frac);
    let subj_hi_damper = safe_smoothstep(0.76, 0.42, l_subj);

    let mut base_need =
        (0.20 + 0.80 * drama_need) * (0.25 + 0.75 * sep_need) * (0.45 + 0.55 * moody_done);
    if spatial_luma_std >= 0.19 {
        base_need *= 0.25;
    }
    let sky_need = if sky_frac > 0.06 {
        0.65 * drama_need
    } else {
        0.0
    };
    let mut discretion = base_need.max(sky_need);
    if discretion < 0.20 {
        discretion = 0.0;
    } else {
        discretion = discretion.min(0.82);
    }

    AnatomyAnalysis {
        base_ok_64,
        subject,
        sky,
        sky_frac,
        lx,
        ly,
        natural_dir,
        l_mean,
        deep_dark_frac,
        spatial_luma_std,
        existing_subj_sep,
        subj_hi_damper,
        discretion,
    }
}

/// Low-key dark moody scenes stay with `v0.7` artistic global; bright/balanced/sky RAWs use `v0.8` RAW Slot-0.
#[must_use]
pub fn should_use_raw_slot0_global(ana: &AnatomyAnalysis) -> bool {
    let is_dark_moody = ana.l_mean < 0.34 || (ana.deep_dark_frac > 0.42 && ana.sky_frac < 0.04);
    !is_dark_moody
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::GradeLightMode;

    fn make_nchw(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Vec<f32> {
        let p = w * h;
        let mut out = vec![0.0_f32; 3 * p];
        for y in 0..h {
            for x in 0..w {
                let rgb = f(x, y);
                let i = y * w + x;
                out[i] = rgb[0];
                out[p + i] = rgb[1];
                out[2 * p + i] = rgb[2];
            }
        }
        out
    }

    #[test]
    fn discretion_silences_already_dramatic_high_contrast_frame() {
        let dramatic = make_nchw(64, 64, |x, _| {
            if x < 32 {
                [0.02, 0.02, 0.03]
            } else {
                [0.95, 0.72, 0.45]
            }
        });
        let ana = analyze_anatomy_and_discretion(&dramatic, 64, 64, &[]);
        assert!(ana.spatial_luma_std > 0.25, "std={}", ana.spatial_luma_std);
        assert_eq!(ana.discretion, 0.0);
        let (_, eff) = build_discreet_light_map_12(&ana, GradeLightMode::AutoSmart, 1.0);
        assert_eq!(eff, 0.0);
    }

    #[test]
    fn flat_midtone_scene_gets_active_discretion_and_raw_route() {
        let flat = make_nchw(64, 64, |x, y| {
            let v = 0.45 + 0.04 * ((x as f32) / 64.0) + 0.03 * ((y as f32) / 64.0);
            [v, v * 0.98, v * 0.95]
        });
        let ana = analyze_anatomy_and_discretion(&flat, 64, 64, &[]);
        assert!(ana.discretion > 0.5, "discretion={}", ana.discretion);
        assert!(should_use_raw_slot0_global(&ana));
    }

    #[test]
    fn dark_low_key_scene_routes_to_v07_artistic_global() {
        let dark = make_nchw(64, 64, |_, _| [0.05, 0.04, 0.04]);
        let ana = analyze_anatomy_and_discretion(&dark, 64, 64, &[]);
        assert!(!should_use_raw_slot0_global(&ana));
    }
}
