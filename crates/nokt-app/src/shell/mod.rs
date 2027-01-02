#![forbid(unsafe_code)]

mod adjustments;
mod ai;
mod browser;
mod culling;
mod desktop;
mod export;
mod export_config;
mod geometry;
mod grading;
mod lut;
mod masks;
mod monitor;
mod navigation;
mod open;
mod presets;
mod preview;
mod rendering;
mod retouch;
mod shortcuts;
mod studio;
mod sync;
mod sync_dialog;
mod thumbnails;

use crate::slint_ui::{DarkroomWindow, L10n};
use nokt_gpu::ViewportSession;
use nokt_state::AppState;
use preview::ingest_background_decode_events;
use slint::ComponentHandle;
use std::error::Error;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use sync::sync_ui_from_state;
use thumbnails::sync_browser_views;

type SharedState = Arc<Mutex<AppState>>;
type SharedSession = Arc<Mutex<Option<ViewportSession>>>;
type ActiveTask = Rc<std::cell::RefCell<nokt_state::CancellationToken>>;

fn notice(app: &DarkroomWindow, text: impl Into<slint::SharedString>, error: bool) {
    app.set_notice_is_error(error);
    app.set_notice_text(text.into());
}

// Decoder and AI workers must not keep their own AppState alive after the window closes.
fn create_state(
    window: &DarkroomWindow,
    session: &SharedSession,
    ai_tracker: &ai::SharedAiTracker,
) -> SharedState {
    Arc::new_cyclic(|state: &std::sync::Weak<Mutex<AppState>>| {
        let state = state.clone();
        let window = window.as_weak();
        let session = Arc::clone(session);
        let tracker = Arc::clone(ai_tracker);
        Mutex::new(AppState::with_default_wakeup(Arc::new(move || {
            let state = state.clone();
            let session = Arc::clone(&session);
            let tracker = Arc::clone(&tracker);
            let _ = window.upgrade_in_event_loop(move |app| {
                if let Some(state) = state.upgrade() {
                    ingest_background_decode_events(&app, &state, &session);
                    ai::ingest_ai_events(&app, &state, &session, &tracker);
                }
            });
        })))
    })
}

fn create_window() -> Result<DarkroomWindow, slint::PlatformError> {
    let mut wgpu_settings = slint::wgpu_30::WGPUSettings::default();
    // Slint raises resolution/buffer limits via `using_resolution(adapter.limits())`, so
    // `downlevel_defaults()` preserves full 16K textures on modern GPUs while avoiding startup
    // failures on older or low-VRAM adapters.
    wgpu_settings.device_required_limits = slint::wgpu_30::wgpu::Limits::downlevel_defaults();
    wgpu_settings.power_preference = slint::wgpu_30::wgpu::PowerPreference::HighPerformance;
    let backend = slint::BackendSelector::new()
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::Automatic(wgpu_settings));
    #[cfg(target_os = "windows")]
    let backend = {
        use slint::winit_030::winit::platform::windows::{
            CornerPreference, WindowAttributesExtWindows,
        };
        backend.with_winit_window_attributes_hook(|attributes| {
            if crate::startup::uses_hwnd() {
                return attributes
                    .with_transparent(false)
                    .with_corner_preference(CornerPreference::Round);
            }
            attributes
                .with_transparent(true)
                .with_corner_preference(CornerPreference::DoNotRound)
        })
    };
    backend.select()?;

    let window = DarkroomWindow::new()?;
    window.set_integrated_titlebar(cfg!(target_os = "windows"));
    Ok(window)
}

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let preferences = nokt_state::desktop::Store::start()?;
    let window = create_window()?;
    let session_slot: Arc<Mutex<Option<ViewportSession>>> = Arc::new(Mutex::new(None));
    let ai_tracker = ai::create_tracker();
    let state = create_state(&window, &session_slot, &ai_tracker);

    if let Ok(mut guard) = state.lock() {
        sync_browser_views(&window, &mut guard);
        sync_ui_from_state(&window, &guard);
        if guard.active_entry().is_some() {
            window.set_decode_stage(2);
        }
    }

    let task = Rc::new(std::cell::RefCell::new(nokt_state::CancellationToken::new()));
    rendering::bind(&window, &state, &session_slot)?;
    shortcuts::bind(&window, &state, &session_slot);
    ai::bind(&window, &state, &session_slot, &ai_tracker);
    let _monitor_timer = monitor::bind(&window, &state, &session_slot)?;
    adjustments::bind(&window, &state, &session_slot);
    retouch::bind(&window, &state, &session_slot);
    masks::bind(&window, &state, &session_slot);
    grading::bind(&window, &state, &session_slot);
    lut::bind(&window, &state, &session_slot);
    studio::bind(&window, &state, &session_slot);
    presets::bind(&window, &state, &session_slot);
    sync_dialog::bind(&window, &state, &session_slot, &task);
    navigation::bind(&window, &state, &session_slot);
    browser::bind(&window, &state, &session_slot);
    let weak = window.as_weak();
    state
        .lock()
        .map_err(|_| "State unavailable")?
        .start_metadata(move |generation, text| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                if app.get_metadata_generation() == generation {
                    app.global::<crate::slint_ui::Studio>()
                        .set_exif(text.into());
                }
            });
        })?;
    let workspaces = open::bind(&window, &state, &session_slot)?;
    culling::bind(&window, &state, &session_slot, &task);
    geometry::bind(&window, &state, &session_slot);
    export_config::bind(&window, &state);
    export::bind(&window, &state, &session_slot, &task);
    let writer = bind_photo_storage(&window, &state)?;
    let desktop = desktop::Session::bind(&window, preferences);
    let result = window.run();
    let preferences_saved = desktop.finish(&window);
    let saved = workspaces.finish(&window, &state);
    task.borrow().cancel();
    if let Ok(mut s) = state.lock() {
        s.shutdown_ai();
        s.stop_writer();
    }
    writer.join().map_err(|_| "Save worker stopped")?;
    saved.map_err(|_| "Workspace worker stopped")?;
    preferences_saved.map_err(|_| "Desktop worker stopped")?;
    result?;
    Ok(())
}

fn bind_photo_storage(
    window: &DarkroomWindow,
    state: &SharedState,
) -> Result<std::thread::JoinHandle<()>, Box<dyn Error>> {
    let weak = window.as_weak();
    let writer = state
        .lock()
        .map_err(|_| "State unavailable")?
        .start_writer(move |result| {
            let _ = weak.upgrade_in_event_loop(move |app| match result {
                Ok(()) => notice(&app, app.global::<L10n>().get_msg_sidecar_saved(), false),
                Err(e) => notice(&app, e, true),
            });
        })?;
    {
        let st = state.clone();
        let weak = window.as_weak();
        window.on_save_sidecar_requested(move || {
            if let Ok(s) = st.lock() {
                let has_unapplied_ai = s.render_snapshot().has_active_ai_proposal;
                s.save_now();
                if has_unapplied_ai && let Some(app) = weak.upgrade() {
                    let zh = app.global::<L10n>().get_zh();
                    notice(
                        &app,
                        if zh {
                            "已保存已提交参数（未应用的 AI 预览不会写入侧车）"
                        } else {
                            "Saved committed edits (unapplied AI preview excluded)"
                        },
                        false,
                    );
                }
            }
        });
        let st = state.clone();
        window.on_load_original(move || {
            if let Ok(s) = st.lock() {
                s.request_original();
            }
        });
    }
    Ok(writer)
}
