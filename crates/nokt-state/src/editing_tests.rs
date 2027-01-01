use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn remaining_live_setters_clamp_and_reset_controls() -> TestResult {
    let mut state = AppState::default();
    state.set_tint_live(150.0);
    state.set_whites_live(-150.0);
    state.set_blacks_live(150.0);
    state.set_vibrance_live(-150.0);
    state.set_saturation_live(150.0);
    state.set_vignette_live(150.0);
    state.set_clarity_live(-150.0);
    state.set_texture_live(150.0);
    state.set_dehaze_live(-150.0);
    state.set_hsl_saturation_live(HslChannel::Red, 150.0);
    state.set_hsl_luminance_live(HslChannel::Blue, -150.0);
    state.set_split_shadows_hue_live(400.0);
    state.set_split_shadows_sat_live(150.0);
    state.set_split_midtones_hue_live(-20.0);
    state.set_split_midtones_sat_live(150.0);
    state.set_split_shadows_lum_live(-150.0);
    state.set_split_midtones_lum_live(150.0);
    state.set_split_highlights_lum_live(-150.0);
    state.set_split_highlights_hue_live(400.0);
    state.set_split_highlights_sat_live(150.0);
    state.set_split_balance_live(150.0);
    {
        let p = state.live_params();
        assert_eq!(p.tint, 100.0);
        assert_eq!(p.whites, -100.0);
        assert_eq!(p.blacks, 100.0);
        assert_eq!(p.vibrance, -100.0);
        assert_eq!(p.saturation, 100.0);
        assert_eq!(p.vignette, 100.0);
        assert_eq!(p.detail.clarity, -100.0);
        assert_eq!(p.detail.texture, 100.0);
        assert_eq!(p.detail.dehaze, -100.0);
        assert_eq!(p.hsl.get(HslChannel::Red).saturation, 100.0);
        assert_eq!(p.hsl.get(HslChannel::Blue).luminance, -100.0);
        assert_eq!(p.split_toning.shadows_hue, 360.0);
        assert_eq!(p.split_toning.shadows_saturation, 100.0);
        assert_eq!(p.split_toning.midtones_hue, 0.0);
        assert_eq!(p.split_toning.midtones_saturation, 100.0);
        assert_eq!(p.split_toning.shadows_luminance, -100.0);
        assert_eq!(p.split_toning.midtones_luminance, 100.0);
        assert_eq!(p.split_toning.highlights_luminance, -100.0);
        assert_eq!(p.split_toning.highlights_hue, 360.0);
        assert_eq!(p.split_toning.highlights_saturation, 100.0);
        assert_eq!(p.split_toning.balance, 100.0);
    }
    assert!(state.commit_live_edit());

    state.reset_hsl_channel(HslChannel::Red);
    assert!(state.live_params().hsl.get(HslChannel::Red).is_neutral());
    assert_eq!(
        state.live_params().hsl.get(HslChannel::Blue).luminance,
        -100.0
    );
    state.reset_hsl_all();
    assert!(state.live_params().hsl.is_neutral());

    state.reset_split_toning();
    assert!(state.live_params().split_toning.is_neutral());
    assert_eq!(state.live_params().split_toning.shadows_hue, 210.0);

    state.update_live(|p| p.reference_temperature = 4600.0);
    state.set_temperature_live(7000.0);
    state.reset_temperature_to_as_shot();
    assert_eq!(state.live_params().temperature, 4600.0);

    state.apply_curve_preset(CurvePreset::FadedMatte);
    assert!(!state.live_params().tone_curve.is_identity());
    state.update_live(|p| p.master_curve = vec![[0.2, 0.3], [0.8, 0.7]]);
    state.reset_tone_curve();
    assert!(state.live_params().tone_curve.is_identity());
    assert!(state.live_params().master_curve.is_empty());
    assert!(state.undo().is_some());
    assert_eq!(
        state.live_params().tone_curve,
        CurvePreset::FadedMatte.params()
    );
    assert!(state.live_params().master_curve.is_empty());
    Ok(())
}

#[test]
fn raw_profile_defaults_and_applicability_follow_format_and_camera_match() -> TestResult {
    let dir = tempfile::tempdir()?;
    let png = dir.path().join("plain.png");
    let nef = dir.path().join("raw.nef");
    std::fs::write(&png, b"stub")?;
    std::fs::write(&nef, b"stub")?;

    let fit = nokt_types::CameraMatch {
        tone: std::array::from_fn(|i| i as f32 / 32.0),
        chroma: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };

    let mut state = AppState::default();
    state.open_path(&nef)?;
    assert!(state.is_raw_photo());
    assert!(state.uses_embedded_preview());
    assert_eq!(state.default_profile(), RawProfile::Natural);
    state.update_live(|p| p.calibration = nokt_types::CameraCalibration::Legacy);
    assert_eq!(state.default_profile(), RawProfile::Linear);
    state.update_live(|p| p.calibration = nokt_types::CameraCalibration::Adaptive);
    assert_eq!(state.default_profile(), RawProfile::Natural);
    state.update_live(|p| p.camera_match = Some(fit));
    assert_eq!(state.default_profile(), RawProfile::Camera);

    let history_position = state.active_history().position();
    state.set_raw_profile(RawProfile::Camera);
    assert_eq!(state.active_history().position(), history_position + 1);
    assert!(state.undo().is_some());
    state.set_raw_profile(RawProfile::Landscape);
    assert_eq!(state.live_params().profile, RawProfile::Landscape);

    let id = state.active_entry().ok_or("missing entry")?.id;
    state.linear_ready_ids.insert(id);
    assert!(!state.uses_embedded_preview());

    state.select_index(0)?;
    state.open_path(&png)?;
    assert!(!state.is_raw_photo());
    assert!(!state.uses_embedded_preview());
    let position = state.active_history().position();
    state.set_raw_profile(RawProfile::Portrait);
    assert_eq!(state.live_params().profile, RawProfile::Linear);
    assert_eq!(state.active_history().position(), position);

    state.open_path(&nef)?;
    state.update_live(|p| p.camera_match = None);
    let position = state.active_history().position();
    state.set_raw_profile(RawProfile::Camera);
    assert_eq!(state.active_history().position(), position);
    state.set_raw_profile(RawProfile::Portrait);
    assert_eq!(state.live_params().profile, RawProfile::Portrait);
    assert_eq!(state.active_history().position(), position + 1);
    Ok(())
}

#[test]
fn master_curve_edit_handles_insert_move_delete_reset_and_bounds() -> TestResult {
    let mut state = AppState::default();
    state.set_curve_shadows_live(20.);
    let index = state.master_curve_edit(-1, 0.4, 0.7, false);
    assert_eq!(index, 2);
    assert_eq!(state.live_params().master_curve.len(), 6);
    let duplicate = state.master_curve_edit(-1, 0.4, 0.2, false);
    assert_eq!(duplicate, index);
    assert_eq!(state.live_params().master_curve.len(), 6);
    assert_eq!(state.live_params().master_curve[2], [0.4, 0.2]);

    assert_eq!(state.master_curve_edit(0, 0.0, -1.0, false), 0);
    assert_eq!(state.live_params().master_curve[0], [0.0, 0.0]);
    let last = state.live_params().master_curve.len() - 1;
    assert_eq!(
        state.master_curve_edit(last as i32, 1.0, 2.0, false),
        last as i32
    );
    assert_eq!(state.live_params().master_curve[last], [1.0, 1.0]);

    let moved = state.master_curve_edit(1, 0.0, 0.33, false);
    assert_eq!(moved, 1);
    let points = &state.live_params().master_curve;
    assert!(points[1][0] - points[0][0] >= 0.0009);
    assert!(points[2][0] - points[1][0] >= 0.0009);
    assert_eq!(points[1][1], 0.33);

    let before = state.live_params().master_curve.clone();
    assert_eq!(state.master_curve_edit(99, 0.5, 0.5, false), -1);
    assert_eq!(state.live_params().master_curve, before);
    assert!(state.commit_live_edit());

    assert_eq!(state.master_curve_edit(2, 0.5, 0.5, true), -1);
    assert_eq!(state.live_params().master_curve.len(), before.len() - 1);
    assert!(state.can_undo());
    let _ = state.undo();
    assert_eq!(state.live_params().master_curve, before);

    assert_eq!(state.master_curve_edit(-2, 0.0, 0.0, false), -1);
    assert!(state.live_params().master_curve.is_empty());
    assert!(state.live_params().tone_curve.is_identity());
    Ok(())
}

#[test]
fn free_curve_drag_crosses_all_zones_and_undo_restores_identity() {
    let mut state = AppState::default();
    assert_eq!(state.master_curve_points(), [[0., 0.], [1., 1.]]);
    let i = state.master_curve_edit(-1, 0.12, 0.2, false);
    assert_eq!(i, 1);
    for x in [0.3, 0.55, 0.86, 0.1] {
        assert_eq!(state.master_curve_edit(i, x, 0.9, false), i);
        assert_eq!(state.master_curve_points()[1], [x, 0.9]);
    }
    assert!(state.commit_live_edit());
    assert!(state.undo().is_some());
    assert!(!state.can_undo());
    assert_eq!(state.master_curve_points(), [[0., 0.], [1., 1.]]);
    state.master_curve_edit(0, 0., 0., true);
    assert!(state.live_params().master_curve.is_empty());
}

#[test]
fn crowded_master_points_remain_adjustable_vertically() {
    let mut state = AppState::default();
    state.update_live(|p| p.master_curve = vec![[0., 0.], [0.0005, 0.2], [0.001, 0.3], [1., 1.]]);
    state.master_curve_edit(1, 0.5, 0.8, false);
    assert_eq!(state.master_curve_points()[1], [0.0005, 0.8]);
}
