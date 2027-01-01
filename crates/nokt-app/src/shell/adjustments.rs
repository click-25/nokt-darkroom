use super::rendering::sync_and_render;
use super::sync::{active_hsl_channel, sync_ui_from_state};
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, EditActions};
use nokt_types::HslChannel;
use slint::ComponentHandle;
use std::sync::Arc;

use crate::slint_ui::Parameter;
use nokt_state::{Adjustment, FinishParameter, MaskParameter};

fn adjustment(key: Parameter, channel: HslChannel) -> Adjustment {
    match key {
        Parameter::Temperature => Adjustment::Temperature,
        Parameter::Tint => Adjustment::Tint,
        Parameter::Exposure => Adjustment::Exposure,
        Parameter::Contrast => Adjustment::Contrast,
        Parameter::Highlights => Adjustment::Highlights,
        Parameter::Shadows => Adjustment::Shadows,
        Parameter::Whites => Adjustment::Whites,
        Parameter::Blacks => Adjustment::Blacks,
        Parameter::DetailLumaNoise => Adjustment::DetailLumaNoise,
        Parameter::DetailColorNoise => Adjustment::DetailColorNoise,
        Parameter::DetailAmount => Adjustment::DetailAmount,
        Parameter::DetailRadius => Adjustment::DetailRadius,
        Parameter::DetailDetail => Adjustment::DetailDetail,
        Parameter::DetailMasking => Adjustment::DetailMasking,
        Parameter::DetailClarity => Adjustment::Clarity,
        Parameter::DetailTexture => Adjustment::Texture,
        Parameter::DetailDehaze => Adjustment::Dehaze,
        Parameter::OpticsRed => Adjustment::OpticsRed,
        Parameter::OpticsBlue => Adjustment::OpticsBlue,
        Parameter::OpticsFalloff => Adjustment::OpticsFalloff,
        Parameter::Vignette => Adjustment::Vignette,
        Parameter::VignetteMidpoint => Adjustment::Finish(FinishParameter::VignetteMidpoint),
        Parameter::VignetteFeather => Adjustment::Finish(FinishParameter::VignetteFeather),
        Parameter::VignetteRoundness => Adjustment::Finish(FinishParameter::VignetteRoundness),
        Parameter::GrainAmount => Adjustment::Finish(FinishParameter::GrainAmount),
        Parameter::GrainSize => Adjustment::Finish(FinishParameter::GrainSize),
        Parameter::GrainRoughness => Adjustment::Finish(FinishParameter::GrainRoughness),
        Parameter::DefringePurple => Adjustment::Finish(FinishParameter::DefringePurple),
        Parameter::DefringeGreen => Adjustment::Finish(FinishParameter::DefringeGreen),
        Parameter::CurveBlacks => Adjustment::CurveBlacks,
        Parameter::CurveShadows => Adjustment::CurveShadows,
        Parameter::CurveMidtones => Adjustment::CurveMidtones,
        Parameter::CurveHighlights => Adjustment::CurveHighlights,
        Parameter::CurveWhites => Adjustment::CurveWhites,
        Parameter::Vibrance => Adjustment::Vibrance,
        Parameter::Saturation => Adjustment::Saturation,
        Parameter::HslHue => Adjustment::HslHue(channel),
        Parameter::HslSat => Adjustment::HslSat(channel),
        Parameter::HslLum => Adjustment::HslLum(channel),
        Parameter::SplitShdHue => Adjustment::SplitShdHue,
        Parameter::SplitShdSat => Adjustment::SplitShdSat,
        Parameter::SplitMidHue => Adjustment::SplitMidHue,
        Parameter::SplitMidSat => Adjustment::SplitMidSat,
        Parameter::SplitHghHue => Adjustment::SplitHghHue,
        Parameter::SplitHghSat => Adjustment::SplitHghSat,
        Parameter::SplitShdLum => Adjustment::SplitShdLum,
        Parameter::SplitMidLum => Adjustment::SplitMidLum,
        Parameter::SplitHghLum => Adjustment::SplitHghLum,
        Parameter::SplitBalance => Adjustment::SplitBalance,
        Parameter::LutIntensity => Adjustment::LutIntensity,
        Parameter::MaskOpacity => Adjustment::Mask(MaskParameter::Opacity),
        Parameter::MaskRx => Adjustment::Mask(MaskParameter::Rx),
        Parameter::MaskRy => Adjustment::Mask(MaskParameter::Ry),
        Parameter::MaskRotation => Adjustment::Mask(MaskParameter::Rotation),
        Parameter::MaskFeather => Adjustment::Mask(MaskParameter::Feather),
        Parameter::MaskLumaMin => Adjustment::Mask(MaskParameter::LumaMin),
        Parameter::MaskLumaMax => Adjustment::Mask(MaskParameter::LumaMax),
        Parameter::MaskExposure => Adjustment::Mask(MaskParameter::Exposure),
        Parameter::MaskContrast => Adjustment::Mask(MaskParameter::Contrast),
        Parameter::MaskHighlights => Adjustment::Mask(MaskParameter::Highlights),
        Parameter::MaskShadows => Adjustment::Mask(MaskParameter::Shadows),
        Parameter::MaskTemp => Adjustment::Mask(MaskParameter::Temp),
        Parameter::MaskTint => Adjustment::Mask(MaskParameter::Tint),
        Parameter::MaskWhites => Adjustment::Mask(MaskParameter::Whites),
        Parameter::MaskBlacks => Adjustment::Mask(MaskParameter::Blacks),
        Parameter::MaskClarity => Adjustment::Mask(MaskParameter::Clarity),
        Parameter::MaskTexture => Adjustment::Mask(MaskParameter::Texture),
        Parameter::MaskDehaze => Adjustment::Mask(MaskParameter::Dehaze),
        Parameter::MaskHueShift => Adjustment::Mask(MaskParameter::HueShift),
        Parameter::MaskSaturation => Adjustment::Mask(MaskParameter::Saturation),
    }
}

fn wheel(index: i32) -> Option<nokt_state::GradingWheel> {
    use nokt_state::GradingWheel;
    match index {
        0 => Some(GradingWheel::Shadows),
        1 => Some(GradingWheel::Midtones),
        2 => Some(GradingWheel::Highlights),
        _ => None,
    }
}

fn bind_wheels(window: &DarkroomWindow, state: &SharedState, session: &SharedSession) {
    let controls = window.global::<crate::slint_ui::ColorControls>();
    let neutral = nokt_types::SplitToningParams::neutral();
    controls.set_neutral_shd_hue(neutral.shadows_hue);
    controls.set_neutral_mid_hue(neutral.midtones_hue);
    controls.set_neutral_hgh_hue(neutral.highlights_hue);
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    controls.on_wheel_preview(move |index, hue, saturation| {
        if let (Some(app), Some(zone), Ok(mut s)) = (weak.upgrade(), wheel(index), shared.lock()) {
            s.set_interactive_gesture_active(true);
            s.preview_wheel(zone, hue, saturation);
            sync_and_render(&app, &s, &gpu);
        }
    });
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    controls.on_wheel_reset(move |index| {
        if let (Some(app), Some(zone), Ok(mut s)) = (weak.upgrade(), wheel(index), shared.lock()) {
            s.set_interactive_gesture_active(false);
            s.reset_wheel(zone);
            sync_and_render(&app, &s, &gpu);
        }
    });
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    bind_wheels(window, state, session_slot);
    // Unified live parameter change callback (global + curve + HSL + split + active mask)
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<EditActions>()
            .on_param_changed(move |key, val| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                let ch = active_hsl_channel(&app);
                let Ok(mut s) = state_ref.lock() else {
                    return;
                };
                s.set_interactive_gesture_active(true);
                s.preview_adjustment(adjustment(key, ch), val);
                sync_and_render(&app, &s, &session_ref);
            });
    }

    // Unified double-click parameter reset callback
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.global::<EditActions>().on_param_reset(move |key| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            let ch = active_hsl_channel(&app);
            let Ok(mut s) = state_ref.lock() else {
                return;
            };
            s.set_interactive_gesture_active(false);
            s.reset_adjustment(adjustment(key, ch));
            sync_and_render(&app, &s, &session_ref);
        });
    }

    // Commit edit snapshot on slider/canvas drag release
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        window.global::<EditActions>().on_edit_committed(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.set_interactive_gesture_active(false);
                let _ = s.commit_live_edit();
                sync_ui_from_state(&app, &s);
            }
        });
    }
}
