mod recording;

use super::{SharedSession, SharedState, notice};
use crate::slint_ui::{DarkroomWindow, L10n, ShortcutRow, Shortcuts};
use nokt_state::{
    AppState, ShortcutBindings, ShortcutStore, default_shortcuts_path, shortcut_action_label,
    shortcut_category_label,
};
use nokt_types::{ShortcutAction, UiLocale};
use slint::{ComponentHandle, ModelRc, SharedString};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const MAC_STYLE: bool = cfg!(target_os = "macos");

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<Shortcuts>();
    let bindings = state.shortcuts();
    let zh = state.locale() == UiLocale::ZhCn;
    let fmt = |action: ShortcutAction| -> SharedString {
        bindings.display_label(action, MAC_STYLE).into()
    };

    ui.set_open_file(fmt(ShortcutAction::OpenFile));
    ui.set_open_folder(fmt(ShortcutAction::OpenFolder));
    ui.set_save_sidecar(fmt(ShortcutAction::SaveSidecar));
    ui.set_export(fmt(ShortcutAction::Export));
    ui.set_open_settings(fmt(ShortcutAction::OpenSettings));
    ui.set_undo(fmt(ShortcutAction::Undo));
    ui.set_redo(fmt(ShortcutAction::Redo));
    ui.set_reset_all(fmt(ShortcutAction::ResetAll));
    ui.set_copy_grade(fmt(ShortcutAction::CopyGrade));
    ui.set_paste_grade(fmt(ShortcutAction::PasteGrade));
    ui.set_toggle_library(fmt(ShortcutAction::ToggleLibrary));
    ui.set_prev_photo(fmt(ShortcutAction::PrevPhoto));
    ui.set_next_photo(fmt(ShortcutAction::NextPhoto));
    ui.set_toggle_before(fmt(ShortcutAction::ToggleBefore));
    ui.set_toggle_split(fmt(ShortcutAction::ToggleSplit));
    ui.set_toggle_actual_zoom(fmt(ShortcutAction::ToggleActualZoom));
    ui.set_toggle_focus_view(fmt(ShortcutAction::ToggleFocusView));
    ui.set_toggle_filmstrip(fmt(ShortcutAction::ToggleFilmstrip));
    ui.set_toggle_inspector(fmt(ShortcutAction::ToggleInspector));
    ui.set_toggle_clipping(fmt(ShortcutAction::ToggleClipping));
    ui.set_toggle_crop(fmt(ShortcutAction::ToggleCrop));
    ui.set_toggle_wb_dropper(fmt(ShortcutAction::ToggleWbDropper));
    ui.set_open_masks(fmt(ShortcutAction::OpenMasks));
    ui.set_toggle_mask_overlay(fmt(ShortcutAction::ToggleMaskOverlay));
    ui.set_brush_size_decrease(fmt(ShortcutAction::BrushSizeDecrease));
    ui.set_brush_size_increase(fmt(ShortcutAction::BrushSizeIncrease));
    ui.set_rate_clear(fmt(ShortcutAction::RateClear));
    ui.set_rate_1(fmt(ShortcutAction::Rate1));
    ui.set_rate_2(fmt(ShortcutAction::Rate2));
    ui.set_rate_3(fmt(ShortcutAction::Rate3));
    ui.set_rate_4(fmt(ShortcutAction::Rate4));
    ui.set_rate_5(fmt(ShortcutAction::Rate5));
    ui.set_toggle_favorite(fmt(ShortcutAction::ToggleFavorite));
    ui.set_toggle_rejected(fmt(ShortcutAction::ToggleRejected));

    let mut rows = Vec::with_capacity(ShortcutAction::COUNT);
    let mut prev_category = None;
    for action in ShortcutAction::ALL {
        let cat = action.category();
        let show_category = prev_category != Some(cat);
        prev_category = Some(cat);
        rows.push(ShortcutRow {
            id: action.id().into(),
            category: shortcut_category_label(cat, zh).into(),
            show_category,
            label: shortcut_action_label(action, zh).into(),
            binding: fmt(action),
            customized: bindings.is_customized(action),
        });
    }
    ui.set_rows(ModelRc::from(rows.as_slice()));
    ui.set_has_custom(bindings.has_any_custom());
    ui.set_config_path(default_shortcuts_path().display().to_string().into());
}

pub(super) fn persist_async(
    window_weak: slint::Weak<DarkroomWindow>,
    save_seq: &Arc<AtomicU64>,
    bindings: ShortcutBindings,
) {
    let ticket = save_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let seq = Arc::clone(save_seq);
    std::thread::spawn(move || {
        let result = ShortcutStore::default_store().save(&bindings);
        let _ = window_weak.upgrade_in_event_loop(move |app| {
            if seq.load(Ordering::SeqCst) != ticket {
                return;
            }
            if let Err(err) = result {
                let ui = app.global::<Shortcuts>();
                ui.set_status_is_error(true);
                ui.set_status_text(err.to_string().into());
            }
        });
    });
}

pub(super) fn set_status(app: &DarkroomWindow, text: impl Into<SharedString>, is_error: bool) {
    let ui = app.global::<Shortcuts>();
    ui.set_status_is_error(is_error);
    ui.set_status_text(text.into());
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    let save_seq = Arc::new(AtomicU64::new(0));
    if let Ok(guard) = state.lock() {
        sync(window, &guard);
    }
    spawn_startup_load(window, state, &save_seq);
    recording::bind_recording_callbacks(window, state, &save_seq);
    recording::bind_mutation_callbacks(window, state, &save_seq);
    bind_window_actions(window, state, session_slot);
}

fn spawn_startup_load(window: &DarkroomWindow, state: &SharedState, save_seq: &Arc<AtomicU64>) {
    let weak = window.as_weak();
    let st = Arc::clone(state);
    let seq = Arc::clone(save_seq);
    std::thread::spawn(move || {
        let loaded = ShortcutStore::default_store().load();
        let _ = weak.upgrade_in_event_loop(move |app| {
            // Skip if the user already modified bindings before startup load finished.
            if seq.load(Ordering::SeqCst) != 0 {
                return;
            }
            match loaded {
                Ok(bindings) => {
                    if let Ok(mut s) = st.lock() {
                        s.set_shortcuts(bindings);
                        sync(&app, &s);
                    }
                }
                Err(err) => {
                    tracing::warn!("Failed to load shortcuts.json: {err}");
                    set_status(&app, err.to_string(), true);
                }
            }
        });
    });
}

fn bind_window_actions(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    // Bind new darkroom shortcut commands: Copy Grade, Paste Grade, Brush Radius Nudge.
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        window.on_copy_grade_requested(move || {
            let Some(app) = weak.upgrade() else { return };
            if let Ok(mut s) = st.lock()
                && s.copy_grade()
            {
                super::sync_dialog::sync_flags(&app, &s);
                let has_unapplied_ai = s.render_snapshot().has_active_ai_proposal;
                let zh = app.global::<L10n>().get_zh();
                let msg = match (zh, has_unapplied_ai) {
                    (true, true) => "已复制已提交的全局调色（未应用的 AI 预览未参与）",
                    (false, true) => "Copied committed grade (unapplied AI preview excluded)",
                    (true, false) => "已复制当前照片的全局调色参数",
                    (false, false) => "Copied global grade",
                };
                notice(&app, msg, false);
            }
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let sessions = Arc::clone(session_slot);
        window.on_paste_grade_requested(move || {
            let Some(app) = weak.upgrade() else { return };
            let copied_groups = {
                let Ok(s) = st.lock() else { return };
                if !s.has_copied_grade() {
                    let zh = app.global::<L10n>().get_zh();
                    notice(
                        &app,
                        if zh {
                            "尚未复制调色参数"
                        } else {
                            "No copied grade to paste"
                        },
                        true,
                    );
                    return;
                }
                s.copied_groups()
            };
            super::sync_dialog::run_paste_with_groups(&app, &st, &sessions, copied_groups);
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        window.on_brush_radius_nudge(move |increase| {
            let Some(app) = weak.upgrade() else { return };
            if let Ok(mut s) = st.lock()
                && s.nudge_active_brush_radius(increase)
            {
                super::sync::sync_active_mask_geometry_ui(&app, &s);
            }
        });
    }
}
