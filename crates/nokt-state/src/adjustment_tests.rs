use super::*;

#[test]
fn every_global_adjustment_clamps_commits_and_resets_through_undo()
-> Result<(), Box<dyn std::error::Error>> {
    type Read = fn(&AppState) -> f32;
    let cases: &[(Adjustment, f32, f32, Read, f32)] = &[
        (
            Adjustment::Temperature,
            15_000.0,
            10_000.0,
            |s| s.live_params().temperature,
            5500.0,
        ),
        (
            Adjustment::Tint,
            -150.0,
            -100.0,
            |s| s.live_params().tint,
            0.0,
        ),
        (
            Adjustment::Exposure,
            5.0,
            4.0,
            |s| s.live_params().exposure,
            0.0,
        ),
        (
            Adjustment::Contrast,
            150.0,
            100.0,
            |s| s.live_params().contrast,
            0.0,
        ),
        (
            Adjustment::Highlights,
            -150.0,
            -100.0,
            |s| s.live_params().highlights,
            0.0,
        ),
        (
            Adjustment::Shadows,
            150.0,
            100.0,
            |s| s.live_params().shadows,
            0.0,
        ),
        (
            Adjustment::Whites,
            150.0,
            100.0,
            |s| s.live_params().whites,
            0.0,
        ),
        (
            Adjustment::Blacks,
            -150.0,
            -100.0,
            |s| s.live_params().blacks,
            0.0,
        ),
        (
            Adjustment::DetailLumaNoise,
            150.0,
            100.0,
            |s| s.live_params().detail.luma_noise,
            0.0,
        ),
        (
            Adjustment::DetailColorNoise,
            150.0,
            100.0,
            |s| s.live_params().detail.color_noise,
            0.0,
        ),
        (
            Adjustment::DetailAmount,
            200.0,
            150.0,
            |s| s.live_params().detail.amount,
            0.0,
        ),
        (
            Adjustment::DetailRadius,
            5.0,
            3.0,
            |s| s.live_params().detail.radius,
            1.0,
        ),
        (
            Adjustment::DetailDetail,
            150.0,
            100.0,
            |s| s.live_params().detail.detail,
            25.0,
        ),
        (
            Adjustment::DetailMasking,
            150.0,
            100.0,
            |s| s.live_params().detail.masking,
            0.0,
        ),
        (
            Adjustment::OpticsRed,
            50.0,
            30.0,
            |s| s.live_params().optics.red,
            0.0,
        ),
        (
            Adjustment::OpticsBlue,
            -50.0,
            -30.0,
            |s| s.live_params().optics.blue,
            0.0,
        ),
        (
            Adjustment::OpticsFalloff,
            5.0,
            3.0,
            |s| s.live_params().optics.falloff,
            0.0,
        ),
        (
            Adjustment::Vignette,
            150.0,
            100.0,
            |s| s.live_params().vignette,
            0.0,
        ),
        (
            Adjustment::Finish(FinishParameter::VignetteMidpoint),
            150.,
            100.,
            |s| s.live_params().vignette_shape.midpoint,
            50.,
        ),
        (
            Adjustment::Finish(FinishParameter::VignetteFeather),
            150.,
            100.,
            |s| s.live_params().vignette_shape.feather,
            80.,
        ),
        (
            Adjustment::Finish(FinishParameter::VignetteRoundness),
            150.,
            100.,
            |s| s.live_params().vignette_shape.roundness,
            0.,
        ),
        (
            Adjustment::Finish(FinishParameter::GrainAmount),
            150.,
            100.,
            |s| s.live_params().grain.amount,
            0.,
        ),
        (
            Adjustment::Finish(FinishParameter::GrainSize),
            150.,
            100.,
            |s| s.live_params().grain.size,
            25.,
        ),
        (
            Adjustment::Finish(FinishParameter::GrainRoughness),
            150.,
            100.,
            |s| s.live_params().grain.roughness,
            50.,
        ),
        (
            Adjustment::Finish(FinishParameter::DefringePurple),
            150.,
            100.,
            |s| s.live_params().defringe.purple,
            0.,
        ),
        (
            Adjustment::Finish(FinishParameter::DefringeGreen),
            150.,
            100.,
            |s| s.live_params().defringe.green,
            0.,
        ),
        (
            Adjustment::Clarity,
            150.0,
            100.0,
            |s| s.live_params().detail.clarity,
            0.0,
        ),
        (
            Adjustment::Texture,
            -150.0,
            -100.0,
            |s| s.live_params().detail.texture,
            0.0,
        ),
        (
            Adjustment::Dehaze,
            150.0,
            100.0,
            |s| s.live_params().detail.dehaze,
            0.0,
        ),
        (
            Adjustment::CurveBlacks,
            150.0,
            100.0,
            |s| s.live_params().tone_curve.blacks,
            0.0,
        ),
        (
            Adjustment::CurveShadows,
            -150.0,
            -100.0,
            |s| s.live_params().tone_curve.shadows,
            0.0,
        ),
        (
            Adjustment::CurveMidtones,
            150.0,
            100.0,
            |s| s.live_params().tone_curve.midtones,
            0.0,
        ),
        (
            Adjustment::CurveHighlights,
            -150.0,
            -100.0,
            |s| s.live_params().tone_curve.highlights,
            0.0,
        ),
        (
            Adjustment::CurveWhites,
            150.0,
            100.0,
            |s| s.live_params().tone_curve.whites,
            0.0,
        ),
        (
            Adjustment::Vibrance,
            150.0,
            100.0,
            |s| s.live_params().vibrance,
            0.0,
        ),
        (
            Adjustment::Saturation,
            -150.0,
            -100.0,
            |s| s.live_params().saturation,
            0.0,
        ),
        (
            Adjustment::HslHue(HslChannel::Red),
            150.0,
            100.0,
            |s| s.live_params().hsl.get(HslChannel::Red).hue,
            0.0,
        ),
        (
            Adjustment::HslSat(HslChannel::Blue),
            -150.0,
            -100.0,
            |s| s.live_params().hsl.get(HslChannel::Blue).saturation,
            0.0,
        ),
        (
            Adjustment::HslLum(HslChannel::Green),
            150.0,
            100.0,
            |s| s.live_params().hsl.get(HslChannel::Green).luminance,
            0.0,
        ),
        (
            Adjustment::SplitShdHue,
            400.0,
            360.0,
            |s| s.live_params().split_toning.shadows_hue,
            210.0,
        ),
        (
            Adjustment::SplitShdSat,
            150.0,
            100.0,
            |s| s.live_params().split_toning.shadows_saturation,
            0.0,
        ),
        (
            Adjustment::SplitMidHue,
            -50.0,
            0.0,
            |s| s.live_params().split_toning.midtones_hue,
            180.0,
        ),
        (
            Adjustment::SplitMidSat,
            150.0,
            100.0,
            |s| s.live_params().split_toning.midtones_saturation,
            0.0,
        ),
        (
            Adjustment::SplitHghHue,
            400.0,
            360.0,
            |s| s.live_params().split_toning.highlights_hue,
            42.0,
        ),
        (
            Adjustment::SplitHghSat,
            150.0,
            100.0,
            |s| s.live_params().split_toning.highlights_saturation,
            0.0,
        ),
        (
            Adjustment::SplitShdLum,
            -150.0,
            -100.0,
            |s| s.live_params().split_toning.shadows_luminance,
            0.0,
        ),
        (
            Adjustment::SplitMidLum,
            150.0,
            100.0,
            |s| s.live_params().split_toning.midtones_luminance,
            0.0,
        ),
        (
            Adjustment::SplitHghLum,
            -150.0,
            -100.0,
            |s| s.live_params().split_toning.highlights_luminance,
            0.0,
        ),
        (
            Adjustment::SplitBalance,
            150.0,
            100.0,
            |s| s.live_params().split_toning.balance,
            0.0,
        ),
        (
            Adjustment::LutIntensity,
            -50.0,
            0.0,
            |s| s.live_params().lut_intensity,
            100.0,
        ),
    ];

    for &(parameter, input, clamped, read, reset) in cases {
        let mut state = AppState::default();
        state.preview_adjustment(parameter, input);
        assert!((read(&state) - clamped).abs() < 1e-5, "{parameter:?}");
        assert!(state.commit_live_edit(), "{parameter:?} should commit");
        state.reset_adjustment(parameter);
        assert!((read(&state) - reset).abs() < 1e-5, "reset {parameter:?}");
        state.undo().ok_or("undo reset")?;
        assert!((read(&state) - clamped).abs() < 1e-5, "undo {parameter:?}");
        state.undo().ok_or("undo preview")?;
        assert!((read(&state) - reset).abs() < 1e-5, "initial {parameter:?}");
    }
    Ok(())
}

#[test]
fn non_finite_previews_fall_back_to_documented_defaults() {
    let mut state = AppState::default();
    state.update_live(|p| p.reference_temperature = 4800.0);
    state.preview_adjustment(Adjustment::Temperature, f32::NAN);
    state.preview_adjustment(Adjustment::Exposure, f32::INFINITY);
    state.preview_adjustment(Adjustment::DetailRadius, f32::NAN);
    state.preview_adjustment(Adjustment::DetailDetail, f32::NEG_INFINITY);
    state.preview_adjustment(Adjustment::SplitShdHue, f32::NAN);
    state.preview_adjustment(Adjustment::HslHue(HslChannel::Red), f32::NAN);
    let p = state.live_params();
    assert_eq!(p.temperature, 4800.0);
    assert_eq!(p.exposure, 0.0);
    assert_eq!(p.detail.radius, 1.0);
    assert_eq!(p.detail.detail, 25.0);
    assert_eq!(p.split_toning.shadows_hue, 210.0);
    assert_eq!(p.hsl.get(HslChannel::Red).hue, 0.0);
}

#[test]
fn mask_parameters_apply_percent_geometry_and_keep_luma_bounds_ordered()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = AppState::default();
    state.add_mask(MaskKind::RadialGradient);
    let param = |p| Adjustment::Mask(p);

    state.preview_adjustment(param(MaskParameter::Opacity), 40.0);
    state.preview_adjustment(param(MaskParameter::Rx), 150.0);
    state.preview_adjustment(param(MaskParameter::Ry), 42.0);
    state.preview_adjustment(param(MaskParameter::Rotation), 270.0);
    state.preview_adjustment(param(MaskParameter::Feather), -10.0);
    {
        let mask = state.active_mask().ok_or("active mask")?;
        assert_eq!(mask.opacity, 40.0);
        assert_eq!(mask.radius_x, 1.2);
        assert!((mask.radius_y - 0.42).abs() < 1e-6);
        assert_eq!(mask.rotation, 180.0);
        assert_eq!(mask.feather, 0.0);
    }

    state.preview_adjustment(param(MaskParameter::LumaMin), 80.0);
    assert_eq!(
        state.active_mask().map(|m| (m.luma_min, m.luma_max)),
        Some((80.0, 100.0))
    );
    state.preview_adjustment(param(MaskParameter::LumaMax), 30.0);
    assert_eq!(
        state.active_mask().map(|m| (m.luma_min, m.luma_max)),
        Some((30.0, 30.0))
    );
    state.preview_adjustment(param(MaskParameter::LumaMin), 90.0);
    assert_eq!(
        state.active_mask().map(|m| (m.luma_min, m.luma_max)),
        Some((90.0, 90.0))
    );
    state.reset_adjustment(param(MaskParameter::LumaMin));
    assert_eq!(
        state.active_mask().map(|m| (m.luma_min, m.luma_max)),
        Some((55.0, 90.0))
    );
    state.reset_adjustment(param(MaskParameter::LumaMax));
    assert_eq!(
        state.active_mask().map(|m| (m.luma_min, m.luma_max)),
        Some((55.0, 100.0))
    );

    state.preview_adjustment(param(MaskParameter::Exposure), 10.0);
    state.preview_adjustment(param(MaskParameter::Contrast), -150.0);
    state.preview_adjustment(param(MaskParameter::Highlights), 150.0);
    state.preview_adjustment(param(MaskParameter::Shadows), -150.0);
    state.preview_adjustment(param(MaskParameter::Temp), 150.0);
    state.preview_adjustment(param(MaskParameter::Tint), -150.0);
    state.preview_adjustment(param(MaskParameter::Saturation), 150.0);
    assert_eq!(
        state.active_mask().map(|m| m.adjustments),
        Some(nokt_types::MaskAdjustments {
            exposure: 4.0,
            contrast: -100.0,
            highlights: 100.0,
            shadows: -100.0,
            temp_shift: 100.0,
            tint_shift: -100.0,
            saturation: 100.0,
            ..Default::default()
        })
    );
    for p in [
        MaskParameter::Opacity,
        MaskParameter::Rx,
        MaskParameter::Ry,
        MaskParameter::Rotation,
        MaskParameter::Feather,
        MaskParameter::Exposure,
        MaskParameter::Contrast,
        MaskParameter::Highlights,
        MaskParameter::Shadows,
        MaskParameter::Temp,
        MaskParameter::Tint,
        MaskParameter::Saturation,
    ] {
        state.reset_adjustment(param(p));
    }
    let mask = state.active_mask().ok_or("active mask")?;
    assert_eq!(mask.opacity, 100.0);
    assert!((mask.radius_x - 0.30).abs() < 1e-6);
    assert!((mask.radius_y - 0.28).abs() < 1e-6);
    assert_eq!(mask.rotation, 0.0);
    assert_eq!(mask.feather, 55.0);
    assert!(mask.adjustments.is_neutral());

    let mut fresh = AppState::default();
    fresh.preview_adjustment(param(MaskParameter::Opacity), 10.0);
    fresh.reset_adjustment(param(MaskParameter::Opacity));
    assert!(!fresh.can_undo());
    Ok(())
}
