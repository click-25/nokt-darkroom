use super::{AppState, Culling, LibrarySort, PhotoEntry, PhotoId};
use crate::CancellationToken;
use nokt_types::PhotoMetadata;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

/// Rebuilt from the current folder. It is never written to disk.
#[derive(Default, Debug)]
pub struct ShotIndex {
    metadata: HashMap<PhotoId, PhotoMetadata>,
    cameras: Vec<String>,
    lenses: Vec<String>,
}

impl ShotIndex {
    /// Run on a cancellable worker, after the first grid has already appeared.
    pub fn read(entries: &[PhotoEntry], cancel: &CancellationToken) -> Option<Self> {
        Self::read_with(entries, cancel, |entry| {
            nokt_raw::exif::read_library_metadata(&entry.path).ok()
        })
    }

    pub(crate) fn read_with(
        entries: &[PhotoEntry],
        cancel: &CancellationToken,
        mut read: impl FnMut(&PhotoEntry) -> Option<PhotoMetadata>,
    ) -> Option<Self> {
        let mut shots = Self::default();
        for entry in entries {
            if cancel.is_cancelled() {
                return None;
            }
            if let Some(m) = read(entry) {
                shots.metadata.insert(entry.id, m);
            }
        }
        if cancel.is_cancelled() {
            return None;
        }
        shots.collect_equipment();
        Some(shots)
    }

    pub(super) fn retain(&mut self, keep: &std::collections::HashSet<PhotoId>) {
        self.metadata.retain(|id, _| keep.contains(id));
        self.collect_equipment();
    }

    fn collect_equipment(&mut self) {
        let collect = |field: fn(&PhotoMetadata) -> Option<&str>| {
            self.metadata
                .values()
                .filter_map(field)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        self.cameras = collect(camera_name);
        self.lenses = collect(|m| m.lens_model.as_deref());
    }
}

fn camera_name(metadata: &PhotoMetadata) -> Option<&str> {
    metadata
        .camera_model
        .as_deref()
        .or(metadata.camera_make.as_deref())
}

impl Culling {
    pub(super) fn matches_equipment(&self, id: PhotoId) -> bool {
        if self.preferences.camera.is_none() && self.preferences.lens.is_none() {
            return true;
        }
        let Some(m) = self.shots.metadata.get(&id) else {
            return false;
        };
        self.preferences
            .camera
            .as_deref()
            .is_none_or(|name| camera_name(m) == Some(name))
            && self
                .preferences
                .lens
                .as_deref()
                .is_none_or(|name| m.lens_model.as_deref() == Some(name))
    }
}

/// Unknown metadata always sorts last, even when descending.
fn known_first<T: Ord>(left: Option<T>, right: Option<T>, desc: bool) -> Ordering {
    match (left, right) {
        (Some(a), Some(b)) if desc => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

impl AppState {
    pub fn offline_metadata(&self) -> Option<String> {
        if !self.offline {
            return None;
        }
        let id = self.active_entry()?.id;
        Some(crate::metadata::format_lines(
            self.culling.shots.metadata.get(&id)?.clone(),
        ))
    }

    pub fn set_shot_index(&mut self, mut shots: ShotIndex) {
        shots.retain(&self.entries.iter().map(|e| e.id).collect());
        self.culling.shots = shots;
        self.rebuild_grid();
    }

    pub fn shot_date(&self, id: PhotoId) -> Option<&str> {
        self.culling
            .shots
            .metadata
            .get(&id)?
            .captured_at
            .as_deref()?
            .get(..10)
    }

    pub fn cameras(&self) -> &[String] {
        &self.culling.shots.cameras
    }

    pub fn lenses(&self) -> &[String] {
        &self.culling.shots.lenses
    }

    pub fn camera_filter(&self) -> Option<&str> {
        self.culling.preferences.camera.as_deref()
    }

    pub fn lens_filter(&self) -> Option<&str> {
        self.culling.preferences.lens.as_deref()
    }

    pub fn filter_camera(&mut self, index: Option<usize>) {
        self.culling.preferences.camera = index.and_then(|i| self.cameras().get(i).cloned());
        self.refresh_filtered_grid();
    }

    pub fn filter_lens(&mut self, index: Option<usize>) {
        self.culling.preferences.lens = index.and_then(|i| self.lenses().get(i).cloned());
        self.refresh_filtered_grid();
    }

    pub(super) fn compare_shots(&self, left: usize, right: usize) -> Ordering {
        let (a, b) = (&self.entries[left], &self.entries[right]);
        let desc = self.culling.preferences.descending;
        let index = &self.culling.shots.metadata;
        let metadata = || (index.get(&a.id), index.get(&b.id));
        let order = match self.culling.preferences.sort {
            LibrarySort::FileName => known_first(Some(&a.file_name), Some(&b.file_name), desc),
            LibrarySort::CaptureTime => {
                let (a, b) = metadata();
                known_first(
                    a.and_then(|m| m.captured_at.as_deref()),
                    b.and_then(|m| m.captured_at.as_deref()),
                    desc,
                )
            }
            LibrarySort::Rating => {
                known_first(Some(self.marks(a.id).0), Some(self.marks(b.id).0), desc)
            }
            LibrarySort::FocalLength => {
                // EXIF focal lengths are unsigned rational values. For positive
                // finite floats the raw bit pattern is monotonically ordered.
                let focal = |m: &PhotoMetadata| {
                    m.focal_length_mm
                        .filter(|v| v.is_finite() && *v > 0.)
                        .map(f32::to_bits)
                };
                let (a, b) = metadata();
                known_first(a.and_then(focal), b.and_then(focal), desc)
            }
            LibrarySort::Iso => {
                let (a, b) = metadata();
                known_first(a.and_then(|m| m.iso), b.and_then(|m| m.iso), desc)
            }
        };
        // Camera entries already arrive newest file first, including files without EXIF.
        if self.card.is_some() && self.culling.preferences.sort == LibrarySort::CaptureTime {
            return order.then_with(|| {
                if desc {
                    left.cmp(&right)
                } else {
                    right.cmp(&left)
                }
            });
        }
        order
            .then_with(|| a.file_name.cmp(&b.file_name))
            .then_with(|| a.path.cmp(&b.path))
    }
}
