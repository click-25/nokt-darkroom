use super::{
    ActiveTask, Browser, DarkroomWindow, L10n, OpenRequest, SharedState, WorkspaceWriter,
    Workspaces,
};
use crate::{shell::thumbnails::thumbnail_to_slint_image, slint_ui::WorkspaceRow};
use nokt_state::{
    AppState,
    workspaces::{Launcher, Workspace, WorkspaceCard, WorkspaceHistory, WorkspaceView},
};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode};
use std::{
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Duration,
};

pub(super) type Rows = Arc<Mutex<Launcher>>;

pub(in crate::shell) struct Session {
    pub(super) writer: WorkspaceWriter,
    worker: JoinHandle<()>,
    scan: ActiveTask,
    timer: Timer,
    pub(super) monitor: Option<super::cards::Monitor>,
}

impl Session {
    pub(super) fn start(
        window: &DarkroomWindow,
        state: &SharedState,
        scan: ActiveTask,
    ) -> std::io::Result<(Self, Rows)> {
        let rows = Rows::default();
        let list = rows.clone();
        let weak = window.as_weak();
        let (writer, worker) = WorkspaceHistory::start(move |result| {
            let list = list.clone();
            let _ = weak.upgrade_in_event_loop(move |app| match result {
                Ok(cards) => {
                    let ui = app.global::<Workspaces>();
                    let mut shoots = Vec::new();
                    let mut folders = Vec::new();
                    for card in &cards {
                        let item = row(card);
                        if card.workspace.is_shoot() {
                            shoots.push(item);
                        } else {
                            folders.push(item);
                        }
                    }
                    if let Ok(mut rows) = list.lock() {
                        // An asynchronous rescan can insert shoots ahead of a
                        // selection. Never confirm an action on a shifted row.
                        if !ui.get_operation().is_empty()
                            && !rows
                                .history
                                .iter()
                                .map(|r| r.workspace.key())
                                .eq(cards.iter().map(|c| c.workspace.key()))
                        {
                            ui.set_operation(Default::default());
                        }
                        rows.history = cards;
                        update_home(&app, &rows);
                    }
                    ui.set_shoots(ModelRc::from(shoots.as_slice()));
                    ui.set_folders(ModelRc::from(folders.as_slice()));
                }
                Err(e) => {
                    let msg = if app.global::<L10n>().get_zh() {
                        format!("无法读写本机工作空间记录 · {e}")
                    } else {
                        format!("Unable to access local workspace history · {e}")
                    };
                    super::show_error(&app, msg);
                }
            });
        })?;
        let timer = Timer::default();
        let save = writer.clone();
        let weak = window.as_weak();
        let state = state.clone();
        timer.start(TimerMode::Repeated, Duration::from_secs(2), move || {
            if let Some(app) = weak.upgrade()
                && let Ok(s) = state.lock()
            {
                checkpoint(&app, &s, &save);
            }
        });
        Ok((
            Self {
                writer,
                worker,
                scan,
                timer,
                monitor: None,
            },
            rows,
        ))
    }

    pub(in crate::shell) fn finish(
        self,
        window: &DarkroomWindow,
        state: &SharedState,
    ) -> std::thread::Result<()> {
        self.timer.stop();
        if let Some(monitor) = self.monitor {
            monitor.finish();
        }
        self.scan.borrow().cancel();
        if let Ok(state) = state.lock() {
            checkpoint(window, &state, &self.writer);
        }
        self.writer.stop();
        self.worker.join()
    }
}

pub(super) fn update_home(app: &DarkroomWindow, rows: &Launcher) {
    let ui = app.global::<Workspaces>();
    let recent: Vec<_> = rows.recent().map(row).collect();
    let connected: Vec<_> = rows
        .cards()
        .map(|choice| {
            let source = choice.card;
            WorkspaceRow {
                name: source.label().into(),
                device: source.id().to_string().into(),
                folder: source.root().to_string_lossy().as_ref().into(),
                count: source.total as i32,
                added: source.added as i32,
                resume_first: choice.resume_first(),
                ..choice.last.map(row).unwrap_or_default()
            }
        })
        .collect();
    ui.set_connected(ModelRc::from(connected.as_slice()));
    ui.set_recent(ModelRc::from(recent.as_slice()));
}

fn row(card: &WorkspaceCard) -> WorkspaceRow {
    let w = &card.workspace;
    let root = w.root();
    let info = &card.info;
    let name = if !info.title.is_empty() {
        Some(info.title.clone())
    } else if w.is_shoot() && !info.dates.is_empty() {
        Some(info.dates.clone())
    } else {
        None
    };
    WorkspaceRow {
        key: w.key().into(),
        device: w
            .card_id()
            .map(|v| v.to_string())
            .unwrap_or_default()
            .into(),
        ready: info.ready as i32,
        imported: info.imported as i32,
        has_previews: info.bytes > 0,
        measured: info.measured,
        shoot: w.is_shoot(),
        dates: info.dates.as_str().into(),
        linked: w
            .linked_folder()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
        storage: if info.bytes < 1024 * 1024 {
            format!("{} KiB", info.bytes.div_ceil(1024)).into()
        } else {
            format!("{:.1} MiB", info.bytes as f64 / 1048576.).into()
        },
        folder: root.to_string_lossy().as_ref().into(),
        name: name.map_or_else(
            || {
                w.card_label().map_or_else(
                    || {
                        root.file_name()
                            .unwrap_or(root.as_os_str())
                            .to_string_lossy()
                            .as_ref()
                            .into()
                    },
                    |name| {
                        w.batch().map_or_else(
                            || name.into(),
                            |batch| format!("{name}   ·   #{batch}").into(),
                        )
                    },
                )
            },
            Into::into,
        ),
        added: 0,
        resume_first: false,
        scope: w.batch().map_or(-1, |b| b as i32),
        last_photo: w
            .last_photo()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .as_ref()
            .into(),
        count: w.photo_count() as i32,
        cover: card
            .cover
            .as_deref()
            .map(thumbnail_to_slint_image)
            .unwrap_or_default(),
        has_cover: card.cover.is_some(),
    }
}

pub(super) fn checkpoint(app: &DarkroomWindow, state: &AppState, writer: &WorkspaceWriter) {
    if let Some(card) = state.workspace_snapshot(view(app)) {
        writer.remember(card);
    }
}

pub(super) fn view(app: &DarkroomWindow) -> WorkspaceView {
    WorkspaceView {
        library: app.get_view_mode() == 1,
        single: app.get_library_single(),
        density: app.get_density(),
        scroll: app.get_grid_scroll(),
    }
}

/// Date headers and newly inserted rows can push the restored selection
/// outside the saved pixel range. Keep the old offset whenever it still fits.
pub(super) fn reveal_camera_selection(app: &DarkroomWindow) {
    if app.get_view_mode() != 1
        || app.get_library_single()
        || app.global::<Workspaces>().get_card_total() == 0
        || app.get_visible_index() < 0
    {
        return;
    }
    let step = app.get_row_step();
    let top = if app.get_day_height() > 0. {
        app.get_day_active_y()
    } else {
        (app.get_visible_index() / app.get_columns().max(1)) as f32 * step
    };
    let offset = -app.get_grid_scroll();
    let last = top + step - app.get_grid_height();
    if offset < last || offset > top {
        app.invoke_restore_scroll(-last.min(top).max(0.));
    }
}

pub(super) fn selected(rows: &Rows, key: &str) -> Option<Workspace> {
    rows.lock()
        .ok()?
        .history
        .iter()
        .find(|r| r.workspace.key() == key)
        .map(|r| r.workspace.clone())
}

pub(super) fn bind(window: &DarkroomWindow, browser: Browser, rows: Rows, scan: ActiveTask) {
    let ui = window.global::<Workspaces>();
    super::manage::bind(window, &browser, &rows, &scan);
    let current = browser.clone();
    ui.on_show(move || {
        if let Some(app) = current.window.upgrade()
            && !app.get_busy()
            && !app.get_cropping()
        {
            if let Ok(s) = current.state.lock() {
                checkpoint(&app, &s, &current.writer);
            }
            let ui = app.global::<Workspaces>();
            ui.set_problem(Default::default());
            ui.set_picker_open(true);
            current.writer.refresh();
        }
    });
    let task = scan.clone();
    let weak = window.as_weak();
    ui.on_dismiss(move || {
        if let Some(app) = weak.upgrade() {
            let ui = app.global::<Workspaces>();
            if ui.get_loading() {
                task.borrow().cancel();
                ui.set_loading(false);
                app.global::<super::Culling>().set_indexing(false);
            }
            ui.set_problem(Default::default());
            ui.set_managing(false);
            ui.set_operation(Default::default());
            ui.set_picker_open(false);
        }
    });
    let list = rows.clone();
    let writer = browser.writer.clone();
    ui.on_forget(move |index| {
        if let Some(workspace) = selected(&list, index.as_str()) {
            writer.forget(workspace);
        }
    });
    ui.on_resume(move |index| {
        if let Some(workspace) = selected(&rows, index.as_str())
            && let Some(app) = browser.window.upgrade()
        {
            let ui = app.global::<Workspaces>();
            if ui.get_picker_open() && ui.get_current_key().as_str() == index.as_str() {
                ui.invoke_dismiss();
            } else {
                browser.start(&scan, OpenRequest::Resume(workspace));
            }
        }
    });
}
