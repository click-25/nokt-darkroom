use std::sync::Arc;

use nokt_state::AppState;
use nokt_state::ai::SemanticTarget;
use slint::ComponentHandle;

use crate::slint_ui::{DarkroomWindow, L10n, SemanticControls};

use super::{SharedState, notice, session_actions::localize_action_error};

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState) {
    let ui = window.global::<SemanticControls>();
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    ui.on_select_region(move |index| {
        let target = match index {
            0 => SemanticTarget::Subject,
            1 => SemanticTarget::Sky,
            2 => SemanticTarget::Background,
            _ => return,
        };
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = shared.lock()
            && s.can_select_semantic()
        {
            if let Err(error) = s.select_semantic(target) {
                let zh = app.global::<L10n>().get_zh();
                notice(&app, localize_action_error(&error, zh), true);
            }
            sync(&app, &s);
        }
    });
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    ui.on_cancel(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = shared.lock()
        {
            s.cancel_semantic_selection();
            sync(&app, &s);
        }
    });
}

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<SemanticControls>();
    ui.set_ready(state.can_select_semantic());
    ui.set_busy(state.semantic_selection_busy());
    ui.set_error_text(state.semantic_selection_error().unwrap_or_default().into());
}
