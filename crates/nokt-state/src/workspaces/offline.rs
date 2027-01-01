//! Rebuild a browsable card without opening a single source file. Incomplete
//! passes expose the photos already on disk and retain the online total.
use super::{inventory::Inventory, smart::Header, *};
use crate::{ScanOutcome, SidecarFile};
use nokt_raw::{
    media::{self, CameraMedia},
    sidecar::LocalSidecar,
};
use nokt_types::PhotoId;
use std::{collections::HashMap, io};

fn location(
    media: &CameraMedia,
    entry: &PhotoEntry,
    inventory: &Inventory,
    imports: &imports::Imports,
) -> Result<(LocalSidecar, Option<SidecarFile>), StateError> {
    let relative = entry
        .path
        .strip_prefix(&media.root)
        .map_err(io::Error::other)?;
    if let Some(original) = imports.original(entry.id) {
        let local = LocalSidecar::card_key(media.id, relative, original.identity.sample())?;
        let file = local
            .read_local()?
            .or_else(|| original.inherited.as_deref().cloned());
        return Ok((local, file));
    }
    let stamp = inventory
        .stamp(entry)
        .ok_or(StateError::CardPreviewMissing)?;
    let h = Header::lookup(media, entry, stamp)?;
    if inventory
        .sample(entry)
        .is_some_and(|s| s != h.source.sample)
    {
        return Err(StateError::CardPreviewMissing);
    }
    let local = LocalSidecar::card_key(media.id, relative, h.source.sample)?;
    let file = local.read_local()?.or(h.inherited);
    if file
        .as_ref()
        .is_some_and(|f| f.params.calibration != h.calibration)
    {
        return Err(io::Error::other("Reconnect the card to update calibration.").into());
    }
    Ok((local, file))
}

pub(super) fn resume(
    saved: Workspace,
    token: &CancellationToken,
) -> Result<WorkspaceScan, StateError> {
    let scope = saved
        .origin
        .card
        .as_ref()
        .ok_or_else(|| io::Error::other("Missing card"))?;
    let media = CameraMedia {
        root: saved
            .origin
            .dcim()
            .ok_or(StateError::CardPreviewMissing)?
            .to_owned(),
        id: scope.id,
        label: scope.label.clone(),
    };
    let mut inventory = Inventory::offline(media.clone(), token)?;
    let selected = inventory.select(&saved.origin, scope.batch);
    let imports = imports::Imports::load(&inventory, &selected, token)?;
    let count = selected.len();
    let mut entries = Vec::new();
    let mut files = HashMap::new();
    let mut local_edits = HashMap::new();
    let mut initial_index = 0;
    for e in selected {
        if token.is_cancelled() {
            return Err(io::Error::from(io::ErrorKind::Interrupted).into());
        }
        let Ok((local, file)) = location(&media, &e, &inventory, &imports) else {
            continue;
        };
        if let Some(file) = file {
            files.insert(e.id, file);
        }
        if e.path == saved.active {
            initial_index = entries.len();
        }
        local_edits.insert(e.id, local);
        entries.push(e);
    }
    if entries.is_empty() && saved.sample.is_some() {
        return super::proxy::resume(saved);
    }
    if entries.is_empty() {
        return Err(StateError::CardPreviewMissing);
    }
    let shots = ShotIndex::read_with(&entries, token, |e| inventory.cached_metadata(e))
        .ok_or_else(|| io::Error::from(io::ErrorKind::Interrupted))?;
    let latest = inventory.latest_members(&entries);
    let scan = ScanOutcome {
        entries,
        initial_index,
        skipped_extensions: Vec::new(),
    };
    let folder = Folder::offline_collection(scan, files, local_edits, shots, token)?;
    let card = CardSession {
        imports: Some(imports),
        priority: Default::default(),
        links: Default::default(),
        disconnected: true,
        media,
        batches: if scope.shoot.is_some() {
            vec![]
        } else {
            inventory.batches()
        },
        count,
        latest,
        days: Vec::new(),
    };
    Ok(WorkspaceScan {
        origin: saved.origin.clone(),
        resume: Some(saved),
        folder,
        indexed: true,
        card: Some(card),
        followup: None,
        preparation: None,
    })
}

/// A background media probe is scoped to the volume, never just the drive letter.
#[derive(Clone, Debug)]
pub struct CardProbe {
    linked: Option<PathBuf>,
    id: PhotoId,
    root: PathBuf,
    disconnected: bool,
}

impl CardProbe {
    pub fn changed(&self) -> bool {
        if let Some(path) = &self.linked
            && !self.disconnected
        {
            return !path.is_dir();
        }
        let online = media::identify(&self.root).is_some_and(|card| card.id == self.id)
            || (self.disconnected && media::mounted().iter().any(|card| card.id == self.id));
        online == self.disconnected
    }
}

impl AppState {
    pub fn reconnect_request(&self, view: WorkspaceView) -> Option<OpenRequest> {
        if !self.offline {
            return None;
        }
        if let Some(snapshot) = self.workspace_snapshot(view) {
            return Some(OpenRequest::Resume(snapshot.workspace));
        }
        // A pre-upgrade one-frame recovery has no online snapshot to publish.
        let origin = self.workspace.clone()?;
        let entry = self.active_entry()?;
        Some(OpenRequest::Resume(Workspace {
            origin,
            active: entry.path.clone(),
            count: 1,
            view,
            preferences: self.culling.preferences.clone(),
            sample: self.local_edits.get(&entry.id).map(LocalSidecar::sample),
        }))
    }

    pub fn card_probe(&self) -> Option<CardProbe> {
        let scope = self.workspace.as_ref()?;
        Some(CardProbe {
            linked: scope
                .card
                .as_ref()?
                .linked
                .clone()
                .filter(|_| self.card.as_ref().is_some_and(|c| !c.links.is_empty())),
            id: scope.card.as_ref()?.id,
            root: scope.dcim()?.to_owned(),
            disconnected: self.offline,
        })
    }

    pub fn reconnected_to(&self, previous: &CardProbe) -> bool {
        previous.disconnected
            && !self.offline
            && self
                .card
                .as_ref()
                .is_some_and(|c| c.media.id == previous.id)
    }

    pub fn accepts_probe(&self, probe: &CardProbe) -> bool {
        self.card_probe().is_some_and(|s| {
            s.id == probe.id
                && s.root == probe.root
                && s.disconnected == probe.disconnected
                && s.linked == probe.linked
        }) && !self.interactive_gesture_active
    }

    /// Keep current edits, selection, zoom and filters when a card is ejected.
    pub fn disconnect_card(&mut self) {
        let Some(card) = self.card.as_mut() else {
            return;
        };
        card.disconnected = true;
        self.offline = true;
        self.decode_queue.cancel_current();
        self.thumbnail_queue.cancel();
        if !self.is_active_linear_ready()
            && let Some(e) = self.active_entry()
        {
            self.request_screen_preview(e);
        }
    }
}
