//! Physically grounded white balance multipliers & CCT estimation in linear sRGB working space.
//!
//! Uses Kang et al. (2002) Planckian locus chromaticity approximation converted via
//! CIE XYZ -> Linear sRGB and anchored to each photo's `reference_temperature` (As-Shot WB)
//! so that `(temperature == reference_temperature, tint == 0)` is always an exact `[1.0, 1.0, 1.0]`
//! identity and luminance stays invariant as white balance changes.

use nokt_types::{TEMPERATURE_MAX, TEMPERATURE_MIN, TEMPERATURE_NEUTRAL, TINT_MAX, TINT_MIN};

use crate::LUMA_WEIGHTS_REC709;

/// Approximates CIE 1931 `(x, y)` chromaticity on the Planckian locus for `kelvin` in `[1667, 25000]`.
#[must_use]
fn planckian_xy(kelvin: f64) -> (f64, f64) {
    let t = kelvin.clamp(1667.0, 25000.0);
    let inv_t = 1.0 / t;
    let inv_t2 = inv_t * inv_t;
    let inv_t3 = inv_t2 * inv_t;

    let x = if t <= 4000.0 {
        -0.266_123_9e9 * inv_t3 - 0.234_358_9e6 * inv_t2 + 0.877_695_6e3 * inv_t + 0.179_910
    } else {
        -3.025_846_9e9 * inv_t3 + 2.107_037_9e6 * inv_t2 + 0.222_634_7e3 * inv_t + 0.240_390
    };

    let x2 = x * x;
    let x3 = x2 * x;
    let y = if t <= 2222.0 {
        -1.106_381_4 * x3 - 1.348_110_2 * x2 + 2.185_558_3 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x3 - 1.374_185_9 * x2 + 2.091_370_2 * x - 0.167_488_67
    } else {
        3.081_758_0 * x3 - 5.873_386_7 * x2 + 3.751_129_9 * x - 0.370_014_83
    };

    (x, y.max(1e-6))
}

/// Converts CIE XYZ (`Y = 1.0`) to Linear sRGB (D65 primaries).
#[must_use]
fn xyz_to_linear_srgb(x: f64, y: f64, z: f64) -> [f64; 3] {
    let r = 3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z;
    let g = -0.969_266_0 * x + 1.876_010_8 * y + 0.041_556_0 * z;
    let b = 0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z;
    [r.max(1e-6), g.max(1e-6), b.max(1e-6)]
}

/// Computes the linear sRGB color of a Planckian illuminant at `kelvin`.
#[must_use]
fn illuminant_linear_srgb(kelvin: f64) -> [f64; 3] {
    let (cx, cy) = planckian_xy(kelvin);
    let big_x = cx / cy;
    let big_y = 1.0;
    let big_z = (1.0 - cx - cy) / cy;
    xyz_to_linear_srgb(big_x, big_y, big_z)
}

/// Estimates correlated color temperature (Kelvin, clamped to `[2000, 10000]`) from a scene
/// illuminant CIE XYZ tristimulus vector.
///
/// Uses exact monotone bisection against [`planckian_xy`] CIE `x` so that estimating a camera's
/// As-Shot Kelvin from RAW `wb_coeffs` + `cam_to_xyz` is self-consistent with our forward WB model.
#[must_use]
pub fn estimate_kelvin_from_xyz(xyz: [f32; 3]) -> f32 {
    let x = f64::from(xyz[0]).max(0.0);
    let y = f64::from(xyz[1]).max(0.0);
    let z = f64::from(xyz[2]).max(0.0);
    let sum = x + y + z;
    if !sum.is_finite() || sum <= 1e-9 {
        return TEMPERATURE_NEUTRAL;
    }

    let target_x = x / sum;
    let mut lo = f64::from(TEMPERATURE_MIN);
    let mut hi = f64::from(TEMPERATURE_MAX);

    // Along the Planckian locus, CIE chromaticity `x` strictly decreases as Kelvin increases.
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        let (mid_x, _) = planckian_xy(mid);
        if mid_x > target_x {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    (0.5 * (lo + hi)) as f32
}

/// Computes luminance-preserving linear RGB white balance multipliers anchored at 5500K.
#[must_use]
pub fn white_balance_multipliers(temperature_k: f32, tint: f32) -> [f32; 3] {
    white_balance_multipliers_relative(temperature_k, TEMPERATURE_NEUTRAL, tint)
}

/// Computes luminance-preserving linear RGB white balance multipliers relative to an image's
/// `reference_kelvin` (As-Shot camera WB).
///
/// Photographic darkroom convention:
/// - `temperature_k == reference_kelvin, tint == 0.0` -> `[1.0, 1.0, 1.0]` (exact identity).
/// - Dragging `temperature_k` higher than `reference_kelvin` warms the image (R up, B down).
/// - Dragging `temperature_k` lower than `reference_kelvin` cools the image (B up, R down).
/// - Positive tint shifts toward magenta (reduces G relative to R/B); negative shifts toward green.
#[must_use]
pub fn white_balance_multipliers_relative(
    temperature_k: f32,
    reference_kelvin: f32,
    tint: f32,
) -> [f32; 3] {
    let temp = f64::from(temperature_k.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX));
    let ref_temp = f64::from(reference_kelvin.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX));
    let tint_clamped = f64::from(tint.clamp(TINT_MIN, TINT_MAX));

    let ref_rgb = illuminant_linear_srgb(ref_temp);
    let target_rgb = illuminant_linear_srgb(temp);

    // Dividing by target illuminant relative to reference_kelvin gives intuitive darkroom WB:
    // assuming a cooler scene light (higher K) boosts warm channels; assuming warmer light boosts cool channels.
    let mut r = ref_rgb[0] / target_rgb[0];
    let mut g = ref_rgb[1] / target_rgb[1];
    let mut b = ref_rgb[2] / target_rgb[2];

    // Smooth green-magenta tint adjustment: +/-100 maps smoothly to ~+/-25% green ratio.
    let tint_scale = 2.0_f64.powf(-tint_clamped / 300.0);
    g *= tint_scale;

    // Normalize by Rec.709 luminance so neutral grays preserve exposure across WB shifts.
    let luma = f64::from(LUMA_WEIGHTS_REC709[0]) * r
        + f64::from(LUMA_WEIGHTS_REC709[1]) * g
        + f64::from(LUMA_WEIGHTS_REC709[2]) * b;
    let norm = if luma > 1e-9 { 1.0 / luma } else { 1.0 };

    r *= norm;
    g *= norm;
    b *= norm;

    [r as f32, g as f32, b as f32]
}

/// Solve the monotone red/blue ratio first, then invert the green tint scale.
pub fn neutral_sample(rgb: [f32; 3], reference: f32) -> Option<[f32; 2]> {
    if rgb.iter().any(|&c| !c.is_finite() || c < 0.0001) {
        return None;
    }
    let [r, g, b] = rgb;
    let (mut lo, mut hi) = (TEMPERATURE_MIN, TEMPERATURE_MAX);
    for _ in 0..18 {
        let k = (lo + hi) * 0.5;
        let [red, _, blue] = white_balance_multipliers_relative(k, reference, 0.);
        if r * red > b * blue { hi = k } else { lo = k }
    }
    let k = (lo + hi) * 0.5;
    let [red, green, blue] = white_balance_multipliers_relative(k, reference, 0.);
    Some([
        k,
        (300. * (2. * g * green / (r * red + b * blue)).log2()).clamp(TINT_MIN, TINT_MAX),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_temperature_and_tint_is_identity() {
        let wb = white_balance_multipliers(TEMPERATURE_NEUTRAL, 0.0);
        assert!((wb[0] - 1.0).abs() < 1e-5);
        assert!((wb[1] - 1.0).abs() < 1e-5);
        assert!((wb[2] - 1.0).abs() < 1e-5);

        // Also exact identity when anchored at a 3200K indoor As-Shot reference!
        let indoor = white_balance_multipliers_relative(3200.0, 3200.0, 0.0);
        assert!((indoor[0] - 1.0).abs() < 1e-5);
        assert!((indoor[1] - 1.0).abs() < 1e-5);
        assert!((indoor[2] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn higher_kelvin_warms_and_lower_kelvin_cools() {
        let warm = white_balance_multipliers(8000.0, 0.0);
        let cool = white_balance_multipliers(3200.0, 0.0);

        assert!(warm[0] > warm[2], "8000K should warm image: {warm:?}");
        assert!(cool[2] > cool[0], "3200K should cool image: {cool:?}");
    }

    #[test]
    fn white_balance_preserves_neutral_luminance() {
        for temp in [2500.0, 3500.0, 5500.0, 7500.0, 9500.0] {
            for tint in [-60.0, 0.0, 60.0] {
                let wb = white_balance_multipliers(temp, tint);
                let luma = LUMA_WEIGHTS_REC709[0] * wb[0]
                    + LUMA_WEIGHTS_REC709[1] * wb[1]
                    + LUMA_WEIGHTS_REC709[2] * wb[2];
                assert!(
                    (luma - 1.0).abs() < 1e-5,
                    "luma drifted for ({temp}, {tint}): {luma}"
                );
            }
        }
    }

    #[test]
    fn white_balance_is_monotonic_across_kelvin_range() {
        let temps = [2000.0, 3000.0, 4000.0, 5500.0, 7000.0, 8500.0, 10000.0];
        let ratios: Vec<f32> = temps
            .iter()
            .map(|&t| {
                let wb = white_balance_multipliers(t, 0.0);
                wb[0] / wb[2]
            })
            .collect();
        for pair in ratios.windows(2) {
            assert!(
                pair[1] > pair[0],
                "R/B ratio must increase monotonically with Kelvin: {ratios:?}"
            );
        }
    }

    #[test]
    fn kelvin_estimation_roundtrips_planckian_illuminants() {
        for expected_k in [2500.0_f32, 3200.0, 4500.0, 5500.0, 6500.0, 8500.0] {
            let (cx, cy) = planckian_xy(f64::from(expected_k));
            let xyz = [(cx / cy) as f32, 1.0_f32, ((1.0 - cx - cy) / cy) as f32];
            let estimated = estimate_kelvin_from_xyz(xyz);
            assert!(
                (estimated - expected_k).abs() < 2.0,
                "expected {expected_k}K, estimated {estimated}K"
            );
        }
    }

    #[test]
    fn kelvin_estimation_falls_back_to_neutral_for_degenerate_xyz() {
        for xyz in [
            [0.0; 3],
            [f32::NAN; 3],
            [f32::INFINITY, 0.0, 0.0],
            [-1.0, -2.0, -3.0],
        ] {
            assert_eq!(estimate_kelvin_from_xyz(xyz), TEMPERATURE_NEUTRAL);
        }
    }
}
