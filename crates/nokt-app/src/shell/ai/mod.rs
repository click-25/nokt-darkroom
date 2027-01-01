mod local_grade_actions;
mod models;
mod proposal_actions;
mod semantic;
mod session_actions;
mod session_sync;
mod settings_actions;
mod settings_sync;

use std::sync::{Arc, Mutex};

use nokt_state::AppState;
use nokt_state::ai::{AiSendRequest, AiTestKind, AiUiEvent};
use slint::ComponentHandle;

use crate::slint_ui::{AiSession, AiSettings, DarkroomWindow, L10n};

use super::rendering::present_from_state;
use super::{SharedSession, SharedState, notice};

#[derive(Default)]
pub(super) struct AiUiTracker {
    pub(super) pending_send: Option<AiSendRequest>,
    pub(super) models_task_id: Option<u64>,
    pub(super) test_task_ids: [Option<u64>; 3],
    pub(super) save_task_id: Option<u64>,
    pub(super) global_defaults_applied: bool,
}

pub(super) type SharedAiTracker = Arc<Mutex<AiUiTracker>>;

pub(super) fn create_tracker() -> SharedAiTracker {
    Arc::new(Mutex::new(AiUiTracker::default()))
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    tracker: &SharedAiTracker,
) {
    settings_sync::populate_presets(window);
    models::bind(window, state);
    local_grade_actions::bind(window, state, session_slot);
    semantic::bind(window, state);
    session_actions::bind(window, state, session_slot, tracker);
    proposal_actions::bind(window, state, session_slot);
    settings_actions::bind(window, state, tracker);
}

pub(super) fn sync_session(window: &DarkroomWindow, state: &AppState) {
    semantic::sync(window, state);
    session_sync::sync_ai_session(window, state);
}

pub(super) fn on_locale_changed(window: &DarkroomWindow, state: &AppState, is_zh: bool) {
    settings_sync::populate_presets(window);
    if let Some(snapshot) = state.ai_settings_snapshot() {
        settings_sync::apply_settings_snapshot(window, snapshot, is_zh, true);
    }
}

pub(super) fn ingest_ai_events(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    tracker: &SharedAiTracker,
) {
    let events: Vec<AiUiEvent> = {
        let Ok(mut s) = state.lock() else {
            return;
        };
        s.poll_ai_events()
    };
    if events.is_empty() {
        return;
    }

    let zh = window.global::<L10n>().get_zh();
    let mut need_session_sync = false;
    let mut need_render = false;

    for event in events {
        let (sync_now, render_now) = handle_event(window, state, tracker, event, zh);
        need_session_sync |= sync_now;
        need_render |= render_now;
    }

    if need_session_sync || need_render {
        let Ok(s) = state.lock() else {
            return;
        };
        if need_session_sync {
            session_sync::sync_ai_session(window, &s);
        }
        if need_render {
            present_from_state(window, session_slot, &s);
        }
    }
}

fn handle_event(
    window: &DarkroomWindow,
    state: &SharedState,
    tracker: &SharedAiTracker,
    event: AiUiEvent,
    zh: bool,
) -> (bool, bool) {
    let settings_ui = window.global::<AiSettings>();
    match event {
        AiUiEvent::LocalModelsUpdated {
            snapshot,
            status,
            is_error,
        } => {
            models::apply_snapshot(window, &snapshot, &status, is_error, zh);
            if let Ok(s) = state.lock() {
                sync_session(window, &s);
            }
            (false, false)
        }
        AiUiEvent::SemanticSelectionFinished { applied } => {
            if let Ok(s) = state.lock() {
                if applied {
                    crate::shell::sync::sync_ui_from_state(window, &s);
                } else {
                    semantic::sync(window, &s);
                }
            }
            (false, applied)
        }
        AiUiEvent::SettingsLoaded(result) => {
            settings_ui.set_loading(false);
            match result {
                Ok(snapshot) => {
                    settings_ui.set_loaded(true);
                    settings_ui.set_status_text("".into());
                    settings_ui.set_status_is_error(false);
                    let first = tracker.lock().ok().is_some_and(|mut t| {
                        let was_first = !t.global_defaults_applied;
                        t.global_defaults_applied = true;
                        was_first
                    });
                    if first {
                        window
                            .global::<AiSession>()
                            .set_enable_refine_review(snapshot.global.enable_refine_review);
                    }
                    settings_sync::apply_settings_snapshot(window, &snapshot, zh, false);
                    (true, false)
                }
                Err(err) => {
                    settings_ui.set_status_is_error(true);
                    settings_ui.set_status_text(err.into());
                    (false, false)
                }
            }
        }
        AiUiEvent::SettingsSaved(result) => {
            settings_ui.set_saving(false);
            if let Ok(mut t) = tracker.lock() {
                t.save_task_id = None;
            }
            match result {
                Ok(snapshot) => {
                    settings_ui.set_loaded(true);
                    settings_ui.set_draft_secret_input("".into());
                    settings_ui.set_status_is_error(false);
                    settings_ui.set_status_text(
                        if zh {
                            "AI 配置已保存"
                        } else {
                            "AI settings saved"
                        }
                        .into(),
                    );
                    settings_sync::apply_settings_snapshot(window, &snapshot, zh, true);
                    (true, true)
                }
                Err(err) => {
                    settings_ui.set_status_is_error(true);
                    settings_ui.set_status_text(err.into());
                    (false, false)
                }
            }
        }
        AiUiEvent::ModelsRefreshed {
            task_id,
            profile_id,
            result,
        } => handle_models_refreshed(window, tracker, task_id, &profile_id, result, zh),
        AiUiEvent::ConnectionTested {
            task_id,
            kind,
            result,
            ..
        } => {
            let idx = test_kind_index(kind);
            let matched = tracker.lock().ok().is_some_and(|mut t| {
                if t.test_task_ids[idx] == Some(task_id) {
                    t.test_task_ids[idx] = None;
                    true
                } else {
                    false
                }
            });
            if !matched {
                return (false, false);
            }
            settings_sync::set_test_result(window, kind, &result);
            if let Ok(s) = state.lock()
                && let Some(snapshot) = s.ai_settings_snapshot()
            {
                settings_sync::apply_settings_snapshot(window, snapshot, zh, true);
            }
            (true, false)
        }
        AiUiEvent::SessionUpdated {
            preview_changed, ..
        } => (true, preview_changed),
        AiUiEvent::Notice { message, is_error } => {
            notice(window, message, is_error);
            (false, false)
        }
    }
}

fn handle_models_refreshed(
    window: &DarkroomWindow,
    tracker: &SharedAiTracker,
    task_id: u64,
    profile_id: &str,
    result: Result<Vec<String>, String>,
    zh: bool,
) -> (bool, bool) {
    let matched = tracker.lock().ok().is_some_and(|mut t| {
        if t.models_task_id == Some(task_id) {
            t.models_task_id = None;
            true
        } else {
            false
        }
    });
    if !matched {
        return (false, false);
    }
    let settings_ui = window.global::<AiSettings>();
    settings_ui.set_refreshing_models(false);
    match result {
        Ok(models) => {
            if settings_ui.get_editing_profile_id().as_str() == profile_id {
                settings_sync::set_discovered_models(window, &models);
            }
            settings_ui.set_status_is_error(false);
            settings_ui.set_status_text(
                if zh {
                    format!("已获取 {} 个模型（保留当前手填）", models.len())
                } else {
                    format!("Loaded {} models (current selection kept)", models.len())
                }
                .into(),
            );
        }
        Err(err) => {
            settings_ui.set_status_is_error(true);
            settings_ui.set_status_text(err.into());
        }
    }
    (false, false)
}

pub(super) const fn test_kind_index(kind: AiTestKind) -> usize {
    match kind {
        AiTestKind::EndpointAndAuth => 0,
        AiTestKind::StructuredPatch => 1,
        AiTestKind::VisionColorPatch => 2,
    }
}
