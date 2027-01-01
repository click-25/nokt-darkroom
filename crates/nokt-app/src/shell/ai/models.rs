//! Thin L5 binder for the AI Models & ONNX Runtime management page (`Settings → Models`).

use std::rc::Rc;
use std::sync::Arc;

use nokt_state::ai::{LocalModelPack, LocalModelsSnapshot, ModelFileAudit, ModelIntegrityState};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::slint_ui::{DarkroomWindow, L10n, LocalModelFileRow, LocalModels};

use super::SharedState;

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState) {
    let ui = window.global::<LocalModels>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_opened(move || {
        if let Some(app) = weak.upgrade()
            && !app.global::<LocalModels>().get_busy()
            && let Ok(mut s) = st.lock()
        {
            app.global::<LocalModels>().set_busy(true);
            s.refresh_local_models_async(false);
        }
    });

    let weak = window.as_weak();
    ui.invoke_opened();
    ui.on_open_settings(move || {
        if let Some(app) = weak.upgrade() {
            app.set_settings_page(3);
            app.set_settings_open(true);
        }
    });

    bind_ort_pickers(window, state);
    bind_pack_pickers(window, state);

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_verify_integrity(move || {
        if let Some(app) = weak.upgrade()
            && !app.global::<LocalModels>().get_busy()
            && let Ok(mut s) = st.lock()
        {
            app.global::<LocalModels>().set_busy(true);
            s.refresh_local_models_async(true);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_reload_engines(move |force_cpu| {
        if let Some(app) = weak.upgrade()
            && !app.global::<LocalModels>().get_busy()
            && let Ok(mut s) = st.lock()
        {
            app.global::<LocalModels>().set_busy(true);
            s.reload_local_model_engines_async(force_cpu);
        }
    });
}

fn bind_ort_pickers(window: &DarkroomWindow, state: &SharedState) {
    let ui = window.global::<LocalModels>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_choose_ort_file(move || {
        let Some(app) = weak.upgrade() else { return };
        let zh = app.global::<L10n>().get_zh();
        let weak = app.as_weak();
        let st = Arc::clone(&st);
        let _ = slint::spawn_local(async move {
            let ext = if cfg!(target_os = "windows") {
                &["dll"][..]
            } else if cfg!(target_os = "macos") {
                &["dylib"][..]
            } else {
                &["so"][..]
            };
            let picked = rfd::AsyncFileDialog::new()
                .set_title(if zh {
                    "选择 ONNX Runtime 动态库"
                } else {
                    "Select ONNX Runtime Library"
                })
                .add_filter("ONNX Runtime", ext)
                .pick_file()
                .await;
            if let Some(file) = picked
                && let Some(app) = weak.upgrade()
                && let Ok(mut s) = st.lock()
            {
                app.global::<LocalModels>().set_busy(true);
                s.set_ort_dylib_path_async(Some(file.path().to_path_buf()));
            }
        });
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_reset_ort_path(move || {
        if let Some(app) = weak.upgrade()
            && !app.global::<LocalModels>().get_busy()
            && let Ok(mut s) = st.lock()
        {
            app.global::<LocalModels>().set_busy(true);
            s.set_ort_dylib_path_async(None);
        }
    });
}

fn bind_pack_pickers(window: &DarkroomWindow, state: &SharedState) {
    let ui = window.global::<LocalModels>();
    bind_dir_action(
        &ui,
        window,
        state,
        LocalModelPack::GradeV08,
        |u, f| u.on_choose_grade_dir(f),
        |u, f| u.on_install_grade_files(f),
        |u, f| u.on_reset_grade_dir(f),
    );
    bind_dir_action(
        &ui,
        window,
        state,
        LocalModelPack::Semantic,
        |u, f| u.on_choose_semantic_dir(f),
        |u, f| u.on_install_semantic_files(f),
        |u, f| u.on_reset_semantic_dir(f),
    );
}

fn bind_dir_action(
    ui: &LocalModels<'_>,
    window: &DarkroomWindow,
    state: &SharedState,
    pack: LocalModelPack,
    on_dir: impl FnOnce(&LocalModels<'_>, Box<dyn Fn()>),
    on_install: impl FnOnce(&LocalModels<'_>, Box<dyn Fn()>),
    on_reset: impl FnOnce(&LocalModels<'_>, Box<dyn Fn()>),
) {
    let weak = window.as_weak();
    let st = Arc::clone(state);
    on_dir(
        ui,
        Box::new(move || {
            let Some(app) = weak.upgrade() else { return };
            let zh = app.global::<L10n>().get_zh();
            let weak = app.as_weak();
            let st = Arc::clone(&st);
            let _ = slint::spawn_local(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title(if zh {
                        "选择模型所在目录"
                    } else {
                        "Select Model Directory"
                    })
                    .pick_folder()
                    .await;
                if let Some(folder) = picked
                    && let Some(app) = weak.upgrade()
                    && let Ok(mut s) = st.lock()
                {
                    app.global::<LocalModels>().set_busy(true);
                    s.set_local_model_dir_async(pack, Some(folder.path().to_path_buf()));
                }
            });
        }),
    );

    let weak = window.as_weak();
    let st = Arc::clone(state);
    on_install(
        ui,
        Box::new(move || {
            let Some(app) = weak.upgrade() else { return };
            let zh = app.global::<L10n>().get_zh();
            let weak = app.as_weak();
            let st = Arc::clone(&st);
            let _ = slint::spawn_local(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title(if zh {
                        "选择要安装的 ONNX 模型文件（可多选）"
                    } else {
                        "Select ONNX Model Files to Install"
                    })
                    .add_filter("ONNX Model", &["onnx"])
                    .pick_files()
                    .await;
                if let Some(files) = picked
                    && !files.is_empty()
                    && let Some(app) = weak.upgrade()
                    && let Ok(mut s) = st.lock()
                {
                    app.global::<LocalModels>().set_busy(true);
                    let paths = files.into_iter().map(|f| f.path().to_path_buf()).collect();
                    s.install_local_model_files_async(pack, paths);
                }
            });
        }),
    );

    let weak = window.as_weak();
    let st = Arc::clone(state);
    on_reset(
        ui,
        Box::new(move || {
            if let Some(app) = weak.upgrade()
                && let Ok(mut s) = st.lock()
            {
                app.global::<LocalModels>().set_busy(true);
                s.set_local_model_dir_async(pack, None);
            }
        }),
    );
}

pub(super) fn apply_snapshot(
    window: &DarkroomWindow,
    snapshot: &LocalModelsSnapshot,
    status: &str,
    is_error: bool,
    zh: bool,
) {
    let ui = window.global::<LocalModels>();
    ui.set_busy(false);
    ui.set_status_text(status.into());
    ui.set_status_is_error(is_error);
    ui.set_config_path(snapshot.config_path.display().to_string().into());

    let rt = &snapshot.runtime;
    let ort_ready = rt.resolved_path.is_some() && rt.size_bytes > 0;
    ui.set_ort_ready(ort_ready);
    ui.set_ort_filename(rt.expected_filename.clone().into());
    ui.set_ort_path(
        rt.resolved_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into(),
    );
    ui.set_ort_badge(
        if !ort_ready {
            if zh { "未安装" } else { "Not installed" }
        } else if rt.loaded_in_process {
            if zh { "已加载" } else { "Loaded" }
        } else if zh {
            "已就绪"
        } else {
            "Ready"
        }
        .into(),
    );
    ui.set_ort_restart_required(rt.restart_required_to_switch);
    ui.set_cpu_fallback_active(rt.cpu_fallback_active);

    ui.set_grade_visible(
        snapshot.grade.custom_dir.is_some()
            || snapshot.grade.env_override.is_some()
            || snapshot.grade.files.iter().any(|file| file.path.is_some()),
    );
    ui.set_grade_ready(snapshot.grade.ready);
    ui.set_grade_has_error(snapshot.grade.has_integrity_error);
    ui.set_grade_dir(snapshot.grade.active_dir.display().to_string().into());
    ui.set_grade_badge(pack_badge(&snapshot.grade, zh).into());
    ui.set_grade_files(to_file_rows(&snapshot.grade.files, zh));

    ui.set_semantic_ready(snapshot.semantic.ready);
    ui.set_semantic_has_error(snapshot.semantic.has_integrity_error);
    ui.set_semantic_dir(snapshot.semantic.active_dir.display().to_string().into());
    ui.set_semantic_badge(pack_badge(&snapshot.semantic, zh).into());
    ui.set_semantic_files(to_file_rows(&snapshot.semantic.files, zh));
}

fn pack_badge(pack: &nokt_state::ai::ModelPackAudit, zh: bool) -> &'static str {
    if pack.has_integrity_error {
        if zh {
            "校验异常"
        } else {
            "Integrity error"
        }
    } else if pack.ready {
        if zh { "离线就绪" } else { "Ready" }
    } else if pack.files.iter().any(|file| file.path.is_some()) && !pack.partial {
        if zh {
            "缺少运行库"
        } else {
            "Runtime missing"
        }
    } else if pack.partial {
        if zh { "部分安装" } else { "Partial" }
    } else if zh {
        "未安装"
    } else {
        "Not installed"
    }
}

fn to_file_rows(files: &[ModelFileAudit], zh: bool) -> ModelRc<LocalModelFileRow> {
    let rows: Vec<LocalModelFileRow> = files
        .iter()
        .map(|f| {
            let (state_kind, status_label) = match &f.state {
                ModelIntegrityState::Missing => (0, if zh { "缺失" } else { "Missing" }),
                ModelIntegrityState::PresentUnpinned => (
                    1,
                    if f.actual_sha256.is_some() {
                        if zh { "已读取" } else { "Readable" }
                    } else if zh {
                        "已存在"
                    } else {
                        "Present"
                    },
                ),
                ModelIntegrityState::Verified => (2, if zh { "SHA-256 匹配" } else { "Verified" }),
                ModelIntegrityState::Mismatch { .. } => (
                    3,
                    if zh {
                        "哈希不匹配"
                    } else {
                        "Hash mismatch"
                    },
                ),
                ModelIntegrityState::Unreadable(_) => (3, if zh { "文件损坏" } else { "Corrupt" }),
            };
            let detail = match &f.state {
                ModelIntegrityState::Missing => String::new(),
                ModelIntegrityState::Mismatch { actual, .. } => {
                    format!("sha256:{}…", &actual[..actual.len().min(12)])
                }
                ModelIntegrityState::Unreadable(reason) => reason.clone(),
                _ => {
                    let mb = (f.size_bytes as f64) / (1024.0 * 1024.0);
                    match &f.actual_sha256 {
                        Some(h) => format!("{mb:.1} MiB · sha256:{}…", &h[..h.len().min(12)]),
                        None => format!("{mb:.1} MiB"),
                    }
                }
            };
            LocalModelFileRow {
                name: f.filename.clone().into(),
                status_label: status_label.into(),
                detail: detail.into(),
                state_kind,
            }
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(rows)))
}
