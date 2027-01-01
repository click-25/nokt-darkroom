//! User preset library CRUD mutations and external `.preset.json` import/export.

use super::super::{SharedSession, SharedState, notice};
use super::{PresetIo, apply_preset_with_optional_lut, set_status, sync};
use crate::slint_ui::{DarkroomWindow, L10n, PresetsConfig};
use nokt_state::{AppState, Preset, PresetStore};
use nokt_types::{GradingPreset, sanitize_preset_name};
use slint::ComponentHandle;
use std::sync::Arc;
use std::sync::atomic::Ordering;

fn run_store_mutation<T, F, A>(
    app: &DarkroomWindow,
    state: &SharedState,
    io: &PresetIo,
    op: F,
    on_ok: A,
) where
    T: Send + 'static,
    F: FnOnce(&PresetStore) -> Result<T, nokt_state::StateError> + Send + 'static,
    A: FnOnce(&DarkroomWindow, &SharedState, T, Option<Vec<GradingPreset>>, bool) + Send + 'static,
{
    let weak = app.as_weak();
    let st = Arc::clone(state);
    let io = io.clone();
    std::thread::spawn(move || {
        let (ticket, result) = {
            let _guard = io.lock.lock();
            let store = PresetStore::default_store();
            let outcome = op(&store);
            let all = outcome.as_ref().ok().and_then(|_| store.load_all().ok());
            let ticket = io.rev.fetch_add(1, Ordering::SeqCst) + 1;
            (ticket, outcome.map(|val| (val, all)))
        };
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Ok((val, all)) => {
                let is_latest = io.rev.load(Ordering::SeqCst) == ticket;
                on_ok(&app, &st, val, all, is_latest);
            }
            Err(err) => set_status(&app, err.to_string(), true),
        });
    });
}

fn require_non_empty_preset_name(app: &DarkroomWindow, raw: &str) -> Option<String> {
    let cleaned = sanitize_preset_name(raw);
    if cleaned.is_empty() {
        let zh = app.global::<L10n>().get_zh();
        set_status(
            app,
            if zh {
                "请输入有效的预设名称"
            } else {
                "Enter a valid preset name"
            },
            true,
        );
        return None;
    }
    Some(cleaned)
}

fn apply_latest_preset_list(
    app: &DarkroomWindow,
    state: &SharedState,
    all: Option<Vec<GradingPreset>>,
    fallback: impl FnOnce(&mut AppState),
    is_latest: bool,
) {
    if is_latest && let Ok(mut s) = state.lock() {
        if let Some(list) = all {
            s.set_user_presets(list);
        }
        fallback(&mut s);
        sync(app, &s);
    }
}

pub(super) fn bind_library_mutations(window: &DarkroomWindow, state: &SharedState, io: &PresetIo) {
    let ui = window.global::<PresetsConfig>();

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let io = io.clone();
        ui.on_save_user_preset(move |name| {
            let Some(app) = weak.upgrade() else { return };
            let Some(cleaned) = require_non_empty_preset_name(&app, name.as_str()) else {
                return;
            };
            let Ok(s) = st.lock() else { return };
            let grade = s.live_params().clone();
            drop(s);
            run_store_mutation(
                &app,
                &st,
                &io,
                move |store| store.save_user_preset(&cleaned, &grade),
                |app, st, saved, all, is_latest| {
                    let zh = app.global::<L10n>().get_zh();
                    let label = saved.name.clone();
                    apply_latest_preset_list(
                        app,
                        st,
                        all,
                        |s| s.upsert_user_preset(saved),
                        is_latest,
                    );
                    set_status(
                        app,
                        if zh {
                            format!("已保存预设「{label}」")
                        } else {
                            format!("Saved preset “{label}”")
                        },
                        false,
                    );
                },
            );
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let io = io.clone();
        ui.on_rename_user_preset(move |id, new_name| {
            let Some(app) = weak.upgrade() else { return };
            let Some(cleaned) = require_non_empty_preset_name(&app, new_name.as_str()) else {
                return;
            };
            let id_owned = id.to_string();
            run_store_mutation(
                &app,
                &st,
                &io,
                move |store| store.rename_user_preset(&id_owned, &cleaned),
                |app, st, renamed, all, is_latest| {
                    let zh = app.global::<L10n>().get_zh();
                    let label = renamed.name.clone();
                    apply_latest_preset_list(
                        app,
                        st,
                        all,
                        |s| s.upsert_user_preset(renamed),
                        is_latest,
                    );
                    set_status(
                        app,
                        if zh {
                            format!("已重命名为「{label}」")
                        } else {
                            format!("Renamed to “{label}”")
                        },
                        false,
                    );
                },
            );
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let io = io.clone();
        ui.on_delete_user_preset(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let id_owned = id.to_string();
            let id_for_cb = id_owned.clone();
            run_store_mutation(
                &app,
                &st,
                &io,
                move |store| store.delete_user_preset(&id_owned),
                move |app, st, _, all, is_latest| {
                    let zh = app.global::<L10n>().get_zh();
                    apply_latest_preset_list(
                        app,
                        st,
                        all,
                        |s| {
                            let _ = s.remove_user_preset(&id_for_cb);
                        },
                        is_latest,
                    );
                    set_status(
                        app,
                        if zh {
                            "已删除用户预设"
                        } else {
                            "Deleted user preset"
                        },
                        false,
                    );
                },
            );
        });
    }
}

pub(super) fn bind_file_import_export(
    window: &DarkroomWindow,
    state: &SharedState,
    session: &SharedSession,
    io: &PresetIo,
) {
    let ui = window.global::<PresetsConfig>();

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        let io = io.clone();
        ui.on_import_preset_file(move || {
            let (weak, st, gpu, io) = (weak.clone(), Arc::clone(&st), Arc::clone(&gpu), io.clone());
            let _ = slint::spawn_local(async move {
                let dlg = rfd::AsyncFileDialog::new().add_filter("Nokt preset", &["json"]);
                let Some(file) = dlg.pick_file().await else {
                    return;
                };
                let Some(app) = weak.upgrade() else { return };
                let path = file.path().to_owned();
                let gpu_cb = Arc::clone(&gpu);
                run_store_mutation(
                    &app,
                    &st,
                    &io,
                    move |store| store.import_external_file(&path),
                    move |app, st, imported, all, is_latest| {
                        let zh = app.global::<L10n>().get_zh();
                        let label = imported.name.clone();
                        if is_latest && let Ok(mut s) = st.lock() {
                            if let Some(list) = all {
                                s.set_user_presets(list);
                            } else {
                                s.upsert_user_preset(imported.clone());
                            }
                            sync(app, &s);
                        }
                        apply_preset_with_optional_lut(app, st, &gpu_cb, imported);
                        set_status(
                            app,
                            if zh {
                                format!("已导入并应用「{label}」")
                            } else {
                                format!("Imported and applied “{label}”")
                            },
                            false,
                        );
                    },
                );
            });
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_export_preset_file(move || {
            let Ok(s) = st.lock() else { return };
            let preset = Preset::new(s.live_params());
            drop(s);
            let weak = weak.clone();
            let _ = slint::spawn_local(async move {
                let dlg = rfd::AsyncFileDialog::new()
                    .add_filter("Nokt preset", &["json"])
                    .set_file_name("Nokt.preset.json");
                let Some(file) = dlg.save_file().await else {
                    return;
                };
                let dest = file.path().to_owned();
                std::thread::spawn(move || {
                    let result = preset.save_replacing(dest);
                    let _ = weak.upgrade_in_event_loop(move |app| match result {
                        Ok(()) => notice(
                            &app,
                            if app.global::<L10n>().get_zh() {
                                "预设文件已导出"
                            } else {
                                "Preset file exported"
                            },
                            false,
                        ),
                        Err(err) => notice(&app, err.to_string(), true),
                    });
                });
            });
        });
    }
}
