mod library;

use super::rendering::{present_from_state, sync_and_render};
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, PresetRow, PresetsConfig};
use nokt_state::{AppState, PresetStore, builtin_grading_presets};
use nokt_types::{GradingPreset, UiLocale};
use slint::{ComponentHandle, Model, ModelRc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

fn preset_rows_equal(model: &ModelRc<PresetRow>, next: &[PresetRow]) -> bool {
    model.row_count() == next.len()
        && next.iter().enumerate().all(|(i, expected)| {
            model.row_data(i).is_some_and(|cur| {
                cur.id == expected.id
                    && cur.name == expected.name
                    && cur.builtin == expected.builtin
                    && cur.active == expected.active
            })
        })
}

#[derive(Clone)]
pub(super) struct PresetIo {
    pub(super) lock: Arc<Mutex<()>>,
    pub(super) rev: Arc<AtomicU64>,
}

impl PresetIo {
    fn new() -> Self {
        Self {
            lock: Arc::new(Mutex::new(())),
            rev: Arc::new(AtomicU64::new(0)),
        }
    }
}

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<PresetsConfig>();
    let zh = state.locale() == UiLocale::ZhCn;
    let active_id = state.active_preset_id();

    let builtins: Vec<PresetRow> = builtin_grading_presets(zh)
        .into_iter()
        .map(|preset| {
            let active = active_id == Some(preset.id.as_str());
            PresetRow {
                id: preset.id.into(),
                name: preset.name.into(),
                builtin: true,
                active,
            }
        })
        .collect();
    let users: Vec<PresetRow> = state
        .user_presets()
        .iter()
        .map(|preset| {
            let active = active_id == Some(preset.id.as_str());
            PresetRow {
                id: preset.id.clone().into(),
                name: preset.name.clone().into(),
                builtin: false,
                active,
            }
        })
        .collect();

    if !preset_rows_equal(&ui.get_builtin_presets(), &builtins) {
        ui.set_builtin_presets(ModelRc::from(builtins.as_slice()));
    }
    if !preset_rows_equal(&ui.get_user_presets(), &users) {
        ui.set_user_presets(ModelRc::from(users.as_slice()));
    }
    sync_active_strength(window, state);
}

pub(super) fn sync_active_strength(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<PresetsConfig>();
    if let Some(name) = state.active_preset_name() {
        let pct = state.active_preset_strength_percent();
        ui.set_has_active_preset(true);
        ui.set_active_preset_name(name.into());
        ui.set_strength(pct);
        ui.set_strength_text(format!("{pct:.0}%").into());
    } else {
        ui.set_has_active_preset(false);
        ui.set_active_preset_name("".into());
        ui.set_strength(100.0);
        ui.set_strength_text("100%".into());
    }
}

pub(super) fn set_status(
    app: &DarkroomWindow,
    text: impl Into<slint::SharedString>,
    is_error: bool,
) {
    let ui = app.global::<PresetsConfig>();
    ui.set_status_is_error(is_error);
    ui.set_status_text(text.into());
}

pub(super) fn apply_preset_with_optional_lut(
    app: &DarkroomWindow,
    state: &SharedState,
    session: &SharedSession,
    preset: GradingPreset,
) {
    let photo_id = state
        .lock()
        .ok()
        .and_then(|s| s.active_entry().map(|e| e.id));
    let Some(lut_path) = preset.grade.lut_path.clone() else {
        if let Ok(mut s) = state.lock() {
            let _ = s.apply_grading_preset(&preset);
            set_status(app, "", false);
            sync_and_render(app, &s, session);
        }
        return;
    };

    // Load external `.cube` LUT off the UI thread before applying the preset.
    let weak = app.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session);
    std::thread::spawn(move || {
        let lut_loaded = nokt_state::load_cube_lut(std::path::Path::new(&lut_path))
            .ok()
            .map(|lut| (lut_path, Arc::new(lut)));
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Ok(mut s) = st.lock()
                && s.active_entry().map(|e| e.id) == photo_id
            {
                if let Some((path, lut)) = lut_loaded {
                    s.cache_lut(path, lut);
                }
                let _ = s.apply_grading_preset(&preset);
                set_status(&app, "", false);
                sync_and_render(&app, &s, &gpu);
            }
        });
    });
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session: &SharedSession) {
    let io = PresetIo::new();
    if let Ok(s) = state.lock() {
        sync(window, &s);
    }

    // Load user preset directory off the UI thread at startup.
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let io = io.clone();
        std::thread::spawn(move || {
            let (ticket, loaded) = {
                let _guard = io.lock.lock();
                let ticket = io.rev.fetch_add(1, Ordering::SeqCst) + 1;
                (ticket, PresetStore::default_store().load_all())
            };
            let _ = weak.upgrade_in_event_loop(move |app| {
                if io.rev.load(Ordering::SeqCst) != ticket {
                    return;
                }
                match loaded {
                    Ok(presets) => {
                        if let Ok(mut s) = st.lock() {
                            s.set_user_presets(presets);
                            sync(&app, &s);
                        }
                    }
                    Err(err) => {
                        tracing::warn!("Failed to load user presets: {err}");
                    }
                }
            });
        });
    }

    bind_apply_and_strength(window, state, session);
    library::bind_library_mutations(window, state, &io);
    library::bind_file_import_export(window, state, session, &io);
}

fn bind_apply_and_strength(window: &DarkroomWindow, state: &SharedState, session: &SharedSession) {
    let ui = window.global::<PresetsConfig>();

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        ui.on_apply_preset(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let preset = st
                .lock()
                .ok()
                .and_then(|s| s.find_grading_preset(id.as_str()));
            if let Some(preset) = preset {
                apply_preset_with_optional_lut(&app, &st, &gpu, preset);
            }
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        ui.on_strength_changed(move |pct| {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            s.set_interactive_gesture_active(true);
            if s.preview_preset_strength(pct) {
                sync_active_strength(&app, &s);
                present_from_state(&app, &gpu, &s);
            }
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        ui.on_strength_committed(move || {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            s.set_interactive_gesture_active(false);
            let _ = s.commit_preset_strength();
            sync_and_render(&app, &s, &gpu);
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        ui.on_strength_reset(move || {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            s.set_interactive_gesture_active(false);
            if s.reset_preset_strength() {
                sync_and_render(&app, &s, &gpu);
            } else {
                sync_active_strength(&app, &s);
            }
        });
    }

    {
        let weak = window.as_weak();
        ui.on_blur_inputs(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<PresetsConfig>().set_text_input_focused(false);
                app.invoke_restore_window_focus();
            }
        });
    }
}
