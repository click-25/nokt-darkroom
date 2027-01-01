//! Synthetic scene-linear `Rgba16Float` studio darkroom calibration image.
//!
//! Designed to validate and visually showcase:
//! - True 16-bit floating-point HDR highlight headroom (radiance > 1.0 recoverable at -EV)
//! - Smooth continuous twilight landscape tonal rolloff (no 8-bit banding)
//! - Calibrated neutral 18% middle gray, 11-step zone ramp, and ColorChecker-inspired swatches

use half::f16;
use nokt_color::srgb_to_linear_rgb;
use nokt_types::ImageDimensions;

/// Generates a deterministic scene-linear `Rgba16Float` buffer (`[f16; 4]` per pixel).
#[must_use]
pub fn generate_studio_test_chart(dimensions: ImageDimensions) -> Vec<[f16; 4]> {
    let width = dimensions.width.max(1);
    let height = dimensions.height.max(1);
    let mut pixels = Vec::with_capacity((width as usize).saturating_mul(height as usize));

    // Classic studio reference sRGB swatches converted to scene-linear.
    let swatches_srgb: [[f32; 3]; 8] = [
        [0.45, 0.32, 0.26], // Dark skin
        [0.76, 0.58, 0.50], // Light skin
        [0.36, 0.48, 0.62], // Blue sky
        [0.34, 0.42, 0.26], // Foliage
        [0.78, 0.34, 0.24], // Terracotta
        [0.91, 0.77, 0.20], // Golden yellow
        [0.21, 0.54, 0.56], // Deep cyan
        [0.68, 0.22, 0.28], // Crimson
    ];
    let swatches_linear: [[f32; 3]; 8] = swatches_srgb.map(srgb_to_linear_rgb);

    let wf = width as f32;
    let hf = height as f32;

    for y in 0..height {
        let v = (y as f32 + 0.5) / hf;
        for x in 0..width {
            let u = (x as f32 + 0.5) / wf;

            let rgb = if v < 0.62 {
                // Upper studio twilight sky + layered ridge + HDR solar disc (> 1.0 linear!).
                let sky_t = (v / 0.62).clamp(0.0, 1.0);
                let zenith = [0.025_f32, 0.055, 0.14];
                let horizon = [0.68_f32, 0.34, 0.16];
                let mut col = [
                    zenith[0] + (horizon[0] - zenith[0]) * sky_t.powf(1.8),
                    zenith[1] + (horizon[1] - zenith[1]) * sky_t.powf(2.1),
                    zenith[2] + (horizon[2] - zenith[2]) * sky_t.powf(2.4),
                ];

                // Soft HDR sun glow centered near (0.68, 0.28) with radiance peaking at ~2.8 linear
                // so pulling exposure down reveals smooth 16-bit highlight detail.
                let dx = (u - 0.68) * (wf / hf);
                let dy = v - 0.28;
                let dist = (dx * dx + dy * dy).sqrt();
                let core = (-dist * dist / 0.0022).exp() * 2.4;
                let halo = (-dist * dist / 0.032).exp() * 0.42;
                col[0] += core * 1.15 + halo * 1.10;
                col[1] += core * 0.92 + halo * 0.68;
                col[2] += core * 0.65 + halo * 0.32;

                // Analytic smoothstep helper for anti-aliased horizon silhouettes (~1.5 px AA).
                let aa_step = |edge: f32, val: f32| -> f32 {
                    let half_w = 0.85 / hf;
                    let t = ((val - (edge - half_w)) / (2.0 * half_w)).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };

                // Distant atmospheric mountain ridge (anti-aliased edge)
                let far_ridge = 0.46 - 0.08 * (u * 5.2 + 0.4).sin() - 0.035 * (u * 13.0).cos();
                let far_a = aa_step(far_ridge, v);
                if far_a > 0.0 {
                    let depth = ((v - far_ridge).max(0.0) / 0.18).clamp(0.0, 1.0);
                    let far_col = [
                        0.055 * (1.0 - depth) + 0.025 * depth,
                        0.068 * (1.0 - depth) + 0.030 * depth,
                        0.105 * (1.0 - depth) + 0.048 * depth,
                    ];
                    col = [
                        col[0] + (far_col[0] - col[0]) * far_a,
                        col[1] + (far_col[1] - col[1]) * far_a,
                        col[2] + (far_col[2] - col[2]) * far_a,
                    ];
                }

                // Foreground dark silhouette ridge (anti-aliased edge)
                let near_ridge =
                    0.54 - 0.065 * (u * 3.8 + 2.2).sin() - 0.025 * (u * 11.3 + 0.7).cos();
                let near_a = aa_step(near_ridge, v);
                if near_a > 0.0 {
                    let rim = (1.0 - ((v - near_ridge).max(0.0) * 38.0).clamp(0.0, 1.0)) * 0.05;
                    let near_col = [0.014 + rim * 1.4, 0.015 + rim * 0.9, 0.019 + rim * 0.6];
                    col = [
                        col[0] + (near_col[0] - col[0]) * near_a,
                        col[1] + (near_col[1] - col[1]) * near_a,
                        col[2] + (near_col[2] - col[2]) * near_a,
                    ];
                }

                col
            } else if v < 0.76 {
                // 11-step photographic Zone System grayscale ramp (with exact 0.18 middle gray at center).
                let margin = 0.04;
                if u < margin || u > (1.0 - margin) {
                    [0.018, 0.018, 0.019]
                } else {
                    let norm_u = (u - margin) / (1.0 - 2.0 * margin);
                    let step = (norm_u * 11.0).floor().clamp(0.0, 10.0);
                    // Centered on step 5 -> 0.18 * 2^((step - 5) * 0.65)
                    let ev_offset = (step - 5.0) * 0.65;
                    let gray = 0.18 * 2.0_f32.powf(ev_offset);
                    [gray, gray, gray]
                }
            } else if v < 0.96 {
                // 8 calibrated ColorChecker-inspired linear swatches on dark neutral matte.
                let margin = 0.04;
                if u < margin || u > (1.0 - margin) {
                    [0.018, 0.018, 0.019]
                } else {
                    let norm_u = (u - margin) / (1.0 - 2.0 * margin);
                    let cell = norm_u * 8.0;
                    let idx = (cell.floor() as usize).min(7);
                    let local_u = cell.fract();
                    let local_v = (v - 0.76) / 0.20;
                    if !(0.06..=0.94).contains(&local_u) || !(0.10..=0.90).contains(&local_v) {
                        [0.018, 0.018, 0.019]
                    } else {
                        swatches_linear[idx]
                    }
                }
            } else {
                // Dark neutral framing strip
                [0.018, 0.018, 0.019]
            };

            pixels.push([
                f16::from_f32(rgb[0]),
                f16::from_f32(rgb[1]),
                f16::from_f32(rgb[2]),
                f16::ONE,
            ]);
        }
    }

    pixels
}

/// Generates a uniform scene-linear `Rgba16Float` flat-field image for exact math regression tests.
#[must_use]
pub fn generate_solid_linear_chart(
    dimensions: ImageDimensions,
    linear_rgb: [f32; 3],
) -> Vec<[f16; 4]> {
    let pixel = [
        f16::from_f32(linear_rgb[0]),
        f16::from_f32(linear_rgb[1]),
        f16::from_f32(linear_rgb[2]),
        f16::ONE,
    ];
    vec![pixel; dimensions.pixel_count()]
}
