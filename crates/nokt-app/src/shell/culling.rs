//! Thin mapping between the library projection and Slint controls.
mod recycle;

use super::{
    ActiveTask, SharedSession, SharedState, notice, preview::activate_selected_photo,
    sync_browser_views, sync_ui_from_state,
};
use crate::slint_ui::{Culling, DarkroomWindow, Studio};
use nokt_state::{AppState, LibraryFlag, LibraryFormat, LibraryGrouping, LibrarySort};
use nokt_types::ColorLabel;
use slint::{ComponentHandle, ModelRc, SharedString};

const ORDERS: [LibrarySort; 5] = [
    LibrarySort::FileName,
    LibrarySort::CaptureTime,
    LibrarySort::Rating,
    LibrarySort::FocalLength,
    LibrarySort::Iso,
];

const FLAGS: [LibraryFlag; 4] = [
    LibraryFlag::All,
    LibraryFlag::Favorites,
    LibraryFlag::Rejected,
    LibraryFlag::HideRejected,
];

const FORMATS: [LibraryFormat; 3] = [LibraryFormat::All, LibraryFormat::Raw, LibraryFormat::Jpeg];

fn string_model(values: &[String]) -> ModelRc<SharedString> {
    ModelRc::from(
        values
            .iter()
            .map(|s| SharedString::from(s.as_str()))
            .collect::<Vec<_>>()
            .as_slice(),
    )
}

pub(super) fn begin_index(window: &DarkroomWindow) {
    let ui = window.global::<Culling>();
    ui.set_cameras(ModelRc::default());
    ui.set_lenses(ModelRc::default());
    ui.set_indexing(true);
    if !ui.get_moving() {
        ui.set_modal(0);
    }
}

pub(super) fn end_index(window: &DarkroomWindow, state: &mut AppState) {
    let ui = window.global::<Culling>();
    ui.set_indexing(false);
    sync_equipment(window, state);
    window.set_grid_items(ModelRc::default());
    sync_browser_views(window, state);
}

fn sync_equipment(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<Culling>();
    ui.set_cameras(string_model(state.cameras()));
    ui.set_lenses(string_model(state.lenses()));
}

pub(super) fn sync(window: &DarkroomWindow, state: &AppState) {
    let ui = window.global::<Culling>();
    ui.set_by_grade(state.library_grouping() == LibraryGrouping::Grade);
    ui.set_matched_count(state.matched_count() as i32);
    let (order, desc) = state.library_order();
    ui.set_order(ORDERS.iter().position(|&v| v == order).unwrap_or(0) as i32);
    ui.set_descending(desc);
    ui.set_min_rating(state.minimum_rating().into());
    ui.set_flag(
        FLAGS
            .iter()
            .position(|&v| v == state.flag_filter())
            .unwrap_or(0) as i32,
    );
    ui.set_format(
        FORMATS
            .iter()
            .position(|&v| v == state.library_format())
            .unwrap_or(0) as i32,
    );
    ui.set_camera(state.camera_filter().unwrap_or_default().into());
    ui.set_lens(state.lens_filter().unwrap_or_default().into());
    ui.set_collapsed(state.pairs_collapsed());
    ui.set_rejects(state.rejected_count() as i32);
    ui.set_label_filter(state.label_filter().unwrap_or_default() as i32);
    ui.set_color_label(
        state
            .active_entry()
            .map_or(0, |e| state.color_label(e.id) as i32),
    );
    ui.set_can_compare(state.can_compare());
    let pin = state.comparison_reference();
    ui.set_pin(pin.map_or(-1, |i| i as i32));
    if let Some(reference) = pin.and_then(|i| state.entries().get(i)) {
        ui.set_pinned_title(reference.file_name.clone().into());
        ui.set_candidate_title(
            state
                .active_entry()
                .map(|e| e.file_name.clone())
                .unwrap_or_default()
                .into(),
        );
    } else {
        ui.set_reference(Default::default());
    }
}

fn refresh(app: &DarkroomWindow, state: &mut AppState, gpu: &SharedSession) {
    app.set_grid_items(ModelRc::default());
    if app.get_view_mode() == 1 {
        if state.grid().is_empty() {
            app.set_library_single(false);
        }
        match state.ensure_visible() {
            Ok(true) => {
                activate_selected_photo(app, state, gpu);
                return;
            }
            Err(err) => notice(app, err.to_string(), true),
            Ok(false) => {}
        }
    }
    sync_browser_views(app, state);
    sync_ui_from_state(app, state);
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    gpu: &SharedSession,
    task: &ActiveTask,
) {
    let action = || {
        let (weak, st, gpu) = (window.as_weak(), state.clone(), gpu.clone());
        move |f: &dyn Fn(&mut AppState)| {
            if let Some(app) = weak.upgrade()
                && let Ok(mut s) = st.lock()
            {
                f(&mut s);
                refresh(&app, &mut s, &gpu);
            }
        }
    };
    let ui = window.global::<Culling>();
    let studio = window.global::<Studio>();
    let run = action();
    studio.on_mark(move |key| run(&|s| s.mark(key)));
    bind_sections(window, state, gpu);
    let run = action();
    ui.on_filter_rating(move |i| {
        if let Ok(minimum) = u8::try_from(i) {
            run(&|s| s.filter_rating(minimum));
        }
    });
    let run = action();
    ui.on_filter_flag(move |i| {
        if let Some(&flag) = FLAGS.get(i as usize) {
            run(&|s| s.filter_flag(flag));
        }
    });
    let run = action();
    ui.on_choose_order(move |i, desc| {
        if let Some(&order) = ORDERS.get(i as usize) {
            run(&|s| s.sort_library(order, desc));
        }
    });
    let run = action();
    ui.on_choose_format(move |i| {
        if let Some(&format) = FORMATS.get(i as usize) {
            run(&|s| s.filter_format(format));
        }
    });
    let run = action();
    ui.on_choose_camera(move |i| run(&|s| s.filter_camera(usize::try_from(i).ok())));
    let run = action();
    ui.on_choose_lens(move |i| run(&|s| s.filter_lens(usize::try_from(i).ok())));
    let run = action();
    ui.on_fold_pairs(move |fold| run(&|s| s.collapse_pairs(fold)));
    let run = action();
    ui.on_choose_label(move |i| {
        if let Some(&label) = ColorLabel::ALL.get(i as usize) {
            run(&|s| s.set_color_label(label));
        }
    });
    let run = action();
    ui.on_filter_label(move |i| {
        let label = ColorLabel::ALL
            .get(i as usize)
            .copied()
            .filter(|l| *l != ColorLabel::None);
        run(&|s| s.filter_label(label));
    });
    let run = action();
    ui.on_reset_filters(move || run(&AppState::reset_library_filters));
    let run = action();
    ui.on_end_comparison(move || run(&AppState::end_comparison));
    bind_compare(window, state, gpu);
    recycle::bind(window, state, gpu, task);
}

fn bind_sections(window: &DarkroomWindow, state: &SharedState, gpu: &SharedSession) {
    let ui = window.global::<Culling>();
    let (weak, shared, session) = (window.as_weak(), state.clone(), gpu.clone());
    ui.on_group_photos(move |grade| {
        if let Some(app) = weak.upgrade()
            && !app.get_busy()
            && let Ok(mut s) = shared.lock()
        {
            // Pixel offsets from another grouping have no meaning here. Start
            // at its first header, keeping the selection on the same photo.
            app.set_grid_scroll(0.);
            s.set_library_grouping(if grade {
                LibraryGrouping::Grade
            } else {
                LibraryGrouping::Batch
            });
            refresh(&app, &mut s, &session);
        }
    });
    let (weak, shared, session) = (window.as_weak(), state.clone(), gpu.clone());
    ui.on_toggle_section(move |index| {
        if let Some(app) = weak.upgrade()
            && !app.get_busy()
            && let Ok(index) = usize::try_from(index)
            && let Ok(mut s) = shared.lock()
        {
            s.toggle_section(index);
            refresh(&app, &mut s, &session);
        }
    });
    let (weak, shared) = (window.as_weak(), state.clone());
    ui.on_regrouped(move || {
        if let Some(app) = weak.upgrade()
            && app.get_view_mode() == 1
            && let Ok(mut s) = shared.lock()
        {
            sync_browser_views(&app, &mut s);
        }
    });
}

fn bind_compare(window: &DarkroomWindow, state: &SharedState, gpu: &SharedSession) {
    let (weak, st, gpu) = (window.as_weak(), state.clone(), gpu.clone());
    window.global::<Culling>().on_compare(move || {
        let Some(app) = weak.upgrade() else { return };
        let ui = app.global::<Culling>();
        if !ui.get_ready() || app.get_view_mode() != 1 {
            return;
        }
        let Ok(mut state) = st.lock() else { return };
        match state.pin_and_advance() {
            Ok(true) => {
                // Source replacement always creates new display textures, so
                // retaining this Slint handle freezes the previous GPU frame.
                ui.set_reference(app.get_preview_image());
                app.set_library_single(true);
                activate_selected_photo(&app, &mut state, &gpu);
            }
            Ok(false) => {}
            Err(err) => notice(&app, err.to_string(), true),
        }
    });
}
