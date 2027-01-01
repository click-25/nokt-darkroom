use crate::slint_ui::{
    ColorControls, CurveControls, DarkroomWindow, DetailControls, L10n, MaskControls, MaskItem,
    ToneControls,
};
use nokt_state::AppState;
use nokt_types::{CompareMode, EditParams, HslChannel, MaskKind, MaskOperation, UiLocale};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

fn hsl_channel_display_name(channel: HslChannel, locale: UiLocale) -> &'static str {
    match (locale, channel) {
        (UiLocale::ZhCn, HslChannel::Red) => "红色通道",
        (UiLocale::ZhCn, HslChannel::Orange) => "橙色通道",
        (UiLocale::ZhCn, HslChannel::Yellow) => "黄色通道",
        (UiLocale::ZhCn, HslChannel::Green) => "绿色通道",
        (UiLocale::ZhCn, HslChannel::Aqua) => "青色通道",
        (UiLocale::ZhCn, HslChannel::Blue) => "蓝色通道",
        (UiLocale::ZhCn, HslChannel::Purple) => "紫色通道",
        (UiLocale::ZhCn, HslChannel::Magenta) => "品红通道",
        (UiLocale::En, HslChannel::Red) => "Red",
        (UiLocale::En, HslChannel::Orange) => "Orange",
        (UiLocale::En, HslChannel::Yellow) => "Yellow",
        (UiLocale::En, HslChannel::Green) => "Green",
        (UiLocale::En, HslChannel::Aqua) => "Aqua",
        (UiLocale::En, HslChannel::Blue) => "Blue",
        (UiLocale::En, HslChannel::Purple) => "Purple",
        (UiLocale::En, HslChannel::Magenta) => "Magenta",
    }
}

fn mask_layer_label(kind: MaskKind, index: usize, locale: UiLocale) -> slint::SharedString {
    let num = index + 1;
    match (locale, kind) {
        (UiLocale::ZhCn, MaskKind::Semantic) => format!("智能选区 {num}").into(),
        (UiLocale::En, MaskKind::Semantic) => format!("AI selection {num}").into(),
        (UiLocale::ZhCn, MaskKind::LinearGradient) => format!("线性渐变 {num}").into(),
        (UiLocale::ZhCn, MaskKind::RadialGradient) => format!("径向渐变 {num}").into(),
        (UiLocale::ZhCn, MaskKind::Brush) => format!("画笔 {num}").into(),
        (UiLocale::En, MaskKind::Brush) => format!("Brush {num}").into(),
        (UiLocale::ZhCn, MaskKind::ColorRange) => format!("颜色范围 {num}").into(),
        (UiLocale::En, MaskKind::ColorRange) => format!("Color range {num}").into(),
        (UiLocale::ZhCn, MaskKind::LuminanceRange) => format!("亮度范围 {num}").into(),
        (UiLocale::En, MaskKind::LinearGradient) => format!("Linear {num}").into(),
        (UiLocale::En, MaskKind::RadialGradient) => format!("Radial {num}").into(),
        (UiLocale::En, MaskKind::LuminanceRange) => format!("Luminance {num}").into(),
    }
}

pub(super) fn active_hsl_channel(window: &DarkroomWindow) -> HslChannel {
    let idx =
        usize::try_from(window.global::<ColorControls>().get_active_hsl_channel()).unwrap_or(0);
    HslChannel::from_index(idx).unwrap_or(HslChannel::Red)
}

fn fmt_signed_int(v: f32) -> slint::SharedString {
    let rounded = v.round() as i32;
    if rounded == 0 {
        "+0".into()
    } else {
        format!("{rounded:+}").into()
    }
}

fn fmt_mask_percent(percent: f32) -> slint::SharedString {
    if percent < 0.995 {
        format!("{percent:.2}%").into()
    } else if percent < 9.95 {
        format!("{percent:.1}%").into()
    } else {
        format!("{percent:.0}%").into()
    }
}

pub(super) fn sync_active_mask_geometry_ui(window: &DarkroomWindow, state: &AppState) {
    let mask = window.global::<MaskControls>();
    if let Some(m) = state.active_mask() {
        mask.set_mask_sx(m.start_x);
        mask.set_mask_sy(m.start_y);
        mask.set_mask_ex(m.end_x);
        mask.set_mask_ey(m.end_y);
        mask.set_mask_cx(m.center_x);
        mask.set_mask_cy(m.center_y);
        mask.set_mask_rx(m.radius_x * 100.0);
        mask.set_mask_ry(m.radius_y * 100.0);
        mask.set_mask_rotation(m.rotation);
        mask.set_mask_feather(m.feather);

        mask.set_mask_rx_text(fmt_mask_percent(m.radius_x * 100.0));
        mask.set_mask_ry_text(fmt_mask_percent(m.radius_y * 100.0));
        mask.set_mask_rotation_text(format!("{:+.0}°", m.rotation).into());
        mask.set_mask_feather_text(format!("{:.0}%", m.feather).into());
    }
}

pub(super) fn sync_ui_from_state(window: &DarkroomWindow, state: &AppState) {
    super::studio::sync(window, state);
    if !state.interactive_gesture_active() {
        super::thumbnails::patch_photo_status(window, state);
    }
    let [l, t, r, b] = state.live_params().crop;
    window.set_crop_left(l);
    window.set_crop_top(t);
    window.set_crop_right(r);
    window.set_crop_bottom(b);
    window.set_targets(state.target_count() as i32);
    let p = state.live_params();
    let locale = state.locale();
    let tone = window.global::<ToneControls>();

    window.global::<L10n>().set_zh(locale == UiLocale::ZhCn);

    if let Some(entry) = state.active_entry() {
        window.set_photo_title(entry.file_name.clone().into());
        window.set_has_disk_photo(true);
    } else {
        window.set_photo_title("".into());
        window.set_has_disk_photo(false);
    }
    window.set_active_photo_index(
        state
            .active_index()
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    window.set_can_undo(state.can_undo());
    window.set_can_redo(state.can_redo());
    let modified = state.modified_groups();
    window.set_tone_modified(modified.tone);
    window.set_curves_modified(modified.curves);
    window.set_color_modified(modified.color);
    window.set_masks_modified(modified.masks);
    window.set_detail_modified(modified.detail);
    window.set_is_neutral(p.is_neutral() && p.profile == state.default_profile());
    tone.set_raw_photo(state.is_raw_photo());
    tone.set_camera_matched(p.camera_match.is_some());
    tone.set_raw_profile(i32::from(p.profile as u8));
    window.set_compare_mode(match state.compare_mode() {
        CompareMode::After => 0,
        CompareMode::Split => 1,
        CompareMode::Before => 2,
    });
    window.set_split_position(state.split_position());

    sync_tone(window, p);
    super::retouch::sync(window, state);
    sync_curve(window, state);
    sync_color(window, p, locale);
    sync_masks(window, state, locale);
    super::presets::sync(window, state);
    super::sync_dialog::sync_flags(window, state);
    super::ai::sync_session(window, state);
}

fn sync_tone(window: &DarkroomWindow, p: &EditParams) {
    let tone = window.global::<ToneControls>();
    let detail = window.global::<DetailControls>();
    // Tab 0: White Balance + Light + Vignette
    tone.set_temperature(p.temperature);
    tone.set_reference_temperature(p.reference_temperature);
    tone.set_tint(p.tint);
    tone.set_exposure(p.exposure);
    tone.set_contrast(p.contrast);
    tone.set_highlights(p.highlights);
    tone.set_shadows(p.shadows);
    tone.set_whites(p.whites);
    tone.set_blacks(p.blacks);
    detail.set_detail_luma_noise(p.detail.luma_noise);
    detail.set_detail_color_noise(p.detail.color_noise);
    detail.set_detail_amount(p.detail.amount);
    detail.set_detail_radius(p.detail.radius);
    detail.set_detail_detail(p.detail.detail);
    detail.set_detail_masking(p.detail.masking);
    detail.set_detail_clarity(p.detail.clarity);
    detail.set_detail_texture(p.detail.texture);
    detail.set_detail_dehaze(p.detail.dehaze);
    detail.set_lut_intensity(p.lut_intensity);
    detail.set_lut_intensity_text(format!("{:.0}%", p.lut_intensity).into());
    detail.set_lut_name(
        p.lut_path
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
    );
    detail.set_optics_red(p.optics.red);
    detail.set_optics_blue(p.optics.blue);
    detail.set_optics_falloff(p.optics.falloff);
    detail.set_reconstruction(p.calibration == nokt_types::CameraCalibration::Reconstruct);
    tone.set_vignette(p.vignette);

    tone.set_temperature_text(format!("{:.0} K", p.temperature).into());
    tone.set_tint_text(fmt_signed_int(p.tint));
    tone.set_exposure_text(format!("{:+.2} EV", p.exposure).into());
    tone.set_contrast_text(fmt_signed_int(p.contrast));
    tone.set_highlights_text(fmt_signed_int(p.highlights));
    tone.set_shadows_text(fmt_signed_int(p.shadows));
    tone.set_whites_text(fmt_signed_int(p.whites));
    tone.set_blacks_text(fmt_signed_int(p.blacks));
    tone.set_vignette_text(fmt_signed_int(p.vignette));
}

fn sync_curve(window: &DarkroomWindow, state: &AppState) {
    let p = state.live_params();
    let curve = window.global::<CurveControls>();
    // Tab 1: Tone Curve
    curve.set_curve_blacks(p.tone_curve.blacks);
    curve.set_curve_shadows(p.tone_curve.shadows);
    curve.set_curve_midtones(p.tone_curve.midtones);
    curve.set_curve_highlights(p.tone_curve.highlights);
    curve.set_curve_whites(p.tone_curve.whites);

    curve.set_curve_blacks_text(fmt_signed_int(p.tone_curve.blacks));
    curve.set_curve_shadows_text(fmt_signed_int(p.tone_curve.shadows));
    curve.set_curve_midtones_text(fmt_signed_int(p.tone_curve.midtones));
    curve.set_curve_highlights_text(fmt_signed_int(p.tone_curve.highlights));
    curve.set_curve_whites_text(fmt_signed_int(p.tone_curve.whites));
}

fn sync_color(window: &DarkroomWindow, p: &EditParams, locale: UiLocale) {
    let ch = active_hsl_channel(window);
    let band = p.hsl.get(ch);
    let color = window.global::<ColorControls>();
    // Tab 2: Color, 8-Band HSL, Split Toning
    color.set_vibrance(p.vibrance);
    color.set_saturation(p.saturation);
    color.set_monochrome(p.monochrome);
    color.set_vibrance_text(fmt_signed_int(p.vibrance));
    color.set_saturation_text(fmt_signed_int(p.saturation));

    color.set_hsl_channel_label(hsl_channel_display_name(ch, locale).into());
    color.set_hsl_hue(band.hue);
    color.set_hsl_sat(band.saturation);
    color.set_hsl_lum(band.luminance);
    color.set_hsl_hue_text(fmt_signed_int(band.hue));
    color.set_hsl_sat_text(fmt_signed_int(band.saturation));
    color.set_hsl_lum_text(fmt_signed_int(band.luminance));

    color.set_split_shd_hue(p.split_toning.shadows_hue);
    color.set_split_shd_sat(p.split_toning.shadows_saturation);
    color.set_split_mid_hue(p.split_toning.midtones_hue);
    color.set_split_mid_sat(p.split_toning.midtones_saturation);
    color.set_split_hgh_hue(p.split_toning.highlights_hue);
    color.set_split_hgh_sat(p.split_toning.highlights_saturation);
    color.set_split_shd_lum(p.split_toning.shadows_luminance);
    color.set_split_mid_lum(p.split_toning.midtones_luminance);
    color.set_split_hgh_lum(p.split_toning.highlights_luminance);
    color.set_split_balance(p.split_toning.balance);

    color.set_split_shd_hue_text(format!("{:.0}°", p.split_toning.shadows_hue).into());
    color.set_split_shd_sat_text(format!("{:.0}", p.split_toning.shadows_saturation).into());
    color.set_split_mid_hue_text(format!("{:.0}°", p.split_toning.midtones_hue).into());
    color.set_split_mid_sat_text(format!("{:.0}", p.split_toning.midtones_saturation).into());
    color.set_split_hgh_hue_text(format!("{:.0}°", p.split_toning.highlights_hue).into());
    color.set_split_hgh_sat_text(format!("{:.0}", p.split_toning.highlights_saturation).into());
    color.set_split_shd_lum_text(fmt_signed_int(p.split_toning.shadows_luminance));
    color.set_split_mid_lum_text(fmt_signed_int(p.split_toning.midtones_luminance));
    color.set_split_hgh_lum_text(fmt_signed_int(p.split_toning.highlights_luminance));
    color.set_split_balance_text(fmt_signed_int(p.split_toning.balance));
}

fn sync_masks(window: &DarkroomWindow, state: &AppState, locale: UiLocale) {
    let p = state.live_params();
    let mask = window.global::<MaskControls>();
    // Tab 3: Parametric Local Masks
    let items: Vec<MaskItem> = p
        .masks
        .iter()
        .enumerate()
        .map(|(i, m)| MaskItem {
            label: {
                let name = if m.name.is_empty() {
                    mask_layer_label(m.kind, i, locale)
                } else {
                    m.name.as_str().into()
                };
                match m.operation {
                    MaskOperation::Independent => name,
                    MaskOperation::Add => format!("  ＋ {name}").into(),
                    MaskOperation::Subtract => format!("  −  {name}").into(),
                    MaskOperation::Intersect => format!("  ∩  {name}").into(),
                }
            },
            enabled: m.enabled,
            inverted: m.inverted,
        })
        .collect();
    mask.set_mask_items(ModelRc::from(Rc::new(VecModel::from(items))));
    mask.set_mask_limit(nokt_types::MAX_MASKS as i32);
    mask.set_mask_count(i32::try_from(p.masks.len()).unwrap_or(0));
    if mask.get_active_mask_index() != state.active_mask_index().map_or(-1, |i| i as i32) {
        mask.set_erasing(false);
    }
    mask.set_active_mask_index(
        state
            .active_mask_index()
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    mask.set_show_mask_overlay(state.show_mask_overlay());

    if let Some(m) = state.active_mask() {
        mask.set_active_mask_kind(match m.kind {
            MaskKind::LinearGradient => 0,
            MaskKind::RadialGradient => 1,
            MaskKind::LuminanceRange => 2,
            MaskKind::Brush => 3,
            MaskKind::ColorRange => 4,
            MaskKind::Semantic => 5,
        });
        mask.set_active_name(m.name.as_str().into());
        mask.set_can_duplicate(state.can_duplicate_mask());
        mask.set_active_operation(match m.operation {
            MaskOperation::Independent => 0,
            MaskOperation::Add => 1,
            MaskOperation::Subtract => 2,
            MaskOperation::Intersect => 3,
        });
        mask.set_mask_opacity(m.opacity);
        sync_active_mask_geometry_ui(window, state);
        mask.set_mask_luma_min(m.luma_min);
        mask.set_mask_luma_max(m.luma_max);

        mask.set_mask_opacity_text(format!("{:.0}%", m.opacity).into());
        mask.set_mask_luma_min_text(format!("{:.0}", m.luma_min).into());
        mask.set_mask_luma_max_text(format!("{:.0}", m.luma_max).into());

        let m = state
            .active_mask_base_index()
            .and_then(|i| p.masks.get(i))
            .unwrap_or(m);
        mask.set_mask_whites(m.adjustments.whites);
        mask.set_mask_blacks(m.adjustments.blacks);
        mask.set_mask_clarity(m.adjustments.clarity);
        mask.set_mask_texture(m.adjustments.texture);
        mask.set_mask_dehaze(m.adjustments.dehaze);
        mask.set_mask_hue_shift(m.adjustments.hue_shift);
        mask.set_mask_exposure(m.adjustments.exposure);
        mask.set_mask_contrast(m.adjustments.contrast);
        mask.set_mask_highlights(m.adjustments.highlights);
        mask.set_mask_shadows(m.adjustments.shadows);
        mask.set_mask_temp(m.adjustments.temp_shift);
        mask.set_mask_tint(m.adjustments.tint_shift);
        mask.set_mask_saturation(m.adjustments.saturation);

        mask.set_mask_exposure_text(format!("{:+.2} EV", m.adjustments.exposure).into());
    }
}

#[cfg(test)]
mod tests {
    use super::fmt_mask_percent;

    #[test]
    fn mask_percent_formatting_preserves_sub_percent_precision() {
        assert_eq!(fmt_mask_percent(0.05).as_str(), "0.05%");
        assert_eq!(fmt_mask_percent(0.20).as_str(), "0.20%");
        assert_eq!(fmt_mask_percent(0.50).as_str(), "0.50%");
        assert_eq!(fmt_mask_percent(0.99).as_str(), "0.99%");
        assert_eq!(fmt_mask_percent(1.0).as_str(), "1.0%");
        assert_eq!(fmt_mask_percent(4.0).as_str(), "4.0%");
        assert_eq!(fmt_mask_percent(9.9).as_str(), "9.9%");
        assert_eq!(fmt_mask_percent(10.0).as_str(), "10%");
        assert_eq!(fmt_mask_percent(30.0).as_str(), "30%");
        assert_eq!(fmt_mask_percent(100.0).as_str(), "100%");
    }
}
