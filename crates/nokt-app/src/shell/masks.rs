use super::rendering::{present_from_state, sync_and_render};
use super::sync::sync_active_mask_geometry_ui;
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, MaskControls};
use nokt_types::{MaskKind, MaskOperation};
use slint::ComponentHandle;
use std::sync::Arc;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    let ui = window.global::<MaskControls>();
    let action = || {
        let weak = window.as_weak();
        let state = Arc::clone(state);
        let session = Arc::clone(session_slot);
        move |edit: &dyn Fn(&mut nokt_state::AppState)| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if let Ok(mut s) = state.lock() {
                edit(&mut s);
                sync_and_render(&app, &s, &session);
            }
        }
    };
    let run = action();
    ui.on_mask_add(move |kind| {
        let kind = match kind {
            0 => MaskKind::LinearGradient,
            1 => MaskKind::RadialGradient,
            2 => MaskKind::LuminanceRange,
            3 => MaskKind::Brush,
            4 => MaskKind::ColorRange,
            _ => return,
        };
        run(&|s| {
            s.add_mask(kind);
        });
    });
    let run = action();
    ui.on_mask_combine(move |op| {
        let op = match op {
            0 => MaskOperation::Independent,
            1 => MaskOperation::Add,
            2 => MaskOperation::Subtract,
            3 => MaskOperation::Intersect,
            _ => return,
        };
        run(&|s| s.set_mask_operation(op));
    });
    let run = action();
    ui.on_mask_rename(move |name| run(&|s| s.rename_active_mask(name.to_string())));
    let run = action();
    ui.on_mask_duplicate(move || {
        run(&|s| {
            s.duplicate_active_mask();
        })
    });
    let run = action();
    ui.on_mask_toggle_overlay(move || {
        run(&|s| {
            s.toggle_mask_overlay();
        })
    });
    let run = action();
    ui.on_mask_reset_adjustments(move || run(&nokt_state::AppState::reset_active_mask_adjustments));
    let run = action();
    ui.on_mask_clear_strokes(move || {
        run(&|s| {
            s.clear_active_brush_strokes();
        })
    });
    let indexed = |edit: fn(&mut nokt_state::AppState, usize)| {
        let run = action();
        move |index: i32| {
            if let Ok(i) = usize::try_from(index) {
                run(&|s| edit(s, i));
            }
        }
    };
    ui.on_mask_select(indexed(nokt_state::AppState::select_mask));
    ui.on_mask_remove(indexed(nokt_state::AppState::remove_mask));
    ui.on_mask_toggle_enabled(indexed(nokt_state::AppState::toggle_mask_enabled));
    ui.on_mask_toggle_inverted(indexed(nokt_state::AppState::toggle_mask_inverted));
    bind_geometry(window, state, session_slot);
}

fn bind_geometry(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    // Direct on-canvas mask geometry drags (zero VecModel reallocation per frame)
    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window
            .global::<MaskControls>()
            .on_mask_linear_dragged(move |sx, sy, ex, ey| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                if let Ok(mut s) = state_ref.lock() {
                    s.set_interactive_gesture_active(true);
                    s.set_active_mask_linear_live(sx, sy, ex, ey);
                    sync_active_mask_geometry_ui(&app, &s);
                    present_from_state(&app, &session_ref, &s);
                }
            });
    }

    {
        let window_weak = window.as_weak();
        let state_ref = Arc::clone(state);
        let session_ref = Arc::clone(session_slot);
        window.global::<MaskControls>().on_mask_radial_changed(
            move |cx, cy, rx, ry, feather, rotation| {
                let Some(app) = window_weak.upgrade() else {
                    return;
                };
                if let Ok(mut s) = state_ref.lock() {
                    s.set_interactive_gesture_active(true);
                    s.set_active_mask_radial_geometry_live(cx, cy, rx, ry, feather, rotation);
                    sync_active_mask_geometry_ui(&app, &s);
                    present_from_state(&app, &session_ref, &s);
                }
            },
        );
    }
}
