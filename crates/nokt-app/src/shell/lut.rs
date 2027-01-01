use super::notice;
use super::rendering::sync_and_render;
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, DetailControls, L10n};
use slint::ComponentHandle;
use std::sync::Arc;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    let weak = window.as_weak();
    let state_ref = Arc::clone(state);
    let session_ref = Arc::clone(session_slot);
    window.global::<DetailControls>().on_choose_lut(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let zh = app.global::<L10n>().get_zh();
        let weak = app.as_weak();
        let state_ref = Arc::clone(&state_ref);
        let session_ref = Arc::clone(&session_ref);
        let _ = slint::spawn_local(async move {
            let Some(file) = rfd::AsyncFileDialog::new()
                .set_title(if zh {
                    "选择 .cube 3D LUT"
                } else {
                    "Choose .cube 3D LUT"
                })
                .add_filter("Cube 3D LUT", &["cube"])
                .pick_file()
                .await
            else {
                return;
            };
            let path = file.path().to_owned();
            std::thread::spawn(move || {
                let result = nokt_state::load_cube_lut(&path);
                let _ = weak.upgrade_in_event_loop(move |app| match result {
                    Ok(lut) => {
                        if let Ok(mut s) = state_ref.lock() {
                            s.set_active_lut(path.to_string_lossy().into_owned(), Arc::new(lut));
                            sync_and_render(&app, &s, &session_ref);
                        }
                    }
                    Err(err) => notice(
                        &app,
                        format!(
                            "{}: {err}",
                            if zh {
                                "无法载入 LUT"
                            } else {
                                "Failed to load LUT"
                            }
                        ),
                        true,
                    ),
                });
            });
        });
    });

    let weak = window.as_weak();
    let state_ref = Arc::clone(state);
    let session_ref = Arc::clone(session_slot);
    window.global::<DetailControls>().on_clear_lut(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if let Ok(mut s) = state_ref.lock() {
            s.clear_active_lut();
            sync_and_render(&app, &s, &session_ref);
        }
    });
}
