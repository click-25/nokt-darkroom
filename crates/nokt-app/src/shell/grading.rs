use super::rendering::sync_and_render;
use super::sync::{active_hsl_channel, sync_ui_from_state};
use super::{SharedSession, SharedState};
use crate::slint_ui::{ColorControls, CurveControls, DarkroomWindow, ToneControls};
use nokt_state::CurvePreset;
use slint::ComponentHandle;
use std::sync::Arc;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    // Monochrome toggle
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<ColorControls>()
            .on_toggle_monochrome(move || {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                if let Ok(mut s) = state_ref.lock() {
                    s.toggle_monochrome();
                    sync_and_render(&app, &s, &session_ref);
                }
            });
    }

    // HSL channel switch & resets
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        window
            .global::<ColorControls>()
            .on_hsl_channel_selected(move |idx| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                app.global::<ColorControls>()
                    .set_active_hsl_channel(idx.clamp(0, 7));
                if let Ok(s) = state_ref.lock() {
                    sync_ui_from_state(&app, &s);
                }
            });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<ColorControls>()
            .on_hsl_reset_channel(move || {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                let ch = active_hsl_channel(&app);
                if let Ok(mut s) = state_ref.lock() {
                    s.reset_hsl_channel(ch);
                    sync_and_render(&app, &s, &session_ref);
                }
            });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.global::<ColorControls>().on_hsl_reset_all(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.reset_hsl_all();
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<ToneControls>()
            .on_raw_profile_selected(move |index| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                if let Ok(i) = usize::try_from(index)
                    && let Some(&profile) = nokt_types::RawProfile::ALL.get(i)
                    && let Ok(mut state) = state_ref.lock()
                {
                    state.set_raw_profile(profile);
                    sync_and_render(&app, &state, &session_ref);
                }
            });
    }

    // Tone Curve presets & reset
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<CurveControls>()
            .on_curve_preset_selected(move |preset_idx| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                let preset = match preset_idx {
                    1 => CurvePreset::MediumContrast,
                    2 => CurvePreset::StrongContrast,
                    3 => CurvePreset::FadedMatte,
                    _ => CurvePreset::Linear,
                };
                if let Ok(mut s) = state_ref.lock() {
                    s.apply_curve_preset(preset);
                    sync_and_render(&app, &s, &session_ref);
                }
            });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.global::<CurveControls>().on_curve_reset(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.reset_tone_curve();
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }

    // Split Toning reset
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<ColorControls>()
            .on_split_toning_reset(move || {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                if let Ok(mut s) = state_ref.lock() {
                    s.reset_split_toning();
                    sync_and_render(&app, &s, &session_ref);
                }
            });
    }
}
