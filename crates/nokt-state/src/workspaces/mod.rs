//! A workspace remembers how the user browsed a directory. The directory
//! remains the source of truth, including additions and removals while closed.
mod camera;
mod imports;
pub(super) use camera::CardSession;
pub(crate) use imports::ImportedPaths;
pub use imports::{ImportError, ImportStatus, ImportTask};
mod inventory;
mod launcher;
pub use launcher::{CardShortcut, Launcher};
mod legacy;
mod offline;
mod smart;
pub use offline::CardProbe;
mod organize;
mod preparation;
mod relink;
mod scheduling;
mod shoots;
pub use organize::WorkspaceAction;
pub use preparation::{OfflineProgress, OfflineTask};
pub use shoots::WorkspaceInfo;
pub(crate) use smart::Source as OfflineSource;
mod proxy;
pub(crate) use proxy::Preview as OfflinePreview;
mod store;
pub use camera::{CardReader, ConnectedCard, IndexResult, IndexTask};
#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod offline_tests;
#[cfg(test)]
mod tests;
pub use store::{WorkspaceError, WorkspaceHistory, WorkspaceWriter};

use super::{
    AppState, CancellationToken, Folder, ShotIndex, StateError, ThumbnailRgba8,
    culling::LibraryPreferences, prepare_folder, scan_folder_for_browser, scanner,
};
use nokt_types::PhotoEntry;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Origin {
    root: PathBuf,
    recursive: bool,
    #[serde(default)]
    card: Option<camera::CardScope>,
}

impl Origin {
    fn dcim(&self) -> Option<&Path> {
        self.root.ancestors().find(|p| nokt_raw::media::is_dcim(p))
    }

    fn relative_folder(&self) -> Option<&Path> {
        self.root.strip_prefix(self.dcim()?).ok()
    }

    fn includes(&self, path: &Path) -> bool {
        if self.recursive {
            path.starts_with(&self.root)
        } else {
            path.parent() == Some(&self.root)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceView {
    pub library: bool,
    pub single: bool,
    pub density: i32,
    pub scroll: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    origin: Origin,
    active: PathBuf,
    count: usize,
    view: WorkspaceView,
    preferences: LibraryPreferences,
    #[serde(default)]
    sample: Option<u64>,
}

impl Workspace {
    pub fn is_camera_workspace(&self) -> bool {
        self.origin.card.is_some() || self.origin.dcim().is_some()
    }

    pub fn card_label(&self) -> Option<&str> {
        Some(&self.origin.card.as_ref()?.label)
    }

    pub fn batch(&self) -> Option<u32> {
        self.origin.card.as_ref()?.batch
    }

    pub fn same_scope(&self, other: &Self) -> bool {
        let same_folder = self.origin.relative_folder() == other.origin.relative_folder()
            && self.origin.recursive == other.origin.recursive;
        match (&self.origin.card, &other.origin.card) {
            (Some(a), Some(b)) => {
                a.id == b.id
                    && a.batch == b.batch
                    && same_folder
                    && a.shoot.as_ref().map(|s| s.id) == b.shoot.as_ref().map(|s| s.id)
            }
            (None, None) => self.root() == other.root(),
            // Retire a plain-folder row only when the same shot was recovered.
            (Some(card), None) | (None, Some(card)) => {
                card.batch.is_none()
                    && card.shoot.is_none()
                    && same_folder
                    && self.sample == other.sample
                    && (self.sample.is_some() || self.root() == other.root())
                    && self.active.strip_prefix(self.root()).ok()
                        == other.active.strip_prefix(other.root()).ok()
            }
        }
    }

    pub fn root(&self) -> &Path {
        &self.origin.root
    }
    pub fn last_photo(&self) -> &Path {
        &self.active
    }
    pub fn photo_count(&self) -> usize {
        self.count
    }
}

#[derive(Clone, Debug)]
pub struct WorkspaceCard {
    pub workspace: Workspace,
    pub info: WorkspaceInfo,
    pub cover: Option<Arc<ThumbnailRgba8>>,
    preview: Option<proxy::Preview>,
}

pub enum OpenRequest {
    Path(PathBuf),
    Resume(Workspace),
    Relink(Workspace, PathBuf),
    Card(camera::CardRequest),
}

pub struct WorkspaceScan {
    preparation: Option<OfflineTask>,
    folder: Folder,
    origin: Origin,
    resume: Option<Workspace>,
    indexed: bool,
    card: Option<camera::CardSession>,
    followup: Option<IndexTask>,
}

impl OpenRequest {
    pub fn path(&self) -> &Path {
        match self {
            Self::Path(path) | Self::Relink(_, path) => path,
            Self::Resume(workspace) => workspace.root(),
            Self::Card(request) => &request.folder,
        }
    }

    /// Background only. Re-opening a single photo's workspace must not
    /// widen its original sibling-only scope, even if the photo is gone.
    pub fn scan(self, token: &CancellationToken) -> Option<Result<WorkspaceScan, StateError>> {
        if token.is_cancelled() {
            return None;
        }
        let (origin, resume, result) = match self {
            Self::Relink(saved, path) => return relink::open(saved, path, token, true),
            Self::Card(request) => return request.scan(None, token),
            Self::Path(path) => {
                let path = match std::path::absolute(path) {
                    Ok(path) => path,
                    Err(err) => return Some(Err(err.into())),
                };
                // A direct open must never silently select a sibling of an unsupported file.
                if nokt_types::ImageFormat::from_path(&path).is_none() && path.is_file() {
                    return Some(Err(StateError::UnsupportedPhoto(
                        path.display().to_string(),
                    )));
                }
                if let Some(request) = camera::CardRequest::from_path(&path) {
                    return request.scan(None, token);
                }
                let recursive = path.is_dir();
                let root = if recursive {
                    path.clone()
                } else {
                    path.parent().unwrap_or(&path).to_owned()
                };
                (
                    Origin {
                        root,
                        recursive,
                        card: None,
                    },
                    None,
                    scan_folder_for_browser(&path, token)?,
                )
            }
            Self::Resume(mut saved) => {
                if let Some(path) = saved.linked_folder() {
                    let path = path.to_owned();
                    return relink::open(saved, path, token, false);
                }
                if saved.is_camera_workspace() {
                    if saved.origin.card.is_none()
                        && let Err(e) = legacy::identify(&mut saved, token)
                    {
                        return (!token.is_cancelled()).then_some(Err(e));
                    }
                    return camera::resume(saved, token);
                }
                let origin = saved.origin.clone();
                let depth = if origin.recursive {
                    scanner::MAX_SCAN_DEPTH
                } else {
                    0
                };
                let scan = match scanner::scan_tree(&origin.root, depth, token) {
                    Ok(scan) => scan,
                    Err(err) => return Some(Err(err)),
                };
                if token.is_cancelled() {
                    return None;
                }
                (origin, Some(saved), prepare_folder(scan, token, false)?)
            }
        };
        let mut folder = match result {
            Ok(folder) => folder,
            Err(err) => return Some(Err(err)),
        };
        let mut indexed = false;
        if let Some(saved) = &resume {
            if let Some(i) = folder
                .scan
                .entries
                .iter()
                .position(|e| e.path == saved.active && !folder.unavailable.contains_key(&e.id))
            {
                folder.scan.initial_index = i;
            }
            // Equipment filters need the index before deciding which photo is visible.
            if saved.preferences.needs_equipment() {
                folder.shots = ShotIndex::read(&folder.scan.entries, token)?;
                indexed = true;
            }
        }
        (!token.is_cancelled()).then_some(Ok(WorkspaceScan {
            preparation: None,
            folder,
            origin,
            resume,
            indexed,
            card: None,
            followup: None,
        }))
    }
}

impl WorkspaceScan {
    pub fn take_offline_task(&mut self) -> Option<OfflineTask> {
        self.preparation.take()
    }
    pub fn entries(&self) -> &[PhotoEntry] {
        &self.folder.scan.entries
    }
    pub fn skipped_extensions(&self) -> &[String] {
        &self.folder.scan.skipped_extensions
    }
    pub fn needs_index(&self) -> bool {
        !self.indexed && !self.entries().is_empty()
    }
}

impl AppState {
    pub fn open_workspace(&mut self, scan: WorkspaceScan) -> Result<WorkspaceView, StateError> {
        let count = self.open_session(scan.folder, scan.card)?;
        let mut view = WorkspaceView {
            library: scan.origin.recursive && count > 1,
            single: false,
            density: 1,
            scroll: 0.0,
        };
        if self.card.is_some() {
            view.library = scan.origin.recursive;
            self.culling.preferences = LibraryPreferences::for_card();
            self.rebuild_grid();
        }
        self.workspace = Some(scan.origin);
        if let Some(saved) = scan.resume {
            self.culling.preferences = saved.preferences;
            self.rebuild_grid();
            view = saved.view;
            view.density = view.density.clamp(0, 2);
            view.scroll = view.scroll.min(0.);
            if view.library {
                self.reveal_active_section();
                self.ensure_visible()?;
            }
            view.single &= view.library && self.visible_position().is_some();
        }
        Ok(view)
    }

    pub fn workspace_snapshot(&self, view: WorkspaceView) -> Option<WorkspaceCard> {
        // Legacy one-photo recovery cannot represent the online scope.
        if self.offline && self.card.is_none() {
            return None;
        }
        let entry = self.active_entry()?;
        Some(WorkspaceCard {
            info: WorkspaceInfo::default(),
            workspace: Workspace {
                origin: self.workspace.clone()?,
                active: self.original_path(entry).to_owned(),
                count: self.card.as_ref().map_or(self.entries.len(), |c| c.count),
                sample: self.local_edits.get(&entry.id).map(|s| s.sample()),
                view,
                preferences: self.culling.preferences.clone(),
            },
            cover: self.thumbnail_cache.peek(&entry.id).cloned(),
            preview: self.proxy_snapshot(entry.id),
        })
    }
}
