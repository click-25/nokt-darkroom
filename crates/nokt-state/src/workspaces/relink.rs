//! Link a verified copy without changing the camera-relative edit destination.
//! Never publish a partially matched folder, or use its path for card edits.
use super::{inventory::Inventory, smart::Header, *};
use crate::{ScanOutcome, culling::SourceStamp};
use nokt_raw::{media::CameraMedia, sidecar::LocalSidecar};
use nokt_types::PhotoId;
use std::{
    collections::{HashMap, HashSet},
    io,
};

#[derive(Debug)]
pub(super) struct Link {
    original: PathBuf,
    source: LocalSidecar,
}
pub(super) type Links = HashMap<PhotoId, Link>;

impl Workspace {
    pub fn linked_folder(&self) -> Option<&Path> {
        self.origin.card.as_ref()?.linked.as_deref()
    }
    pub(super) fn media(&self) -> Option<CameraMedia> {
        let scope = self.origin.card.as_ref()?;
        Some(CameraMedia {
            root: self.origin.dcim()?.to_owned(),
            id: scope.id,
            label: scope.label.clone(),
        })
    }
}

impl AppState {
    pub(super) fn original_path<'a>(&'a self, entry: &'a PhotoEntry) -> &'a Path {
        self.card
            .as_ref()
            .and_then(|c| c.links.get(&entry.id))
            .map_or(&entry.path, |l| &l.original)
    }
    pub(crate) fn export_source_identity(&self, id: PhotoId) -> Option<LocalSidecar> {
        self.card
            .as_ref()?
            .links
            .get(&id)
            .map(|l| l.source.clone())
            .or_else(|| self.local_edits.get(&id).cloned())
    }
}

pub(super) fn open(
    saved: Workspace,
    path: PathBuf,
    token: &CancellationToken,
    explicit: bool,
) -> Option<Result<WorkspaceScan, StateError>> {
    let result = resolve(saved.clone(), path, token);
    if token.is_cancelled() {
        return None;
    }
    if !explicit && result.is_err() {
        return camera::resume(saved, token);
    }
    Some(result)
}

fn resolve(
    mut saved: Workspace,
    path: PathBuf,
    t: &CancellationToken,
) -> Result<WorkspaceScan, StateError> {
    let media = saved.media().ok_or(StateError::CardPreviewMissing)?;
    let mut inventory = Inventory::offline(media.clone(), t)?;
    let originals = inventory.select(&saved.origin, saved.batch());
    let total = originals.len();
    let mut candidates = HashMap::<String, Vec<_>>::new();
    let scan = scanner::scan_tree(&path, scanner::MAX_SCAN_DEPTH, t)?;
    for entry in scan.entries {
        candidates
            .entry(entry.file_name.to_lowercase())
            .or_default()
            .push(entry);
    }
    let mut entries = vec![];
    let mut links = Links::new();
    let mut files = HashMap::new();
    let mut edits = HashMap::new();
    let mut sources = HashMap::new();
    let mut used = HashSet::new();
    let mut latest = HashSet::new();
    let mut initial_index = 0;
    for original in originals {
        if t.is_cancelled() {
            return Err(io::Error::from(io::ErrorKind::Interrupted).into());
        }
        let Some(stamp) = inventory.stamp(&original) else {
            continue;
        };
        let header = Header::lookup(&media, &original, stamp).ok();
        let Some(sample) = inventory
            .sample(&original)
            .or_else(|| header.as_ref().map(|h| h.source.sample))
        else {
            continue;
        };
        let Some(choices) = candidates.get(&original.file_name.to_lowercase()) else {
            continue;
        };
        let mut matches = choices.iter().filter_map(|e| {
            if t.is_cancelled() || std::fs::metadata(&e.path).ok()?.len() != stamp.bytes {
                return None;
            }
            let source = LocalSidecar::locate(&e.path).ok()?;
            (source.sample() == sample).then_some((e, source))
        });
        let Some((entry, source)) = matches.next() else {
            continue;
        };
        if entry.path == original.path {
            continue;
        }
        if matches.next().is_some() || !used.insert(entry.id) {
            continue;
        }
        let relative = original
            .path
            .strip_prefix(&media.root)
            .map_err(io::Error::other)?;
        let local = LocalSidecar::card_key(media.id, relative, sample)?;
        if let Some(file) = local.read_local()?.or_else(|| {
            header
                .filter(|h| h.source.sample == sample)
                .and_then(|h| h.inherited)
        }) {
            files.insert(entry.id, file);
        }
        if original.path == saved.active {
            initial_index = entries.len();
        }
        sources.insert(entry.id, SourceStamp::read(&entry.path)?);
        edits.insert(entry.id, local);
        if inventory.is_latest(&original) {
            latest.insert(entry.id);
        }
        links.insert(
            entry.id,
            Link {
                original: original.path,
                source,
            },
        );
        entries.push(entry.clone());
    }
    if total == 0 || entries.len() != total || total < saved.count {
        return Err(StateError::RelinkMismatch {
            matched: entries.len(),
            total: total.max(saved.count),
        });
    }
    let shots =
        ShotIndex::read(&entries, t).ok_or_else(|| io::Error::from(io::ErrorKind::Interrupted))?;
    let scan = ScanOutcome {
        entries,
        initial_index,
        skipped_extensions: vec![],
    };
    let mut folder = Folder::offline_collection(scan, files, edits, shots, t)?;
    folder.sources = sources;
    if let Some(scope) = saved.origin.card.as_mut() {
        scope.linked = Some(path);
    }
    Ok(WorkspaceScan {
        origin: saved.origin.clone(),
        resume: Some(saved),
        folder,
        indexed: true,
        card: Some(CardSession {
            imports: None,
            media,
            links,
            disconnected: false,
            batches: vec![],
            count: total,
            latest,
            days: vec![],
            priority: Default::default(),
        }),
        followup: None,
        preparation: None,
    })
}
