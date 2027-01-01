//! Slint adapters for finishing sliders and the two source-space repair handles.
use super::rendering::{present_from_state, sync_and_render};
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, RepairPin, Retouch};
use nokt_state::{AppState, RepairHandle};
use nokt_types::{CompareMode, MAX_REPAIR_SPOTS, RepairMode, RepairSpot};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use std::sync::Arc;

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let p = state.live_params();
    let ui = window.global::<Retouch>();
    ui.set_vignette_midpoint(p.vignette_shape.midpoint);
    ui.set_vignette_feather(p.vignette_shape.feather);
    ui.set_vignette_roundness(p.vignette_shape.roundness);
    ui.set_grain_amount(p.grain.amount);
    ui.set_grain_size(p.grain.size);
    ui.set_grain_roughness(p.grain.roughness);
    ui.set_defringe_purple(p.defringe.purple);
    ui.set_defringe_green(p.defringe.green);
    ui.set_capacity(MAX_REPAIR_SPOTS as i32);
    ui.set_ready(state.is_active_linear_ready());
    ui.set_comparing(state.compare_mode() != CompareMode::After);
    let photo = state
        .active_entry()
        .map(|e| e.id.as_u64().to_string())
        .unwrap_or_default();
    if ui.get_photo_key().as_str() != photo {
        ui.set_photo_key(photo.into());
        ui.set_selected(-1);
        ui.set_editing(false);
    }
    sync_pins(window, state);
}

fn sync_pins(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<Retouch>();
    let spots = &state.live_params().repairs;
    if let Some(s) = usize::try_from(ui.get_selected())
        .ok()
        .and_then(|i| spots.get(i))
    {
        ui.set_radius(s.radius * 100.);
        ui.set_opacity(s.opacity);
        ui.set_feather(s.feather);
        ui.set_clone_mode(s.mode == RepairMode::Clone);
    } else {
        ui.set_selected(-1);
    }
    let pins = ui.get_pins();
    let pin = |s: &RepairSpot| RepairPin {
        cx: s.center[0],
        cy: s.center[1],
        sx: s.source[0],
        sy: s.source[1],
        radius: s.radius,
    };
    if pins.row_count() != spots.len() || !pins.iter().eq(spots.iter().map(pin)) {
        ui.set_pins(ModelRc::from(Rc::new(VecModel::from(
            spots.iter().map(pin).collect::<Vec<_>>(),
        ))));
    }
}

fn style(window: &DarkroomWindow) -> RepairSpot {
    let ui = window.global::<Retouch>();
    RepairSpot {
        radius: ui.get_radius() * 0.01,
        feather: ui.get_feather(),
        opacity: ui.get_opacity(),
        mode: if ui.get_clone_mode() {
            RepairMode::Clone
        } else {
            RepairMode::Heal
        },
        ..Default::default()
    }
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session: &SharedSession) {
    let ui = window.global::<Retouch>();
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    ui.on_refresh(move || {
        if let (Some(app), Ok(s)) = (weak.upgrade(), shared.lock()) {
            present_from_state(&app, &gpu, &s);
        }
    });

    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    ui.on_begin(move |x, y, aspect, hit| {
        let (Some(app), Ok(mut s)) = (weak.upgrade(), shared.lock()) else {
            return -1;
        };
        let ui = app.global::<Retouch>();
        let active = usize::try_from(ui.get_selected()).ok();
        let draft = RepairSpot {
            center: [x, y],
            ..style(&app)
        };
        let Some(handle) = s.begin_repair(active, draft, aspect, hit) else {
            return -1;
        };
        ui.set_selected(handle.index as i32);
        s.set_interactive_gesture_active(true);
        sync_and_render(&app, &s, &gpu);
        i32::from(handle.source)
    });

    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    ui.on_move_pin(move |source, x, y| {
        if let (Some(app), Ok(mut s)) = (weak.upgrade(), shared.lock())
            && let Ok(index) = usize::try_from(app.global::<Retouch>().get_selected())
        {
            s.move_repair_live(RepairHandle { index, source }, [x, y]);
            sync_pins(&app, &s);
            present_from_state(&app, &gpu, &s);
        }
    });
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    ui.on_style_changed(move || {
        if let (Some(app), Ok(mut s)) = (weak.upgrade(), shared.lock())
            && let Ok(index) = usize::try_from(app.global::<Retouch>().get_selected())
        {
            s.set_interactive_gesture_active(true);
            s.set_repair_style_live(index, style(&app));
            sync_and_render(&app, &s, &gpu);
        }
    });
    let weak = window.as_weak();
    let shared = Arc::clone(state);
    let gpu = Arc::clone(session);
    ui.on_remove_spot(move || {
        if let (Some(app), Ok(mut s)) = (weak.upgrade(), shared.lock())
            && let Ok(index) = usize::try_from(app.global::<Retouch>().get_selected())
        {
            s.remove_repair(index);
            app.global::<Retouch>().set_selected(-1);
            sync_and_render(&app, &s, &gpu);
        }
    });
}
