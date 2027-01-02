use super::notice;
use super::preview::{ingest_background_decode_events, show_cached_preview};
use super::sync::sync_ui_from_state;
use super::{SharedSession, SharedState};
use crate::slint_ui::{
    AiSession, CropTools, Culling, CurveControls, DarkroomWindow, L10n, MaskControls, Theme,
};
use nokt_gpu::{DevelopPipeline, DisplayOptions, GpuContext, MaskOverlayMode, ViewportSession};
use nokt_state::{AppState, RenderStateSnapshot};
use nokt_types::{CompareBaseline, CompareMode, ImageDimensions};
use slint::ComponentHandle;
use std::error::Error;
use std::sync::{Arc, Mutex};
use tracing::{error, info};

fn display_options_for_snapshot(
    window: &DarkroomWindow,
    snapshot: &RenderStateSnapshot,
    hold_baseline: bool,
) -> DisplayOptions {
    let on_mask_tab =
        window.get_view_mode() == 0 && window.get_active_tab() == 3 && !window.get_cropping();
    let mask_overlay = if on_mask_tab && snapshot.active_mask_index.is_some() {
        if snapshot.show_mask_overlay {
            MaskOverlayMode::RubyOverlay
        } else {
            MaskOverlayMode::GuidesOnly
        }
    } else {
        MaskOverlayMode::Off
    };
    let (compare_mode, compare_baseline) = if hold_baseline || window.get_view_mode() == 1 {
        (CompareMode::After, CompareBaseline::Original)
    } else {
        (snapshot.compare_mode, snapshot.compare_baseline)
    };
    DisplayOptions {
        embedded_preview: snapshot.embedded_preview,
        compare_mode,
        compare_baseline,
        split_position: snapshot.split_position,
        active_mask_index: snapshot.active_mask_index,
        mask_overlay,
        clipping_warnings: window.get_show_clipping(),
    }
}

/// Single unified L5 canvas presentation entry point consuming `AppState::render_snapshot()`.
pub(super) fn present_render_snapshot(
    window: &DarkroomWindow,
    session_slot: &Arc<Mutex<Option<ViewportSession>>>,
    snapshot: &RenderStateSnapshot,
) {
    // A pinned photo retains the current Slint texture. Until the next source
    // replaces the session, no callback may repaint those textures as another photo.
    if !window.global::<Culling>().get_ready() {
        return;
    }
    let Ok(mut guard) = session_slot.lock() else {
        error!("GPU viewport session mutex poisoned");
        return;
    };
    let Some(session) = guard.as_mut() else {
        return;
    };

    session.set_lut(snapshot.active_lut.clone());

    let ai_ui = window.global::<AiSession>();
    let hold_baseline = ai_ui.get_hold_baseline() && snapshot.ai_base_params.is_some();
    let params = if hold_baseline {
        snapshot
            .ai_base_params
            .as_ref()
            .unwrap_or(&snapshot.effective_params)
    } else {
        &snapshot.effective_params
    };
    let display_options = display_options_for_snapshot(window, snapshot, hold_baseline);

    let editing = window.get_cropping();
    let mask_guides = window.get_active_tab() == 3
        && window.global::<MaskControls>().get_active_mask_index() >= 0
        && matches!(
            window.global::<MaskControls>().get_active_mask_kind(),
            0 | 1 | 3 | 4
        );
    let repair_guides =
        window.get_active_tab() == 4 && window.global::<crate::slint_ui::Retouch>().get_editing();
    let guides = !editing
        && window.get_view_mode() == 0
        && (mask_guides || repair_guides)
        && display_options.compare_mode == CompareMode::After
        && (params.geometry != Default::default() || params.crop != [0.; 4]);
    window.set_source_view(guides);
    let mut draft;
    let preview = if editing || guides {
        draft = params.clone();
        draft.geometry = if editing {
            window.global::<CropTools>().get_draft().into()
        } else {
            Default::default()
        };
        &draft
    } else {
        params
    };

    let ai_base = if hold_baseline || editing || guides {
        None
    } else {
        snapshot.ai_base_params.as_ref()
    };
    let frame = session.render_frame_with_baseline(preview, ai_base, display_options);

    let prev_fallback = ai_ui.get_baseline_fallback();
    if frame.ai_baseline_fallback != prev_fallback {
        ai_ui.set_baseline_fallback(frame.ai_baseline_fallback);
        if frame.ai_baseline_fallback {
            let zh = window.global::<L10n>().get_zh();
            notice(
                window,
                if zh {
                    "显存分配受限：AI 分屏已降级为“按住看基准”"
                } else {
                    "VRAM limit reached: AI split degraded to Hold Baseline"
                },
                true,
            );
        }
    }

    window.set_image_aspect(
        frame.preview_texture.width() as f32 / frame.preview_texture.height().max(1) as f32,
    );
    match slint::Image::try_from(frame.preview_texture) {
        Ok(image) => window.set_preview_image(image),
        Err(err) => error!("zero-copy preview texture import failed: {err}"),
    }
    present_histogram(window, frame.histogram_texture);
    match slint::Image::try_from(frame.curve_texture) {
        Ok(curve_img) => window.global::<CurveControls>().set_curve_image(curve_img),
        Err(err) => error!("zero-copy curve texture import failed: {err}"),
    }
}

fn present_histogram(window: &DarkroomWindow, texture: slint::wgpu_30::wgpu::Texture) {
    match slint::Image::try_from(texture) {
        Ok(image) => window.set_histogram_image(image),
        Err(err) => error!("zero-copy histogram texture import failed: {err}"),
    }
}

fn bind_histogram_theme(window: &DarkroomWindow, session_slot: &SharedSession) {
    let weak = window.as_weak();
    let session = Arc::downgrade(session_slot);
    window.global::<Theme>().on_scheme_changed(move |dark| {
        let (Some(app), Some(slot)) = (weak.upgrade(), session.upgrade()) else {
            return;
        };
        if let Ok(mut guard) = slot.lock()
            && let Some(viewport) = guard.as_mut()
            && let Some(texture) = viewport.set_light_histogram(!dark)
            && app.global::<Culling>().get_ready()
        {
            present_histogram(&app, texture);
        }
    });
}

pub(super) fn present_from_state(
    window: &DarkroomWindow,
    session_slot: &Arc<Mutex<Option<ViewportSession>>>,
    state: &AppState,
) {
    let snapshot = state.render_snapshot();
    present_render_snapshot(window, session_slot, &snapshot);
}

pub(super) fn sync_and_render(
    window: &DarkroomWindow,
    state: &AppState,
    session_slot: &Arc<Mutex<Option<ViewportSession>>>,
) {
    sync_ui_from_state(window, state);
    present_from_state(window, session_slot, state);
}

/// Keep driver compilation off Slint's event loop. A recreated
/// surface can only adopt the session created for its current shared device.
pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) -> Result<(), Box<dyn Error>> {
    bind_histogram_theme(window, session_slot);
    let weak = window.as_weak();
    let state = Arc::downgrade(state);
    let session = Arc::downgrade(session_slot);
    let mut generation = nokt_state::CancellationToken::new();
    window.window().set_rendering_notifier(move |event, api| {
        #[cfg(windows)]
        if matches!(event, slint::RenderingState::AfterRendering) {
            crate::startup::frame_ready();
        }
        if matches!(event, slint::RenderingState::RenderingTeardown) {
            generation.cancel();
            if let Some(slot) = session.upgrade()
                && let Ok(mut guard) = slot.lock()
            {
                guard.take();
            }
            return;
        }
        let (
            slint::RenderingState::RenderingSetup,
            slint::GraphicsAPI::WGPU30 { device, queue, .. },
            Some(app),
        ) = (event, api, weak.upgrade())
        else {
            return;
        };
        generation.cancel();
        generation = nokt_state::CancellationToken::new();
        let token = generation.clone();
        let (state, session, weak) = (state.clone(), session.clone(), weak.clone());
        let ctx = GpuContext::from_shared(device.clone(), queue.clone());
        app.set_gpu_starting(true);
        app.global::<Culling>().set_ready(false);
        let result = std::thread::Builder::new()
            .name("nokt-gpu-setup".into())
            .spawn(move || {
                let pipeline = Arc::new(DevelopPipeline::new(&ctx));
                if token.is_cancelled() {
                    return;
                }
                // Warm the shared session without rendering a frame before the first photo.
                let result = ViewportSession::new(
                    ctx,
                    pipeline,
                    ImageDimensions::new(1, 1),
                    &[Default::default()],
                );
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if token.is_cancelled() {
                        return;
                    }
                    app.set_gpu_starting(false);
                    let (Some(slot), Some(state)) = (session.upgrade(), state.upgrade()) else {
                        return;
                    };
                    match result {
                        Ok(viewport) => install_viewport(&app, &slot, &state, viewport),
                        Err(err) => notice(&app, err.to_string(), true),
                    }
                });
            });
        if let Err(err) = result {
            app.set_gpu_starting(false);
            notice(&app, err.to_string(), true);
        }
    })?;
    Ok(())
}

fn install_viewport(
    app: &DarkroomWindow,
    slot: &SharedSession,
    state: &SharedState,
    mut viewport: ViewportSession,
) {
    info!("Shared 16-bit GPU viewport ready");
    let _ = viewport.set_light_histogram(!app.global::<Theme>().get_dark());
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(viewport);
    }
    if let Ok(mut s) = state.lock() {
        show_cached_preview(app, &mut s, slot);
    }
    app.global::<crate::slint_ui::DisplayControls>()
        .invoke_refresh();
    ingest_background_decode_events(app, state, slot);
}
