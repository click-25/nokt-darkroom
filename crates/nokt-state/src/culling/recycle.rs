//! A rejected mark is inert. Only the separately reviewed list of visible
//! rejected source files can enter this worker. Sidecars are never candidates.
use super::{AppState, PhotoEntry, PhotoId, StateError};
use crate::{CancellationToken, EditParams};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceStamp {
    bytes: u64,
    created: Option<SystemTime>,
    modified: SystemTime,
}

impl SourceStamp {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || path.to_str().is_none() {
            return Err(io::Error::other("Not a regular, unambiguous photo path"));
        }
        Ok(Self {
            bytes: meta.len(),
            created: meta.created().ok(),
            modified: meta.modified()?,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecyclePlan(Vec<(PathBuf, Option<SourceStamp>)>);

#[derive(Debug, Default)]
pub struct RecycleReport {
    moved: HashSet<PathBuf>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

impl RecycleReport {
    pub fn moved_count(&self) -> usize {
        self.moved.len()
    }
}

impl RecyclePlan {
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(|(path, _)| path.as_path())
    }

    /// Consumes the reviewed plan once. Must run off the UI thread.
    /// No permanent-delete fallback when the OS bin is unavailable.
    pub fn execute_confirmed(self, token: &CancellationToken) -> RecycleReport {
        let context = trash::TrashContext::new();
        #[cfg(target_os = "macos")]
        let context = {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            let mut context = context;
            context.set_delete_method(DeleteMethod::NsFileManager);
            context
        };
        self.execute_with(token, |path| context.delete(path).map_err(io::Error::other))
    }

    fn execute_with(
        self,
        token: &CancellationToken,
        mut recycle: impl FnMut(&Path) -> io::Result<()>,
    ) -> RecycleReport {
        let mut result = RecycleReport::default();
        for (path, expected) in self.0 {
            if token.is_cancelled() {
                result.cancelled = true;
                break;
            }
            let moved = SourceStamp::read(&path).and_then(|stamp| {
                if Some(stamp) != expected {
                    return Err(io::Error::other("File changed since folder was opened"));
                }
                recycle(&path)
            });
            match moved {
                Ok(()) => {
                    result.moved.insert(path);
                }
                Err(error) => result.errors.push(format!("{} · {error}", path.display())),
            }
        }
        result
    }
}

impl AppState {
    fn visible_rejects(&self) -> impl Iterator<Item = &PhotoEntry> {
        self.grid
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .filter(|e| {
                !self.offline
                    && self.card.is_none()
                    && !self.unavailable.contains_key(&e.id)
                    && self.marks(e.id).2
            })
    }

    pub fn rejected_count(&self) -> usize {
        self.visible_rejects().count()
    }

    pub fn review_rejected(&self) -> RecyclePlan {
        RecyclePlan(
            self.visible_rejects()
                .map(|e| (e.path.clone(), self.culling.sources.get(&e.id).copied()))
                .collect(),
        )
    }

    /// Reconcile only results actually reported as moved. Rebase all numeric
    /// indices; keep edits, selection by ID and filtering for the survivors.
    pub fn apply_recycle_report(&mut self, report: &RecycleReport) -> Result<(), StateError> {
        if report.moved.is_empty() {
            return Ok(());
        }
        let previous = self.active_entry().map(|e| e.id);
        self.end_comparison();
        self.clear_targets();
        self.clear_active_preset();
        self.decode_queue.cancel_current();
        self.thumbnail_queue.cancel();
        self.entries.retain(|e| !report.moved.contains(&e.path));
        let keep: HashSet<PhotoId> = self.entries.iter().map(|e| e.id).collect();
        self.culling.sources.retain(|id, _| keep.contains(id));
        self.culling.shots.retain(&keep);
        self.library.retain(|id, _| keep.contains(id));
        self.histories.retain(|id, _| keep.contains(id));
        self.has_saved_sidecar.retain(|id, _| keep.contains(id));
        self.linear_ready_ids.retain(|id| keep.contains(id));
        self.ai_on_workspace_changed(&keep);
        for path in &report.moved {
            let id = PhotoId::from_path(path);
            self.thumbnail_cache.pop(&id);
            self.preview_cache.remove(&id);
        }
        self.rebuild_grid();
        self.active_index = None;
        let next = self
            .entries
            .iter()
            .position(|e| Some(e.id) == previous)
            .or_else(|| {
                self.grid
                    .iter()
                    .copied()
                    .find(|&i| self.selectable_candidate(i))
            })
            .or_else(|| (0..self.entries.len()).find(|&i| self.selectable_candidate(i)));
        if let Some(i) = next {
            self.select_index(i)?;
            self.ensure_visible()?;
        } else {
            self.live_params = EditParams::neutral();
            self.active_mask_index = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    #[ignore = "uses the system recycle bin on one newly created temporary JPEG"]
    fn recycle_disposable_jpeg_preserves_sidecar_and_clears_selection() -> TestResult {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("nokt-recycle-test.jpg");
        image::RgbImage::new(4, 4).save(&path)?;
        let mut state = AppState::default();
        state.open_path(folder.path())?;
        state.mark(7);
        let sidecar = state.save_active_sidecar()?.ok_or("no sidecar")?;
        let plan = state.review_rejected();
        assert_eq!(plan.paths().collect::<Vec<_>>(), [path.as_path()]);
        let report = plan.execute_confirmed(&CancellationToken::new());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.moved_count(), 1);
        state.apply_recycle_report(&report)?;
        assert!(sidecar.exists() && !path.exists());
        assert!(state.active_entry().is_none() && state.grid().is_empty());
        Ok(())
    }

    #[test]
    fn recycle_requires_unchanged_physical_files_and_applies_only_successes() -> TestResult {
        let folder = tempfile::tempdir()?;
        let a = folder.path().join("a.jpg");
        let b = folder.path().join("b.jpg");
        let c = folder.path().join("c.jpg");
        for path in [&a, &b, &c] {
            image::RgbImage::new(4, 4).save(path)?;
        }
        let mut state = AppState::default();
        state.open_path(folder.path())?;
        state.mark(7);
        let sidecar = state.save_active_sidecar()?.ok_or("missing sidecar")?;
        state.select_index(1)?;
        state.mark(7);
        let plan = state.review_rejected();
        assert_eq!(plan.paths().collect::<Vec<_>>(), [a.as_path(), b.as_path()]);
        fs::write(&b, b"changed")?;
        let mut seen = Vec::new();
        let report = plan.execute_with(&CancellationToken::new(), |path| {
            seen.push(path.to_owned());
            Ok(())
        });
        assert_eq!(seen, std::slice::from_ref(&a));
        assert_eq!(report.errors.len(), 1);
        state.apply_recycle_report(&report)?;
        assert_eq!(state.active_index(), Some(0));
        assert_eq!(state.entries()[0].path, b);
        assert_eq!(state.rejected_count(), 1);
        assert!(sidecar.exists() && a.exists() && b.exists() && c.exists());
        let token = CancellationToken::new();
        token.cancel();
        let report = state
            .review_rejected()
            .execute_with(&token, |_| Err(io::Error::other("must not run")));
        assert!(report.cancelled && report.errors.is_empty());
        Ok(())
    }
}
