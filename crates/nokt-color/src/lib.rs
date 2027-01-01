//! L1 (`nokt-color`): Deterministic linear color math, tone curves, parametric masks, and GPU uniform packing.
//!
//! All formulas in this crate are 100% deterministic, UI-free, and GPU-free.
//! They act as the mathematical reference specification mirrored by `nokt-gpu`'s WGSL shaders.

pub mod blend;
pub mod camera_match;
pub mod channel;
pub mod crop;
pub mod curve;
pub mod detail;
pub mod display;
pub mod geometry;
pub mod grading;
pub mod input;
pub mod lut;
pub mod preview_transform;
pub mod rendering;
pub mod retouch;
pub mod transfer;
pub mod white_balance;

use bytemuck::{Pod, Zeroable};
use nokt_types::{EditParams, HSL_BAND_COUNT, MAX_MASKS};

pub use blend::{blend_edit_params, blend_temperature};
pub use curve::{ControlPoint, ToneCurve};
pub use grading::{
    CurvePreset, HSL_BAND_CENTERS_DEG, build_tone_curve, coverage as mask_coverage,
    curve_offset_from_knot_y, eval_mask_alpha, evaluate_develop_linear,
    evaluate_develop_linear_at_uv, rgb_hue_deg_and_sat, split_toning_tint_rgb, tone_curve_knot_ys,
};
pub use preview_transform::{
    DEFAULT_SNAPSHOT_LONG_EDGE, PreviewError, PreviewImage, PreviewRequest,
    render_display_srgb_reference, render_preview,
};
pub use transfer::{linear_to_srgb, linear_to_srgb_rgb, srgb_to_linear, srgb_to_linear_rgb};
pub use white_balance::{
    estimate_kelvin_from_xyz, white_balance_multipliers, white_balance_multipliers_relative,
};

/// Scene-linear photographic 18% middle gray pivot used for linear contrast.
pub const MIDDLE_GRAY_PIVOT: f32 = 0.18;

/// Rec.709 / Linear sRGB luminance weights.
pub const LUMA_WEIGHTS_REC709: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Computes the linear scene exposure multiplier $2^{\text{ev}}$.
#[must_use]
pub fn exposure_gain(ev: f32) -> f32 {
    2.0_f32.powf(ev)
}

/// Maps darkroom contrast (`-100.0 ..= +100.0`) to a positive power-law slope around 18% gray.
#[must_use]
pub fn contrast_slope(contrast: f32) -> f32 {
    2.0_f32.powf(contrast / 100.0)
}

/// Computes Rec.709 luminance of a linear sRGB triplet.
#[must_use]
pub fn linear_luma(rgb: [f32; 3]) -> f32 {
    LUMA_WEIGHTS_REC709[0] * rgb[0]
        + LUMA_WEIGHTS_REC709[1] * rgb[1]
        + LUMA_WEIGHTS_REC709[2] * rgb[2]
}

mod mask_storage;
pub use mask_storage::{DevelopUniforms, MaskUniforms};

/// Fixed 16-byte-vector prefix shared by develop, display and curve passes.
/// The runtime-sized storage tail holds only active brush segments and matte samples.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct DevelopHeader {
    pub wb_and_exposure: [f32; 4],
    pub tone_basic: [f32; 4],
    pub tone_range: [f32; 4],
    pub grading_flags: [f32; 4],
    pub split_shadows: [f32; 4],
    pub split_highlights: [f32; 4],
    pub split_midtones: [f32; 4],
    pub split_luminance: [f32; 4],
    pub split_meta: [f32; 4],
    pub curve_knots_y: [f32; 4],
    pub hsl_bands: [[f32; 4]; HSL_BAND_COUNT],
    pub curve_lut: [[f32; 4]; 64],
    pub mask_meta: [f32; 4],
    pub masks: [MaskUniforms; MAX_MASKS],
    /// Display-only gain, exponent, chroma, and warm-tone protection.
    pub rendering: [f32; 4],
    pub camera_tone: [[f32; 4]; 8],
    pub camera_chroma: [[f32; 4]; 2],
    pub noise: [f32; 4],
    pub sharpen: [f32; 4],
    pub optics: [f32; 4],
    pub lens_profile: [[f32; 4]; 3],
    pub finishing: [f32; 4],
    pub lut: [f32; 4],
    pub channels: [[f32; 4]; 256],
    pub denoiser: [[f32; 4]; 6],
    pub retouch: retouch::RetouchUniforms,
}

impl DevelopUniforms {
    /// Packs [`EditParams`] (after clamping) into GPU-ready 16-bit linear shader uniforms
    /// assuming unit aspect ratio (`1.0`). Use [`Self::from_edit_params_with_aspect`] when
    /// image dimensions are known so rotated radial masks remain isotropic without shearing.
    #[must_use]
    pub fn from_edit_params(params: &EditParams) -> Self {
        Self::from_edit_params_with_aspect(params, 1.0)
    }

    /// Packs [`EditParams`] (after clamping) with explicit image aspect ratio (`width / height`)
    /// so rotated radial masks execute true rigid Euclidean rotation in image pixel space.
    #[must_use]
    pub fn from_edit_params_with_aspect(params: &EditParams, aspect: f32) -> Self {
        let safe_aspect = if aspect.is_finite() {
            aspect.clamp(0.05, 20.0)
        } else {
            1.0
        };
        let p = params.clone().clamped();
        let mut camera = p
            .camera_match
            .filter(|_| p.profile == nokt_types::RawProfile::Camera);
        if (p.monochrome || p.saturation <= -100.0)
            && let Some(m) = camera.as_mut()
        {
            m.chroma = [[1., 0., 0.], [0., 1., 0.]];
        }
        let wb = white_balance_multipliers_relative(p.temperature, p.reference_temperature, p.tint);
        let exp_gain = exposure_gain(p.exposure);
        let slope = contrast_slope(p.contrast);

        let knots_y = tone_curve_knot_ys(p.tone_curve);
        let curve = if p.master_curve.len() >= 2 {
            ToneCurve::from_points(
                p.master_curve
                    .iter()
                    .map(|&[x, y]| ControlPoint::new(x, y))
                    .collect(),
            )
        } else {
            build_tone_curve(p.tone_curve)
        };
        let curve_enabled = !curve.is_identity();
        let lut_samples = curve.sample_lut(256);

        let mut curve_lut = [[0.0_f32; 4]; 64];
        for (idx, &val) in lut_samples.iter().enumerate() {
            curve_lut[idx / 4][idx % 4] = val;
        }

        let y_hi = lut_samples[255].max(0.0).powf(2.2);
        let y_prev = lut_samples[245].max(0.0).powf(2.2);
        let x_prev = (245.0_f32 / 255.0).powf(2.2);
        let curve_top_slope = ((y_hi - y_prev) / (1.0 - x_prev).max(1e-4)).clamp(0.15, 4.0);

        let shd_tint = split_toning_tint_rgb(p.split_toning.shadows_hue);
        let mid_tint = split_toning_tint_rgb(p.split_toning.midtones_hue);
        let hgh_tint = split_toning_tint_rgb(p.split_toning.highlights_hue);
        let balance_pivot = (0.5 - (p.split_toning.balance / 100.0) * 0.35).clamp(0.15, 0.85);

        let hsl_active = !p.hsl.is_neutral();
        let mut hsl_bands = [[0.0_f32; 4]; HSL_BAND_COUNT];
        for (i, band) in p.hsl.bands.iter().enumerate() {
            let hue_rad = (band.hue / 100.0) * 30.0_f32.to_radians();
            hsl_bands[i] = [
                hue_rad,
                band.saturation / 100.0,
                band.luminance / 100.0,
                0.0,
            ];
        }

        let mask_count = p.masks.len().min(MAX_MASKS);
        let mut out = Self::pack_masks(&p, safe_aspect);
        out.wb_and_exposure = [wb[0], wb[1], wb[2], exp_gain];
        out.tone_basic = [
            slope,
            MIDDLE_GRAY_PIVOT,
            p.highlights / 100.0,
            p.shadows / 100.0,
        ];
        out.tone_range = [
            p.whites / 100.0,
            p.blacks / 100.0,
            p.vibrance / 100.0,
            p.saturation / 100.0,
        ];
        out.grading_flags = [
            if p.monochrome { 1.0 } else { 0.0 },
            p.vignette / 100.0,
            if curve_enabled { 1.0 } else { 0.0 },
            curve_top_slope,
        ];
        out.split_shadows = [
            shd_tint[0],
            shd_tint[1],
            shd_tint[2],
            p.split_toning.shadows_saturation / 100.0,
        ];
        out.split_highlights = [
            hgh_tint[0],
            hgh_tint[1],
            hgh_tint[2],
            p.split_toning.highlights_saturation / 100.0,
        ];
        out.split_midtones = [
            mid_tint[0],
            mid_tint[1],
            mid_tint[2],
            p.split_toning.midtones_saturation / 100.0,
        ];
        out.split_luminance = [
            p.split_toning.shadows_luminance / 100.0,
            p.split_toning.midtones_luminance / 100.0,
            p.split_toning.highlights_luminance / 100.0,
            0.0,
        ];
        out.split_meta = [
            balance_pivot,
            if hsl_active { 1.0 } else { 0.0 },
            y_hi,
            knots_y[4],
        ];
        out.curve_knots_y = [knots_y[0], knots_y[1], knots_y[2], knots_y[3]];
        out.hsl_bands = hsl_bands;
        out.curve_lut = curve_lut;
        out.denoiser = detail::DENOISER;
        out.retouch = retouch::RetouchUniforms::pack(&p, safe_aspect);
        out.channels = channel::lut(&p.channels);
        out.mask_meta = [
            mask_count as f32,
            safe_aspect,
            if p.calibration != nokt_types::CameraCalibration::Legacy {
                1.0
            } else {
                0.0
            },
            0.0,
        ];
        out.rendering = rendering::profile_parameters(p.profile);
        out.camera_tone = camera.map_or([[0.; 4]; 8], |m| {
            std::array::from_fn(|i| std::array::from_fn(|j| m.tone[4 * i + j]))
        });
        out.noise = [
            p.detail.luma_noise * 0.01,
            p.detail.color_noise * 0.01,
            0.,
            0.,
        ];
        out.sharpen = [
            p.detail.amount * 0.01,
            p.detail.radius,
            p.detail.detail * 0.01,
            p.detail.masking * 0.01,
        ];
        out.optics = [
            p.optics.red * 0.0001,
            p.optics.blue * 0.0001,
            p.optics.falloff,
            0.,
        ];
        let [red, blue] = p.geometry.lens_tca;
        let k = p.geometry.lens_falloff;
        let scale = p.geometry.lens[3];
        out.lens_profile = [
            [red[0], red[1], red[2], scale],
            [blue[0], blue[1], blue[2], scale],
            [k[0], k[1], k[2], scale * scale],
        ];
        out.finishing = [
            p.detail.clarity / 100.0,
            p.detail.texture / 100.0,
            p.detail.dehaze / 100.0,
            0.0,
        ];
        out.lut = [p.lut_intensity / 100.0, 0.0, 0.0, 0.0];
        out.camera_chroma =
            camera.map_or([[0.; 4]; 2], |m| m.chroma.map(|[a, b, c]| [a, b, c, 1.]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_uniforms_are_exact_identity() {
        let uniforms = DevelopUniforms::from_edit_params(&EditParams::neutral());
        assert!((uniforms.wb_and_exposure[0] - 1.0).abs() < 1e-5);
        assert!((uniforms.wb_and_exposure[1] - 1.0).abs() < 1e-5);
        assert!((uniforms.wb_and_exposure[2] - 1.0).abs() < 1e-5);
        assert!((uniforms.wb_and_exposure[3] - 1.0).abs() < 1e-6);
        assert!((uniforms.tone_basic[0] - 1.0).abs() < 1e-6);
        assert_eq!(uniforms.grading_flags[2], 0.0);
        assert_eq!(uniforms.split_meta[1], 0.0);
        assert_eq!(uniforms.mask_meta[0], 0.0);

        let sample = [0.18, 0.42, 0.85];
        let result = evaluate_develop_linear(sample, &uniforms);
        for i in 0..3 {
            assert!((result[i] - sample[i]).abs() < 1e-5);
        }
    }

    #[test]
    fn exposure_one_stop_doubles_linear_signal() {
        let params = EditParams {
            exposure: 1.0,
            ..EditParams::neutral()
        };
        let uniforms = DevelopUniforms::from_edit_params(&params);
        let result = evaluate_develop_linear([0.18, 0.18, 0.18], &uniforms);
        for channel in result {
            assert!((channel - 0.36).abs() < 1e-5);
        }
    }

    #[test]
    fn exposure_minus_one_stop_halves_linear_signal() {
        let params = EditParams {
            exposure: -1.0,
            ..EditParams::neutral()
        };
        let uniforms = DevelopUniforms::from_edit_params(&params);
        let result = evaluate_develop_linear([0.40, 0.20, 0.10], &uniforms);
        assert!((result[0] - 0.20).abs() < 1e-5);
        assert!((result[1] - 0.10).abs() < 1e-5);
        assert!((result[2] - 0.05).abs() < 1e-5);
    }

    #[test]
    fn linear_contrast_preserves_middle_gray_and_widens_dynamic_spread() {
        let params = EditParams {
            contrast: 50.0,
            ..EditParams::neutral()
        };
        let uniforms = DevelopUniforms::from_edit_params(&params);

        let mid = evaluate_develop_linear([MIDDLE_GRAY_PIVOT; 3], &uniforms);
        assert!((mid[0] - MIDDLE_GRAY_PIVOT).abs() < 1e-5);

        let dark = evaluate_develop_linear([0.05; 3], &uniforms);
        let bright = evaluate_develop_linear([0.50; 3], &uniforms);
        assert!(dark[0] < 0.05);
        assert!(bright[0] > 0.50);
    }

    #[test]
    fn develop_uniforms_alignment_matches_wgsl_std140() {
        assert_eq!(std::mem::size_of::<MaskUniforms>(), 112);
        // Offset of mask_data in the three WGSL storage layouts.
        assert_eq!(std::mem::size_of::<DevelopHeader>(), 11_504);
        assert_eq!(std::mem::align_of::<DevelopHeader>(), 4);
    }
}

#[cfg(test)]
mod uniform_tests;
