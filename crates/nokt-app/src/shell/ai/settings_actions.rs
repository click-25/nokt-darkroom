use std::sync::Arc;

use nokt_state::ai::{AiEndpointMode, AiTestKind, SecretInputChange, ai_provider_presets};
use slint::ComponentHandle;

use crate::slint_ui::{AiSession, AiSettings, DarkroomWindow, L10n};

use super::settings_sync::{
    apply_settings_snapshot, auth_to_index, build_draft_from_ui, build_global_from_ui,
    clear_draft_for_new_profile, load_profile_into_draft, populate_presets, protocol_to_index,
    reset_running_tests, set_test_running,
};
use super::{SharedAiTracker, SharedState, test_kind_index};

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, tracker: &SharedAiTracker) {
    bind_lifecycle_and_selection(window, state, tracker);
    bind_profile_mutations(window, state, tracker);
    bind_models_tests_and_global(window, state, tracker);
}

fn bind_lifecycle_and_selection(
    window: &DarkroomWindow,
    state: &SharedState,
    tracker: &SharedAiTracker,
) {
    let ui = window.global::<AiSettings>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_opened(move || {
        let Some(app) = weak.upgrade() else { return };
        let zh = app.global::<L10n>().get_zh();
        populate_presets(&app);
        if let Ok(mut s) = st.lock() {
            if let Some(snapshot) = s.ai_settings_snapshot().cloned() {
                let sui = app.global::<AiSettings>();
                sui.set_loaded(true);
                sui.set_loading(false);
                apply_settings_snapshot(&app, &snapshot, zh, true);
            } else {
                app.global::<AiSettings>().set_loading(true);
                s.load_ai_settings_async();
            }
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_closed(move || {
        if let Ok(mut t) = tr.lock() {
            t.models_task_id = None;
            t.test_task_ids = [None, None, None];
            t.save_task_id = None;
        }
        if let Ok(mut s) = st.lock() {
            s.cancel_ai_settings_tasks();
        }
        if let Some(app) = weak.upgrade() {
            let sui = app.global::<AiSettings>();
            sui.set_refreshing_models(false);
            sui.set_saving(false);
            sui.set_draft_secret_input("".into());
            reset_running_tests(&app);
            app.global::<AiSession>().set_text_input_focused(false);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_select_editing_profile(move |id| {
        let Some(app) = weak.upgrade() else { return };
        let zh = app.global::<L10n>().get_zh();
        if let Ok(s) = st.lock()
            && let Some(profile) = s
                .ai_settings_snapshot()
                .and_then(|snap| snap.profile(id.as_str()))
                .cloned()
        {
            app.global::<AiSettings>().set_preset_note("".into());
            load_profile_into_draft(&app, &profile, zh);
        }
    });

    let weak = window.as_weak();
    ui.on_new_profile(move || {
        if let Some(app) = weak.upgrade() {
            let zh = app.global::<L10n>().get_zh();
            clear_draft_for_new_profile(&app, zh);
        }
    });

    let weak = window.as_weak();
    ui.on_apply_preset(move |preset_id| {
        let Some(app) = weak.upgrade() else { return };
        let Some(preset) = ai_provider_presets()
            .iter()
            .find(|p| p.id == preset_id.as_str())
        else {
            return;
        };
        let zh = app.global::<L10n>().get_zh();
        let sui = app.global::<AiSettings>();
        if sui.get_draft_name().trim().is_empty() {
            sui.set_draft_name(preset.name.into());
        }
        sui.set_draft_protocol(protocol_to_index(preset.protocol));
        sui.set_draft_endpoint_mode(match preset.endpoint_mode {
            AiEndpointMode::BaseUrl => 0,
            AiEndpointMode::FullRequestUrl => 1,
        });
        sui.set_draft_base_url(preset.base_url.into());
        sui.set_draft_auth(auth_to_index(preset.auth));
        sui.set_draft_models_list_url(preset.models_list_url.unwrap_or_default().into());
        sui.set_preset_note(
            if zh {
                preset.region_note_zh
            } else {
                preset.region_note_en
            }
            .into(),
        );
    });
}

fn bind_profile_mutations(window: &DarkroomWindow, state: &SharedState, tracker: &SharedAiTracker) {
    let ui = window.global::<AiSettings>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_duplicate_profile(move || {
        let Some(app) = weak.upgrade() else { return };
        let id = app
            .global::<AiSettings>()
            .get_editing_profile_id()
            .to_string();
        if !id.is_empty()
            && let Ok(mut s) = st.lock()
        {
            let tid = s.duplicate_ai_profile_without_secret_async(&id);
            if let Ok(mut t) = tr.lock() {
                t.save_task_id = Some(tid);
            }
            app.global::<AiSettings>().set_saving(true);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_delete_profile(move || {
        let Some(app) = weak.upgrade() else { return };
        let id = app
            .global::<AiSettings>()
            .get_editing_profile_id()
            .to_string();
        if !id.is_empty()
            && let Ok(mut s) = st.lock()
        {
            let tid = s.delete_ai_profile_async(&id);
            if let Ok(mut t) = tr.lock() {
                t.save_task_id = Some(tid);
            }
            app.global::<AiSettings>().set_saving(true);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_save_profile(move || {
        let Some(app) = weak.upgrade() else { return };
        save_with_secret_override(&app, &st, &tr, None);
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_clear_secret(move || {
        let Some(app) = weak.upgrade() else { return };
        save_with_secret_override(&app, &st, &tr, Some(SecretInputChange::Clear));
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_unremember_secret(move || {
        let Some(app) = weak.upgrade() else { return };
        app.global::<AiSettings>().set_draft_remember_secret(false);
        save_with_secret_override(&app, &st, &tr, Some(SecretInputChange::Unremember));
    });
}

fn save_with_secret_override(
    app: &DarkroomWindow,
    state: &SharedState,
    tracker: &SharedAiTracker,
    override_secret: Option<SecretInputChange>,
) {
    if let Ok(mut s) = state.lock() {
        let id = app
            .global::<AiSettings>()
            .get_editing_profile_id()
            .to_string();
        let existing = s
            .ai_settings_snapshot()
            .and_then(|snap| snap.profile(&id))
            .cloned();
        let (mut draft, default_secret) = build_draft_from_ui(app, existing.as_ref());
        let secret = match override_secret {
            Some(SecretInputChange::Unremember) => {
                draft.remember_secret = false;
                SecretInputChange::Unremember
            }
            Some(other) => other,
            None => default_secret,
        };
        let tid = s.save_ai_profile_async(draft, secret);
        if let Ok(mut t) = tracker.lock() {
            t.save_task_id = Some(tid);
        }
        app.global::<AiSettings>().set_saving(true);
    }
}

fn bind_models_tests_and_global(
    window: &DarkroomWindow,
    state: &SharedState,
    tracker: &SharedAiTracker,
) {
    let ui = window.global::<AiSettings>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_refresh_models(move || {
        let Some(app) = weak.upgrade() else { return };
        let id = app
            .global::<AiSettings>()
            .get_editing_profile_id()
            .to_string();
        if !id.is_empty()
            && let Ok(mut s) = st.lock()
        {
            let tid = s.refresh_ai_models_async(&id);
            if let Ok(mut t) = tr.lock() {
                t.models_task_id = Some(tid);
            }
            app.global::<AiSettings>().set_refreshing_models(true);
        }
    });

    let weak = window.as_weak();
    ui.on_pick_discovered_model(move |model_id| {
        if let Some(app) = weak.upgrade() {
            app.global::<AiSettings>().set_draft_model_id(model_id);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_run_test(move |kind_idx| {
        let Some(app) = weak.upgrade() else { return };
        let sui = app.global::<AiSettings>();
        let id = sui.get_editing_profile_id().to_string();
        if id.is_empty() {
            return;
        }
        let kind = match kind_idx {
            1 => AiTestKind::StructuredPatch,
            2 => AiTestKind::VisionColorPatch,
            _ => AiTestKind::EndpointAndAuth,
        };
        let model_raw = sui.get_draft_model_id().trim().to_owned();
        let model_opt = if model_raw.is_empty() {
            None
        } else {
            Some(model_raw.as_str())
        };
        if let Ok(mut s) = st.lock() {
            let tid = s.run_ai_test_async(&id, model_opt, kind);
            if let Ok(mut t) = tr.lock() {
                t.test_task_ids[test_kind_index(kind)] = Some(tid);
            }
            set_test_running(&app, kind);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let tr = Arc::clone(tracker);
    ui.on_save_global(move || {
        let Some(app) = weak.upgrade() else { return };
        let global = build_global_from_ui(&app);
        if let Ok(mut s) = st.lock() {
            let tid = s.save_ai_global_settings_async(global);
            if let Ok(mut t) = tr.lock() {
                t.save_task_id = Some(tid);
            }
            app.global::<AiSettings>().set_saving(true);
        }
    });
}
