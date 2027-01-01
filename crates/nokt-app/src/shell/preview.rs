use super::notice;
use super::rendering::{present_from_state, present_render_snapshot};
use super::sync::sync_ui_from_state;
use super::thumbnails::{patch_ready_thumbnails, sync_browser_views};
use crate::slint_ui::{Culling, DarkroomWindow};
use nokt_gpu::ViewportSession;
use nokt_state::{AppState, DecodeEvent, LinearImageF16, ViewportPreview};
use slint::ComponentHandle;
use std::sync::{Arc, Mutex};
use tracing::{error, info, warn};

fn prepare_preview(
    window: &DarkroomWindow,
    state: &AppState,
    session_slot: &super::SharedSession,
    image: Arc<LinearImageF16>,
    linear: bool,
) -> Option<ViewportPreview> {
    let limit = session_slot
        .lock()
        .ok()?
        .as_ref()?
        .max_texture_dimension_2d();
    match state.prepare_viewport_preview(image, limit, linear) {
        Ok(preview) => preview,
        Err(err) => {
            window.set_full_pending(false);
            window.set_decode_stage(0);
            notice(window, err.to_string(), true);
            None
        }
    }
}

fn upload_preview_to_vram(
    window: &DarkroomWindow,
    session_slot: &super::SharedSession,
    frame: &ViewportPreview,
) -> bool {
    let Ok(mut guard) = session_slot.lock() else {
        return false;
    };
    let Some(session) = guard.as_mut() else {
        return false;
    };
    let limit = session.max_texture_dimension_2d();
    let active = &frame.image;
    let dimensions = active.dimensions;
    match session.replace_source_image(dimensions, &active.pixels) {
        Ok(()) => {
            window.global::<Culling>().set_ready(true);
            window.set_resolution_text(
                format!("{} × {}", frame.source.width, frame.source.height).into(),
            );
            window.set_image_aspect(dimensions.width as f32 / (dimensions.height.max(1) as f32));
            if frame.source != dimensions {
                let zh = window.global::<crate::slint_ui::L10n>().get_zh();
                notice(
                    window,
                    if zh {
                        format!("画布已按当前显卡纹理上限（{limit} px）降采样显示")
                    } else {
                        format!("Viewport scaled to GPU texture limit ({limit} px)")
                    },
                    false,
                );
            }
            true
        }
        Err(err) => {
            error!("Failed to upload decoded image to VRAM: {err}");
            notice(window, err.to_string(), true);
            false
        }
    }
}

pub(super) fn activate_selected_photo(
    window: &DarkroomWindow,
    state: &mut AppState,
    session_slot: &Arc<Mutex<Option<ViewportSession>>>,
) {
    state.set_interactive_gesture_active(false);
    window.global::<Culling>().set_ready(false);
    window.set_preview_image(Default::default());
    window.set_histogram_image(Default::default());
    super::studio::metadata(window, state);
    super::export_config::sync(window, state);
    window.invoke_fit();
    window.set_cropping(false);
    window.set_notice_text("".into());
    sync_browser_views(window, state);
    sync_ui_from_state(window, state);

    show_cached_preview(window, state, session_slot);
}

// The decoder may finish while the shared render pipeline is still compiling.
pub(super) fn show_cached_preview(
    window: &DarkroomWindow,
    state: &mut AppState,
    session_slot: &super::SharedSession,
) {
    if let Some(cached) = state.active_cached_preview() {
        let linear_ready = state.is_active_linear_ready();
        window.set_decode_stage(if linear_ready { 0 } else { 1 });
        if let Some(frame) = prepare_preview(window, state, session_slot, cached, linear_ready)
            && upload_preview_to_vram(window, session_slot, &frame)
        {
            present_from_state(window, session_slot, state);
        }
    } else if state.active_entry().is_some() {
        window.set_decode_stage(2);
    } else {
        window.set_decode_stage(0);
        window.set_resolution_text(Default::default());
    }
}

pub(super) fn ingest_background_decode_events(
    window: &DarkroomWindow,
    state: &Arc<Mutex<AppState>>,
    session_slot: &Arc<Mutex<Option<ViewportSession>>>,
) {
    let (events, fitted, render_snapshot) = {
        let Ok(mut s) = state.lock() else {
            return;
        };
        let thumb_events = s.poll_thumbnail_events();
        if !thumb_events.is_empty() {
            patch_ready_thumbnails(window, &s, &thumb_events);
        }

        let evs = s.poll_decode_events();
        let fitted = s.take_viewport_preview();
        if evs.is_empty() && fitted.is_none() {
            return;
        }
        sync_ui_from_state(window, &s);
        (evs, fitted, s.render_snapshot())
    };

    let mut latest_image = None;
    let mut saw_linear = false;
    let mut saw_preview = false;
    let mut last_error: Option<String> = None;

    for ev in events {
        match ev {
            DecodeEvent::EmbeddedPreviewReady { image, .. } => {
                info!(
                    "Fast-lane embedded preview ready: {}x{}",
                    image.dimensions.width, image.dimensions.height
                );
                if !saw_linear {
                    latest_image = Some(image);
                }
                saw_preview = true;
            }
            DecodeEvent::ScreenLinearReady { image, .. } => {
                info!(
                    "Slow-lane 16-bit linear ready: {}x{} (as_shot={:?}K)",
                    image.dimensions.width, image.dimensions.height, image.as_shot_temperature_k
                );
                latest_image = Some(image);
                saw_linear = true;
                last_error = None;
            }
            DecodeEvent::Failed { error, .. } => {
                warn!("Background decode failed: {error}");
                last_error = Some(error);
            }
        }
    }

    if !window.get_gpu_starting() {
        let frame = if let Some(img) = latest_image {
            let Ok(s) = state.lock() else {
                return;
            };
            let frame = prepare_preview(window, &s, session_slot, img, saw_linear);
            if frame.is_none() && last_error.is_none() {
                return;
            }
            frame
        } else {
            fitted
        };
        if let Some(frame) = frame {
            if !upload_preview_to_vram(window, session_slot, &frame) {
                window.set_full_pending(false);
                window.set_decode_stage(0);
                return;
            }
            saw_linear = frame.linear;
            saw_preview = !saw_linear;
            present_render_snapshot(window, session_slot, &render_snapshot);
        }
    }

    if window.get_full_pending() && (saw_linear || last_error.is_some()) {
        window.set_full_pending(false);
        window.set_actual(saw_linear);
    }
    if saw_linear {
        window.set_decode_stage(0);
        if window.get_notice_is_error() {
            window.set_notice_text("".into());
        }
    } else if let Some(err) = last_error {
        window.set_decode_stage(0);
        window.set_notice_is_error(true);
        if window.global::<crate::slint_ui::Workspaces>().get_offline() {
            window.set_notice_text(
                if window.global::<crate::slint_ui::L10n>().get_zh() {
                    "这张照片暂时没有可用的离线预览，请插回原卡。"
                } else {
                    "Offline preview unavailable. Reconnect the original card."
                }
                .into(),
            );
        } else {
            window.set_notice_text(err.into());
        }
    } else if saw_preview {
        window.set_decode_stage(1);
    }
}
