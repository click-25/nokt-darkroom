//! Virtualized contact sheet. Foldable headers have their own model so that
//! even an entirely collapsed grid can be reopened. Date captions stay on
//! their first visible tile to avoid materializing thousands of headers.
use super::{AppState, DarkroomWindow};
use crate::slint_ui::{Culling, GridSection};
use nokt_state::SectionKind;
use slint::{ComponentHandle, Model, ModelRc};
use std::ops::Range;

struct Section {
    items: Range<usize>,
    top: f32,
}

pub(super) struct Layout {
    sections: Vec<Section>,
    columns: usize,
    step: f32,
}

impl Layout {
    pub fn new(app: &DarkroomWindow, state: &AppState) -> Option<Self> {
        let columns = app.get_columns().max(1) as usize;
        let step = app.get_row_step().max(1.);
        let mut height = 0.;
        let mut sections = Vec::new();
        let mut headers = Vec::new();
        let mut add = |items: &Range<usize>| {
            let y = height;
            let top = y + app.get_day_header();
            height = top + items.len().div_ceil(columns) as f32 * step;
            sections.push(Section {
                items: items.clone(),
                top,
            });
            y
        };
        for group in state.library_sections() {
            headers.push(GridSection {
                kind: match group.kind {
                    SectionKind::Latest => 0,
                    SectionKind::Earlier => 1,
                    SectionKind::Ungraded => 2,
                    SectionKind::Graded => 3,
                },
                top: add(&group.visible),
                folded: group.visible.is_empty(),
                count: group.count as i32,
            });
        }
        for items in state.camera_days() {
            add(items);
        }
        let ui = app.global::<Culling>();
        if !ui.get_sections().iter().eq(headers.iter().cloned()) {
            ui.set_sections(ModelRc::from(headers.as_slice()));
        }
        app.set_day_height(height);
        if sections.is_empty() {
            return None;
        }
        let layout = Self {
            sections,
            columns,
            step,
        };
        if let Some(index) = state.visible_position() {
            app.set_day_active_y(layout.position(index).1);
        }
        Some(layout)
    }

    fn position(&self, index: usize) -> (&Section, f32, i32) {
        let i = self.sections.partition_point(|s| s.items.end <= index);
        let section = &self.sections[i];
        let offset = index - section.items.start;
        (
            section,
            section.top + (offset / self.columns) as f32 * self.step,
            (offset % self.columns) as i32,
        )
    }

    pub fn visible(&self, app: &DarkroomWindow, total: usize) -> Range<usize> {
        let y = (-app.get_grid_scroll() - self.step * 2.).max(0.);
        let index = self
            .sections
            .partition_point(|s| s.top <= y)
            .saturating_sub(1);
        let section = &self.sections[index];
        let row = ((y - section.top).max(0.) / self.step).floor() as usize;
        let first = (section.items.start + row * self.columns).min(section.items.end);
        let rows = (app.get_grid_height() / self.step).ceil() as usize + 6;
        first..(first + rows * self.columns).min(total)
    }

    pub fn place(&self, app: &DarkroomWindow, state: &AppState) {
        let model = app.get_grid_items();
        for row in 0..model.row_count() {
            let Some(mut item) = model.row_data(row) else {
                continue;
            };
            let index = item.position as usize;
            let (section, y, column) = self.position(index);
            let count = if state.library_sections().is_empty() && index == section.items.start {
                section.items.len() as i32
            } else {
                0
            };
            if item.day_y == y && item.day_col == column && item.day_count == count {
                continue;
            }
            item.day_y = y;
            item.day_col = column;
            item.day_count = count;
            if count > 0 {
                let id = state.entries()[item.index as usize].id;
                item.day = state
                    .shot_date(id)
                    .unwrap_or_default()
                    .replace(':', "-")
                    .into();
            }
            model.set_row_data(row, item);
        }
    }
}
