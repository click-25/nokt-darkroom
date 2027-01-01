use nokt_types::{EditParams, HslChannel, MaskKind, MaskLayer, SplitToningParams};

use super::*;

#[test]
fn highlights_and_shadows_target_opposite_tonal_zones() {
    let recover = DevelopUniforms::from_edit_params(&EditParams {
        highlights: -80.0,
        ..EditParams::neutral()
    });
    let lift = DevelopUniforms::from_edit_params(&EditParams {
        shadows: 80.0,
        ..EditParams::neutral()
    });

    let hdr_px = [1.8_f32, 1.8, 1.8];
    let dark_px = [0.03_f32, 0.03, 0.03];

    let rec_hdr = evaluate_develop_linear(hdr_px, &recover)[0];
    let rec_dark = evaluate_develop_linear(dark_px, &recover)[0];
    assert!(rec_hdr < hdr_px[0] * 0.65);
    assert!((rec_dark - dark_px[0]).abs() < 1e-4);

    let lift_dark = evaluate_develop_linear(dark_px, &lift)[0];
    let lift_hdr = evaluate_develop_linear(hdr_px, &lift)[0];
    assert!(lift_dark > dark_px[0] * 2.0);
    assert!((lift_hdr - hdr_px[0]).abs() < 1e-3);
}

#[test]
fn hsl_red_band_modulates_reds_without_shifting_neutral_grays() {
    let mut params = EditParams::neutral();
    params.hsl.get_mut(HslChannel::Red).luminance = 80.0;
    params.hsl.get_mut(HslChannel::Red).saturation = -50.0;
    let uniforms = DevelopUniforms::from_edit_params(&params);

    let gray = evaluate_develop_linear([0.25, 0.25, 0.25], &uniforms);
    assert!((gray[0] - 0.25).abs() < 1e-5);
    assert!((gray[1] - 0.25).abs() < 1e-5);
    assert!((gray[2] - 0.25).abs() < 1e-5);

    let red = evaluate_develop_linear([0.50, 0.08, 0.08], &uniforms);
    assert!(linear_luma(red) > linear_luma([0.50, 0.08, 0.08]));
}

#[test]
fn monochrome_and_split_toning_produce_toned_bw_print() {
    let params = EditParams {
        monochrome: true,
        split_toning: SplitToningParams {
            shadows_hue: 220.0,
            shadows_saturation: 60.0,
            highlights_hue: 40.0,
            highlights_saturation: 60.0,
            ..SplitToningParams::neutral()
        },
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);

    let dark = evaluate_develop_linear([0.04, 0.04, 0.04], &uniforms);
    let bright = evaluate_develop_linear([0.80, 0.80, 0.80], &uniforms);
    assert!(dark[2] > dark[0], "shadows should tint cool blue: {dark:?}");
    assert!(
        bright[0] > bright[2],
        "highlights should tint warm gold: {bright:?}"
    );
}

#[test]
fn custom_master_curve_overrides_five_zone_curve() {
    let params = EditParams {
        tone_curve: CurvePreset::StrongContrast.params(),
        master_curve: vec![[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]],
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let mid = evaluate_develop_linear([0.25, 0.25, 0.25], &uniforms);
    let zone_only = DevelopUniforms::from_edit_params(&EditParams {
        tone_curve: CurvePreset::StrongContrast.params(),
        ..EditParams::neutral()
    });
    let zone_mid = evaluate_develop_linear([0.25, 0.25, 0.25], &zone_only);
    assert!(mid[0] > zone_mid[0]);
}

#[test]
fn midtone_tint_and_zone_luminance_grade_independently() {
    let params = EditParams {
        split_toning: SplitToningParams {
            midtones_hue: 120.0,
            midtones_saturation: 60.0,
            midtones_luminance: 50.0,
            ..SplitToningParams::neutral()
        },
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let base = evaluate_develop_linear(
        [0.18, 0.18, 0.18],
        &DevelopUniforms::from_edit_params(&EditParams::neutral()),
    );
    let graded = evaluate_develop_linear([0.18, 0.18, 0.18], &uniforms);
    assert!(graded[1] > graded[0]);
    assert!(graded[1] > base[1]);
}

#[test]
fn faded_matte_tone_curve_lifts_blacks_and_preserves_hdr_monotonicity() {
    let params = EditParams {
        tone_curve: CurvePreset::FadedMatte.params(),
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);

    let black = evaluate_develop_linear([0.0, 0.0, 0.0], &uniforms)[0];
    let hdr_1 = evaluate_develop_linear([1.2, 1.2, 1.2], &uniforms)[0];
    let hdr_2 = evaluate_develop_linear([2.0, 2.0, 2.0], &uniforms)[0];
    assert!(
        black > 0.002,
        "faded matte should lift black floor: {black}"
    );
    assert!(
        hdr_2 > hdr_1,
        "tone curve must preserve >1.0 HDR monotonicity"
    );
}

#[test]
fn vignette_darkens_corners_while_preserving_center() {
    let uniforms = DevelopUniforms::from_edit_params(&EditParams {
        vignette: -75.0,
        ..EditParams::neutral()
    });
    let center = evaluate_develop_linear_at_uv([0.30, 0.30, 0.30], [0.5, 0.5], &uniforms);
    let corner = evaluate_develop_linear_at_uv([0.30, 0.30, 0.30], [0.0, 0.0], &uniforms);
    assert!((center[0] - 0.30).abs() < 1e-5);
    assert!(corner[0] < center[0] * 0.55);
}

#[test]
fn linear_radial_and_luminance_masks_target_expected_regions() {
    // 1. Linear gradient (top darkened by -1 EV, bottom untouched)
    let mut lin_mask = MaskLayer::new_default(1, MaskKind::LinearGradient);
    lin_mask.start_y = 0.2;
    lin_mask.end_y = 0.8;
    lin_mask.adjustments.exposure = -1.0;
    let u_lin = DevelopUniforms::from_edit_params(&EditParams {
        masks: vec![lin_mask],
        ..EditParams::neutral()
    });
    let top = evaluate_develop_linear_at_uv([0.40; 3], [0.5, 0.05], &u_lin)[0];
    let bottom = evaluate_develop_linear_at_uv([0.40; 3], [0.5, 0.95], &u_lin)[0];
    assert!((top - 0.20).abs() < 1e-4);
    assert!((bottom - 0.40).abs() < 1e-4);

    // 2. Inverted radial mask brightens corners while leaving center untouched
    let mut rad_mask = MaskLayer::new_default(2, MaskKind::RadialGradient);
    rad_mask.center_x = 0.5;
    rad_mask.center_y = 0.5;
    rad_mask.radius_x = 0.25;
    rad_mask.radius_y = 0.25;
    rad_mask.inverted = true;
    rad_mask.adjustments.exposure = 1.0;
    let u_rad = DevelopUniforms::from_edit_params(&EditParams {
        masks: vec![rad_mask],
        ..EditParams::neutral()
    });
    let center = evaluate_develop_linear_at_uv([0.20; 3], [0.5, 0.5], &u_rad)[0];
    let corner = evaluate_develop_linear_at_uv([0.20; 3], [0.0, 0.0], &u_rad)[0];
    assert!((center - 0.20).abs() < 1e-4);
    assert!((corner - 0.40).abs() < 1e-4);

    // 3. Luminance range mask targets bright highlights only
    let mut luma_mask = MaskLayer::new_default(3, MaskKind::LuminanceRange);
    luma_mask.luma_min = 65.0;
    luma_mask.luma_max = 100.0;
    luma_mask.feather = 15.0;
    luma_mask.adjustments.exposure = -1.0;
    let u_luma = DevelopUniforms::from_edit_params(&EditParams {
        masks: vec![luma_mask],
        ..EditParams::neutral()
    });
    let bright = evaluate_develop_linear_at_uv([1.20; 3], [0.5, 0.5], &u_luma)[0];
    let shadow = evaluate_develop_linear_at_uv([0.04; 3], [0.5, 0.5], &u_luma)[0];
    assert!((bright - 0.60).abs() < 1e-3);
    assert!((shadow - 0.04).abs() < 1e-4);
}

#[test]
fn rotated_radial_mask_preserves_isotropic_angle_on_non_square_canvas() {
    // Horizontal narrow ellipse (rx=0.25 in U -> 0.40 iso at 1.6 aspect, ry=0.08 iso)
    // rotated +90 deg clockwise becomes vertical (major axis along V, minor along U).
    let mut rad = MaskLayer::new_default(1, MaskKind::RadialGradient);
    rad.center_x = 0.5;
    rad.center_y = 0.5;
    rad.radius_x = 0.25;
    rad.radius_y = 0.08;
    rad.rotation = 90.0;
    rad.feather = 10.0;
    rad.adjustments.exposure = 1.0;

    let uniforms = DevelopUniforms::from_edit_params_with_aspect(
        &EditParams {
            masks: vec![rad],
            ..EditParams::neutral()
        },
        1.6,
    );

    // Along vertical axis (du=0, dv=0.25 -> inside rotated major axis 0.40): fully boosted
    let along_major = evaluate_develop_linear_at_uv([0.20; 3], [0.5, 0.75], &uniforms)[0];
    // Along horizontal axis (du=0.15 -> px=0.24 > rotated minor axis 0.08): untouched
    let along_minor = evaluate_develop_linear_at_uv([0.20; 3], [0.65, 0.5], &uniforms)[0];
    assert!(
        (along_major - 0.40).abs() < 1e-3,
        "point on rotated major axis should be masked: {along_major}"
    );
    assert!(
        (along_minor - 0.20).abs() < 1e-4,
        "point outside rotated minor axis should be untouched: {along_minor}"
    );
}
