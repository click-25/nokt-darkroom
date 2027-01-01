//! Non-spatial display statistics. No sample locations leave the accumulator.
use nokt_color::{
    HSL_BAND_CENTERS_DEG, rgb_hue_deg_and_sat, srgb_to_linear_rgb, white_balance::neutral_sample,
};
use nokt_types::{EditParams, HSL_BAND_COUNT, TINT_MAX, TINT_MIN};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ColorSummary {
    pub hue_fraction: [f32; HSL_BAND_COUNT],
    pub high_clip_rgb: [f32; 3],
    pub neutral_candidate_fraction: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neutral_wb_set: Option<[f32; 2]>,
}

#[derive(Default)]
pub(super) struct PaletteSamples {
    bands: [u64; HSL_BAND_COUNT],
    high: [u64; 3],
    candidates: u64,
    sum: [f64; 3],
}

impl PaletteSamples {
    pub(super) fn observe(&mut self, encoded: [f32; 3], luma: f32) {
        for (count, c) in self.high.iter_mut().zip(encoded) {
            *count += u64::from(c >= 0.998);
        }
        if !(0.05..=0.95).contains(&luma) {
            return;
        }
        let linear = srgb_to_linear_rgb(encoded);
        let (hue, sat) = rgb_hue_deg_and_sat(linear);
        if sat >= 0.14 {
            let mut nearest = 0;
            let mut distance = f32::MAX;
            for (i, center) in HSL_BAND_CENTERS_DEG.into_iter().enumerate() {
                let d = (hue - center).abs();
                let circular = d.min(360.0 - d);
                if circular < distance {
                    nearest = i;
                    distance = circular;
                }
            }
            self.bands[nearest] += 1;
        }
        // Include moderately tinted gray, but exclude extremes and clipped samples.
        if (0.2..=0.8).contains(&luma) && sat <= 0.45 && encoded.iter().all(|c| *c < 0.98) {
            self.candidates += 1;
            for (sum, c) in self.sum.iter_mut().zip(linear) {
                *sum += f64::from(c);
            }
        }
    }

    pub(super) fn finish(self, total: u64, params: &EditParams) -> ColorSummary {
        let fraction = |n: u64| (10000.0 * n as f64 / total.max(1) as f64).round() as f32 / 10000.0;
        let neutral_wb_set =
            if !params.monochrome && self.candidates >= 32 && self.candidates * 20 >= total {
                let mean = self.sum.map(|v| (v / self.candidates as f64) as f32);
                neutral_sample(mean, params.temperature).map(|[k, dt]| {
                    [
                        k.round(),
                        (params.tint + dt).clamp(TINT_MIN, TINT_MAX).round(),
                    ]
                })
            } else {
                None
            };
        ColorSummary {
            hue_fraction: self.bands.map(fraction),
            high_clip_rgb: self.high.map(fraction),
            neutral_candidate_fraction: fraction(self.candidates),
            neutral_wb_set,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_color::{linear_to_srgb_rgb, white_balance_multipliers_relative};

    #[test]
    fn neutral_candidate_compensates_color_cast_from_current_settings() -> Result<(), &'static str>
    {
        let mut samples = PaletteSamples::default();
        let params = EditParams {
            temperature: 5100.0,
            tint: 10.0,
            ..EditParams::neutral()
        };
        let rgb = [0.28, 0.4, 0.5];
        for _ in 0..64 {
            samples.observe(linear_to_srgb_rgb(rgb), 0.6);
        }
        let [k, tint] = samples
            .finish(64, &params)
            .neutral_wb_set
            .ok_or("missing estimate")?;
        let gains = white_balance_multipliers_relative(k, params.temperature, tint - params.tint);
        let corrected: [f32; 3] = std::array::from_fn(|i| rgb[i] * gains[i]);
        assert!(corrected.iter().all(|c| (c - corrected[1]).abs() < 0.001));
        Ok(())
    }

    #[test]
    fn saturated_and_clipped_colors_are_not_white_balance_targets() {
        let mut samples = PaletteSamples::default();
        for _ in 0..64 {
            samples.observe([1.0, 0.0, 0.1], 0.22);
            samples.observe([0.0, 0.8, 0.0], 0.57);
        }
        let color = samples.finish(128, &EditParams::neutral());
        assert_eq!(color.high_clip_rgb, [0.5, 0.0, 0.0]);
        assert_eq!(color.hue_fraction, [0.5, 0., 0., 0.5, 0., 0., 0., 0.]);
        assert_eq!(color.neutral_wb_set, None);
    }
}
