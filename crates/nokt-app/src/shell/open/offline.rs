//! Bridge cancellable preparation and volume notifications to Slint.
use super::{ActiveTask, Browser, DarkroomWindow, L10n, Workspaces, cards, notice, recent};
use nokt_state::{
    AppState, CancellationToken,
    workspaces::{CardProbe, OfflineProgress, OfflineTask},
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, Weak};

/// A successful preview decode should not erase the media transition. Let it
/// expire independently, without dismissing any newer notification or error.
pub(super) fn hint(app: &DarkroomWindow, message: impl Into<SharedString>) {
    let message = message.into();
    notice(app, message.clone(), false);
    let weak = app.as_weak();
    Timer::single_shot(std::time::Duration::from_secs(4), move || {
        if let Some(app) = weak.upgrade()
            && !app.get_notice_is_error()
            && app.get_notice_text() == message
        {
            app.set_notice_text(Default::default());
        }
    });
}

pub(super) fn progress(app: &DarkroomWindow, p: OfflineProgress) {
    let ui = app.global::<Workspaces>();
    let stage = if p.total == 0 {
        0
    } else if p.low_space {
        5
    } else if p.finished {
        if p.failed > 0 { 4 } else { 3 }
    } else {
        1
    };
    ui.set_new_ready(p.new_ready as i32);
    ui.set_new_total(p.new_total as i32);
    ui.set_new_failed(p.new_failed as i32);
    ui.set_offline_done(p.ready as i32);
    ui.set_offline_total(p.total as i32);
    ui.set_offline_stage(stage);
}

pub(super) fn prepare(window: &Weak<DarkroomWindow>, task: OfflineTask, token: &CancellationToken) {
    let result = task.run(token, |p| {
        let t = token.clone();
        let _ = window.upgrade_in_event_loop(move |app| {
            if !t.is_cancelled() {
                progress(&app, p);
            }
        });
    });
    if let Err(e) = result {
        let t = token.clone();
        let _ = window.upgrade_in_event_loop(move |app| {
            if !t.is_cancelled() {
                app.global::<Workspaces>().set_offline_stage(4);
                let label = if app.global::<L10n>().get_zh() {
                    "离线准备中断"
                } else {
                    "Offline preparation stopped"
                };
                notice(&app, format!("{label} · {e}"), true);
            }
        });
    }
}

pub(super) fn explain(app: &DarkroomWindow, state: &AppState) {
    let zh = app.global::<L10n>().get_zh();
    let n = state.entries().len();
    let total = state.camera_total();
    if state.active_imported() || state.import_status().done > 0 {
        hint(
            app,
            if zh {
                "已离线，导入的照片仍可全尺寸导出。"
            } else {
                "Offline. Imported photos can still be exported at full size."
            },
        );
        return;
    }
    let message = match (zh, n < total) {
        (true, true) => format!("已有 {n} / {total} 张可离线编辑，插回原卡后继续准备。"),
        (false, true) => format!("{n} of {total} available offline. Reconnect the card to finish."),
        (true, false) => "已离线，调整会保存在本机。插回原卡即可导出。".to_owned(),
        (false, false) => {
            "Editing offline. Reconnect the original card for full-size export.".to_owned()
        }
    };
    hint(app, message);
}

pub(super) fn transition(
    app: &DarkroomWindow,
    browser: &Browser,
    scan: &ActiveTask,
    probe: &CardProbe,
) {
    if app.get_busy() || app.get_cropping() {
        return;
    }
    let Ok(mut state) = browser.state.lock() else {
        return;
    };
    if !state.accepts_probe(probe) {
        return;
    }
    if state.using_offline_preview() {
        if let Some(request) = state.reconnect_request(recent::view(app)) {
            drop(state);
            browser.start(scan, request);
        }
        return;
    }
    scan.borrow().cancel();
    app.global::<Workspaces>().set_importing(false);
    app.global::<Workspaces>().set_choosing_import(false);
    state.disconnect_card();
    app.global::<super::Culling>().set_indexing(false);
    app.set_full_pending(false);
    cards::update(app, &state);
    app.set_grid_items(ModelRc::default());
    app.set_photo_items(ModelRc::default());
    super::super::thumbnails::sync_browser_views(app, &mut state);
    if state.active_imported() || state.import_status().done > 0 {
        explain(app, &state);
        return;
    }
    let zh = app.global::<L10n>().get_zh();
    let ui = app.global::<Workspaces>();
    let ready = ui.get_offline_stage() == 3;
    let new_ready = ui.get_new_ready();
    let new_total = ui.get_new_total();
    if !ready && new_total > 0 {
        let message = if zh {
            format!("新片中有 {new_ready}/{new_total} 张可离线编辑。插回原卡即可导出。")
        } else {
            format!("{new_ready}/{new_total} new photos available offline. Reconnect to export.")
        };
        hint(app, message);
        return;
    }
    hint(
        app,
        match (zh, ready) {
            (true, true) => "已离线，调整会保存在本机。插回原卡即可导出。",
            (false, true) => "Editing offline. Reconnect the card to export.",
            (true, false) => "离线准备尚未完成。插回原卡后可继续。",
            (false, false) => "Some photos are unavailable offline. Reconnect the card to finish.",
        },
    );
}
