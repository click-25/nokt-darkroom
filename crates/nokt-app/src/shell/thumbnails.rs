mod layout;
use crate::slint_ui::{Culling, DarkroomWindow, PhotoItem};
use nokt_state::{AppState, ThumbnailEvent, ThumbnailRgba8};
use nokt_types::PhotoEntry;
use slint::{ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

pub(super) fn thumbnail_to_slint_image(thumb: &ThumbnailRgba8) -> slint::Image {
    let mut buf =
        SharedPixelBuffer::<Rgba8Pixel>::new(thumb.dimensions.width, thumb.dimensions.height);
    let dst = buf.make_mut_bytes();
    if dst.len() == thumb.rgba8.len() {
        dst.copy_from_slice(&thumb.rgba8);
    }
    slint::Image::from_rgba8(buf)
}

fn build_photo_item(
    position: usize,
    entry_index: usize,
    entry: &PhotoEntry,
    thumb: Option<Arc<ThumbnailRgba8>>,
    marks: (u8, bool, bool),
    targeted: bool,
) -> PhotoItem {
    let (has_thumb, thumb) = match thumb {
        Some(thumb) => (true, thumbnail_to_slint_image(&thumb)),
        None => (false, slint::Image::default()),
    };
    let (stars, favorite, rejected) = marks;
    PhotoItem {
        color_label: 0,
        paired: false,
        position: i32::try_from(position).unwrap_or(i32::MAX),
        badge: format!(
            "{}{} ",
            if favorite {
                "♥ "
            } else if rejected {
                "× "
            } else {
                ""
            },
            "★".repeat(stars.into())
        )
        .into(),
        index: i32::try_from(entry_index).unwrap_or(i32::MAX),
        name: entry.file_name.clone().into(),
        ext: entry.format.short_label().into(),
        is_raw: entry.format.is_raw(),
        targeted,
        has_thumb,
        thumb,
        ..Default::default()
    }
}

fn item_for_entry(state: &mut AppState, position: usize, entry_index: usize) -> PhotoItem {
    let entry_id = state.entries()[entry_index].id;
    let thumb = state.cached_thumbnail(&entry_id);
    let marks = state.marks(entry_id);
    let targeted = state.targeted(entry_index);
    let entry = &state.entries()[entry_index];
    let mut item = build_photo_item(position, entry_index, entry, thumb, marks, targeted);
    item.color_label = state.color_label(entry_id) as i32;
    item.paired = state.has_collapsed_jpeg(entry_id);
    item.graded = state.is_graded(entry_id);
    item
}

// Reuse overlapping rows by handle so scrolling only copies new thumbnail pixels.
pub(super) fn sync_grid(window: &DarkroomWindow, state: &mut AppState) {
    if let Some(layout) = layout::Layout::new(window, state) {
        sync_range(
            window,
            state,
            layout.visible(window, state.grid().len()),
            true,
        );
        layout.place(window, state);
        return;
    }
    let first = window.get_grid_first().max(0) as usize;
    let end = (window.get_grid_end().max(0) as usize).min(state.grid().len());
    sync_range(window, state, first.min(end)..end, true);
}

pub(super) fn sync_filmstrip(window: &DarkroomWindow, state: &mut AppState) {
    let total = if window.get_view_mode() == 1 {
        state.grid().len()
    } else {
        state.entries().len()
    };
    let first = window.get_film_first().max(0) as usize;
    let end = (window.get_film_end().max(0) as usize).min(total);
    sync_range(window, state, first.min(end)..end, false);
}

fn sync_range(
    window: &DarkroomWindow,
    state: &mut AppState,
    range: std::ops::Range<usize>,
    grid: bool,
) {
    let first = range.start;
    let end = range.end;
    let filtered = grid || window.get_view_mode() == 1;
    let entry_at = |state: &AppState, position: usize| {
        if filtered {
            state.grid()[position]
        } else {
            position
        }
    };
    let desired_len = end - first;
    let previous = if grid {
        window.get_grid_items()
    } else {
        window.get_photo_items()
    };
    if let Some(vec_model) = previous.as_any().downcast_ref::<VecModel<PhotoItem>>()
        && previous.row_count() == desired_len
    {
        let mut present = HashSet::with_capacity(desired_len);
        for row in 0..desired_len {
            if let Some(item) = vec_model.row_data(row) {
                let position = item.position.max(0) as usize;
                if (first..end).contains(&position)
                    && item.index as usize == entry_at(state, position)
                {
                    present.insert(position);
                }
            }
        }
        if present.len() == desired_len {
            return;
        }
        let mut missing = (first..end)
            .filter(|position| !present.contains(position))
            .map(|position| {
                let entry_index = entry_at(state, position);
                item_for_entry(state, position, entry_index)
            });
        for row in 0..desired_len {
            let keep = vec_model.row_data(row).is_some_and(|item| {
                let position = item.position.max(0) as usize;
                present.contains(&position)
            });
            if !keep && let Some(item) = missing.next() {
                vec_model.set_row_data(row, item);
            }
        }
    } else {
        let items = (first..end)
            .map(|position| {
                let entry_index = entry_at(state, position);
                item_for_entry(state, position, entry_index)
            })
            .collect::<Vec<_>>();
        if let Some(vec_model) = previous.as_any().downcast_ref::<VecModel<PhotoItem>>() {
            vec_model.set_vec(items);
        } else {
            let model = ModelRc::from(Rc::new(VecModel::from(items)));
            if grid {
                window.set_grid_items(model);
            } else {
                window.set_photo_items(model);
            }
        }
    }
    let mut indices: Vec<_> = range.map(|pos| entry_at(state, pos)).collect();
    if !grid && let Some(active) = state.active_index() {
        indices.sort_by_key(|idx| idx.abs_diff(active));
    }
    state.request_thumbnails_for_indices(&indices);
}

pub(super) fn sync_browser_views(window: &DarkroomWindow, state: &mut AppState) {
    window
        .global::<crate::slint_ui::Workspaces>()
        .set_active_imported(state.active_imported());
    window.set_visible_count(state.grid().len() as i32);
    window.set_visible_index(state.visible_position().map_or(-1, |i| i as i32));
    super::culling::sync(window, state);
    let total = state.entries().len();
    window.set_photo_count(i32::try_from(total).unwrap_or(0));
    window.set_active_photo_index(
        state
            .active_index()
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    let library = window.get_view_mode() == 1;
    if library && !window.get_library_single() {
        sync_grid(window, state);
        return;
    }
    if !library {
        state.clear_targets();
        window.set_targets(0);
    }
    window.set_grid_items(ModelRc::default());
    // A folder, filter or mark change can invalidate items at unchanged positions.
    window.set_photo_items(ModelRc::default());
    sync_filmstrip(window, state);
}

fn visible_items(window: &DarkroomWindow) -> ModelRc<PhotoItem> {
    if window.get_view_mode() == 1 && !window.get_library_single() {
        window.get_grid_items()
    } else {
        window.get_photo_items()
    }
}

/// A commit or batch sync can change badges without changing the visible range.
/// Keep the existing image handles and only notify Slint for changed rows.
pub(super) fn patch_photo_status(window: &DarkroomWindow, state: &AppState) {
    window
        .global::<Culling>()
        .set_grade_revision(state.grade_revision() as i32);
    let model = visible_items(window);
    for row in 0..model.row_count() {
        let Some(mut item) = model.row_data(row) else {
            continue;
        };
        let index = item.index as usize;
        let Some(entry) = state.entries().get(index) else {
            continue;
        };
        let graded = state.is_graded(entry.id);
        let targeted = state.targeted(index);
        if (item.graded, item.targeted) != (graded, targeted) {
            item.graded = graded;
            item.targeted = targeted;
            model.set_row_data(row, item);
        }
    }
}

/// Patches newly decoded thumbnails in-place inside the live filmstrip & grid models
/// without resetting scroll positions or rebuilding the model.
pub(super) fn patch_ready_thumbnails(
    window: &DarkroomWindow,
    state: &AppState,
    events: &[ThumbnailEvent],
) {
    if events.is_empty() {
        return;
    }
    let ready: HashMap<_, _> = events
        .iter()
        .map(|ev| (ev.photo_id, &ev.thumbnail))
        .collect();
    let model = visible_items(window);
    for row in 0..model.row_count() {
        if let Some(mut item) = model.row_data(row)
            && let Some(entry) = state.entries().get(item.index as usize)
            && let Some(thumb) = ready.get(&entry.id)
        {
            item.has_thumb = true;
            item.thumb = thumbnail_to_slint_image(thumb);
            model.set_row_data(row, item);
        }
    }
}
