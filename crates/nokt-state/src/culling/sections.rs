//! Section membership is a projection over the filtered, paired and sorted
//! library. Folding removes rows from navigation and visible exports, never
//! from the source list, edits or workspace inventory.
use super::{AppState, HashSet};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryGrouping {
    #[default]
    Batch,
    Grade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionKind {
    Latest,
    Earlier,
    Ungraded,
    Graded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibrarySection {
    pub kind: SectionKind,
    pub count: usize,
    /// Folded headers have an empty range but keep their filtered count.
    pub visible: Range<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Sections {
    pub(super) ordered: Vec<usize>,
    rows: Vec<LibrarySection>,
    // Store deviations from defaults. Earlier is the only initially folded group.
    toggled: HashSet<SectionKind>,
    graded: Vec<bool>,
    revision: u32,
}

impl Sections {
    fn folded(&self, kind: SectionKind) -> bool {
        self.toggled.contains(&kind) != (kind == SectionKind::Earlier)
    }

    fn append(&mut self, grid: &mut Vec<usize>, kind: SectionKind, items: &[usize]) {
        if items.is_empty() {
            return;
        }
        let start = grid.len();
        if !self.folded(kind) {
            grid.extend_from_slice(items);
        }
        self.rows.push(LibrarySection {
            kind,
            count: items.len(),
            visible: start..grid.len(),
        });
    }
}

impl AppState {
    pub fn library_grouping(&self) -> LibraryGrouping {
        self.culling.preferences.grouping
    }

    pub fn library_sections(&self) -> &[LibrarySection] {
        &self.culling.sections.rows
    }

    pub fn matched_count(&self) -> usize {
        self.culling.sections.ordered.len()
    }

    pub fn grade_revision(&self) -> u32 {
        self.culling.sections.revision
    }

    pub fn set_library_grouping(&mut self, grouping: LibraryGrouping) {
        if self.library_grouping() != grouping {
            self.culling.preferences.grouping = grouping;
            self.rebuild_sections();
            self.reveal_active_section();
        }
    }

    pub fn toggle_section(&mut self, index: usize) {
        let Some(row) = self.library_sections().get(index) else {
            return;
        };
        let kind = row.kind;
        if !self.culling.sections.toggled.remove(&kind) {
            self.culling.sections.toggled.insert(kind);
        }
        self.project_sections();
    }

    /// Restoring a workspace or leaving the darkroom must not silently
    /// replace the active photo just because its section was folded.
    pub fn reveal_active_section(&mut self) {
        let Some(active) = self.active_index else {
            return;
        };
        if self.library_sections().is_empty() || self.visible_position().is_some() {
            return;
        }
        if !self.culling.sections.ordered.contains(&active) {
            return;
        }
        let kind = match self.library_grouping() {
            LibraryGrouping::Grade if self.is_graded(self.entries[active].id) => {
                SectionKind::Graded
            }
            LibraryGrouping::Grade => SectionKind::Ungraded,
            LibraryGrouping::Batch
                if self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.latest.contains(&self.entries[active].id)) =>
            {
                SectionKind::Latest
            }
            LibraryGrouping::Batch => SectionKind::Earlier,
        };
        if let Some(i) = self
            .library_sections()
            .iter()
            .position(|s| s.kind == kind && s.visible.is_empty())
        {
            self.toggle_section(i);
        }
    }

    /// Repartition only when a committed edit crosses the neutral boundary.
    /// Live slider drags and AI proposals do not affect library membership.
    pub(crate) fn refresh_grade_section(&mut self) {
        let Some(index) = self.active_index else {
            return;
        };
        let Some(&previous) = self.culling.sections.graded.get(index) else {
            return;
        };
        let graded = self.is_graded(self.entries[index].id);
        if previous != graded {
            self.culling.sections.graded[index] = graded;
            self.publish_grade_change();
        }
    }

    pub(crate) fn refresh_grade_groups(&mut self) {
        if self.library_grouping() == LibraryGrouping::Grade {
            self.read_grade_flags();
            self.publish_grade_change();
        }
    }

    fn publish_grade_change(&mut self) {
        self.project_sections();
        self.reveal_active_section();
        let revision = &mut self.culling.sections.revision;
        *revision = revision.wrapping_add(1);
    }

    // Reuse these classifications when folding or changing a single photo.
    // The index is the stable source index, not a position in the sorted grid.
    fn read_grade_flags(&mut self) {
        self.culling.sections.graded = self.entries.iter().map(|e| self.is_graded(e.id)).collect();
    }

    pub(super) fn rebuild_sections(&mut self) {
        if self.library_grouping() == LibraryGrouping::Grade {
            self.read_grade_flags();
        } else {
            self.culling.sections.graded.clear();
        }
        self.project_sections();
    }

    fn project_sections(&mut self) {
        use SectionKind::*;
        let grade = self.library_grouping() == LibraryGrouping::Grade;
        let latest = self
            .card
            .as_ref()
            .map(|c| &c.latest)
            .filter(|s| !s.is_empty());
        let sections = &mut self.culling.sections;
        sections.rows.clear();
        self.grid.clear();
        if grade || latest.is_some() {
            let (first, second): (Vec<_>, Vec<_>) =
                sections.ordered.iter().copied().partition(|&i| {
                    if grade {
                        !sections.graded[i]
                    } else {
                        latest.is_some_and(|ids| ids.contains(&self.entries[i].id))
                    }
                });
            if grade {
                sections.append(&mut self.grid, Ungraded, &first);
                sections.append(&mut self.grid, Graded, &second);
            } else if first.is_empty() {
                // A filter or a partially cached card may contain only older shots.
                self.grid.extend(second);
            } else {
                sections.append(&mut self.grid, Latest, &first);
                sections.append(&mut self.grid, Earlier, &second);
            }
        } else {
            self.grid.extend_from_slice(&sections.ordered);
        }
        if self
            .culling
            .reference
            .is_some_and(|i| self.grid.len() < 2 || !self.grid.contains(&i))
        {
            self.end_comparison();
        }
        if !self.targets.is_empty() {
            let visible: HashSet<_> = self.grid.iter().copied().collect();
            self.targets.retain(|i| visible.contains(i));
        }
        self.group_camera_days();
    }
}
