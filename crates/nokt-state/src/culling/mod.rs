//! Stable folder indices; filters, order, pair stacks and the comparison
//! reference only affect the visible projection used by the library.
mod recycle;
mod sections;
pub use sections::{LibraryGrouping, LibrarySection, SectionKind};
mod shots;
#[cfg(test)]
mod tests;

pub(crate) use recycle::SourceStamp;
pub use recycle::{RecyclePlan, RecycleReport};
pub use shots::ShotIndex;

use super::{AppState, PhotoEntry, PhotoId, StateError};
use nokt_types::{ColorLabel, ImageFormat};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySort {
    #[default]
    FileName,
    CaptureTime,
    Rating,
    FocalLength,
    Iso,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryFormat {
    #[default]
    All,
    Raw,
    Jpeg,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryFlag {
    #[default]
    All,
    Favorites,
    Rejected,
    HideRejected,
}

#[derive(Default, Debug)]
pub(super) struct Culling {
    pub(super) sources: HashMap<PhotoId, SourceStamp>,
    pub(super) shots: ShotIndex,
    pub(super) preferences: LibraryPreferences,
    paired: HashSet<PhotoId>,
    reference: Option<usize>,
    fallback_position: usize,
    sections: sections::Sections,
}

/// Only user-selected filters, grouping and order survive a session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct LibraryPreferences {
    grouping: LibraryGrouping,
    sort: LibrarySort,
    descending: bool,
    min_rating: u8,
    flag: LibraryFlag,
    format: LibraryFormat,
    camera: Option<String>,
    lens: Option<String>,
    label: Option<ColorLabel>,
    collapse: bool,
}

impl LibraryPreferences {
    pub(super) fn for_card() -> Self {
        Self {
            sort: LibrarySort::CaptureTime,
            descending: true,
            ..Default::default()
        }
    }

    pub(super) fn needs_equipment(&self) -> bool {
        self.camera.is_some() || self.lens.is_some()
    }
}

impl AppState {
    pub fn color_label(&self, id: PhotoId) -> ColorLabel {
        self.library
            .get(&id)
            .map_or(ColorLabel::None, |m| m.color_label)
    }

    pub fn set_color_label(&mut self, label: ColorLabel) {
        if let Some(id) = self.active_entry().map(|e| e.id) {
            self.library.entry(id).or_default().color_label = label;
            self.refresh_filtered_grid();
            self.autosave();
        }
    }

    pub fn sort_library(&mut self, by: LibrarySort, descending: bool) {
        self.culling.preferences.sort = by;
        self.culling.preferences.descending = descending;
        self.rebuild_grid();
    }

    pub fn library_order(&self) -> (LibrarySort, bool) {
        (
            self.culling.preferences.sort,
            self.culling.preferences.descending,
        )
    }

    pub(super) fn refresh_filtered_grid(&mut self) {
        self.clear_targets();
        self.rebuild_grid();
    }

    pub fn filter_rating(&mut self, minimum: u8) {
        self.culling.preferences.min_rating = minimum.min(5);
        self.refresh_filtered_grid();
    }

    pub fn minimum_rating(&self) -> u8 {
        self.culling.preferences.min_rating
    }

    pub fn filter_flag(&mut self, flag: LibraryFlag) {
        self.culling.preferences.flag = flag;
        self.refresh_filtered_grid();
    }

    pub fn flag_filter(&self) -> LibraryFlag {
        self.culling.preferences.flag
    }

    pub fn filter_format(&mut self, format: LibraryFormat) {
        self.culling.preferences.format = format;
        self.refresh_filtered_grid();
    }

    pub fn library_format(&self) -> LibraryFormat {
        self.culling.preferences.format
    }

    pub fn filter_label(&mut self, label: Option<ColorLabel>) {
        self.culling.preferences.label = label;
        self.refresh_filtered_grid();
    }

    pub fn label_filter(&self) -> Option<ColorLabel> {
        self.culling.preferences.label
    }

    pub fn collapse_pairs(&mut self, collapse: bool) {
        self.culling.preferences.collapse = collapse;
        self.refresh_filtered_grid();
    }

    pub fn pairs_collapsed(&self) -> bool {
        self.culling.preferences.collapse
    }

    pub fn has_collapsed_jpeg(&self, id: PhotoId) -> bool {
        self.culling.paired.contains(&id)
    }

    /// Sorting and RAW+JPEG grouping are view preferences, independent of filters.
    pub fn reset_library_filters(&mut self) {
        self.culling.preferences.min_rating = 0;
        self.culling.preferences.flag = LibraryFlag::All;
        self.culling.preferences.format = LibraryFormat::All;
        self.culling.preferences.camera = None;
        self.culling.preferences.lens = None;
        self.culling.preferences.label = None;
        self.refresh_filtered_grid();
    }

    pub fn visible_position(&self) -> Option<usize> {
        let active = self.active_index?;
        self.grid.iter().position(|i| *i == active)
    }

    fn matches_filter(&self, entry: &PhotoEntry) -> bool {
        let options = &self.culling.preferences;
        let (stars, favorite, rejected) = self.marks(entry.id);
        let marked = match options.flag {
            LibraryFlag::All => true,
            LibraryFlag::Favorites => favorite,
            LibraryFlag::Rejected => rejected,
            LibraryFlag::HideRejected => !rejected,
        };
        let matches_format = match options.format {
            LibraryFormat::All => true,
            LibraryFormat::Raw => entry.format.is_raw(),
            LibraryFormat::Jpeg => entry.format == ImageFormat::Jpeg,
        };
        stars >= options.min_rating
            && marked
            && matches_format
            && options
                .label
                .is_none_or(|label| label == self.color_label(entry.id))
            && self.culling.matches_equipment(entry.id)
    }

    pub(super) fn rebuild_grid(&mut self) {
        self.culling.fallback_position = self.visible_position().unwrap_or(0);
        let mut grid = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| self.matches_filter(entry).then_some(i))
            .collect::<Vec<_>>();
        self.culling.paired.clear();
        if self.culling.preferences.collapse
            && self.culling.preferences.format == LibraryFormat::All
        {
            self.fold_matching_jpegs(&mut grid);
        }
        grid.sort_unstable_by(|&left, &right| self.compare_shots(left, right));
        self.culling.sections.ordered = grid;
        self.rebuild_sections();
    }

    fn fold_matching_jpegs(&mut self, grid: &mut Vec<usize>) {
        // Never merge across subdirectories or hide a JPEG behind an unavailable RAW.
        let key = |e: &PhotoEntry| {
            Some((
                e.path.parent()?.to_path_buf(),
                e.path.file_stem()?.to_ascii_lowercase(),
            ))
        };
        let mut raws = HashMap::new();
        for &index in grid.iter() {
            let e = &self.entries[index];
            if e.format.is_raw()
                && !self.unavailable.contains_key(&e.id)
                && let Some(stem) = key(e)
            {
                raws.entry(stem).or_insert(e.id);
            }
        }
        grid.retain(|&i| {
            let e = &self.entries[i];
            if e.format == ImageFormat::Jpeg
                && let Some(raw_id) = key(e).and_then(|stem| raws.remove(&stem))
            {
                self.culling.paired.insert(raw_id);
                return false;
            }
            true
        });
    }

    fn selectable_candidate(&self, index: usize) -> bool {
        self.culling.reference != Some(index)
            && self
                .entries
                .get(index)
                .is_some_and(|e| !self.unavailable.contains_key(&e.id))
    }

    pub fn ensure_visible(&mut self) -> Result<bool, StateError> {
        if self.visible_position().is_some() || self.grid.is_empty() {
            return Ok(false);
        }
        let preferred = self.culling.fallback_position.min(self.grid.len() - 1);
        let choice = self.grid[preferred..]
            .iter()
            .chain(self.grid[..preferred].iter().rev())
            .copied()
            .find(|&index| self.selectable_candidate(index));
        if let Some(index) = choice.or_else(|| self.culling.reference.take()) {
            self.select_index(index)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn adjacent_grid_index(&self, forward: bool) -> Option<usize> {
        let pos = self.visible_position()?;
        if forward {
            self.grid[pos + 1..]
                .iter()
                .copied()
                .find(|&i| self.selectable_candidate(i))
        } else {
            self.grid[..pos]
                .iter()
                .rev()
                .copied()
                .find(|&i| self.selectable_candidate(i))
        }
    }

    pub fn step_grid(&mut self, forward: bool) -> Result<Option<&PhotoEntry>, StateError> {
        match self.adjacent_grid_index(forward) {
            Some(index) => self.select_index(index),
            None => Ok(None),
        }
    }

    pub fn comparison_reference(&self) -> Option<usize> {
        self.culling.reference
    }

    pub fn can_compare(&self) -> bool {
        self.culling.reference.is_some()
            || self.adjacent_grid_index(true).is_some()
            || self.adjacent_grid_index(false).is_some()
    }

    /// Pin the active photo, then choose its neighbor. During comparison this
    /// swaps the two photos so either can be rated using the same controls.
    pub fn pin_and_advance(&mut self) -> Result<bool, StateError> {
        let Some(active) = self
            .active_index
            .filter(|_| self.visible_position().is_some())
        else {
            return Ok(false);
        };
        let Some(other) = self
            .culling
            .reference
            .or_else(|| self.adjacent_grid_index(true))
            .or_else(|| self.adjacent_grid_index(false))
        else {
            return Ok(false);
        };
        self.select_index(other)?;
        self.culling.reference = Some(active);
        Ok(true)
    }

    pub fn end_comparison(&mut self) {
        self.culling.reference = None;
    }
}
