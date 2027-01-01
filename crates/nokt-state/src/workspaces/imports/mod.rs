//! Import is opt-in. Keep the card's IDs and edit keys even when reading a
//! verified local original. A session publishes each file only after commit.
mod copy;
mod receipt;

use super::{inventory::Inventory, smart::Stamp, *};
use nokt_raw::{media::CameraMedia, sidecar::LocalSidecar};
use nokt_types::PhotoId;
use std::{
    collections::HashMap,
    io,
    sync::{
        OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("Choose a folder outside the camera card")]
    Destination,
    #[error("Card or original changed: {0}")]
    Changed(PathBuf),
    #[error("A different file already exists: {0}")]
    Conflict(PathBuf),
    #[error("Import cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Photo(#[from] nokt_raw::RawError),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImportStatus {
    pub total: usize,
    pub done: usize,
    pub remaining_bytes: u64,
    pub latest: bool,
}

#[derive(Debug)]
struct Item {
    relative: PathBuf,
    batch: u32,
    stamp: Stamp,
    sample: Option<u64>,
    local: OnceLock<Box<receipt::Original>>,
}

#[derive(Debug)]
pub(super) struct Imports {
    media: CameraMedia,
    items: HashMap<PhotoId, Item>,
    scope: Vec<PhotoId>,
    latest: bool,
    done: AtomicUsize,
    remaining: AtomicU64,
}

impl Imports {
    pub(super) fn load(
        inv: &Inventory,
        entries: &[PhotoEntry],
        token: &CancellationToken,
    ) -> io::Result<Arc<Self>> {
        let latest = entries.iter().any(|e| inv.is_latest(e));
        let mut items = HashMap::new();
        let mut scope = Vec::new();
        let mut done = 0;
        let mut bytes = 0;
        let records = receipt::directory(inv.media.id).ok().filter(|p| p.is_dir());
        for e in entries {
            if token.is_cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let selected = !latest || inv.is_latest(e);
            if !selected && records.is_none() {
                continue;
            }
            let Some(stamp) = inv.stamp(e) else { continue };
            let item = Item {
                relative: e
                    .path
                    .strip_prefix(&inv.media.root)
                    .map_err(io::Error::other)?
                    .to_owned(),
                batch: inv.batch_of(e).unwrap_or_default(),
                sample: inv.sample(e),
                stamp,
                local: OnceLock::new(),
            };
            if let Some(dir) = &records
                && let Some(original) = receipt::lookup(dir, &item)
            {
                let _ = item.local.set(Box::new(original));
            }
            if selected {
                scope.push(e.id);
                if item.local.get().is_some() {
                    done += 1;
                } else {
                    bytes += stamp.bytes;
                }
            }
            if selected || item.local.get().is_some() {
                items.insert(e.id, item);
            }
        }
        Ok(Arc::new(Self {
            media: inv.media.clone(),
            items,
            scope,
            latest,
            remaining: AtomicU64::new(bytes),
            done: AtomicUsize::new(done),
        }))
    }

    fn status(&self) -> ImportStatus {
        ImportStatus {
            latest: self.latest,
            total: self.scope.len(),
            done: self.done.load(Ordering::Acquire),
            remaining_bytes: self.remaining.load(Ordering::Acquire),
        }
    }

    pub(super) fn original(&self, id: PhotoId) -> Option<&receipt::Original> {
        self.items.get(&id)?.local.get().map(Box::as_ref)
    }
}

pub struct ImportTask {
    plan: Arc<Imports>,
}

impl ImportTask {
    pub fn status(&self) -> ImportStatus {
        self.plan.status()
    }

    /// The session token also interrupts a large file on ejection or navigation.
    pub fn run(
        &self,
        folder: &Path,
        session: &CancellationToken,
        cancel: &CancellationToken,
        mut progress: impl FnMut(ImportStatus),
    ) -> Result<(), ImportError> {
        let check = || {
            if session.is_cancelled() || cancel.is_cancelled() {
                Err(ImportError::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        let worker = copy::Worker::new(&self.plan.media, folder, check)?;
        for id in &self.plan.scope {
            check()?;
            let item = &self.plan.items[id];
            if item.local.get().is_some() {
                continue;
            }
            let original = worker.import(item)?;
            if item.local.set(Box::new(original)).is_ok() {
                self.plan
                    .remaining
                    .fetch_sub(item.stamp.bytes, Ordering::Release);
                self.plan.done.fetch_add(1, Ordering::Release);
                progress(self.status());
            }
        }
        Ok(())
    }
}

/// An import may finish while the export picker is open. The copy keeps the
/// card filename, even when its edit identity is no longer usable for decode.
pub(crate) struct ImportedPaths(Arc<Imports>);

impl ImportedPaths {
    pub(crate) fn get(&self, id: PhotoId) -> Option<&Path> {
        Some(&self.0.original(id)?.path)
    }
}

impl AppState {
    pub(crate) fn imported_paths(&self) -> Option<ImportedPaths> {
        self.card.as_ref()?.imports.clone().map(ImportedPaths)
    }

    pub fn import_status(&self) -> ImportStatus {
        self.card
            .as_ref()
            .and_then(|c| c.imports.as_ref())
            .map(|i| i.status())
            .unwrap_or_default()
    }

    pub fn import_task(&self) -> Option<ImportTask> {
        let plan = self.card.as_ref()?.imports.as_ref()?;
        let status = plan.status();
        (!self.offline && status.done < status.total).then(|| ImportTask { plan: plan.clone() })
    }

    pub(crate) fn imported_source(&self, id: PhotoId) -> Option<(&Path, &LocalSidecar)> {
        let file = self.card.as_ref()?.imports.as_ref()?.original(id)?;
        (self.local_edits.get(&id)?.sample() == file.identity.sample())
            .then_some((&file.path, &file.identity))
    }

    pub fn active_imported(&self) -> bool {
        self.active_entry()
            .is_some_and(|e| self.imported_source(e.id).is_some())
    }

    /// Preserve the original entry for thumbnails, selection, and edit history.
    pub(crate) fn decode_entry(&self, entry: &PhotoEntry) -> Option<PhotoEntry> {
        let mut source = entry.clone();
        if self.offline {
            source.path = self.imported_source(entry.id)?.0.to_owned();
        }
        Some(source)
    }
}
