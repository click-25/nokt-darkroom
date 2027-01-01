use super::preview::activate_selected_photo;
use super::thumbnails::{sync_browser_views, sync_filmstrip, sync_grid};
use super::{SharedSession, SharedState};
use crate::slint_ui::{Culling, DarkroomWindow};
use slint::ComponentHandle;
use std::sync::Arc;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_photo_selected(move |idx| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if app.get_library_single() && app.global::<Culling>().get_pin() == idx && idx >= 0 {
                app.global::<Culling>().invoke_compare();
                return;
            }
            let Ok(idx_u) = usize::try_from(idx) else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                match s.select_index(idx_u) {
                    Ok(Some(_)) => activate_selected_photo(&app, &mut s, &session_ref),
                    Ok(None) => {}
                    Err(err) => {
                        app.set_notice_is_error(true);
                        app.set_notice_text(err.to_string().into());
                    }
                }
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_photo_opened(move |idx| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            let Ok(idx_u) = usize::try_from(idx) else {
                return;
            };
            app.set_library_single(false);
            app.set_view_mode(0);
            if let Ok(mut s) = state_ref.lock() {
                s.end_comparison();
                if s.active_index() == Some(idx_u) {
                    sync_browser_views(&app, &mut s);
                    super::rendering::present_from_state(&app, &session_ref, &s);
                    return;
                }
                match s.select_index(idx_u) {
                    Ok(Some(_)) => activate_selected_photo(&app, &mut s, &session_ref),
                    Ok(None) => {}
                    Err(err) => {
                        app.set_notice_is_error(true);
                        app.set_notice_text(err.to_string().into());
                    }
                }
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_photo_loupe(move |idx| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            let Ok(idx_u) = usize::try_from(idx) else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                if s.active_index() != Some(idx_u) {
                    match s.select_index(idx_u) {
                        Ok(Some(_)) => {}
                        Ok(None) => return,
                        Err(err) => {
                            app.set_notice_is_error(true);
                            app.set_notice_text(err.to_string().into());
                            return;
                        }
                    }
                }
                app.set_library_single(true);
                activate_selected_photo(&app, &mut s, &session_ref);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_prev_photo_requested(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                match if app.get_view_mode() == 1 {
                    s.step_grid(false)
                } else {
                    s.select_prev()
                } {
                    Ok(Some(_)) => activate_selected_photo(&app, &mut s, &session_ref),
                    Ok(None) => {}
                    Err(err) => {
                        app.set_notice_is_error(true);
                        app.set_notice_text(err.to_string().into());
                    }
                }
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.on_next_photo_requested(move || {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state_ref.lock() {
                match if app.get_view_mode() == 1 {
                    s.step_grid(true)
                } else {
                    s.select_next()
                } {
                    Ok(Some(_)) => activate_selected_photo(&app, &mut s, &session_ref),
                    Ok(None) => {}
                    Err(err) => {
                        app.set_notice_is_error(true);
                        app.set_notice_text(err.to_string().into());
                    }
                }
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let gpu = Arc::clone(session_slot);
        window.on_view_mode_changed(move |mode| {
            let Some(app) = window_weak.upgrade() else {
                return;
            };
            if mode == 1 && app.get_library_single() {
                app.set_library_single(false);
            }
            if let Ok(mut s) = state_ref.lock() {
                s.end_comparison();
                if mode == 1 {
                    s.reveal_active_section();
                }
                if mode == 1 && matches!(s.ensure_visible(), Ok(true)) {
                    activate_selected_photo(&app, &mut s, &gpu);
                    return;
                }
                sync_browser_views(&app, &mut s);
                super::rendering::present_from_state(&app, &gpu, &s);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        window.on_film_range_changed(move || {
            if let Some(app) = window_weak.upgrade()
                && (app.get_view_mode() == 0 || app.get_library_single())
                && let Ok(mut s) = state_ref.lock()
            {
                sync_filmstrip(&app, &mut s);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        window.on_grid_range_changed(move || {
            if let Some(app) = window_weak.upgrade()
                && app.get_view_mode() == 1
                && !app.get_library_single()
                && let Ok(mut s) = state_ref.lock()
            {
                sync_grid(&app, &mut s);
            }
        });
    }
}
