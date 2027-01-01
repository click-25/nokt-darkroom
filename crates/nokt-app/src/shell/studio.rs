use super::*;
use crate::slint_ui::{Knot, SnapshotRow, Studio};
use rendering::sync_and_render;
use slint::{Model, ModelRc, SharedString};

pub(super) fn metadata(w: &DarkroomWindow, s: &AppState) {
    let ui = w.global::<Studio>();
    ui.set_dropper(false);
    ui.set_exif("".into());
    w.set_metadata_generation(w.get_metadata_generation().wrapping_add(1));
    if let Some(cached) = s.offline_metadata() {
        ui.set_exif(cached.into());
    } else if let Some(entry) = s.active_entry() {
        s.request_metadata(entry.path.clone(), w.get_metadata_generation());
    }
}

fn curve_path(samples: impl IntoIterator<Item = f32>) -> SharedString {
    use std::fmt::Write;

    // Keep the 256 LUT positions in SVG coordinates, with zero at the bottom.
    let mut path = String::with_capacity(3072);
    for (x, value) in samples.into_iter().enumerate() {
        let command = if x == 0 { 'M' } else { 'L' };
        let y = (1.0 - value) * 255.0;
        if write!(path, "{command}{x} {y:.3}").is_err() {
            return SharedString::default();
        }
    }
    path.into()
}

fn sync_channel(w: &DarkroomWindow, s: &AppState) {
    let ui = w.global::<Studio>();
    let p = s.live_params();
    if ui.get_channel() == 0 {
        let points = s.master_curve_points();
        let samples = if p.master_curve.len() >= 2 {
            nokt_color::ToneCurve::from_points(
                points
                    .iter()
                    .map(|&[x, y]| nokt_color::ControlPoint::new(x, y))
                    .collect(),
            )
        } else {
            nokt_color::build_tone_curve(p.tone_curve)
        }
        .sample_lut(256);
        ui.set_points(ModelRc::from(
            points
                .iter()
                .map(|&[u, v]| Knot { u, v })
                .collect::<Vec<_>>()
                .as_slice(),
        ));
        ui.set_curve_path(curve_path(samples));
        return;
    }
    if let Some(points) = p.channels.get((ui.get_channel() - 1) as usize) {
        ui.set_points(ModelRc::from(
            points
                .iter()
                .map(|&[u, v]| Knot { u, v })
                .collect::<Vec<_>>()
                .as_slice(),
        ));
        ui.set_curve_path(curve_path(nokt_color::channel::samples(points)));
    }
}
pub(super) fn sync(w: &DarkroomWindow, s: &AppState) {
    let ui = w.global::<Studio>();
    let (stars, f, r) = s.active_entry().map(|e| s.marks(e.id)).unwrap_or_default();
    ui.set_disk(s.active_entry().is_some());
    ui.set_stars(stars.into());
    ui.set_favorite(f);
    ui.set_rejected(r);
    let zh = s.locale() == nokt_types::UiLocale::ZhCn;
    let snapshot_rows: Vec<SnapshotRow> = s
        .snapshots()
        .iter()
        .enumerate()
        .map(|(idx, snap)| SnapshotRow {
            name: snap.display_name(idx, zh).into(),
            raw_name: snap.name.clone().into(),
            index: idx as i32,
        })
        .collect();
    ui.set_snapshots(snapshot_rows.len() as i32);
    let current_snaps = ui.get_snapshot_items();
    let snaps_unchanged = current_snaps.row_count() == snapshot_rows.len()
        && snapshot_rows.iter().enumerate().all(|(i, expected)| {
            current_snaps.row_data(i).is_some_and(|cur| {
                cur.name == expected.name
                    && cur.raw_name == expected.raw_name
                    && cur.index == expected.index
            })
        });
    if !snaps_unchanged {
        ui.set_snapshot_items(ModelRc::from(snapshot_rows.as_slice()));
    }
    ui.set_segments(s.active_mask().map_or(0, |m| m.strokes.len() as i32));
    ui.set_max_segments(nokt_types::MAX_BRUSH_STROKES as i32);
    ui.set_visible_selection(s.visible_position().is_some());
    if w.get_active_tab() == 5 {
        let history = s.active_history();
        ui.set_position(history.position() as i32);
        let steps = history
            .descriptions(s.locale() == nokt_types::UiLocale::ZhCn)
            .into_iter()
            .rev()
            .map(SharedString::from)
            .collect::<Vec<_>>();
        ui.set_steps(ModelRc::from(steps.as_slice()));
    }
    if w.get_active_tab() == 1 {
        sync_channel(w, s);
    }
}

pub(super) fn bind(w: &DarkroomWindow, state: &SharedState, session: &SharedSession) {
    let ui = w.global::<Studio>();
    let action = || {
        let (weak, st, gpu) = (w.as_weak(), state.clone(), session.clone());
        move |f: &dyn Fn(&DarkroomWindow, &mut AppState)| {
            if let Some(app) = weak.upgrade()
                && let Ok(mut s) = st.lock()
            {
                f(&app, &mut s);
                sync_and_render(&app, &s, &gpu);
            }
        }
    };
    let run = action();
    ui.on_seek(move |i| run(&|_, s| s.seek(i as usize)));
    let run = action();
    ui.on_snapshot(move |i, d| run(&|_, s| s.snapshot(i, d)));
    let run = action();
    ui.on_create_snapshot(move |name| {
        run(&|_, s| {
            let _ = s.create_snapshot(name.as_str());
        })
    });
    let run = action();
    ui.on_rename_snapshot(move |index, name| {
        if let Ok(idx) = usize::try_from(index) {
            run(&|_, s| {
                let _ = s.rename_snapshot(idx, name.as_str());
            });
        }
    });
    {
        let weak = w.as_weak();
        ui.on_blur_inputs(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<Studio>().set_text_input_focused(false);
                app.invoke_restore_window_focus();
            }
        });
    }
    let run = action();
    ui.on_pick(move |x, y, wb| {
        run(&|app, s| {
            if !s.sample_photo([x, y], wb) {
                notice(
                    app,
                    if app.global::<L10n>().get_zh() {
                        "无法取样，请等待解码或换一个区域"
                    } else {
                        "Wait for decoding or sample another area"
                    },
                    true,
                )
            }
        })
    });
    {
        let (weak, st, gpu) = (w.as_weak(), state.clone(), session.clone());
        ui.on_stroke(move |x, y, u, v| {
            let Some(app) = weak.upgrade() else { return };
            let Ok(mut s) = st.lock() else { return };
            s.set_interactive_gesture_active(true);
            let erase = app.global::<crate::slint_ui::MaskControls>().get_erasing();
            if s.paint_segment([x, y, u, v], erase) {
                let count = s.active_mask().map_or(0, |m| m.strokes.len() as i32);
                app.global::<Studio>().set_segments(count);
                rendering::present_from_state(&app, &gpu, &s);
            } else {
                let msg = if app.global::<L10n>().get_zh() {
                    "当前画笔已满，请新建蒙版"
                } else {
                    "Brush full. Add a mask."
                };
                if app.get_notice_text().as_str() != msg {
                    notice(&app, msg, true);
                }
            }
        });
    }
    let run = action();
    ui.on_switch_channel(move || run(&|_, _| {}));
    let (weak, st, gpu) = (w.as_weak(), state.clone(), session.clone());
    let graph = w.as_weak();
    ui.on_hit_point(move |x, y, width, height| {
        let Some(app) = graph.upgrade() else {
            return -1;
        };
        app.global::<Studio>()
            .get_points()
            .iter()
            .enumerate()
            .map(|(i, k)| (i, (k.u * width - x).hypot((1. - k.v) * height - y)))
            .filter(|(_, distance)| *distance <= 10.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(-1, |(i, _)| i as i32)
    });
    ui.on_edit_point(move |i, x, y, d| {
        let Some(app) = weak.upgrade() else { return -1 };
        let Ok(mut s) = st.lock() else { return -1 };
        let channel = app.global::<Studio>().get_channel();
        let idx = if channel == 0 {
            s.master_curve_edit(i, x, y, d)
        } else {
            s.channel_edit((channel - 1) as usize, i, x, y, d)
        };
        if d || i == -2 {
            s.set_interactive_gesture_active(false);
            sync_and_render(&app, &s, &gpu);
        } else {
            // The release handler syncs the rest of the inspector and history.
            s.set_interactive_gesture_active(true);
            sync_channel(&app, &s);
            rendering::present_from_state(&app, &gpu, &s);
        }
        idx
    });
}

#[cfg(test)]
mod tests {
    use super::curve_path;

    #[test]
    fn identity_curve_is_one_continuous_bottom_left_to_top_right_path() {
        let path = curve_path((0..256).map(|i| i as f32 / 255.0));
        assert!(path.starts_with("M0 255.000L1 254.000"));
        assert_eq!(path.matches('L').count(), 255);
        assert!(path.ends_with("L255 0.000"));
    }
}
