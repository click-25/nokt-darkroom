//! A shoot references the card inventory. A new batch under the same file
//! name cannot silently join an older shoot. No original path is stored twice.
use super::{inventory::Inventory, smart::Header, store::Recent, *};
use nokt_types::PhotoId;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Shoot {
    pub id: u64,
    pub members: Arc<BTreeMap<PhotoId, u32>>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceInfo {
    pub title: String,
    pub hidden: bool,
    pub dates: String,
    pub ready: usize,
    pub imported: usize,
    pub bytes: u64,
    pub measured: bool,
}

impl Origin {
    pub(super) fn shoot(&self) -> Option<&Shoot> {
        self.card.as_ref()?.shoot.as_ref()
    }
}
impl Workspace {
    pub(super) fn shoot(&self) -> Option<&Shoot> {
        self.origin.shoot()
    }
    pub fn is_shoot(&self) -> bool {
        self.shoot().is_some()
    }
    pub fn can_merge(&self, other: &Self) -> bool {
        self.is_shoot()
            && other.is_shoot()
            && self.card_id() == other.card_id()
            && !self.same_scope(other)
    }
    pub fn card_id(&self) -> Option<PhotoId> {
        Some(self.origin.card.as_ref()?.id)
    }
    fn shoot_cover(&self) -> Option<Arc<ThumbnailRgba8>> {
        let entry = PhotoEntry::from_path(self.active.clone())?;
        smart::Source::new(&self.media()?, &entry, self.sample?)
            .ok()?
            .thumbnail()
            .ok()
            .map(Arc::new)
    }
    pub fn key(&self) -> String {
        if self.card_id().is_none() {
            return format!("folder-{}", PhotoId::from_path(self.root()));
        }
        if let Some(s) = self.shoot() {
            return format!(
                "shoot-{}-{}",
                self.card_id().map(|i| i.to_string()).unwrap_or_default(),
                s.id
            );
        }
        format!(
            "{}-{}-{:?}-{}",
            self.card_id().map(|i| i.to_string()).unwrap_or_default(),
            PhotoId::from_path(self.origin.relative_folder().unwrap_or(self.root())),
            self.batch(),
            self.origin.recursive
        )
    }
}

pub(super) struct Frame {
    pub key: PhotoId,
    pub batch: u32,
    pub path: PathBuf,
    pub captured: String,
    pub sample: Option<u64>,
    pub size: u64,
    imported: bool,
}
impl Frame {
    fn day(&self) -> &str {
        self.captured.get(..10).unwrap_or_default()
    }
    pub(super) fn belongs(&self, w: &Workspace) -> bool {
        if let Some(s) = w.shoot() {
            return s.members.get(&self.key) == Some(&self.batch);
        }
        w.origin.includes(&self.path) && w.batch().is_none_or(|b| b == self.batch)
    }
}

pub(super) fn frames(w: &Workspace, t: &CancellationToken) -> Result<Vec<Frame>, WorkspaceError> {
    let media = w.media().ok_or(WorkspaceError::Conflict)?;
    let inv = Inventory::offline(media.clone(), t)?;
    let imports = imports::Imports::load(&inv, &inv.entries, t)?;
    let mut frames = Vec::new();
    for e in &inv.entries {
        if t.is_cancelled() {
            return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
        }
        let Some(stamp) = inv.stamp(e) else { continue };
        let header = Header::lookup(&media, e, stamp)
            .ok()
            .filter(|h| inv.sample(e).is_none_or(|s| s == h.source.sample));
        let captured = inv
            .cached_metadata(e)
            .and_then(|m| m.captured_at)
            .unwrap_or_default();
        let key = inv.key(e);
        let original = imports.original(e.id);
        frames.push(Frame {
            key,
            imported: original.is_some(),
            batch: inv.batch_of(e).unwrap_or_default(),
            path: e.path.clone(),
            captured,
            sample: inv
                .sample(e)
                .or_else(|| original.map(|o| o.identity.sample()))
                .or_else(|| header.as_ref().map(|h| h.source.sample)),
            size: header
                .and_then(|_| super::smart::size(media.id, key))
                .unwrap_or_default(),
        });
    }
    frames.sort_by(|a, b| {
        a.captured
            .cmp(&b.captured)
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(frames)
}

pub(super) fn make_shoot(
    template: &Workspace,
    list: &[&Frame],
    id: u64,
    title: String,
) -> Result<Recent, WorkspaceError> {
    let first = list.first().ok_or(WorkspaceError::Conflict)?;
    let mut w = template.clone();
    w.origin.root = w.origin.dcim().ok_or(WorkspaceError::Conflict)?.to_owned();
    w.origin.recursive = true;
    let card = w.origin.card.as_mut().ok_or(WorkspaceError::Conflict)?;
    card.batch = None;
    card.shoot = Some(Shoot {
        id,
        members: Arc::new(list.iter().map(|f| (f.key, f.batch)).collect()),
    });
    w.count = list.len();
    w.active = first.path.clone();
    w.sample = first.sample;
    w.preferences = LibraryPreferences::for_card();
    w.view = WorkspaceView {
        library: true,
        single: false,
        density: 1,
        scroll: 0.,
    };
    let mut row = Recent {
        workspace: w,
        title,
        hidden: true,
        info: Default::default(),
        jpeg: vec![],
        cover: None,
    };
    summarize(&mut row, list.iter().copied());
    Ok(row)
}
fn summarize<'a>(row: &mut Recent, frames: impl Iterator<Item = &'a Frame>) -> bool {
    let mut info = WorkspaceInfo {
        measured: true,
        ..Default::default()
    };
    let mut first = None;
    let mut last = None;
    let mut count = 0;
    for f in frames {
        count += 1;
        info.imported += usize::from(f.imported);
        if f.size > 0 || f.imported {
            info.ready += 1;
            info.bytes += f.size;
        }
        if !f.day().is_empty() {
            first.get_or_insert(f.day());
            last = Some(f.day());
        }
    }
    if let (Some(a), Some(b)) = (first, last) {
        info.dates = if a == b {
            a.to_owned()
        } else {
            format!("{a} – {b}")
        }
        .replace(':', "-");
    }
    row.info = info;
    // The last open may have been the new batch only. Keep the whole-card
    // denominator in sync with the same inventory as the preview count.
    // A shoot has explicit membership, even if some originals are now absent.
    let changed = !row.workspace.is_shoot() && count > 0 && row.workspace.count != count;
    if changed {
        row.workspace.count = count;
    }
    changed
}

impl WorkspaceHistory {
    pub(super) fn next_id(&self) -> u64 {
        self.recent
            .iter()
            .filter_map(|r| r.workspace.shoot().map(|s| s.id))
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Refresh on the writer, never on the UI or checkpoint timer.
    pub(super) fn refresh(&mut self, t: &CancellationToken) -> Result<bool, WorkspaceError> {
        let mut by_card = HashMap::new();
        let mut added = vec![];
        let mut changed = false;
        let mut next = self.next_id();
        for row in &self.recent {
            let Some(id) = row.workspace.card_id() else {
                continue;
            };
            by_card.entry(id).or_insert_with(|| row.workspace.clone());
        }
        for (id, base) in by_card {
            let photos = frames(&base, t)?;
            let mut claimed = HashSet::new();
            let lookup: HashMap<_, _> =
                photos.iter().enumerate().map(|(i, f)| (f.key, i)).collect();
            for row in self
                .recent
                .iter_mut()
                .filter(|r| r.workspace.card_id() == Some(id))
            {
                let mut w = row.workspace.clone();
                if let Some(s) = w.shoot() {
                    claimed.extend(s.members.iter().map(|(k, b)| (*k, *b)));
                    let mut indexes: Vec<_> = s
                        .members
                        .keys()
                        .filter_map(|key| lookup.get(key))
                        .copied()
                        .collect();
                    indexes.sort_unstable();
                    summarize(
                        row,
                        indexes
                            .into_iter()
                            .map(|i| &photos[i])
                            .filter(|f| f.belongs(&w)),
                    );
                } else {
                    // A later batch can have a different drive letter. Measure
                    // every scope against the inventory's current DCIM root.
                    if let (Some(root), Some(folder)) =
                        (base.origin.dcim(), w.origin.relative_folder())
                    {
                        w.origin.root = root.join(folder);
                    }
                    changed |= summarize(row, photos.iter().filter(|f| f.belongs(&w)));
                }
            }
            let mut groups = BTreeMap::new();
            for f in &photos {
                if !claimed.contains(&(f.key, f.batch)) {
                    groups
                        .entry((f.batch, f.day()))
                        .or_insert_with(Vec::new)
                        .push(f);
                }
            }
            for (_, list) in groups.into_iter().rev() {
                let mut shoot = make_shoot(&base, &list, next, String::new())?;
                if let Some(c) = shoot.workspace.origin.card.as_mut() {
                    c.linked = None;
                }
                added.push(shoot);
                next = next.saturating_add(1);
            }
        }
        if !added.is_empty() {
            // New shoots lead the management list. They stay hidden on the
            // welcome page until opened, preserving recent workspace order.
            let first = self
                .recent
                .iter()
                .position(|r| r.workspace.is_shoot())
                .unwrap_or(self.recent.len());
            self.recent.splice(first..first, added);
            changed = true;
        }
        // Bound memory even on very long shooting histories.
        for row in self
            .recent
            .iter_mut()
            .filter(|r| r.workspace.is_shoot())
            .take(64)
        {
            if t.is_cancelled() {
                break;
            }
            if row.cover.is_none() && row.info.ready > 0 {
                row.cover = row.workspace.shoot_cover();
            }
        }
        Ok(changed)
    }
}
