//! Exact IEC 61966-2-1 sRGB <-> Scene-Linear transfer functions.

/// Converts a single sRGB-encoded channel in `[0.0, 1.0]` to scene-linear radiance.
#[must_use]
pub fn srgb_to_linear(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c >= 1.0 {
        return 1.0;
    }
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a single scene-linear channel to display-encoded sRGB in `[0.0, 1.0]`.
#[must_use]
pub fn linear_to_srgb(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c >= 1.0 {
        return 1.0;
    }
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts an sRGB RGB triplet to linear sRGB.
#[must_use]
pub fn srgb_to_linear_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(rgb[0]),
        srgb_to_linear(rgb[1]),
        srgb_to_linear(rgb[2]),
    ]
}

/// Converts a linear sRGB RGB triplet to display sRGB.
#[must_use]
pub fn linear_to_srgb_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        linear_to_srgb(rgb[0]),
        linear_to_srgb(rgb[1]),
        linear_to_srgb(rgb[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_linear_roundtrip_is_accurate_across_full_range() {
        for i in 0..=255 {
            let srgb = f32::from(i as u8) / 255.0;
            let linear = srgb_to_linear(srgb);
            let recovered = linear_to_srgb(linear);
            assert!(
                (srgb - recovered).abs() < 1e-5,
                "roundtrip mismatch at {srgb}: recovered {recovered}"
            );
        }
    }

    #[test]
    fn srgb_endpoints_and_midgray_match_standard() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert_eq!(srgb_to_linear(1.0), 1.0);
        assert_eq!(linear_to_srgb(0.0), 0.0);
        assert_eq!(linear_to_srgb(1.0), 1.0);
        // 18% linear gray corresponds to ~0.4613 sRGB
        let mid_srgb = linear_to_srgb(0.18);
        assert!((mid_srgb - 0.461_356).abs() < 1e-4);
    }

    #[test]
    fn rgb_helpers_clamp_out_of_range_and_match_scalar_functions() {
        let srgb = srgb_to_linear_rgb([-0.5, 0.5, 2.0]);
        assert_eq!(srgb, [0.0, srgb_to_linear(0.5), 1.0]);
        let linear = linear_to_srgb_rgb([-1.0, 0.18, 3.0]);
        assert_eq!(linear, [0.0, linear_to_srgb(0.18), 1.0]);
        for value in [-0.25, 0.0, 0.02, 0.18, 0.5, 1.0, 1.5] {
            let scalar = linear_to_srgb(value);
            assert_eq!(linear_to_srgb_rgb([value; 3]), [scalar; 3]);
            assert_eq!(srgb_to_linear_rgb([value; 3]), [srgb_to_linear(value); 3]);
        }
    }
}
