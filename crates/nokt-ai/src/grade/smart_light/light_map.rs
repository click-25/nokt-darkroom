//! 12-channel `Light Pilot v0.2` spatial light-intent tensor synthesis.

use crate::grade::GradeLightMode;
use crate::grade::descriptor::safe_smoothstep;

use super::AnatomyAnalysis;
use super::grid::{N64, P64};

/// Builds the 12-channel `64 × 64` NCHW light-intent tensor for `Light Pilot v0.2` and returns
/// `(lm12, effective_strength)`.
#[must_use]
pub fn build_discreet_light_map_12(
    ana: &AnatomyAnalysis,
    mode: GradeLightMode,
    user_strength: f32,
) -> (Vec<f32>, f32) {
    let u = user_strength.clamp(0.0, 1.5);
    let eff = match mode {
        GradeLightMode::Off => 0.0,
        GradeLightMode::AutoSmart => ana.discretion * u,
        GradeLightMode::SubjectPop | GradeLightMode::GoldenBeam => 0.74 * u,
    };

    let mut lm12 = vec![0.0_f32; 12 * P64];
    for i in 0..P64 {
        lm12[i] = ana.base_ok_64[i][0];
        lm12[P64 + i] = ana.base_ok_64[i][1];
        lm12[2 * P64 + i] = ana.base_ok_64[i][2];
    }
    for y in 0..N64 {
        let gy = (y as f32 + 0.5) / N64 as f32;
        for x in 0..N64 {
            let gx = (x as f32 + 0.5) / N64 as f32;
            let i = y * N64 + x;
            lm12[10 * P64 + i] = gx;
            lm12[11 * P64 + i] = gy;
        }
    }

    if eff <= 1e-4 {
        return (lm12, 0.0);
    }

    let pos_scale = 0.45 + 0.55 * ana.subj_hi_damper;
    let ang = (0.55 - ana.ly).atan2(0.50 - ana.lx);
    let ca = ang.cos();
    let sa = ang.sin();
    let ox = 1.0 - ana.lx;
    let oy = (1.0 - ana.ly * 0.85).max(0.25);
    let vx = ox - ana.lx;
    let vy = oy - ana.ly;
    let v_len2 = (vx * vx + vy * vy).max(1e-4);
    let has_sky = ana.sky_frac > 0.04;
    let w_subj = if ana.natural_dir { 0.65 } else { 0.38 };
    let w_beam = if ana.natural_dir { 0.50 } else { 0.82 };

    for y in 0..N64 {
        let gy = (y as f32 + 0.5) / N64 as f32;
        for x in 0..N64 {
            let gx = (x as f32 + 0.5) / N64 as f32;
            let i = y * N64 + x;
            let base_l = ana.base_ok_64[i][0];
            let s = ana.subject[i];
            let sky = ana.sky[i];
            let surr = (1.0 - s) * (1.0 - sky);

            let hi_safe = 1.0 - 0.92 * safe_smoothstep(0.52, 0.84, base_l);
            let shd_safe = safe_smoothstep(0.08, 0.30, base_l);

            let dx = gx - ana.lx;
            let dy = gy - ana.ly;
            let u_rot = dx * ca + dy * sa;
            let v_rot = -dx * sa + dy * ca;
            let beam = (-0.5 * ((u_rot / 0.52).powi(2) + (v_rot / 0.34).powi(2))).exp();
            let proj = (((gx - ana.lx) * vx + (gy - ana.ly) * vy) / v_len2).clamp(0.0, 1.0);
            let shade = safe_smoothstep(0.32, 0.96, proj);

            let sky_term = if has_sky { 0.15 * sky } else { 0.0 };
            let sky_b = if has_sky { 0.020 * sky } else { 0.0 };

            let (dl, da, db, dc, dcon) = match mode {
                GradeLightMode::SubjectPop => (
                    (0.12 * pos_scale * s * hi_safe) - (0.16 * surr * shd_safe) - sky_term,
                    0.006 * s - 0.005 * surr,
                    0.018 * pos_scale * s * hi_safe - 0.022 * surr - sky_b,
                    0.014 * s - 0.022 * surr,
                    0.022 * s - 0.012 * surr,
                ),
                GradeLightMode::GoldenBeam => (
                    (0.16 * pos_scale * beam * hi_safe)
                        - (0.17 * shade * shd_safe)
                        - 0.8 * sky_term,
                    0.012 * pos_scale * beam * hi_safe - 0.005 * shade,
                    0.044 * pos_scale * beam * hi_safe - 0.026 * shade - 0.8 * sky_b,
                    0.018 * pos_scale * beam * hi_safe - 0.020 * shade,
                    -0.018 * beam + 0.012 * shade,
                ),
                GradeLightMode::AutoSmart | GradeLightMode::Off => {
                    let sky_w = if has_sky { 1.10 } else { 0.0 };
                    (
                        w_subj * (0.11 * pos_scale * s * hi_safe - 0.14 * surr * shd_safe)
                            + w_beam
                                * (0.15 * pos_scale * beam * hi_safe - 0.14 * shade * shd_safe)
                            - sky_w * sky_term,
                        w_subj * 0.005 * s + w_beam * 0.010 * pos_scale * beam * hi_safe
                            - 0.004 * shade,
                        w_subj * 0.014 * pos_scale * s * hi_safe
                            + w_beam * 0.038 * pos_scale * beam * hi_safe
                            - 0.024 * shade
                            - sky_w * sky_b,
                        w_subj * 0.012 * s + w_beam * 0.015 * pos_scale * beam * hi_safe
                            - 0.020 * surr,
                        w_subj * 0.015 * s - w_beam * 0.015 * beam,
                    )
                }
            };

            let dl = (dl * eff).clamp(-0.22, 0.22);
            let da = (da * eff).clamp(-0.07, 0.07);
            let db = (db * eff).clamp(-0.09, 0.09);
            let dc = (dc * eff).clamp(-0.07, 0.07);
            let dcon = (dcon * eff).clamp(-0.05, 0.05);
            let dl_hi = dl * safe_smoothstep(0.50, 0.85, base_l);
            let dl_lo = dl * safe_smoothstep(0.50, 0.15, base_l);

            lm12[3 * P64 + i] = dl;
            lm12[4 * P64 + i] = da;
            lm12[5 * P64 + i] = db;
            lm12[6 * P64 + i] = dc;
            lm12[7 * P64 + i] = dcon;
            lm12[8 * P64 + i] = dl_hi;
            lm12[9 * P64 + i] = dl_lo;
        }
    }

    (lm12, eff)
}
