//! Native destination picker and progress for the current card session.
use super::{
    ActiveTask, Browser, CancellationToken, DarkroomWindow, L10n, Workspaces, notice, offline,
};
use nokt_state::{
    AppState,
    workspaces::{ImportError, ImportTask},
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..10_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        10_000_000..1_000_000_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

pub(super) fn sync(app: &DarkroomWindow, state: &AppState) {
    let ui = app.global::<Workspaces>();
    let s = state.import_status();
    ui.set_import_total(s.total as i32);
    ui.set_import_done(s.done as i32);
    ui.set_import_latest(s.latest);
    ui.set_import_size(size(s.remaining_bytes).into());
    ui.set_active_imported(state.active_imported());
}

pub(super) fn bind(window: &DarkroomWindow, browser: Browser, scan: ActiveTask) {
    let ui = window.global::<Workspaces>();
    let cancel = Rc::new(RefCell::new(CancellationToken::new()));
    let stop = cancel.clone();
    ui.on_cancel_import(move || stop.borrow().cancel());
    ui.on_import_originals(move || {
        let Some(app) = browser.window.upgrade() else {
            return;
        };
        let ui = app.global::<Workspaces>();
        if ui.get_importing() || ui.get_choosing_import() || ui.get_loading() || app.get_busy() {
            return;
        }
        let Some(task) = browser.state.lock().ok().and_then(|s| s.import_task()) else {
            return;
        };
        let browser = browser.clone();
        let session = scan.borrow().clone();
        let stop = CancellationToken::new();
        cancel.replace(stop.clone()).cancel();
        let zh = app.global::<L10n>().get_zh();
        let s = task.status();
        let n = s.total - s.done;
        let bytes = size(s.remaining_bytes);
        let title = if zh {
            format!("导入 {n} 个原片 · {bytes} · 选择本机文件夹")
        } else if n == 1 {
            format!("Import 1 original · {bytes} · Choose a local folder")
        } else {
            format!("Import {n} originals · {bytes} · Choose a local folder")
        };
        ui.set_choosing_import(true);
        if slint::spawn_local(async move {
            let selected = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await;
            let Some(app) = browser.window.upgrade() else {
                return;
            };
            if session.is_cancelled() {
                return;
            }
            let ui = app.global::<Workspaces>();
            ui.set_choosing_import(false);
            let Some(folder) = selected else { return };
            ui.set_importing(true);
            let path = folder.path().to_owned();
            if let Err(e) = std::thread::Builder::new()
                .name("nokt-import".into())
                .spawn(move || run(browser, task, path, session, stop))
            {
                ui.set_importing(false);
                notice(&app, e.to_string(), true);
            }
        })
        .is_err()
        {
            ui.set_choosing_import(false);
            notice(
                &app,
                if zh {
                    "无法选择导入位置"
                } else {
                    "Cannot open folder picker"
                },
                true,
            );
        }
    });
}

fn run(
    browser: Browser,
    task: ImportTask,
    path: PathBuf,
    session: CancellationToken,
    stop: CancellationToken,
) {
    let mut last = Instant::now();
    let result = task.run(&path, &session, &stop, |s| {
        if last.elapsed() < Duration::from_millis(80) && s.done != 1 {
            return;
        }
        last = Instant::now();
        let session = session.clone();
        let state = browser.state.clone();
        let _ = browser.window.upgrade_in_event_loop(move |app| {
            if !session.is_cancelled()
                && let Ok(guard) = state.lock()
            {
                sync(&app, &guard);
            }
        });
    });
    let _ = browser.window.upgrade_in_event_loop(move |app| {
        if session.is_cancelled() {
            return;
        }
        app.global::<Workspaces>().set_importing(false);
        if let Ok(state) = browser.state.lock() {
            sync(&app, &state);
        }
        let zh = app.global::<L10n>().get_zh();
        match result {
            Ok(()) => offline::hint(
                &app,
                if zh {
                    "已导入，拔卡后也可全尺寸导出。"
                } else {
                    "Imported. Full-size export is available offline."
                },
            ),
            Err(ImportError::Cancelled) => offline::hint(
                &app,
                if zh {
                    "已停止导入，已完成的原片已保留。"
                } else {
                    "Import stopped. Completed copies were kept."
                },
            ),
            Err(e) => {
                let msg = match (zh, e) {
                    (true, ImportError::Destination) => "请选择相机卡以外的本机文件夹。".into(),
                    (true, ImportError::Changed(_)) => {
                        "原片或相机卡已更改，请重新打开相机卡。".into()
                    }
                    (true, ImportError::Conflict(p)) => format!(
                        "同名文件内容不同，已停止导入。请选择其他文件夹。 {}",
                        p.display()
                    ),
                    (true, e) => format!("导入中断 · {e}"),
                    (_, e) => format!("Import stopped · {e}"),
                };
                notice(&app, msg, true);
            }
        }
    });
}
