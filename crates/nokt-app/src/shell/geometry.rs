use super::rendering::{present_from_state, sync_and_render};
use super::{SharedSession, SharedState};
use crate::slint_ui::{Correction, CropBox, CropTools, DarkroomWindow, L10n};
use nokt_color::crop::{CropDraft, CropHandle, CropHistory, CropRect};
use slint::ComponentHandle;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

type SharedCropHistory = Arc<Mutex<CropHistory>>;

impl From<CropBox> for CropRect {
    fn from(b: CropBox) -> Self {
        Self::normalized(b.left, b.top, b.right, b.bottom)
    }
}

impl From<CropRect> for CropBox {
    fn from(r: CropRect) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

impl From<nokt_types::Geometry> for Correction {
    fn from(g: nokt_types::Geometry) -> Self {
        let [a, b, c, factor] = g.lens;
        let [[vr, cr, br], [vb, cb, bb]] = g.lens_tca;
        let [k1, k2, k3] = g.lens_falloff;
        Self {
            turns: g.turns.into(),
            flip_x: g.flip_x,
            flip_y: g.flip_y,
            degrees: g.angle,
            horizontal: g.horizontal,
            vertical: g.vertical,
            distortion: g.distortion,
            a,
            b,
            c,
            factor,
            vr,
            cr,
            br,
            vb,
            cb,
            bb,
            k1,
            k2,
            k3,
        }
    }
}

impl From<Correction> for nokt_types::Geometry {
    fn from(g: Correction) -> Self {
        Self {
            turns: g.turns as u8,
            flip_x: g.flip_x,
            flip_y: g.flip_y,
            angle: g.degrees,
            horizontal: g.horizontal,
            vertical: g.vertical,
            distortion: g.distortion,
            lens: [g.a, g.b, g.c, g.factor],
            lens_tca: [[g.vr, g.cr, g.br], [g.vb, g.cb, g.bb]],
            lens_falloff: [g.k1, g.k2, g.k3],
        }
        .clamped()
    }
}

fn capture_draft(app: &DarkroomWindow) -> CropDraft {
    let tools = app.global::<CropTools>();
    CropDraft {
        frame: CropRect::normalized(
            tools.get_ax(),
            tools.get_ay(),
            tools.get_bx(),
            tools.get_by(),
        ),
        ratio: tools.get_ratio(),
        ratio_preset: tools.get_ratio_preset(),
        ratio_base: tools.get_ratio_base().into(),
        custom_w: tools.get_custom_w().into(),
        custom_h: tools.get_custom_h().into(),
        geometry: tools.get_draft().into(),
    }
}

fn sync_history_flags(app: &DarkroomWindow, history: &CropHistory) {
    let tools = app.global::<CropTools>();
    tools.set_can_undo(history.can_undo());
    tools.set_can_redo(history.can_redo());
}

fn push_draft(app: &DarkroomWindow, history_slot: &SharedCropHistory) {
    if let Ok(mut hist) = history_slot.lock() {
        hist.push(capture_draft(app));
        sync_history_flags(app, &hist);
    }
}

fn apply_draft(app: &DarkroomWindow, snap: &CropDraft) {
    let tools = app.global::<CropTools>();
    tools.set_ax(snap.frame.left);
    tools.set_ay(snap.frame.top);
    tools.set_bx(snap.frame.right);
    tools.set_by(snap.frame.bottom);
    tools.set_ratio(snap.ratio);
    tools.set_ratio_preset(snap.ratio_preset);
    tools.set_ratio_base(snap.ratio_base.into());
    tools.set_draft(snap.geometry.into());
    tools.set_custom_w(snap.custom_w.as_str().into());
    tools.set_custom_h(snap.custom_h.as_str().into());
    tools.invoke_preview_geometry();
}

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    let history: SharedCropHistory = Arc::new(Mutex::new(CropHistory::default()));
    let tools = window.global::<CropTools>();

    let st = state.clone();
    let weak = window.as_weak();
    let sessions = session_slot.clone();
    let hist = history.clone();
    tools.on_crop_set(move |l, t, r, b| {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            if let Ok(mut h) = hist.lock() {
                h.clear();
                sync_history_flags(&app, &h);
            }
            s.set_interactive_gesture_active(false);
            s.set_framing([l, t, r, b], app.global::<CropTools>().get_draft().into());
            app.invoke_fit();
            sync_and_render(&app, &s, &sessions);
        }
    });

    let st = state.clone();
    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_begin_geometry(move || {
        if let Some(app) = weak.upgrade() {
            let tools = app.global::<CropTools>();
            if let Ok(mut s) = st.lock() {
                s.set_interactive_gesture_active(true);
                tools.set_draft(s.live_params().geometry.into());
                super::ai::sync_session(&app, &s);
            }
            if let Ok(mut h) = hist.lock() {
                h.reset(capture_draft(&app));
                sync_history_flags(&app, &h);
            }
            tools.invoke_preview_geometry();
        }
    });

    let st = state.clone();
    let weak = window.as_weak();
    let sessions = session_slot.clone();
    tools.on_preview_geometry(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.try_lock()
        {
            let cropping = app.get_cropping();
            if s.interactive_gesture_active() != cropping {
                s.set_interactive_gesture_active(cropping);
                super::ai::sync_session(&app, &s);
            }
            present_from_state(&app, &sessions, &s);
        }
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_straighten(move |dx, dy| {
        if let Some(app) = weak.upgrade() {
            let tools = app.global::<CropTools>();
            let mut g = tools.get_draft();
            g.degrees = nokt_color::geometry::straighten(g.clone().into(), dx, dy);
            tools.set_draft(g);
            tools.invoke_preview_geometry();
            push_draft(&app, &hist);
        }
    });

    bind_crop_tools(window, &history);
    bind_lens(window, state, &history);
}

fn bind_crop_tools(window: &DarkroomWindow, history: &SharedCropHistory) {
    let tools = window.global::<CropTools>();
    tools.on_hit_test(|left, top, right, bottom, mx, my| {
        nokt_color::crop::hit_test(left, top, right, bottom, mx, my).map_or(0, |h| h as i32)
    });
    tools.on_drag_handle(|initial, handle_id, du, dv, ratio, image_aspect| {
        let rect = CropRect::from(initial);
        match CropHandle::from_id(handle_id) {
            Some(handle) => {
                nokt_color::crop::drag_handle(rect, handle, du, dv, ratio, image_aspect).into()
            }
            None => rect.into(),
        }
    });
    tools.on_redraw(|su, sv, cu, cv, ratio, image_aspect| {
        nokt_color::crop::redraw_live(su, sv, cu, cv, ratio, image_aspect).into()
    });
    tools.on_fit_ratio(|base, ratio, image_aspect| {
        nokt_color::crop::fit_aspect_ratio(base.into(), ratio, image_aspect).into()
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_apply_custom_ratio(move |w_text, h_text| {
        let Some(app) = weak.upgrade() else {
            return false;
        };
        let Some((ratio, pw, ph)) = nokt_color::crop::parse_custom_ratio(&w_text, &h_text) else {
            return false;
        };
        let tools = app.global::<CropTools>();
        tools.set_custom_w(nokt_color::crop::format_ratio_part(pw).into());
        tools.set_custom_h(nokt_color::crop::format_ratio_part(ph).into());
        tools.set_ratio(ratio);
        tools.set_ratio_preset(8);
        let fitted = nokt_color::crop::fit_aspect_ratio(
            tools.get_ratio_base().into(),
            ratio,
            app.get_image_aspect(),
        );
        tools.set_ax(fitted.left);
        tools.set_ay(fitted.top);
        tools.set_bx(fitted.right);
        tools.set_by(fitted.bottom);
        push_draft(&app, &hist);
        true
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_commit_draft(move || {
        if let Some(app) = weak.upgrade() {
            push_draft(&app, &hist);
        }
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_clear_history(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut h) = hist.lock()
        {
            h.clear();
            sync_history_flags(&app, &h);
        }
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_undo(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut h) = hist.lock()
            && let Some(snap) = h.undo().cloned()
        {
            sync_history_flags(&app, &h);
            apply_draft(&app, &snap);
        }
    });

    let weak = window.as_weak();
    let hist = history.clone();
    tools.on_redo(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut h) = hist.lock()
            && let Some(snap) = h.redo().cloned()
        {
            sync_history_flags(&app, &h);
            apply_draft(&app, &snap);
        }
    });
}

fn bind_lens(window: &DarkroomWindow, state: &SharedState, history: &SharedCropHistory) {
    let weak = window.as_weak();
    let st = state.clone();
    let hist = history.clone();
    let seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
    window
        .global::<CropTools>()
        .on_lens_requested(move |custom| {
            let Some(app) = weak.upgrade() else { return };
            let Some(path) = st
                .lock()
                .ok()
                .and_then(|s| s.active_entry().map(|e| e.path.clone()))
            else {
                return;
            };
            let zh = app.global::<L10n>().get_zh();
            let ticket = seq.fetch_add(1, Ordering::Relaxed) + 1;
            let seq = seq.clone();
            let weak = app.as_weak();
            let st = st.clone();
            let hist = hist.clone();
            let _ = slint::spawn_local(async move {
                let xml = if custom {
                    let Some(file) = rfd::AsyncFileDialog::new()
                        .add_filter("Lensfun XML", &["xml"])
                        .pick_file()
                        .await
                    else {
                        return;
                    };
                    Some(file.path().to_owned())
                } else {
                    None
                };

                std::thread::spawn(move || {
                    let result = nokt_state::lens_calibration(&path, xml.as_deref());

                    let _ = weak.upgrade_in_event_loop(move |app| {
                        if seq.load(Ordering::Relaxed) != ticket {
                            return;
                        }
                        if !app.get_cropping()
                            || st
                                .lock()
                                .ok()
                                .is_none_or(|s| s.active_entry().is_none_or(|e| e.path != path))
                        {
                            return;
                        }
                        let tools = app.global::<CropTools>();
                        match result {
                            Ok(Some(profile)) => {
                                let [[vr, cr, br], [vb, cb, bb]] = profile.tca;
                                let [k1, k2, k3] = profile.falloff;
                                tools.set_draft(Correction {
                                    a: profile.k1,
                                    b: profile.k2,
                                    c: profile.k3,
                                    factor: profile.crop_ratio,
                                    vr,
                                    cr,
                                    br,
                                    vb,
                                    cb,
                                    bb,
                                    k1,
                                    k2,
                                    k3,
                                    ..tools.get_draft()
                                });
                                tools.set_lens_status("".into());
                                tools.invoke_preview_geometry();
                                push_draft(&app, &hist);
                            }
                            Ok(None) => tools.set_lens_status(
                                if zh {
                                    "未找到匹配项，保留现有校正"
                                } else {
                                    "No match · settings unchanged"
                                }
                                .into(),
                            ),
                            Err(e) => tools.set_lens_status(e.to_string().into()),
                        }
                    });
                });
            });
        });
}
