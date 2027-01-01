use super::export::refresh_targets;
use super::rendering::sync_and_render;
use super::{ActiveTask, SharedSession, SharedState, notice};
use crate::slint_ui::{DarkroomWindow, L10n, SyncConfig};
use nokt_state::AppState;
use nokt_types::SyncGroups;
use slint::ComponentHandle;
use std::sync::Arc;

fn write_groups_to_ui(window: &DarkroomWindow, groups: SyncGroups) {
    let ui = window.global::<SyncConfig>();
    ui.set_grp_wb(groups.white_balance);
    ui.set_grp_tone(groups.tone);
    ui.set_grp_curves(groups.curves);
    ui.set_grp_color(groups.color);
    ui.set_grp_detail(groups.detail);
    ui.set_grp_optics(groups.optics);
    ui.set_grp_crop(groups.crop);
    ui.set_grp_masks(groups.masks);
}

fn write_modified_to_ui(window: &DarkroomWindow, modified: SyncGroups) {
    let ui = window.global::<SyncConfig>();
    ui.set_mod_wb(modified.white_balance);
    ui.set_mod_tone(modified.tone);
    ui.set_mod_curves(modified.curves);
    ui.set_mod_color(modified.color);
    ui.set_mod_detail(modified.detail);
    ui.set_mod_optics(modified.optics);
    ui.set_mod_crop(modified.crop);
    ui.set_mod_masks(modified.masks);
}

fn read_groups_from_ui(window: &DarkroomWindow) -> SyncGroups {
    let ui = window.global::<SyncConfig>();
    SyncGroups {
        white_balance: ui.get_grp_wb(),
        tone: ui.get_grp_tone(),
        curves: ui.get_grp_curves(),
        color: ui.get_grp_color(),
        detail: ui.get_grp_detail(),
        optics: ui.get_grp_optics(),
        crop: ui.get_grp_crop(),
        masks: ui.get_grp_masks(),
    }
}

pub(super) fn sync_flags(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<SyncConfig>();
    ui.set_has_copied(state.has_copied_grade());
    ui.set_target_count(state.target_count() as i32);
    ui.set_ai_proposal_active(state.render_snapshot().has_active_ai_proposal);
}

pub(super) fn open_batch_dialog(window: &DarkroomWindow, state: &AppState) {
    if state.target_count() == 0 {
        return;
    }
    let ui = window.global::<SyncConfig>();
    ui.set_mode(0);
    sync_flags(window, state);
    write_modified_to_ui(window, state.active_modified_sync_groups());
    write_groups_to_ui(window, state.sync_groups());
    ui.set_open(true);
}

fn open_copy_dialog(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<SyncConfig>();
    ui.set_mode(1);
    sync_flags(window, state);
    write_modified_to_ui(window, state.active_modified_sync_groups());
    write_groups_to_ui(window, state.sync_groups());
    ui.set_open(true);
}

fn open_paste_dialog(window: &DarkroomWindow, state: &AppState) {
    if !state.has_copied_grade() {
        let zh = window.global::<L10n>().get_zh();
        notice(
            window,
            if zh {
                "尚未复制任何参数"
            } else {
                "No copied adjustments to paste"
            },
            true,
        );
        return;
    }
    let ui = window.global::<SyncConfig>();
    ui.set_mode(2);
    sync_flags(window, state);
    write_modified_to_ui(window, state.copied_modified_sync_groups());
    write_groups_to_ui(window, state.copied_groups());
    ui.set_open(true);
}

fn run_batch_sync(
    app: &DarkroomWindow,
    state: &SharedState,
    task: &ActiveTask,
    groups: SyncGroups,
) {
    let Ok(mut s) = state.lock() else { return };
    if !groups.any() || s.target_count() == 0 {
        return;
    }
    s.set_sync_groups(groups);
    let had_unapplied_ai = s.render_snapshot().has_active_ai_proposal;
    let batch = s.batch_with_groups(groups);
    drop(s);

    let token = nokt_state::CancellationToken::new();
    task.replace(token.clone());
    app.set_busy(true);
    let weak = app.as_weak();
    let st = Arc::clone(state);
    let group_count = groups.selected_count();
    std::thread::spawn(move || {
        let result = batch.prepare(&token);
        let _ = weak.upgrade_in_event_loop(move |app| {
            app.set_busy(false);
            if token.is_cancelled() {
                return;
            }
            match result {
                Ok(prepared) => {
                    if let Ok(mut s) = st.lock() {
                        let n = s.apply_batch(prepared);
                        refresh_targets(&app, &s);
                        sync_flags(&app, &s);
                        let zh = app.global::<L10n>().get_zh();
                        let msg = match (zh, had_unapplied_ai) {
                            (true, true) => {
                                format!(
                                    "已同步 {n} 张（{group_count} 组，未应用的 AI 预览未参与）"
                                )
                            }
                            (false, true) => {
                                format!(
                                    "Synced {n} photos ({group_count} groups; unapplied AI preview excluded)"
                                )
                            }
                            (true, false) => format!("已同步 {n} 张照片（{group_count} 组参数）"),
                            (false, false) => {
                                format!("Synced {n} photos ({group_count} groups)")
                            }
                        };
                        notice(&app, msg, false);
                    }
                }
                Err(err) => notice(&app, err.to_string(), true),
            }
        });
    });
}

fn apply_paste_and_notify(
    app: &DarkroomWindow,
    state: &mut AppState,
    session: &SharedSession,
    groups: SyncGroups,
) {
    let zh = app.global::<L10n>().get_zh();
    let group_count = groups.selected_count();
    if state.paste_grade_with_groups(groups) {
        sync_and_render(app, state, session);
        notice(
            app,
            if zh {
                format!("已粘贴 {group_count} 组参数")
            } else {
                format!("Pasted {group_count} adjustment groups")
            },
            false,
        );
    } else {
        notice(
            app,
            if zh {
                "目标参数未发生变化"
            } else {
                "No changes to paste"
            },
            false,
        );
    }
}

pub(super) fn run_paste_with_groups(
    app: &DarkroomWindow,
    state: &SharedState,
    session: &SharedSession,
    groups: SyncGroups,
) {
    let (photo_id, lut_path) = {
        let Ok(s) = state.lock() else { return };
        let lut = if groups.color {
            s.copied_grade_lut_path().map(str::to_owned)
        } else {
            None
        };
        (s.active_entry().map(|e| e.id), lut)
    };

    let Some(lut_path) = lut_path else {
        if let Ok(mut s) = state.lock() {
            apply_paste_and_notify(app, &mut s, session, groups);
        }
        return;
    };

    let weak = app.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session);
    std::thread::spawn(move || {
        let loaded = nokt_state::load_cube_lut(std::path::Path::new(&lut_path))
            .ok()
            .map(|lut| (lut_path, Arc::new(lut)));
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Ok(mut s) = st.lock()
                && s.active_entry().map(|e| e.id) == photo_id
            {
                if let Some((path, lut)) = loaded {
                    s.cache_lut(path, lut);
                }
                apply_paste_and_notify(&app, &mut s, &gpu, groups);
            }
        });
    });
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session: &SharedSession,
    task: &ActiveTask,
) {
    if let Ok(s) = state.lock() {
        sync_flags(window, &s);
        write_groups_to_ui(window, s.sync_groups());
    }

    let ui = window.global::<SyncConfig>();
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_open_batch(move || {
            if let Some(app) = weak.upgrade()
                && let Ok(s) = st.lock()
            {
                open_batch_dialog(&app, &s);
            }
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_open_copy(move || {
            if let Some(app) = weak.upgrade()
                && let Ok(s) = st.lock()
            {
                open_copy_dialog(&app, &s);
            }
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_open_paste(move || {
            if let Some(app) = weak.upgrade()
                && let Ok(s) = st.lock()
            {
                open_paste_dialog(&app, &s);
            }
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_select_preset(move |kind| {
            let Some(app) = weak.upgrade() else { return };
            let next = match kind {
                0 => SyncGroups::default_grade(),
                1 => {
                    let mode = app.global::<SyncConfig>().get_mode();
                    st.lock().ok().map_or_else(SyncGroups::default_grade, |s| {
                        let m = if mode == 2 {
                            s.copied_modified_sync_groups()
                        } else {
                            s.active_modified_sync_groups()
                        };
                        if m.any() {
                            m
                        } else {
                            SyncGroups::default_grade()
                        }
                    })
                }
                2 => SyncGroups::all(),
                _ => SyncGroups::none(),
            };
            write_groups_to_ui(&app, next);
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let gpu = Arc::clone(session);
        let active = task.clone();
        ui.on_confirm(move || {
            let Some(app) = weak.upgrade() else { return };
            let groups = read_groups_from_ui(&app);
            if !groups.any() {
                return;
            }
            match app.global::<SyncConfig>().get_mode() {
                0 => run_batch_sync(&app, &st, &active, groups),
                1 => {
                    if let Ok(mut s) = st.lock()
                        && s.copy_grade_with_groups(groups)
                    {
                        sync_flags(&app, &s);
                        let has_unapplied_ai = s.render_snapshot().has_active_ai_proposal;
                        let zh = app.global::<L10n>().get_zh();
                        let count = groups.selected_count();
                        let msg = match (zh, has_unapplied_ai) {
                            (true, true) => {
                                format!("已复制 {count} 组已提交参数（未应用的 AI 预览未参与）")
                            }
                            (false, true) => {
                                format!(
                                    "Copied {count} committed groups (unapplied AI preview excluded)"
                                )
                            }
                            (true, false) => format!("已复制 {count} 组参数"),
                            (false, false) => format!("Copied {count} adjustment groups"),
                        };
                        notice(&app, msg, false);
                    }
                }
                2 => run_paste_with_groups(&app, &st, &gpu, groups),
                _ => {}
            }
        });
    }
}
