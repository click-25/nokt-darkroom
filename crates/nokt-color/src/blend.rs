//! Deterministic strength interpolation between an AI proposal baseline and its target.
//!
//! Strength semantics:
//! - `0.0` returns `base` exactly; `1.0` returns `target` exactly.
//! - Exposure interpolates in EV, temperature in reciprocal Kelvin (mired).
//! - Split-toning hues travel the shortest circular arc; a zero-saturation side keeps the
//!   effective hue of the other side.
//! - Monochrome is a discrete operation that switches at 50% when it changed.
//! - Five-zone and free curves interpolate on unified sample positions and are rebuilt in
//!   the same saveable representation.
//! - Existing masks are protected; masks introduced by the target only scale their opacity.

use nokt_types::{
    Detail, EditParams, HslParams, MaskLayer, SplitToningParams, TEMPERATURE_MAX, TEMPERATURE_MIN,
    ToneCurveParams,
};

use crate::{ControlPoint, ToneCurve, build_tone_curve, channel};

const EPS: f32 = 1e-5;

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_angle_deg(a: f32, b: f32, t: f32) -> f32 {
    let mut delta = (b - a).rem_euclid(360.0);
    if delta > 180.0 {
        delta -= 360.0;
    }
    (a + delta * t).rem_euclid(360.0)
}

/// Interpolates color temperature in reciprocal Kelvin so equal strength steps feel even.
#[must_use]
pub fn blend_temperature(base_k: f32, target_k: f32, t: f32) -> f32 {
    let base = base_k.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX);
    let target = target_k.clamp(TEMPERATURE_MIN, TEMPERATURE_MAX);
    if (base - target).abs() <= EPS {
        return base;
    }
    let mired = lerp(1.0 / base, 1.0 / target, t);
    if mired <= 0.0 {
        return base;
    }
    (1.0 / mired).clamp(TEMPERATURE_MIN, TEMPERATURE_MAX)
}

fn curve_of(params: &EditParams) -> ToneCurve {
    if params.master_curve.len() >= 2 {
        ToneCurve::from_points(
            params
                .master_curve
                .iter()
                .map(|&[x, y]| ControlPoint::new(x, y))
                .collect(),
        )
    } else {
        build_tone_curve(params.tone_curve)
    }
}

fn blend_curves(
    base: &EditParams,
    target: &EditParams,
    t: f32,
) -> (ToneCurveParams, Vec<[f32; 2]>) {
    let base_custom = base.master_curve.len() >= 2;
    let target_custom = target.master_curve.len() >= 2;
    if !base_custom && !target_custom {
        let a = base.tone_curve;
        let b = target.tone_curve;
        return (
            ToneCurveParams {
                blacks: lerp(a.blacks, b.blacks, t),
                shadows: lerp(a.shadows, b.shadows, t),
                midtones: lerp(a.midtones, b.midtones, t),
                highlights: lerp(a.highlights, b.highlights, t),
                whites: lerp(a.whites, b.whites, t),
            },
            Vec::new(),
        );
    }
    let base_curve = curve_of(base);
    let target_curve = curve_of(target);
    // Uniform 64-point resampling keeps readback error far below one 8-bit display step.
    let points: Vec<[f32; 2]> = (0..64)
        .map(|i| {
            let x = i as f32 / 63.0;
            let y = lerp(base_curve.evaluate(x), target_curve.evaluate(x), t);
            [x, y.clamp(0.0, 1.0)]
        })
        .collect();
    (ToneCurveParams::identity(), points)
}

fn blend_zone_hue(base_hue: f32, base_sat: f32, target_hue: f32, target_sat: f32, t: f32) -> f32 {
    let a_hue = if base_sat > EPS { base_hue } else { target_hue };
    let b_hue = if target_sat > EPS {
        target_hue
    } else {
        base_hue
    };
    lerp_angle_deg(a_hue, b_hue, t)
}

fn blend_split_toning(
    base: SplitToningParams,
    target: SplitToningParams,
    t: f32,
) -> SplitToningParams {
    SplitToningParams {
        shadows_hue: blend_zone_hue(
            base.shadows_hue,
            base.shadows_saturation,
            target.shadows_hue,
            target.shadows_saturation,
            t,
        ),
        shadows_saturation: lerp(base.shadows_saturation, target.shadows_saturation, t),
        midtones_hue: blend_zone_hue(
            base.midtones_hue,
            base.midtones_saturation,
            target.midtones_hue,
            target.midtones_saturation,
            t,
        ),
        midtones_saturation: lerp(base.midtones_saturation, target.midtones_saturation, t),
        highlights_hue: blend_zone_hue(
            base.highlights_hue,
            base.highlights_saturation,
            target.highlights_hue,
            target.highlights_saturation,
            t,
        ),
        highlights_saturation: lerp(base.highlights_saturation, target.highlights_saturation, t),
        shadows_luminance: lerp(base.shadows_luminance, target.shadows_luminance, t),
        midtones_luminance: lerp(base.midtones_luminance, target.midtones_luminance, t),
        highlights_luminance: lerp(base.highlights_luminance, target.highlights_luminance, t),
        balance: lerp(base.balance, target.balance, t),
    }
}

fn blend_hsl(base: HslParams, target: HslParams, t: f32) -> HslParams {
    let bands = std::array::from_fn(|i| {
        let a = base.bands[i];
        let b = target.bands[i];
        nokt_types::HslBand {
            hue: lerp(a.hue, b.hue, t),
            saturation: lerp(a.saturation, b.saturation, t),
            luminance: lerp(a.luminance, b.luminance, t),
        }
    });
    HslParams { bands }
}

fn blend_masks(base: &[MaskLayer], target: &[MaskLayer], t: f32) -> Vec<MaskLayer> {
    let mut masks = base.to_vec();
    for mask in target {
        if base.iter().any(|existing| existing.id == mask.id) {
            continue;
        }
        let mut added = mask.clone();
        added.opacity = (added.opacity * t).clamp(0.0, 100.0);
        masks.push(added);
    }
    masks
}

/// Blends `base` toward a grading preset `target` by `strength` (`0.0 ..= 1.0`).
///
/// Unlike AI proposal blending, preset intensity scales every global preset parameter:
/// light/tone, curves (master + RGB channels), color/HSL/split toning, detail (clarity,
/// texture, dehaze, sharpening, noise reduction), and creative 3D LUT intensity, while
/// strictly preserving `base`'s white balance, crop, geometry, optics, masks, and RAW anchor.
#[must_use]
pub fn blend_preset_params(base: &EditParams, target: &EditParams, strength: f32) -> EditParams {
    let base = base.clone().clamped();
    let target = target.clone().clamped();
    let t = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if t <= 0.0 {
        return base;
    }
    if t >= 1.0 {
        return target;
    }

    let (tone_curve, master_curve) = blend_curves(&base, &target, t);
    let channels = blend_channel_curves(&base.channels, &target.channels, t);
    let (lut_path, lut_intensity) = blend_lut(&base, &target, t);
    EditParams {
        // Protected fields always stay anchored to `base`.
        temperature: base.temperature,
        reference_temperature: base.reference_temperature,
        tint: base.tint,
        optics: base.optics,
        geometry: base.geometry,
        crop: base.crop,
        pending_reference: base.pending_reference,
        calibration: base.calibration,
        profile: base.profile,
        camera_match: base.camera_match,
        masks: base.masks.clone(),
        // Global preset fields interpolate deterministically.
        exposure: lerp(base.exposure, target.exposure, t),
        contrast: lerp(base.contrast, target.contrast, t),
        highlights: lerp(base.highlights, target.highlights, t),
        shadows: lerp(base.shadows, target.shadows, t),
        whites: lerp(base.whites, target.whites, t),
        blacks: lerp(base.blacks, target.blacks, t),
        vibrance: lerp(base.vibrance, target.vibrance, t),
        saturation: lerp(base.saturation, target.saturation, t),
        monochrome: if base.monochrome == target.monochrome {
            base.monochrome
        } else if t >= 0.5 {
            target.monochrome
        } else {
            base.monochrome
        },
        tone_curve,
        master_curve,
        channels,
        hsl: blend_hsl(base.hsl, target.hsl, t),
        split_toning: blend_split_toning(base.split_toning, target.split_toning, t),
        vignette: lerp(base.vignette, target.vignette, t),
        vignette_shape: nokt_types::VignetteShape {
            midpoint: lerp(
                base.vignette_shape.midpoint,
                target.vignette_shape.midpoint,
                t,
            ),
            feather: lerp(
                base.vignette_shape.feather,
                target.vignette_shape.feather,
                t,
            ),
            roundness: lerp(
                base.vignette_shape.roundness,
                target.vignette_shape.roundness,
                t,
            ),
        },
        grain: nokt_types::FilmGrain {
            amount: lerp(base.grain.amount, target.grain.amount, t),
            size: lerp(base.grain.size, target.grain.size, t),
            roughness: lerp(base.grain.roughness, target.grain.roughness, t),
        },
        repairs: base.repairs.clone(),
        defringe: base.defringe,
        detail: blend_detail(base.detail, target.detail, t),
        lut_path,
        lut_intensity,
    }
    .clamped()
}

fn blend_detail(base: Detail, target: Detail, t: f32) -> Detail {
    Detail {
        luma_noise: lerp(base.luma_noise, target.luma_noise, t),
        color_noise: lerp(base.color_noise, target.color_noise, t),
        amount: lerp(base.amount, target.amount, t),
        radius: lerp(base.radius, target.radius, t),
        detail: lerp(base.detail, target.detail, t),
        masking: lerp(base.masking, target.masking, t),
        clarity: lerp(base.clarity, target.clarity, t),
        texture: lerp(base.texture, target.texture, t),
        dehaze: lerp(base.dehaze, target.dehaze, t),
    }
}

fn blend_channel_curves(
    base: &[Vec<[f32; 2]>; 3],
    target: &[Vec<[f32; 2]>; 3],
    t: f32,
) -> [Vec<[f32; 2]>; 3] {
    std::array::from_fn(|idx| {
        if base[idx].is_empty() && target[idx].is_empty() {
            return Vec::new();
        }
        if base[idx] == target[idx] {
            return base[idx].clone();
        }
        let a = channel::samples(&base[idx]);
        let b = channel::samples(&target[idx]);
        // 15 interior knots in (0, 1) keep the interpolated RGB channel curve smooth and compact.
        const KNOTS: usize = 15;
        let mut points = Vec::with_capacity(KNOTS);
        for k in 1..=KNOTS {
            let x = k as f32 / (KNOTS + 1) as f32;
            let sample_idx = ((x * 255.0).round() as usize).min(255);
            let y = lerp(a[sample_idx], b[sample_idx], t).clamp(0.0, 1.0);
            points.push([x, y]);
        }
        points
    })
}

fn blend_lut(base: &EditParams, target: &EditParams, t: f32) -> (Option<String>, f32) {
    match (&base.lut_path, &target.lut_path) {
        (None, None) => (None, lerp(base.lut_intensity, target.lut_intensity, t)),
        (Some(a), Some(b)) if a == b => (
            Some(a.clone()),
            lerp(base.lut_intensity, target.lut_intensity, t),
        ),
        (None, Some(b)) => (
            Some(b.clone()),
            (target.lut_intensity * t).clamp(0.0, 100.0),
        ),
        (Some(a), None) => (
            Some(a.clone()),
            (base.lut_intensity * (1.0 - t)).clamp(0.0, 100.0),
        ),
        (Some(a), Some(b)) => {
            if t < 0.5 {
                let scale = (1.0 - 2.0 * t).clamp(0.0, 1.0);
                (
                    Some(a.clone()),
                    (base.lut_intensity * scale).clamp(0.0, 100.0),
                )
            } else {
                let scale = (2.0 * t - 1.0).clamp(0.0, 1.0);
                (
                    Some(b.clone()),
                    (target.lut_intensity * scale).clamp(0.0, 100.0),
                )
            }
        }
    }
}

/// Blends `base` toward `target` by `strength` (`0.0 ..= 1.0`) with exact endpoints.
#[must_use]
pub fn blend_edit_params(base: &EditParams, target: &EditParams, strength: f32) -> EditParams {
    let base = base.clone().clamped();
    let target = target.clone().clamped();
    let t = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if t <= 0.0 {
        return base;
    }
    if t >= 1.0 {
        return target;
    }
    interpolate(&base, &target, t)
}

/// Explore a creative delta around a technically corrected base. This never
/// changes the UI slider range. Keep existing layers and their geometry intact.
#[must_use]
pub fn print_bracket(base: &EditParams, target: &EditParams, bold: bool) -> EditParams {
    let t = if bold { 1.45 } else { 0.65 };
    let mut result = interpolate(base, target, t);
    if base.master_curve == target.master_curve && base.tone_curve == target.tone_curve {
        result.master_curve.clone_from(&target.master_curve);
        result.tone_curve = target.tone_curve;
    }
    result.masks.clone_from(&target.masks);
    for mask in &mut result.masks {
        if base.masks.iter().any(|old| old.id == mask.id) {
            continue;
        }
        let a = &mut mask.adjustments;
        a.exposure *= t;
        a.contrast *= t;
        a.shadows *= t;
        a.highlights *= t;
        a.temp_shift *= t;
        a.tint_shift *= t;
        a.saturation *= t;
    }
    result.clamped()
}

fn interpolate(base: &EditParams, target: &EditParams, t: f32) -> EditParams {
    let (tone_curve, master_curve) = blend_curves(base, target, t);
    EditParams {
        // Protected fields always come from the untouched baseline.
        channels: base.channels.clone(),
        vignette_shape: base.vignette_shape,
        grain: base.grain,
        defringe: base.defringe,
        repairs: base.repairs.clone(),
        detail: base.detail,
        optics: base.optics,
        geometry: base.geometry,
        crop: base.crop,
        pending_reference: base.pending_reference,
        calibration: base.calibration,
        profile: base.profile,
        camera_match: base.camera_match,
        reference_temperature: base.reference_temperature,
        lut_path: base.lut_path.clone(),
        lut_intensity: base.lut_intensity,
        // Open fields interpolate deterministically.
        temperature: blend_temperature(base.temperature, target.temperature, t),
        tint: lerp(base.tint, target.tint, t),
        exposure: lerp(base.exposure, target.exposure, t),
        contrast: lerp(base.contrast, target.contrast, t),
        highlights: lerp(base.highlights, target.highlights, t),
        shadows: lerp(base.shadows, target.shadows, t),
        whites: lerp(base.whites, target.whites, t),
        blacks: lerp(base.blacks, target.blacks, t),
        vibrance: lerp(base.vibrance, target.vibrance, t),
        saturation: lerp(base.saturation, target.saturation, t),
        monochrome: if base.monochrome == target.monochrome {
            base.monochrome
        } else if t >= 0.5 {
            target.monochrome
        } else {
            base.monochrome
        },
        tone_curve,
        master_curve,
        hsl: blend_hsl(base.hsl, target.hsl, t),
        split_toning: blend_split_toning(base.split_toning, target.split_toning, t),
        vignette: lerp(base.vignette, target.vignette, t),
        masks: blend_masks(&base.masks, &target.masks, t),
    }
    .clamped()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_types::{HslChannel, MaskKind};

    fn base_with(mutate: impl FnOnce(&mut EditParams)) -> EditParams {
        let mut p = EditParams::neutral();
        mutate(&mut p);
        p.clamped()
    }

    #[test]
    fn print_strength_preserves_corrections_and_bounds_new_local_adjustments() {
        let mut base = EditParams::neutral();
        base.exposure = 0.4;
        base.master_curve = vec![[0., 0.], [0.5, 0.45], [1., 1.]];
        let mut existing = MaskLayer::new_default(1, MaskKind::LinearGradient);
        existing.adjustments.contrast = -15.;
        base.masks.push(existing);
        let mut target = base.clone();
        target.exposure += 1.;
        let mut added = MaskLayer::new_default(2, MaskKind::RadialGradient);
        added.adjustments.exposure = 3.5;
        added.adjustments.temp_shift = 40.;
        target.masks.push(added);
        let soft = print_bracket(&base, &target, false);
        let bold = print_bracket(&base, &target, true);
        assert!((soft.exposure - 1.05).abs() < 0.001);
        assert!((bold.exposure - 1.85).abs() < 0.001);
        assert_eq!(bold.masks[0], base.masks[0]);
        assert_eq!(bold.master_curve, base.master_curve);
        assert_eq!(bold.masks[1].adjustments.exposure, 4.);
        assert!((bold.masks[1].adjustments.temp_shift - 58.).abs() < 0.001);
        assert_eq!(blend_edit_params(&base, &target, 1.45), target);
    }

    #[test]
    fn endpoints_are_exact_and_strength_is_sanitized() {
        let base = base_with(|p| p.exposure = 0.2);
        let target = base_with(|p| p.exposure = 1.0);
        assert_eq!(blend_edit_params(&base, &target, 0.0), base);
        assert_eq!(blend_edit_params(&base, &target, 1.0), target);
        assert_eq!(blend_edit_params(&base, &target, f32::NAN), base);
        assert_eq!(blend_edit_params(&base, &target, -3.0), base);
        assert_eq!(blend_edit_params(&base, &target, 7.0), target);
        assert!((blend_edit_params(&base, &target, 0.5).exposure - 0.6).abs() < 1e-5);
    }

    #[test]
    fn temperature_interpolates_in_reciprocal_kelvin() {
        let base = base_with(|p| p.temperature = 3000.0);
        let target = base_with(|p| p.temperature = 6000.0);
        let mid = blend_edit_params(&base, &target, 0.5).temperature;
        let expected = 1.0 / ((1.0_f32 / 3000.0 + 1.0 / 6000.0) * 0.5);
        assert!(
            (mid - expected).abs() < 1e-2,
            "mid={mid} expected={expected}"
        );
        assert!(mid > 3000.0 && mid < 6000.0);
        assert_eq!(blend_edit_params(&base, &target, 0.0).temperature, 3000.0);
        assert_eq!(blend_edit_params(&base, &target, 1.0).temperature, 6000.0);
    }

    #[test]
    fn monochrome_switches_discretely_at_half_only_when_changed() {
        let base = EditParams::neutral();
        let target = base_with(|p| p.monochrome = true);
        assert!(!blend_edit_params(&base, &target, 0.49).monochrome);
        assert!(blend_edit_params(&base, &target, 0.5).monochrome);
        assert!(blend_edit_params(&base, &target, 0.51).monochrome);

        let both = base_with(|p| p.monochrome = true);
        let other = base_with(|p| {
            p.monochrome = true;
            p.exposure = 1.0;
        });
        assert!(blend_edit_params(&both, &other, 0.2).monochrome);
    }

    #[test]
    fn split_toning_hue_takes_shortest_arc_and_zero_saturation_tracks_active_side() {
        let base = base_with(|p| {
            p.split_toning.shadows_hue = 350.0;
            p.split_toning.shadows_saturation = 80.0;
        });
        let target = base_with(|p| {
            p.split_toning.shadows_hue = 10.0;
            p.split_toning.shadows_saturation = 80.0;
        });
        let mid = blend_edit_params(&base, &target, 0.5)
            .split_toning
            .shadows_hue;
        assert!((mid - 360.0).abs() < 1e-3 || mid.abs() < 1e-3, "mid={mid}");

        let zero_base = base_with(|p| {
            p.split_toning.shadows_hue = 300.0;
            p.split_toning.shadows_saturation = 0.0;
        });
        let active_target = base_with(|p| {
            p.split_toning.shadows_hue = 120.0;
            p.split_toning.shadows_saturation = 60.0;
        });
        let blended = blend_edit_params(&zero_base, &active_target, 0.4).split_toning;
        assert!((blended.shadows_hue - 120.0).abs() < 1e-3);
        let reversed = blend_edit_params(&active_target, &zero_base, 0.4).split_toning;
        assert!((reversed.shadows_hue - 120.0).abs() < 1e-3);
    }

    #[test]
    fn new_masks_only_scale_opacity_and_existing_masks_are_protected() {
        let mut existing = MaskLayer::new_default(1, MaskKind::RadialGradient);
        existing.adjustments.exposure = -0.5;
        let base = base_with(|p| p.masks = vec![existing.clone()]);
        let target = base_with(|p| {
            let mut modified_existing = existing.clone();
            modified_existing.adjustments.exposure = 3.0;
            let mut added = MaskLayer::new_default(2, MaskKind::LinearGradient);
            added.opacity = 80.0;
            added.adjustments.exposure = -1.0;
            p.masks = vec![modified_existing, added];
        });
        let blended = blend_edit_params(&base, &target, 0.25);
        assert_eq!(blended.masks.len(), 2);
        assert_eq!(blended.masks[0].adjustments.exposure, -0.5);
        assert!((blended.masks[1].opacity - 20.0).abs() < 1e-4);
        assert_eq!(blended.masks[1].adjustments.exposure, -1.0);
        let full = blend_edit_params(&base, &target, 1.0);
        assert_eq!(full.masks.len(), 2);
        assert_eq!(full.masks[0].adjustments.exposure, 3.0);
        assert_eq!(full.masks[1].opacity, 80.0);
    }

    #[test]
    fn free_curve_blending_resamples_and_reads_back_within_tolerance() {
        let base = base_with(|p| p.master_curve = vec![[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
        let target = base_with(|p| p.master_curve = vec![[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]]);
        let blended = blend_edit_params(&base, &target, 0.5);
        assert!(blended.master_curve.len() >= 2);
        assert!(blended.tone_curve.is_identity());
        let rebuilt = ToneCurve::from_points(
            blended
                .master_curve
                .iter()
                .map(|&[x, y]| ControlPoint::new(x, y))
                .collect(),
        );
        let base_curve = curve_of(&base);
        let target_curve = curve_of(&target);
        for i in 0..=20 {
            let x = i as f32 / 20.0;
            let expected = lerp(base_curve.evaluate(x), target_curve.evaluate(x), 0.5);
            assert!((rebuilt.evaluate(x) - expected).abs() < 1e-3, "x={x}");
        }
        assert_eq!(
            blend_edit_params(&base, &target, 0.0).master_curve,
            base.master_curve
        );
        assert_eq!(
            blend_edit_params(&base, &target, 1.0).master_curve,
            target.master_curve
        );
    }

    #[test]
    fn zone_to_free_curve_switch_uses_saveable_master_curve() {
        let base = base_with(|p| p.tone_curve = crate::CurvePreset::StrongContrast.params());
        let target = base_with(|p| p.master_curve = vec![[0.0, 0.1], [0.5, 0.5], [1.0, 0.9]]);
        let blended = blend_edit_params(&base, &target, 0.5);
        assert_eq!(blended.tone_curve, ToneCurveParams::identity());
        assert!(blended.master_curve.len() >= 5);
        assert!(
            blended
                .master_curve
                .windows(2)
                .all(|pair| pair[1][0] > pair[0][0])
        );
    }

    #[test]
    fn protected_fields_and_hsl_interpolate_as_specified() {
        let base = base_with(|p| {
            p.reference_temperature = 4800.0;
            p.temperature = 5000.0;
            p.crop = [0.1, 0.1, 0.1, 0.1];
            p.detail.clarity = 10.0;
            p.lut_intensity = 50.0;
            p.hsl.get_mut(HslChannel::Red).saturation = 0.0;
        });
        let target = base_with(|p| {
            p.reference_temperature = 4800.0;
            p.temperature = 6000.0;
            p.crop = [0.2, 0.2, 0.2, 0.2];
            p.detail.clarity = 40.0;
            p.lut_intensity = 90.0;
            p.hsl.get_mut(HslChannel::Red).saturation = 80.0;
        });
        let blended = blend_edit_params(&base, &target, 0.5);
        assert_eq!(blended.reference_temperature, 4800.0);
        assert_eq!(blended.crop, [0.1, 0.1, 0.1, 0.1]);
        assert_eq!(blended.detail.clarity, 10.0);
        assert_eq!(blended.lut_intensity, 50.0);
        assert!((blended.hsl.get(HslChannel::Red).saturation - 40.0).abs() < 1e-4);
    }

    #[test]
    fn preset_blending_scales_detail_channels_and_lut_while_protecting_wb_crop_and_masks() {
        let mut mask = MaskLayer::new_default(1, MaskKind::RadialGradient);
        mask.adjustments.exposure = -0.6;
        let base = base_with(|p| {
            p.temperature = 4600.0;
            p.reference_temperature = 4600.0;
            p.tint = -8.0;
            p.crop = [0.1, 0.05, 0.1, 0.05];
            p.masks = vec![mask.clone()];
            p.exposure = 0.0;
            p.detail.clarity = 0.0;
            p.detail.dehaze = 10.0;
            p.lut_path = None;
            p.lut_intensity = 100.0;
        });
        let target = base_with(|p| {
            p.temperature = 4600.0;
            p.reference_temperature = 4600.0;
            p.tint = -8.0;
            p.crop = [0.1, 0.05, 0.1, 0.05];
            p.masks = vec![mask.clone()];
            p.exposure = 1.0;
            p.detail.clarity = 40.0;
            p.detail.dehaze = 30.0;
            p.channels[0] = vec![[0.5, 0.7]];
            p.lut_path = Some("film.cube".into());
            p.lut_intensity = 80.0;
        });

        assert_eq!(blend_preset_params(&base, &target, 0.0), base);
        assert_eq!(blend_preset_params(&base, &target, 1.0), target);

        let mid = blend_preset_params(&base, &target, 0.5);
        assert!((mid.exposure - 0.5).abs() < 1e-4);
        assert!((mid.detail.clarity - 20.0).abs() < 1e-4);
        assert!((mid.detail.dehaze - 20.0).abs() < 1e-4);
        assert_eq!(mid.lut_path.as_deref(), Some("film.cube"));
        assert!((mid.lut_intensity - 40.0).abs() < 1e-4);
        assert!(!mid.channels[0].is_empty());
        assert!(mid.channels[1].is_empty());
        assert_eq!(mid.temperature, 4600.0);
        assert_eq!(mid.tint, -8.0);
        assert_eq!(mid.crop, [0.1, 0.05, 0.1, 0.05]);
        assert_eq!(mid.masks, vec![mask]);

        // Cross-fading between two different LUTs reaches zero strength at the midpoint.
        let lut_a = base_with(|p| {
            p.lut_path = Some("a.cube".into());
            p.lut_intensity = 100.0;
        });
        let lut_b = base_with(|p| {
            p.lut_path = Some("b.cube".into());
            p.lut_intensity = 60.0;
        });
        let q1 = blend_preset_params(&lut_a, &lut_b, 0.25);
        assert_eq!(q1.lut_path.as_deref(), Some("a.cube"));
        assert!((q1.lut_intensity - 50.0).abs() < 1e-3);
        let q3 = blend_preset_params(&lut_a, &lut_b, 0.75);
        assert_eq!(q3.lut_path.as_deref(), Some("b.cube"));
        assert!((q3.lut_intensity - 30.0).abs() < 1e-3);
    }
}
