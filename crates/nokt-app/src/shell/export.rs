use super::{ActiveTask, SharedSession, SharedState, notice};
use crate::slint_ui::{DarkroomWindow, ExportConfig, L10n};
use nokt_gpu::ViewportSession;
use nokt_state::AppState;
use slint::ComponentHandle;

pub(super) fn refresh_targets(app: &DarkroomWindow, state: &AppState) {
    app.set_targets(state.target_count() as i32);
    super::sync_dialog::sync_flags(app, state);
    super::thumbnails::patch_photo_status(app, state);
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    task: &ActiveTask,
) {
    let st = state.clone();
    let weak = window.as_weak();
    window.on_toggle_target(move |i| {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
            && !app.get_busy()
        {
            s.toggle_target(i as usize);
            refresh_targets(&app, &s);
        }
    });
    let st = state.clone();
    let weak = window.as_weak();
    window.on_clear_targets(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.clear_targets();
            refresh_targets(&app, &s);
        }
    });
    {
        let active = task.clone();
        window.on_cancel_task(move || active.borrow().cancel());
        let st = state.clone();
        let weak = window.as_weak();
        window.on_sync_targets(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_busy() {
                return;
            }
            if let Ok(s) = st.lock() {
                super::sync_dialog::open_batch_dialog(&app, &s);
            }
        });
    }

    bind_files(window, state, session_slot, task);
}

use nokt_state::{ExportReport, ExportScope, ExportStage};
use nokt_types::ExportOptions;

fn bind_files(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    task: &ActiveTask,
) {
    let st = state.clone();
    let weak = window.as_weak();
    let sessions = session_slot.clone();
    let active = task.clone();
    window
        .global::<ExportConfig>()
        .on_start_export(move |scope| {
            let Some(app) = weak.upgrade() else { return };
            if app.get_busy() {
                return;
            }
            let zh = app.global::<L10n>().get_zh();
            let scope = match scope {
                1 => ExportScope::Targets,
                2 => ExportScope::Visible,
                _ => ExportScope::Current,
            };
            let Some((queue, options)) = st.lock().ok().and_then(|s| {
                let q = s.export_queue(scope)?;
                Some((q, s.export_options().clone().sanitized()))
            }) else {
                notice(
                    &app,
                    if zh {
                        "没有可导出的照片"
                    } else {
                        "No photos to export"
                    },
                    true,
                );
                return;
            };
            let Some((gpu, pipeline)) = sessions
                .lock()
                .ok()
                .and_then(|s| s.as_ref().map(ViewportSession::export_resources))
            else {
                notice(
                    &app,
                    if zh {
                        "GPU 尚未就绪"
                    } else {
                        "GPU unavailable"
                    },
                    true,
                );
                return;
            };
            let token = nokt_state::CancellationToken::new();
            active.replace(token.clone());
            app.set_busy(true);
            let weak = app.as_weak();
            let needs_date = !queue.is_batch() && options.naming_template.contains("{date}");
            if needs_date
                && let Some(src) = queue.single_source_path().map(std::path::Path::to_path_buf)
            {
                std::thread::spawn(move || {
                    let capture_date = nokt_state::read_photo_capture_date(&src);
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        if token.is_cancelled() {
                            app.set_busy(false);
                            return;
                        }
                        launch_picker_and_export(
                            &app,
                            queue,
                            options,
                            capture_date,
                            gpu,
                            pipeline,
                            token,
                            zh,
                        );
                    });
                });
            } else {
                launch_picker_and_export(&app, queue, options, None, gpu, pipeline, token, zh);
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn launch_picker_and_export(
    app: &DarkroomWindow,
    queue: nokt_state::ExportQueue,
    options: ExportOptions,
    capture_date: Option<String>,
    gpu: nokt_gpu::GpuContext,
    pipeline: std::sync::Arc<nokt_gpu::DevelopPipeline>,
    token: nokt_state::CancellationToken,
    zh: bool,
) {
    let weak = app.as_weak();
    let result = slint::spawn_local(async move {
        let dest = pick_output(&queue, &options, capture_date.as_deref(), zh).await;
        let Some(file) = dest else {
            if let Some(app) = weak.upgrade() {
                app.set_busy(false);
            }
            return;
        };
        if token.is_cancelled() {
            if let Some(app) = weak.upgrade() {
                app.set_busy(false);
            }
            return;
        }
        std::thread::spawn(move || {
            let report = queue.run_with_options(
                file.path().to_owned(),
                &token,
                &options,
                |i, total, name, stage| {
                    let status = format!("{i}/{total}  ·  {}  ·  {name}", stage_label(stage, zh));
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        app.set_export_status(status.into());
                    });
                },
                |img, params, depth, lut| {
                    nokt_gpu::export_pixels_with_lut(
                        &gpu,
                        &pipeline,
                        img.dimensions,
                        &img.pixels,
                        params,
                        depth,
                        lut,
                    )
                    .map_err(|e| nokt_state::WorkflowError::Render(e.to_string()))
                },
            );
            let _ = weak.upgrade_in_event_loop(move |app| finish(&app, report));
        });
    });
    if let Err(e) = result {
        app.set_busy(false);
        notice(app, e.to_string(), true);
    }
}

async fn pick_output(
    queue: &nokt_state::ExportQueue,
    options: &ExportOptions,
    capture_date: Option<&str>,
    zh: bool,
) -> Option<rfd::FileHandle> {
    let picker =
        rfd::AsyncFileDialog::new().set_title(if zh { "导出照片" } else { "Export photos" });
    if let Some(name) = queue.suggested_name_for_options_with_date(options, capture_date) {
        let ext = options.format.extension();
        let extensions = match ext {
            "jpg" => &["jpg", "jpeg"][..],
            "png" => &["png"][..],
            "webp" => &["webp"][..],
            "heic" => &["heic", "heif"][..],
            "avif" => &["avif"][..],
            "jxl" => &["jxl"][..],
            _ => &["tif", "tiff"][..],
        };
        picker
            .set_file_name(name)
            .add_filter(options.format.short_label(), extensions)
            .save_file()
            .await
    } else {
        picker.pick_folder().await
    }
}

fn stage_label(stage: ExportStage, zh: bool) -> &'static str {
    match (stage, zh) {
        (ExportStage::Decode, true) => "解码原图",
        (ExportStage::Decode, false) => "Decoding",
        (ExportStage::Render, true) => "渲染",
        (ExportStage::Render, false) => "Rendering",
        (ExportStage::Write, true) => "编码写入",
        (ExportStage::Write, false) => "Encoding",
    }
}

fn finish(app: &DarkroomWindow, report: ExportReport) {
    app.set_busy(false);
    app.set_export_status("".into());
    let zh = app.global::<L10n>().get_zh();
    let label = match (report.cancelled, zh) {
        (true, true) => "已取消 · 已导出",
        (true, false) => "Cancelled · Exported",
        (false, true) => "已导出",
        (false, false) => "Exported",
    };
    let mut message = format!("{label} {}/{}", report.written.len(), report.total);
    if !report.skipped.is_empty() {
        message += &format!(
            " · {} {}",
            if zh { "跳过" } else { "Skipped" },
            report.skipped.len()
        );
    }
    if let Some((name, e)) = report.errors.last() {
        let count = report.errors.len();
        let reason = match (zh, e) {
            (true, nokt_state::WorkflowError::Timeout) => "解码超时，已停止队列".to_owned(),
            (true, nokt_state::WorkflowError::SourceProtected) => "禁止覆盖原始照片".to_owned(),
            (true, nokt_state::WorkflowError::Metadata(_)) => {
                "EXIF 读取失败，可选“移除 EXIF”重试".to_owned()
            }
            _ => e.to_string(),
        };
        message += &format!(
            " · {} {count} · {reason} · {name}",
            if zh { "失败" } else { "Failed" }
        );
        for (name, e) in &report.errors {
            tracing::warn!("Export {name}: {e}");
        }
    } else if let Some(path) = report.written.first() {
        message += &format!(
            " · {}",
            if report.total == 1 {
                path.as_path()
            } else {
                path.parent().unwrap_or(path)
            }
            .display()
        );
    }
    notice(app, message, !report.errors.is_empty());
}
