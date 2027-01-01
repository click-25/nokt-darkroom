use super::rendering::{present_from_state, sync_and_render};
use super::sync::sync_ui_from_state;
use super::{SharedSession, SharedState};
use crate::slint_ui::DarkroomWindow;
use nokt_types::{CompareBaseline, CompareMode, UiLocale};
use slint::ComponentHandle;
use std::sync::Arc;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    // Tab switch (controls whether mask geometry guides & overlay appear on canvas)
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_tab_changed(move |tab_idx| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                if tab_idx == 8 {
                    s.load_ai_settings_async();
                }
                super::studio::sync(&app, &s);
                super::ai::sync_session(&app, &s);
                present_from_state(&app, &session_ref, &s);
            }
        });
    }

    // Before / After Comparison Mode & Split Position Drag
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_compare_mode_changed(move |mode_idx| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            let mode = match mode_idx {
                1 => CompareMode::Split,
                2 => CompareMode::Before,
                _ => CompareMode::After,
            };
            if let Ok(mut s) = state_ref.lock() {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(mode);
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_split_position_changed(move |pos| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.set_split_position(pos);
                present_from_state(&app, &session_ref, &s);
            }
        });
    }

    // Locale switch from Settings overlay
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        window.on_locale_changed(move |is_zh| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.set_locale(if is_zh { UiLocale::ZhCn } else { UiLocale::En });
                super::ai::on_locale_changed(&app, &s, is_zh);
                super::shortcuts::sync(&app, &s);
                super::export_config::sync(&app, &s);
                super::presets::sync(&app, &s);
                sync_ui_from_state(&app, &s);
            }
        });
    }

    // Reset All / Undo / Redo / Save Sidecar
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_reset_all(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                s.reset_edits();
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_undo_requested(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock()
                && s.undo().is_some()
            {
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_redo_requested(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock()
                && s.redo().is_some()
            {
                sync_and_render(&app, &s, &session_ref);
            }
        });
    }
}
