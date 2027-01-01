//! Only a complete directory walk supplies online paths. Cached relative names
//! reconstruct offline display entries, never a source to decode or export.
use crate::{CancellationToken, StateError, scanner::MAX_SCAN_DEPTH};
use nokt_raw::{media::CameraMedia, sidecar::local_data_dir};
use nokt_types::{PhotoEntry, PhotoId, PhotoMetadata};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PHOTOS: usize = 250_000;

#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sample: Option<u64>,
    #[serde(default)]
    relative: Option<PathBuf>,
    bytes: u64,
    modified: SystemTime,
    batch: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<PhotoMetadata>,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    schema_version: u32,
    latest: u32,
    #[serde(default)]
    pending: bool,
    photos: HashMap<PhotoId, Record>,
}

pub(super) struct Inventory {
    pub media: CameraMedia,
    pub entries: Vec<PhotoEntry>,
    pub added: usize,
    data: Manifest,
    counts: BTreeMap<u32, usize>,
    path: PathBuf,
}

impl Manifest {
    fn load(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    schema_version: 1,
                    latest: 0,
                    pending: false,
                    photos: HashMap::new(),
                });
            }
            Err(e) => return Err(e),
        };
        if file.metadata()?.len() > MAX_BYTES {
            return Err(io::Error::other("Oversized camera inventory"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES).read_to_end(&mut bytes)?;
        let data: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if data.schema_version != 1
            || data.photos.len() > MAX_PHOTOS
            || data.photos.values().any(|r| r.batch > data.latest)
        {
            return Err(io::Error::other("Unsupported camera inventory"));
        }
        Ok(data)
    }
}

impl Inventory {
    pub fn scan(media: CameraMedia, token: &CancellationToken) -> Result<Self, StateError> {
        let path = local_data_dir()?
            .join("cards")
            .join(format!("{}.json", media.id));
        let mut old = Manifest::load(&path)?;
        let mut inventory = Self {
            media,
            path,
            entries: Vec::new(),
            added: 0,
            counts: BTreeMap::new(),
            data: Manifest {
                schema_version: 1,
                latest: old.latest,
                pending: old.pending,
                photos: HashMap::new(),
            },
        };
        let next = if old.photos.is_empty() {
            0
        } else {
            old.latest
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Camera batch limit"))?
        };
        let root = inventory.media.root.clone();
        inventory.walk(&root, 0, next, &mut old, token)?;
        if token.is_cancelled()
            || nokt_raw::media::identify(&root).as_ref() != Some(&inventory.media)
        {
            return Err(StateError::InvalidDirectory(root.display().to_string()));
        }
        if inventory.data.pending {
            inventory.added = inventory
                .counts
                .get(&inventory.data.latest)
                .copied()
                .unwrap_or(0);
        }
        Ok(inventory)
    }

    fn walk(
        &mut self,
        dir: &Path,
        depth: usize,
        next: u32,
        old: &mut Manifest,
        token: &CancellationToken,
    ) -> io::Result<()> {
        for item in fs::read_dir(dir)? {
            if token.is_cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let item = item?;
            if item.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let ty = item.file_type()?;
            if ty.is_dir() && depth < MAX_SCAN_DEPTH {
                self.walk(&item.path(), depth + 1, next, old, token)?;
            }
            if !ty.is_file() {
                continue;
            }
            let Some(entry) = PhotoEntry::from_path(item.path()) else {
                continue;
            };
            if self.entries.len() >= MAX_PHOTOS {
                return Err(io::Error::other(
                    "More than 250000 photos. Open a subfolder.",
                ));
            }
            let meta = item.metadata()?;
            let modified = meta.modified()?;
            let bytes = meta.len();
            let key = self.key(&entry);
            let mut record = match old.photos.remove(&key) {
                Some(record) if record.bytes == bytes && record.modified == modified => record,
                _ => {
                    self.data.latest = next;
                    self.data.pending = next > 0;
                    Record {
                        sample: None,
                        relative: None,
                        bytes,
                        modified,
                        batch: next,
                        metadata: None,
                    }
                }
            };
            record.relative = entry
                .path
                .strip_prefix(&self.media.root)
                .ok()
                .map(Path::to_owned);
            *self.counts.entry(record.batch).or_default() += 1;
            self.data.photos.insert(key, record);
            self.entries.push(entry);
        }
        Ok(())
    }

    pub(super) fn key(&self, entry: &PhotoEntry) -> PhotoId {
        PhotoId::from_path(
            entry
                .path
                .strip_prefix(&self.media.root)
                .unwrap_or(&entry.path),
        )
    }

    pub fn batches(&self) -> Vec<(u32, usize)> {
        self.counts.iter().rev().map(|(&k, &v)| (k, v)).collect()
    }

    pub(super) fn batch_of(&self, entry: &PhotoEntry) -> Option<u32> {
        self.data.photos.get(&self.key(entry)).map(|r| r.batch)
    }

    pub(super) fn includes(&self, origin: &super::Origin, e: &PhotoEntry) -> bool {
        origin.includes(&e.path)
            && origin
                .shoot()
                .is_none_or(|s| s.members.get(&self.key(e)).copied() == self.batch_of(e))
    }

    pub fn offline(media: CameraMedia, token: &CancellationToken) -> io::Result<Self> {
        let path = local_data_dir()?
            .join("cards")
            .join(format!("{}.json", media.id));
        let data = Manifest::load(&path)?;
        let mut entries = Vec::new();
        let mut counts = BTreeMap::new();
        for (key, record) in &data.photos {
            if token.is_cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let Some(name) = &record.relative else {
                continue;
            };
            if name
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
                || PhotoId::from_path(name) != *key
            {
                continue;
            }
            if let Some(entry) = PhotoEntry::from_path(media.root.join(name)) {
                entries.push(entry);
                *counts.entry(record.batch).or_default() += 1;
            }
        }
        Ok(Self {
            media,
            path,
            data,
            entries,
            counts,
            added: 0,
        })
    }

    pub fn cached_metadata(&self, entry: &PhotoEntry) -> Option<PhotoMetadata> {
        self.data.photos.get(&self.key(entry))?.metadata.clone()
    }

    pub fn stamp(&self, entry: &PhotoEntry) -> Option<super::smart::Stamp> {
        let r = self.data.photos.get(&self.key(entry))?;
        Some(super::smart::Stamp {
            bytes: r.bytes,
            modified: r.modified,
        })
    }

    pub fn preparation(
        &self,
        origin: &super::Origin,
        active: Option<&Path>,
        batch: Option<u32>,
    ) -> super::OfflineTask {
        let mut items: Vec<_> = self
            .entries
            .iter()
            .filter_map(|e| {
                let selected = self.includes(origin, e)
                    && batch.is_none_or(|b| {
                        self.data
                            .photos
                            .get(&self.key(e))
                            .is_some_and(|r| r.batch == b)
                    });
                Some((e.clone(), self.stamp(e)?, selected))
            })
            .collect();
        // An explicit return to an older photo keeps its interactive priority.
        // On entry to the latest batch, finish that batch before touching older previews.
        let focus_latest = active.is_none_or(|p| {
            items
                .iter()
                .any(|(e, _, selected)| *selected && e.path == p && self.is_latest(e))
        });
        items.sort_by_cached_key(|(e, s, selected)| {
            let incoming = focus_latest && *selected && self.is_latest(e);
            std::cmp::Reverse((
                incoming,
                *selected,
                Some(e.path.as_path()) == active,
                self.batch_of(e),
                s.modified,
            ))
        });
        let new_count = items
            .partition_point(|(e, _, selected)| focus_latest && *selected && self.is_latest(e));
        let priority = super::scheduling::Priority::default();
        if let Some(path) = active {
            priority.promote(PhotoId::from_path(path));
        }
        super::OfflineTask {
            priority,
            new_count,
            media: self.media.clone(),
            items,
        }
    }

    // The welcome notification is consumed once. The gallery keeps the last
    // non-baseline batch until a newer complete inventory supersedes it.
    pub fn acknowledge_additions(&mut self) {
        self.data.pending = false;
    }

    pub fn is_latest(&self, entry: &PhotoEntry) -> bool {
        self.data.latest > 0 && self.batch_of(entry) == Some(self.data.latest)
    }

    pub fn latest_members(&self, entries: &[PhotoEntry]) -> std::collections::HashSet<PhotoId> {
        entries
            .iter()
            .filter(|e| self.is_latest(e))
            .map(|e| e.id)
            .collect()
    }

    pub fn select(&mut self, origin: &super::Origin, batch: Option<u32>) -> Vec<PhotoEntry> {
        let mut entries = std::mem::take(&mut self.entries);
        if origin.root != self.media.root || !origin.recursive || origin.shoot().is_some() {
            // Restrict the visible batches without truncating the physical inventory.
            self.counts.clear();
            entries.retain(|e| self.includes(origin, e));
            for entry in &entries {
                if let Some(record) = self.data.photos.get(&self.key(entry)) {
                    *self.counts.entry(record.batch).or_default() += 1;
                }
            }
        } else if batch == Some(self.data.latest) {
            self.data.pending = false;
        }
        if let Some(batch) = batch {
            entries.retain(|e| {
                self.data
                    .photos
                    .get(&self.key(e))
                    .is_some_and(|r| r.batch == batch)
            });
        }
        entries.sort_by_cached_key(|e| {
            let record = self.data.photos.get(&self.key(e));
            std::cmp::Reverse((
                record.is_some_and(|r| r.batch == self.data.latest),
                record.map(|r| r.modified),
                e.path.clone(),
            ))
        });
        entries
    }

    pub fn metadata(&mut self, entry: &PhotoEntry) -> Option<PhotoMetadata> {
        let key = self.key(entry);
        let record = self.data.photos.get_mut(&key)?;
        if record.metadata.is_none() {
            record.metadata = nokt_raw::exif::read_library_metadata(&entry.path).ok();
        }
        record.metadata.clone()
    }

    pub(super) fn sample(&self, entry: &PhotoEntry) -> Option<u64> {
        self.data.photos.get(&self.key(entry))?.sample
    }

    pub(super) fn record_samples(&mut self, folder: &super::Folder) {
        for e in &folder.scan.entries {
            let key = self.key(e);
            if let Some(local) = folder.local_edits.get(&e.id)
                && let Some(r) = self.data.photos.get_mut(&key)
            {
                r.sample = Some(local.sample());
            }
        }
    }

    pub fn save(&self, token: &CancellationToken) -> io::Result<()> {
        if self.data.photos.is_empty() || token.is_cancelled() {
            return Ok(());
        }
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("Missing cache folder"))?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        {
            use io::Write;
            let mut out = io::BufWriter::new(temp.as_file_mut());
            serde_json::to_writer(&mut out, &self.data).map_err(io::Error::other)?;
            out.flush()?;
        }
        if temp.as_file().metadata()?.len() > MAX_BYTES {
            return Err(io::Error::other("Oversized camera inventory"));
        }
        temp.as_file().sync_all()?;
        if !token.is_cancelled() {
            temp.persist(&self.path).map_err(|e| e.error)?;
        }
        Ok(())
    }
}
