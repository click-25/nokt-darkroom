use super::SharedState;
use crate::slint_ui::{DarkroomWindow, ExportConfig, ExportPresetRow, L10n};
use nokt_state::{
    AppState, ExportSettingsStore, builtin_export_presets, format_export_filename,
    format_export_summary,
};
use nokt_types::{
    EXPORT_PRESET_NAME_MAX_CHARS, ExportBitDepth, ExportColorSpace, ExportConflictPolicy,
    ExportFormat, ExportMetadataPolicy, ExportOptions, ExportResizeMode, ExportSettingsFile,
    ExportSharpening, UiLocale,
};
use slint::{ComponentHandle, ModelRc};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<ExportConfig>();
    let opts = state.export_options().clone().sanitized();
    let zh = state.locale() == UiLocale::ZhCn;

    ui.set_format(opts.format.index() as i32);
    ui.set_color_space(opts.color_space.index() as i32);
    ui.set_bit_depth(opts.bit_depth.index() as i32);
    ui.set_jpeg_quality(f32::from(opts.jpeg_quality));
    ui.set_resize_mode(opts.resize_mode.index() as i32);
    if !ui.get_resize_pixels_focused() {
        ui.set_resize_pixels(opts.resize_pixels.to_string().into());
    }
    if !ui.get_naming_template_focused() {
        ui.set_naming_template(opts.naming_template.clone().into());
    }
    ui.set_resize_percent(f32::from(opts.resize_percent));
    ui.set_dont_enlarge(opts.dont_enlarge);
    ui.set_sharpening(opts.sharpening.index() as i32);
    ui.set_metadata(opts.metadata.index() as i32);
    ui.set_conflict(opts.conflict.index() as i32);

    let stem = state
        .active_entry()
        .and_then(|e| e.path.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "DSC_0001".to_owned());
    let preview = format_export_filename(&opts.naming_template, &stem, 1, Some("20260501"), &opts);
    ui.set_preview_filename(preview.into());
    ui.set_summary_text(format_export_summary(&opts, zh).into());

    let mut rows = Vec::new();
    for preset in builtin_export_presets(zh) {
        let active = preset.options.clone().sanitized() == opts;
        rows.push(ExportPresetRow {
            id: preset.id.into(),
            name: preset.name.into(),
            builtin: true,
            active,
        });
    }
    for preset in &state.export_settings().user_presets {
        let active = preset.options.clone().sanitized() == opts;
        rows.push(ExportPresetRow {
            id: preset.id.clone().into(),
            name: preset.name.clone().into(),
            builtin: false,
            active,
        });
    }
    ui.set_presets(ModelRc::from(rows.as_slice()));
}

fn read_options_from_ui(window: &DarkroomWindow, fallback: &ExportOptions) -> ExportOptions {
    let ui = window.global::<ExportConfig>();
    let pixels = ui
        .get_resize_pixels()
        .trim()
        .parse::<u32>()
        .unwrap_or(fallback.resize_pixels);
    let template = ui.get_naming_template().to_string();
    ExportOptions {
        format: ExportFormat::from_index(ui.get_format().max(0) as usize)
            .unwrap_or(fallback.format),
        color_space: ExportColorSpace::from_index(ui.get_color_space().max(0) as usize)
            .unwrap_or(fallback.color_space),
        bit_depth: ExportBitDepth::from_index(ui.get_bit_depth().max(0) as usize)
            .unwrap_or(fallback.bit_depth),
        jpeg_quality: ui.get_jpeg_quality().round().clamp(50.0, 100.0) as u8,
        resize_mode: ExportResizeMode::from_index(ui.get_resize_mode().max(0) as usize)
            .unwrap_or(fallback.resize_mode),
        resize_pixels: pixels,
        resize_percent: ui.get_resize_percent().round().clamp(10.0, 100.0) as u8,
        dont_enlarge: ui.get_dont_enlarge(),
        sharpening: ExportSharpening::from_index(ui.get_sharpening().max(0) as usize)
            .unwrap_or(fallback.sharpening),
        metadata: ExportMetadataPolicy::from_index(ui.get_metadata().max(0) as usize)
            .unwrap_or(fallback.metadata),
        naming_template: template,
        conflict: ExportConflictPolicy::from_index(ui.get_conflict().max(0) as usize)
            .unwrap_or(fallback.conflict),
    }
    .sanitized()
}

#[derive(Clone)]
struct PersistState {
    seq: Arc<AtomicU64>,
    user_modified: Arc<AtomicBool>,
    save_lock: Arc<Mutex<()>>,
}

impl PersistState {
    fn new() -> Self {
        Self {
            seq: Arc::new(AtomicU64::new(0)),
            user_modified: Arc::new(AtomicBool::new(false)),
            save_lock: Arc::new(Mutex::new(())),
        }
    }

    fn persist_async(&self, weak: slint::Weak<DarkroomWindow>, file: ExportSettingsFile) {
        self.user_modified.store(true, Ordering::SeqCst);
        let ticket = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let seq = Arc::clone(&self.seq);
        let lock = Arc::clone(&self.save_lock);
        std::thread::spawn(move || {
            let Ok(_guard) = lock.lock() else {
                return;
            };
            // Skip stale snapshots superseded while waiting on an in-flight fsync.
            if seq.load(Ordering::SeqCst) != ticket {
                return;
            }
            let result = ExportSettingsStore::default_store().save(&file);
            let _ = weak.upgrade_in_event_loop(move |app| {
                if seq.load(Ordering::SeqCst) != ticket {
                    return;
                }
                if let Err(err) = result {
                    let ui = app.global::<ExportConfig>();
                    ui.set_status_is_error(true);
                    ui.set_status_text(err.to_string().into());
                }
            });
        });
    }
}

fn clear_dialog_status(app: &DarkroomWindow) {
    let ui = app.global::<ExportConfig>();
    ui.set_status_is_error(false);
    ui.set_status_text("".into());
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState) {
    let persist = PersistState::new();
    let dirty = Rc::new(Cell::new(false));
    if let Ok(s) = state.lock() {
        sync(window, &s);
    }

    // Load persisted `export.json` off the UI thread at startup.
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let modified = Arc::clone(&persist.user_modified);
        std::thread::spawn(move || {
            let loaded = ExportSettingsStore::default_store().load();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if modified.load(Ordering::SeqCst) {
                    return;
                }
                match loaded {
                    Ok(file) => {
                        if let Ok(mut s) = st.lock() {
                            s.set_export_settings(file);
                            sync(&app, &s);
                        }
                    }
                    Err(err) => {
                        tracing::warn!("Failed to load export.json: {err}");
                    }
                }
            });
        });
    }

    let ui = window.global::<ExportConfig>();
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let modified = Arc::clone(&persist.user_modified);
        let dirty_flag = Rc::clone(&dirty);
        ui.on_options_preview(move || {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            let next = read_options_from_ui(&app, s.export_options());
            s.set_export_options(next);
            modified.store(true, Ordering::SeqCst);
            dirty_flag.set(true);
            clear_dialog_status(&app);
            sync(&app, &s);
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let p = persist.clone();
        let dirty_flag = Rc::clone(&dirty);
        ui.on_options_commit(move || {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            let next = read_options_from_ui(&app, s.export_options());
            s.set_export_options(next);
            let snapshot = s.export_settings().clone();
            dirty_flag.set(false);
            clear_dialog_status(&app);
            sync(&app, &s);
            drop(s);
            p.persist_async(weak.clone(), snapshot);
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        ui.on_dialog_opened(move || {
            let Some(app) = weak.upgrade() else { return };
            let cfg = app.global::<ExportConfig>();
            cfg.set_resize_pixels_focused(false);
            cfg.set_naming_template_focused(false);
            clear_dialog_status(&app);
            if let Ok(s) = st.lock() {
                sync(&app, &s);
            }
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let p = persist.clone();
        let dirty_flag = Rc::clone(&dirty);
        ui.on_dialog_closed(move || {
            let Some(app) = weak.upgrade() else { return };
            let cfg = app.global::<ExportConfig>();
            cfg.set_resize_pixels_focused(false);
            cfg.set_naming_template_focused(false);
            clear_dialog_status(&app);
            let snapshot = if let Ok(mut s) = st.lock() {
                let pending = dirty_flag.replace(false);
                if pending {
                    let next = read_options_from_ui(&app, s.export_options());
                    s.set_export_options(next);
                }
                sync(&app, &s);
                pending.then(|| s.export_settings().clone())
            } else {
                None
            };
            if let Some(file) = snapshot {
                p.persist_async(weak.clone(), file);
            }
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let p = persist.clone();
        let dirty_flag = Rc::clone(&dirty);
        ui.on_apply_preset(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            let zh = app.global::<L10n>().get_zh();
            if !s.apply_export_preset(id.as_str(), zh) {
                return;
            }
            let snapshot = s.export_settings().clone();
            let cfg = app.global::<ExportConfig>();
            cfg.set_resize_pixels_focused(false);
            cfg.set_naming_template_focused(false);
            dirty_flag.set(false);
            clear_dialog_status(&app);
            sync(&app, &s);
            drop(s);
            p.persist_async(weak.clone(), snapshot);
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let p = persist.clone();
        let dirty_flag = Rc::clone(&dirty);
        ui.on_save_preset(move |name| {
            let Some(app) = weak.upgrade() else { return };
            let cleaned: String = name
                .trim()
                .chars()
                .take(EXPORT_PRESET_NAME_MAX_CHARS)
                .collect();
            if cleaned.is_empty() {
                return;
            }
            let Ok(mut s) = st.lock() else { return };
            let zh = app.global::<L10n>().get_zh();
            let opts = read_options_from_ui(&app, s.export_options());
            s.set_export_options(opts.clone());
            if !s.save_export_preset(cleaned.clone(), opts) {
                return;
            }
            let snapshot = s.export_settings().clone();
            dirty_flag.set(false);
            sync(&app, &s);
            drop(s);
            let cfg = app.global::<ExportConfig>();
            cfg.set_status_is_error(false);
            cfg.set_status_text(
                if zh {
                    format!("已保存导出预设「{cleaned}」")
                } else {
                    format!("Saved export preset “{cleaned}”")
                }
                .into(),
            );
            p.persist_async(weak.clone(), snapshot);
        });
    }

    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let p = persist.clone();
        ui.on_delete_preset(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            if !s.delete_export_preset(id.as_str()) {
                return;
            }
            let snapshot = s.export_settings().clone();
            sync(&app, &s);
            drop(s);
            p.persist_async(weak.clone(), snapshot);
        });
    }
}
