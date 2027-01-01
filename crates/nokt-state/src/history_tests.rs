use super::*;

#[test]
fn seek_restores_forward_and_backward_and_limit_zero_keeps_one_step() {
    let mut history = EditHistory::with_limit(EditParams::neutral(), 0);
    let step1 = EditParams {
        exposure: 1.0,
        ..EditParams::neutral()
    };
    let step2 = EditParams {
        exposure: 2.0,
        ..EditParams::neutral()
    };
    assert!(history.commit(step1.clone()));
    assert_eq!(history.position(), 1);
    assert!(history.commit(step2.clone()));
    assert_eq!(history.position(), 1);
    assert_eq!(history.undo(), Some(step1));
    assert!(history.undo().is_none());

    let mut timeline = EditHistory::default();
    for ev in [0.5, 1.0, 1.5] {
        assert!(timeline.commit(EditParams {
            exposure: ev,
            ..EditParams::neutral()
        }));
    }
    assert_eq!(timeline.position(), 3);
    timeline.seek(1);
    assert_eq!(timeline.current().exposure, 0.5);
    assert_eq!(timeline.position(), 1);
    assert!(timeline.can_redo());
    timeline.seek(3);
    assert_eq!(timeline.current().exposure, 1.5);
    assert!(!timeline.can_redo());
    timeline.seek(99);
    assert_eq!(timeline.position(), 3);
    timeline.seek(0);
    assert!(timeline.current().is_neutral());
    assert_eq!(timeline.position(), 0);
    assert_eq!(timeline.timeline().count(), 4);
}

#[test]
fn descriptions_label_every_edit_category_in_both_locales() {
    fn exposure(p: &mut EditParams) {
        p.exposure = 1.0;
    }
    fn channels(p: &mut EditParams) {
        p.channels[0].push([0.5, 0.6]);
    }
    fn tone_curve(p: &mut EditParams) {
        p.tone_curve.midtones = 10.0;
    }
    fn masks(p: &mut EditParams) {
        p.masks.push(nokt_types::MaskLayer::new_default(
            1,
            nokt_types::MaskKind::RadialGradient,
        ));
    }
    fn geometry(p: &mut EditParams) {
        p.geometry.turns = 1;
    }
    fn crop(p: &mut EditParams) {
        p.crop = [0.1, 0.0, 0.0, 0.0];
    }
    fn temperature(p: &mut EditParams) {
        p.temperature = 6500.0;
    }
    fn tint(p: &mut EditParams) {
        p.tint = 10.0;
    }
    fn contrast(p: &mut EditParams) {
        p.contrast = 10.0;
    }
    fn highlights(p: &mut EditParams) {
        p.highlights = 10.0;
    }
    fn shadows(p: &mut EditParams) {
        p.shadows = 10.0;
    }
    fn blacks(p: &mut EditParams) {
        p.blacks = 10.0;
    }
    fn whites(p: &mut EditParams) {
        p.whites = 10.0;
    }
    fn vibrance(p: &mut EditParams) {
        p.vibrance = 10.0;
    }
    fn saturation(p: &mut EditParams) {
        p.saturation = 10.0;
    }
    fn monochrome(p: &mut EditParams) {
        p.monochrome = true;
    }
    fn vignette(p: &mut EditParams) {
        p.vignette = 10.0;
    }
    fn detail(p: &mut EditParams) {
        p.detail.amount = 10.0;
    }
    fn optics(p: &mut EditParams) {
        p.optics.red = 1.0;
    }
    fn hsl(p: &mut EditParams) {
        p.hsl.get_mut(nokt_types::HslChannel::Red).hue = 10.0;
    }
    fn split_toning(p: &mut EditParams) {
        p.split_toning.shadows_hue = 220.0;
    }
    fn lut(p: &mut EditParams) {
        p.lut_path = Some("look.cube".into());
    }
    fn profile(p: &mut EditParams) {
        p.profile = nokt_types::RawProfile::Portrait;
    }
    fn calibration(p: &mut EditParams) {
        p.calibration = nokt_types::CameraCalibration::Adaptive;
    }

    type EditStep = (fn(&mut EditParams), &'static str, &'static str);
    let steps: &[EditStep] = &[
        (channels, "RGB curves", "RGB 曲线"),
        (tone_curve, "Tone curve", "影调曲线"),
        (masks, "Local mask", "局部蒙版"),
        (geometry, "Geometry", "几何校正"),
        (crop, "Crop", "裁剪"),
        (temperature, "White balance", "白平衡"),
        (tint, "Tint", "色调"),
        (exposure, "Exposure", "曝光"),
        (contrast, "Contrast", "对比度"),
        (highlights, "Highlights", "高光"),
        (shadows, "Shadows", "阴影"),
        (blacks, "Blacks", "黑场"),
        (whites, "Whites", "白场"),
        (vibrance, "Vibrance", "自然饱和度"),
        (saturation, "Saturation", "饱和度"),
        (monochrome, "Monochrome", "黑白"),
        (vignette, "Vignette", "暗角"),
        (detail, "Detail", "细节"),
        (optics, "Optics", "光学校正"),
        (hsl, "HSL", "HSL"),
        (split_toning, "Split toning", "分离色调"),
        (lut, "3D LUT", "3D LUT"),
        (profile, "Profile", "配置文件"),
        (calibration, "Edit", "调整"),
    ];

    let mut history = EditHistory::default();
    let mut params = EditParams::neutral();
    for (index, &(apply, en, zh)) in steps.iter().enumerate() {
        apply(&mut params);
        assert!(history.commit(params.clone()), "step {index} should commit");
        let en_lines = history.descriptions(false);
        let zh_lines = history.descriptions(true);
        assert_eq!(en_lines.len(), index + 2);
        assert_eq!(en_lines[0], "0   Initial");
        assert_eq!(en_lines[index + 1], format!("{}   {en}", index + 1));
        assert_eq!(zh_lines[0], "0   初始状态");
        assert_eq!(zh_lines[index + 1], format!("{}   {zh}", index + 1));
    }
}

#[test]
fn camera_metadata_updates_all_timeline_entries_and_neutral_reset_commits() {
    let mut history = EditHistory::default();
    assert!(!history.reset_to_neutral());
    assert!(history.commit(EditParams {
        exposure: 1.0,
        ..EditParams::neutral()
    }));
    assert!(history.commit(EditParams {
        exposure: 2.0,
        ..EditParams::neutral()
    }));
    assert!(history.undo().is_some());
    assert_eq!(history.position(), 1);
    history.update_camera_metadata(|p| {
        p.reference_temperature = 4200.0;
    });
    assert!(
        history
            .timeline()
            .all(|p| p.reference_temperature == 4200.0)
    );
    assert_eq!(history.position(), 1);
    assert!(history.can_undo());
    assert!(history.can_redo());
    assert!(history.reset_to_neutral());
    assert!(history.current().is_neutral());
    assert!(!history.can_redo());
    assert!(history.undo().is_some());
    assert_eq!(history.current().exposure, 1.0);
    assert_eq!(history.current().reference_temperature, 4200.0);
}
