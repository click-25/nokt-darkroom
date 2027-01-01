mod cards;
mod drop_files;
mod imports;
mod manage;
mod offline;
mod recent;
use super::preview::activate_selected_photo;
use super::{ActiveTask, SharedSession, SharedState, notice};
use crate::slint_ui::{Culling, DarkroomWindow, L10n, Workspaces};
use nokt_state::{
    CancellationToken, StateError,
    workspaces::{OpenRequest, WorkspaceScan, WorkspaceWriter},
};
use slint::{ComponentHandle, ModelRc};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::error;

#[derive(Clone)]
struct Browser {
    window: slint::Weak<DarkroomWindow>,
    state: SharedState,
    gpu: SharedSession,
    writer: WorkspaceWriter,
}

fn launch_async_open(
    browser: Browser,
    dialog_busy: Arc<AtomicBool>,
    folder_mode: bool,
    scan: ActiveTask,
) {
    if dialog_busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let is_zh = browser
        .window
        .upgrade()
        .map(|w| w.global::<L10n>().get_zh())
        .unwrap_or(true);
    let initial_dir: Option<PathBuf> = browser
        .state
        .lock()
        .ok()
        .and_then(|s| s.active_entry()?.path.parent().map(PathBuf::from));

    let dialog_busy_task = Arc::clone(&dialog_busy);
    let spawn_result = slint::spawn_local(async move {
        let picked: Option<PathBuf> = if folder_mode {
            let title = if is_zh {
                "选择照片文件夹（零导入直读）"
            } else {
                "Open Photo Folder (Zero-Catalog)"
            };
            let mut dlg = rfd::AsyncFileDialog::new().set_title(title);
            if let Some(dir) = initial_dir.as_ref() {
                dlg = dlg.set_directory(dir);
            }
            dlg.pick_folder().await.map(|h| h.path().to_path_buf())
        } else {
            let title = if is_zh {
                "选择 RAW / 照片文件"
            } else {
                "Open RAW / Photo File"
            };
            let filter_name = if is_zh {
                "支持的 RAW 与照片"
            } else {
                "Supported RAW & Photos"
            };
            let all_name = if is_zh { "所有文件" } else { "All Files" };
            let mut dlg = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filter_name, &nokt_types::ImageFormat::extensions())
                .add_filter("Nikon NEF / DNG", &["nef", "nrw", "dng"])
                .add_filter(all_name, &["*"]);
            if let Some(dir) = initial_dir.as_ref() {
                dlg = dlg.set_directory(dir);
            }
            dlg.pick_file().await.map(|h| h.path().to_path_buf())
        };

        dialog_busy_task.store(false, Ordering::SeqCst);

        let Some(path) = picked else {
            return;
        };

        browser.start(&scan, OpenRequest::Path(path));
    });

    if spawn_result.is_err() {
        dialog_busy.store(false, Ordering::SeqCst);
        error!("Failed to spawn async file picker on Slint event loop");
    }
}

impl Browser {
    fn start(&self, scan: &ActiveTask, request: OpenRequest) {
        let token = CancellationToken::new();
        scan.replace(token.clone()).cancel();
        if let Some(app) = self.window.upgrade() {
            let home = app.global::<Workspaces>();
            home.set_importing(false);
            home.set_choosing_import(false);
            home.set_loading(true);
            home.set_problem(Default::default());
            app.set_notice_text(Default::default());
        }
        let browser = self.clone();
        std::thread::spawn(move || browser.scan(request, token));
    }

    fn scan(self, request: OpenRequest, token: CancellationToken) {
        let resume_card =
            matches!(&request, OpenRequest::Resume(saved) if saved.is_camera_workspace());
        let path = request.path().to_owned();
        let Some(mut result) = request.scan(&token) else {
            return;
        };
        let index_task = result
            .as_mut()
            .ok()
            .and_then(WorkspaceScan::take_index_task);
        let preparation = result
            .as_mut()
            .ok()
            .and_then(WorkspaceScan::take_offline_task);
        let progress = preparation
            .as_ref()
            .map(|p| p.initial_progress())
            .unwrap_or_default();
        let browser = self.clone();
        let current = token.clone();
        let _ = self.window.upgrade_in_event_loop(move |app| {
            if current.is_cancelled() {
                return;
            }
            app.global::<Workspaces>().set_loading(false);
            app.global::<Culling>().set_indexing(false);
            match result {
                Ok(folder) if folder.entries().is_empty() => {
                    let zh = app.global::<L10n>().get_zh();
                    show_error(&app, empty_message(&path, folder.skipped_extensions(), zh));
                }
                Ok(folder) => {
                    if let Err(e) = browser.publish(&app, folder, &current) {
                        current.cancel();
                        show_error(&app, e.to_string());
                    } else {
                        offline::progress(&app, progress);
                        if app.global::<Workspaces>().get_offline() {
                            app.global::<Workspaces>()
                                .set_current_folder(path.to_string_lossy().as_ref().into());
                        }
                    }
                }
                Err(StateError::RelinkMismatch{matched,total})=>{
                    let message=if app.global::<L10n>().get_zh(){
                        format!("只匹配到 {matched}/{total} 张原片。请检查缺失或重复的照片，原关联已保留。")
                    }else{format!("Matched {matched}/{total} originals. Check for missing or duplicate files. No links changed.")};
                    show_error(&app,message);
                }
                Err(StateError::CardPreviewMissing) => {
                    let message = if app.global::<L10n>().get_zh() {
                        "本机还没有可用的离线预览。请插回原卡，打开照片并等到离线预览准备完成。"
                    } else {
                        "No offline previews available. Reconnect the card, open your photos and wait for offline previews to finish."
                    };
                    show_error(&app, message.to_owned());
                }
                Err(StateError::UnsupportedPhoto(path)) => {
                    let message = if app.global::<L10n>().get_zh() {
                        format!("不支持此文件，请打开照片或文件夹。  {path}")
                    } else {
                        format!("Unsupported file. Open a photo or folder.  {path}")
                    };
                    show_error(&app, message);
                }
                Err(StateError::InvalidDirectory(path)) => {
                    let message = if app.global::<L10n>().get_zh() {
                        format!("无法访问文件夹，请连接存储设备后重试。  {path}")
                    } else {
                        format!("Folder unavailable. Reconnect the drive and try again.  {path}")
                    };
                    show_error(&app, message);
                }
                Err(err) => show_error(&app, err.to_string()),
            }
        });
        if let Some(task) = index_task
            && let Some(result) = task.run(&token)
        {
            let token = token.clone();
            let state = self.state.clone();
            let _ = self.window.upgrade_in_event_loop(move |app| {
                if !token.is_cancelled()
                    && let Ok(mut state) = state.lock()
                {
                    match result {
                        Ok(index) => state.finish_index(index),
                        Err(err) => show_error(&app, err.to_string()),
                    }
                    super::culling::end_index(&app, &mut state);
                    if resume_card {
                        recent::reveal_camera_selection(&app);
                    }
                }
            });
        }
        if let Some(task) = preparation
            && !token.is_cancelled()
        {
            self.writer.refresh();
            offline::prepare(&self.window, task, &token);
            self.writer.refresh();
        }
    }

    fn publish(
        &self,
        app: &DarkroomWindow,
        folder: WorkspaceScan,
        token: &CancellationToken,
    ) -> Result<(), StateError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| std::io::Error::other("State unavailable"))?;
        recent::checkpoint(app, &state, &self.writer);
        let indexing = folder.needs_index();
        let previous = state.card_probe();
        let view = state.open_workspace(folder)?;
        cards::update(app, &state);
        app.set_grid_items(ModelRc::default());
        app.set_grid_scroll(0.);
        app.set_density(view.density);
        app.set_view_mode(i32::from(view.library));
        app.set_library_single(view.single);
        app.global::<Workspaces>().set_picker_open(false);
        app.global::<Workspaces>().set_operation(Default::default());
        app.global::<Workspaces>().set_managing(false);
        super::culling::begin_index(app);
        activate_selected_photo(app, &mut state, &self.gpu);
        if state.using_offline_preview() {
            offline::explain(app, &state);
        } else if previous.is_some_and(|probe| state.reconnected_to(&probe)) {
            offline::hint(
                app,
                if app.global::<L10n>().get_zh() {
                    "已连接原片，可以全尺寸导出。"
                } else {
                    "Originals reconnected. Full-size export is available."
                },
            );
        }
        if !indexing {
            super::culling::end_index(app, &mut state);
        }
        if let Some(card) = state.workspace_snapshot(view) {
            app.global::<Workspaces>()
                .set_current_folder(card.workspace.root().to_string_lossy().as_ref().into());
            let ui = app.global::<Workspaces>();
            ui.set_current_key(card.workspace.key().into());
            ui.set_current_device(
                card.workspace
                    .card_id()
                    .map(|id| id.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            self.writer.remember(card);
        }
        if view.library && view.scroll < 0. {
            // Slint first reveals the selected item when switching views.
            let window = app.as_weak();
            let token = token.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if !token.is_cancelled()
                    && let Some(app) = window.upgrade()
                {
                    app.invoke_restore_scroll(view.scroll);
                    recent::reveal_camera_selection(&app);
                }
            });
        }
        Ok(())
    }
}

fn empty_message(path: &Path, extensions: &[String], zh: bool) -> String {
    let suffix = if extensions.is_empty() {
        String::new()
    } else {
        format!(" ({})", extensions.join(", "))
    };
    if zh {
        format!("未找到支持的照片  {}{suffix}", path.display())
    } else {
        format!("No supported photos in {}{suffix}", path.display())
    }
}

fn show_error(app: &DarkroomWindow, message: String) {
    let home = app.global::<Workspaces>();
    if home.get_picker_open() || !app.get_has_disk_photo() {
        home.set_problem(message.into());
    } else {
        notice(app, message, true);
    }
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) -> std::io::Result<recent::Session> {
    let scan = Rc::new(std::cell::RefCell::new(CancellationToken::new()));
    let (mut session, rows) = recent::Session::start(window, state, scan.clone())?;
    let browser = Browser {
        window: window.as_weak(),
        state: state.clone(),
        gpu: session_slot.clone(),
        writer: session.writer.clone(),
    };
    if let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) {
        browser.start(&scan, OpenRequest::Path(path));
    }
    let busy = Arc::new(AtomicBool::new(false));
    let bind_picker = |folder| {
        let browser = browser.clone();
        let scan = scan.clone();
        let busy = busy.clone();
        move || launch_async_open(browser.clone(), busy.clone(), folder, scan.clone())
    };
    window.on_open_file_requested(bind_picker(false));
    window.on_open_folder_requested(bind_picker(true));
    drop_files::bind(window, browser.clone(), scan.clone(), busy);
    imports::bind(window, browser.clone(), scan.clone());
    session.monitor = Some(cards::Monitor::start(
        window,
        browser.clone(),
        scan.clone(),
        rows.clone(),
    )?);
    recent::bind(window, browser, rows, scan);
    Ok(session)
}
