use super::{inventory::Inventory, *};
use crate::ScanOutcome;
use nokt_raw::media::{self, CameraMedia};
use nokt_types::PhotoId;
use std::io;

const FIRST_PAGE: usize = 96;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CardScope {
    pub id: PhotoId,
    pub label: String,
    pub batch: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoot: Option<shoots::Shoot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct CardSession {
    pub(super) imports: Option<Arc<imports::Imports>>,
    pub(super) priority: scheduling::Priority,
    pub(super) links: relink::Links,
    pub(crate) disconnected: bool,
    pub(super) media: CameraMedia,
    pub(super) batches: Vec<(u32, usize)>,
    pub(super) count: usize,
    pub(crate) latest: std::collections::HashSet<PhotoId>,
    pub(super) days: Vec<std::ops::Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedCard {
    media: CameraMedia,
    pub added: usize,
    pub total: usize,
}

impl ConnectedCard {
    pub fn id(&self) -> PhotoId {
        self.media.id
    }

    pub(super) fn discover(media: CameraMedia, token: &CancellationToken) -> Option<Self> {
        let list = Inventory::scan(media.clone(), token).ok()?;
        (!list.entries.is_empty()).then_some(Self {
            media,
            added: list.added,
            total: list.entries.len(),
        })
    }

    pub fn label(&self) -> &str {
        &self.media.label
    }
    pub fn root(&self) -> &Path {
        &self.media.root
    }
    pub fn open(&self) -> OpenRequest {
        OpenRequest::Card(CardRequest {
            folder: self.media.root.clone(),
            recursive: true,
            focus: None,
            media: self.media.clone(),
            batch: None,
            acknowledge_additions: true,
        })
    }
}

/// Poll only the mount list while the launcher is visible. Rebuild counts on
/// arrival and after returning from a workspace. No baseline is written here.
#[derive(Default)]
pub struct CardReader {
    previous: Option<Vec<CameraMedia>>,
}

impl CardReader {
    pub fn refresh(
        &mut self,
        force: bool,
        token: &CancellationToken,
    ) -> Option<Vec<ConnectedCard>> {
        let media = media::mounted();
        if !force && self.previous.as_ref() == Some(&media) {
            return None;
        }
        let mut rows = Vec::new();
        for item in &media {
            if token.is_cancelled() {
                return None;
            }
            if let Some(card) = ConnectedCard::discover(item.clone(), token) {
                rows.push(card);
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.added));
        self.previous = Some(media);
        Some(rows)
    }
}

pub struct CardRequest {
    media: CameraMedia,
    pub(super) folder: PathBuf,
    recursive: bool,
    focus: Option<PathBuf>,
    batch: Option<u32>,
    acknowledge_additions: bool,
}

pub(super) fn resume(
    mut saved: Workspace,
    token: &CancellationToken,
) -> Option<Result<WorkspaceScan, StateError>> {
    let scope = saved.origin.card.as_ref()?;
    let Some(dcim) = saved.origin.dcim() else {
        return Some(Err(StateError::CardPreviewMissing));
    };
    let current = media::identify(dcim)
        .filter(|item| item.id == scope.id)
        .or_else(|| {
            media::mounted()
                .into_iter()
                .find(|item| item.id == scope.id)
        });
    let Some(media) = current else {
        let result = super::offline::resume(saved, token);
        return (!token.is_cancelled()).then_some(result);
    };
    let folder = match saved.origin.relative_folder()? {
        p if p.as_os_str().is_empty() => media.root.clone(),
        p => media.root.join(p),
    };
    let active = saved
        .active
        .strip_prefix(dcim)
        .ok()
        .map(|r| media.root.join(r));
    let request = CardRequest {
        folder: folder.clone(),
        recursive: saved.origin.recursive,
        focus: None,
        media,
        batch: scope.batch,
        acknowledge_additions: false,
    };
    if let Some(active) = active {
        saved.active = active;
    }
    saved.origin.root = folder;
    request.scan(Some(saved), token)
}

impl CardRequest {
    pub(super) fn from_path(path: &Path) -> Option<Self> {
        let volume = path.parent().is_none() || path.parent() == Some(Path::new("/Volumes"));
        let folder = if volume {
            path.join("DCIM")
        } else {
            path.to_owned()
        };
        let media = folder.ancestors().find_map(media::identify)?;
        let (folder, focus) = if folder.is_dir() {
            (folder, None)
        } else if folder.is_file() {
            PhotoEntry::from_path(folder.clone())?;
            (folder.parent()?.to_owned(), Some(folder))
        } else {
            return None;
        };
        let recursive = focus.is_none();
        Some(Self {
            acknowledge_additions: recursive && folder == media.root,
            folder,
            recursive,
            focus,
            media,
            batch: None,
        })
    }

    pub(super) fn scan(
        self,
        resume: Option<Workspace>,
        token: &CancellationToken,
    ) -> Option<Result<WorkspaceScan, StateError>> {
        let result = self.prepare(resume, token);
        (!token.is_cancelled()).then_some(result)
    }

    fn prepare(
        self,
        resume: Option<Workspace>,
        token: &CancellationToken,
    ) -> Result<WorkspaceScan, StateError> {
        let mut inventory = Inventory::scan(self.media.clone(), token)?;
        let batch = self.batch;
        if self.acknowledge_additions {
            inventory.acknowledge_additions();
        }
        let label = if self.folder == self.media.root {
            self.media.label.clone()
        } else {
            self.folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let origin = Origin {
            root: self.folder,
            recursive: self.recursive,
            card: Some(CardScope {
                id: self.media.id,
                label,
                batch,
                shoot: resume.as_ref().and_then(Workspace::shoot).cloned(),
                linked: resume
                    .as_ref()
                    .and_then(Workspace::linked_folder)
                    .map(Path::to_owned),
            }),
        };
        let active = self
            .focus
            .as_deref()
            .or_else(|| resume.as_ref().map(Workspace::last_photo));
        let preparation = Some(inventory.preparation(&origin, active, batch));
        let mut entries = inventory.select(&origin, batch);
        let card = CardSession {
            imports: Some(imports::Imports::load(&inventory, &entries, token)?),
            priority: preparation
                .as_ref()
                .map(|p| p.priority.clone())
                .unwrap_or_default(),
            links: Default::default(),
            disconnected: false,
            media: self.media,
            batches: if origin.shoot().is_some() {
                vec![]
            } else {
                inventory.batches()
            },
            latest: inventory.latest_members(&entries),
            count: entries.len(),
            days: Vec::new(),
        };
        let index = active.and_then(|p| entries.iter().position(|e| e.path == p));
        if self.focus.is_some() && index.is_none() {
            return Err(io::Error::from(io::ErrorKind::NotFound).into());
        }
        let index = index.unwrap_or(0);
        let indexed = resume
            .as_ref()
            .is_some_and(|s| s.preferences.needs_equipment());
        let tail = if entries.len() > FIRST_PAGE && active.is_none() {
            entries.split_off(FIRST_PAGE)
        } else {
            Vec::new()
        };
        let scan = ScanOutcome {
            entries,
            initial_index: index,
            skipped_extensions: vec![],
        };
        let mut folder =
            prepare_folder(scan, token, self.focus.is_some()).ok_or_else(interrupted)??;
        if index < folder.scan.entries.len()
            && !folder
                .unavailable
                .contains_key(&folder.scan.entries[index].id)
        {
            folder.scan.initial_index = index;
        }
        if indexed {
            folder.shots =
                ShotIndex::read_with(&folder.scan.entries, token, |e| inventory.metadata(e))
                    .ok_or_else(interrupted)?;
        }
        inventory.record_samples(&folder);
        inventory.save(token)?;
        let followup = (!indexed).then(|| IndexTask {
            first: folder.scan.entries.clone(),
            tail,
            inventory: Some(inventory),
        });
        Ok(WorkspaceScan {
            preparation,
            folder,
            origin,
            resume,
            indexed,
            card: Some(card),
            followup,
        })
    }
}

fn interrupted() -> io::Error {
    io::ErrorKind::Interrupted.into()
}

pub struct IndexTask {
    first: Vec<PhotoEntry>,
    tail: Vec<PhotoEntry>,
    inventory: Option<Inventory>,
}

pub struct IndexResult {
    more: Option<Folder>,
    shots: ShotIndex,
}

impl WorkspaceScan {
    pub fn take_index_task(&mut self) -> Option<IndexTask> {
        if !self.needs_index() {
            return None;
        }
        self.followup.take().or_else(|| {
            Some(IndexTask {
                first: self.entries().to_vec(),
                tail: vec![],
                inventory: None,
            })
        })
    }
}

impl IndexTask {
    pub fn run(mut self, token: &CancellationToken) -> Option<Result<IndexResult, StateError>> {
        let more = if self.tail.is_empty() {
            None
        } else {
            self.first.extend_from_slice(&self.tail);
            let scan = ScanOutcome {
                entries: self.tail,
                initial_index: 0,
                skipped_extensions: vec![],
            };
            match prepare_folder(scan, token, false)? {
                Ok(folder) => Some(folder),
                Err(err) => return Some(Err(err)),
            }
        };
        let shots = if let Some(mut inventory) = self.inventory {
            if let Some(folder) = &more {
                inventory.record_samples(folder);
            }
            let shots = ShotIndex::read_with(&self.first, token, |e| inventory.metadata(e))?;
            if media::identify(&inventory.media.root).as_ref() != Some(&inventory.media) {
                return Some(Err(StateError::InvalidDirectory(
                    inventory.media.root.display().to_string(),
                )));
            }
            if let Err(err) = inventory.save(token) {
                tracing::warn!("Could not cache camera metadata: {err}");
            }
            shots
        } else {
            ShotIndex::read(&self.first, token)?
        };
        Some(Ok(IndexResult { more, shots }))
    }
}

impl AppState {
    pub fn finish_index(&mut self, result: IndexResult) {
        if let Some(folder) = result.more {
            self.append_camera_folder(folder);
        }
        self.set_shot_index(result.shots);
    }

    pub fn camera_days(&self) -> &[std::ops::Range<usize>] {
        self.card.as_ref().map_or(&[], |c| c.days.as_slice())
    }

    pub(crate) fn group_camera_days(&mut self) {
        if self.card.is_none() {
            return;
        }
        let mut days = Vec::new();
        if self.library_sections().is_empty()
            && self.library_order().0 == crate::LibrarySort::CaptureTime
        {
            let mut start = 0;
            let mut dated = false;
            while start < self.grid.len() {
                let day = self.shot_date(self.entries[self.grid[start]].id);
                dated |= day.is_some();
                let mut end = start + 1;
                while end < self.grid.len()
                    && self.shot_date(self.entries[self.grid[end]].id) == day
                {
                    end += 1;
                }
                days.push(start..end);
                start = end;
            }
            if !dated {
                days.clear();
            }
        }
        if let Some(card) = self.card.as_mut() {
            card.days = days;
        }
    }

    pub fn camera_batches(&self) -> &[(u32, usize)] {
        self.card.as_ref().map_or(&[], |c| c.batches.as_slice())
    }

    pub fn camera_total(&self) -> usize {
        self.card.as_ref().map_or(0, |c| c.count)
    }

    pub fn current_batch(&self) -> Option<u32> {
        self.workspace.as_ref()?.card.as_ref()?.batch
    }

    pub fn camera_request(&self, index: Option<usize>) -> Option<OpenRequest> {
        let card = self.card.as_ref()?;
        let batch = match index {
            Some(i) => Some(card.batches.get(i)?.0),
            None => None,
        };
        if self.offline {
            let mut saved = self
                .workspace_snapshot(WorkspaceView {
                    library: true,
                    single: false,
                    density: 1,
                    scroll: 0.,
                })?
                .workspace;
            saved.origin.card.as_mut()?.batch = batch;
            // Never fall back to the previous batch's emergency frame.
            saved.sample = None;
            saved.preferences = LibraryPreferences::for_card();
            return Some(OpenRequest::Resume(saved));
        }
        let origin = self.workspace.as_ref()?;
        Some(OpenRequest::Card(CardRequest {
            folder: origin.root.clone(),
            recursive: origin.recursive,
            focus: None,
            media: card.media.clone(),
            batch,
            acknowledge_additions: false,
        }))
    }
}
