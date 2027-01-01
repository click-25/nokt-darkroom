//! Workspace manager bindings. All filesystem/metadata work lives on state workers.
use super::{
    ActiveTask, Browser, DarkroomWindow, L10n, OpenRequest, Workspaces,
    recent::{Rows, selected},
};
use nokt_state::workspaces::WorkspaceAction;
use slint::ComponentHandle;

pub(super) fn bind(window: &DarkroomWindow, browser: &Browser, rows: &Rows, scan: &ActiveTask) {
    let ui = window.global::<Workspaces>();
    let writer = browser.writer.clone();
    let weak = window.as_weak();
    ui.on_manage(move || {
        if let Some(app) = weak.upgrade() {
            let ui = app.global::<Workspaces>();
            ui.set_problem(Default::default());
            ui.set_operation(Default::default());
            ui.set_managing(true);
            writer.refresh();
        }
    });
    let writer = browser.writer.clone();
    ui.on_rename_workspace(move |key, name| {
        writer.organize(WorkspaceAction::Rename(key.to_string(), name.to_string()))
    });
    let writer = browser.writer.clone();
    ui.on_split_shoot(move |key, n| {
        writer.organize(WorkspaceAction::Split(key.to_string(), n.max(0) as usize))
    });
    let writer = browser.writer.clone();
    ui.on_merge_shoots(move |a, b| {
        writer.organize(WorkspaceAction::Merge(a.to_string(), b.to_string()))
    });
    let writer = browser.writer.clone();
    ui.on_clear_previews(move |key| {
        writer.organize(WorkspaceAction::ClearPreviews(key.to_string()))
    });
    let writer = browser.writer.clone();
    ui.on_unlink(move |key| writer.organize(WorkspaceAction::Unlink(key.to_string())));
    let browser = browser.clone();
    let scan = scan.clone();
    let rows = rows.clone();
    ui.on_relink(move |key| {
        let Some(workspace) = selected(&rows, key.as_str()) else {
            return;
        };
        let Some(app) = browser.window.upgrade() else {
            return;
        };
        let title = if app.global::<L10n>().get_zh() {
            "选择已复制的原片文件夹"
        } else {
            "Choose the folder containing the originals"
        };
        let browser = browser.clone();
        let scan = scan.clone();
        app.global::<Workspaces>().set_loading(true);
        let weak = app.as_weak();
        if slint::spawn_local(async move {
            let picked = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await;
            if let Some(app) = weak.upgrade() {
                app.global::<Workspaces>().set_loading(false);
                if let Some(dir) = picked {
                    browser.start(
                        &scan,
                        OpenRequest::Relink(workspace, dir.path().to_path_buf()),
                    );
                }
            }
        })
        .is_err()
        {
            app.global::<Workspaces>().set_loading(false);
        }
    });
}
