//! One cancellable pass over the physical card, independent of the visible batch.
use super::{
    OfflinePreview,
    smart::{Source, Stamp},
};
use crate::{CancellationToken, DEFAULT_PREVIEW_MAX_EDGE, DEFAULT_THUMBNAIL_MAX_EDGE, StateError};
use nokt_raw::{
    DecoderRegistry,
    media::{self, CameraMedia},
    sidecar::{LocalSidecar, local_data_dir},
    smart_preview,
};
use nokt_types::{CameraCalibration, PhotoEntry, SidecarFile};
use std::{
    fs, io,
    sync::Arc,
    time::{Duration, Instant},
};

// Leave room for edits, OS updates and temporary files. Never evict another
// card's offline collection to finish the current one.
pub(super) const RESERVE: u64 = 2 * 1024 * 1024 * 1024;

pub struct OfflineTask {
    pub(super) priority: super::scheduling::Priority,
    pub(super) media: CameraMedia,
    pub(super) new_count: usize,
    pub(super) items: Vec<(PhotoEntry, Stamp, bool)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfflineProgress {
    pub new_total: usize,
    pub new_ready: usize,
    pub new_failed: usize,
    pub total: usize,
    pub checked: usize,
    pub reused: usize,
    pub ready: usize,
    pub failed: usize,
    pub low_space: bool,
    pub finished: bool,
}

pub(super) struct Pending {
    pub(super) rank: u8,
    pub(super) entry: PhotoEntry,
    stamp: Stamp,
    source: Source,
    calibration: CameraCalibration,
    inherited: Option<Box<SidecarFile>>,
}

impl Pending {
    pub(super) fn check(
        media: &CameraMedia,
        entry: PhotoEntry,
        stamp: Stamp,
        selected: bool,
    ) -> Result<Option<Self>, StateError> {
        // No reads from older originals when opening the incoming batch.
        if !selected
            && super::smart::Header::lookup(media, &entry, stamp)
                .is_ok_and(|h| h.current_color(&entry))
        {
            return Ok(None);
        }
        let location = LocalSidecar::on_card(&entry.path, media)?;
        let source = Source::new(media, &entry, location.sample())?;
        let local = location.read_local()?;
        let inherited = if local.is_none() {
            location.read(&entry.path)?
        } else {
            None
        };
        let calibration = local
            .as_ref()
            .or(inherited.as_ref())
            .map(|f| f.params.calibration)
            .unwrap_or_else(|| {
                if entry.format.is_raw() {
                    CameraCalibration::Reconstruct
                } else {
                    CameraCalibration::default()
                }
            });
        if source.valid(stamp, calibration, &inherited, &entry) {
            return Ok(None);
        }
        let rank = match local.as_ref().or(inherited.as_ref()) {
            Some(f) if f.library.favorite || f.library.stars > 0 => 0,
            Some(f) if !f.library.rejected => 1,
            _ if selected => 2,
            _ => 3,
        };
        Ok(Some(Self {
            rank,
            entry,
            stamp,
            source,
            calibration,
            inherited: inherited.map(Box::new),
        }))
    }

    pub(super) fn build(
        self,
        media: &CameraMedia,
        registry: &DecoderRegistry,
        token: &CancellationToken,
    ) -> Result<(), StateError> {
        let path = &self.entry.path;
        let full =
            registry
                .decoder_for(path)?
                .decode_cancellable(path, self.calibration, &|| token.is_cancelled())?;
        if token.is_cancelled() {
            return Ok(());
        }
        let embedded = if self.entry.format.is_raw() {
            registry.decode_embedded_preview(path).ok().flatten()
        } else {
            None
        };
        let camera_match = embedded.as_ref().and_then(|p| full.match_camera_preview(p));
        if token.is_cancelled() {
            return Ok(());
        }
        let image = Arc::new(full.downsample_max_edge(DEFAULT_PREVIEW_MAX_EDGE));
        drop(full);
        if token.is_cancelled() {
            return Ok(());
        }
        let encoded = smart_preview::encode(
            &image,
            embedded.as_ref().unwrap_or(&image),
            DEFAULT_THUMBNAIL_MAX_EDGE,
        )?;
        drop(embedded);
        let preview = OfflinePreview {
            image,
            calibration: self.calibration,
            camera_match,
        };
        if token.is_cancelled() {
            return Ok(());
        }
        let meta = fs::metadata(path)?;
        if meta.len() != self.stamp.bytes
            || meta.modified()? != self.stamp.modified
            || !mounted(media)
            || LocalSidecar::on_card(path, media)?.sample() != self.source.sample
        {
            return Err(io::Error::other("Original changed while preparing offline photo").into());
        }
        if !token.is_cancelled() {
            self.source
                .save(self.stamp, &preview, encoded, self.inherited.map(|s| *s))?;
        }
        Ok(())
    }
}

pub(super) fn mounted(card: &CameraMedia) -> bool {
    media::identify(&card.root).is_some_and(|current| current.id == card.id)
}

impl OfflineTask {
    pub fn initial_progress(&self) -> OfflineProgress {
        OfflineProgress {
            new_total: self.new_count,
            total: self.items.len(),
            ..Default::default()
        }
    }

    /// Publish the completed incoming batch before checking the rest of the card.
    /// Each pass uses the same bounded worker pool and cancellation token.
    pub fn run(
        mut self,
        token: &CancellationToken,
        mut publish: impl FnMut(OfflineProgress),
    ) -> Result<(), StateError> {
        let mut status = self.initial_progress();
        if token.is_cancelled() || status.total == 0 {
            return Ok(());
        }
        let root = local_data_dir()?;
        fs::create_dir_all(&root)?;
        publish(status);
        if self.new_count > 0 {
            let older = self.items.split_off(self.new_count);
            let latest = std::mem::replace(&mut self.items, older);
            self.prepare(latest, token, &mut status, &mut |p| {
                publish(OfflineProgress {
                    new_ready: p.ready,
                    new_failed: p.failed,
                    ..p
                });
            })?;
            if token.is_cancelled() || !mounted(&self.media) {
                return Ok(());
            }
            status.new_ready = status.ready;
            status.new_failed = status.failed;
            publish(status);
        }
        if !status.low_space && !self.items.is_empty() {
            let rest = std::mem::take(&mut self.items);
            self.prepare(rest, token, &mut status, &mut publish)?;
        }
        if !token.is_cancelled()
            && mounted(&self.media)
            && (status.low_space || status.ready + status.failed == status.total)
        {
            status.finished = true;
            publish(status);
        }
        Ok(())
    }

    fn prepare(
        &self,
        items: Vec<(PhotoEntry, Stamp, bool)>,
        token: &CancellationToken,
        status: &mut OfflineProgress,
        publish: &mut impl FnMut(OfflineProgress),
    ) -> Result<(), StateError> {
        let mut last = Instant::now();
        let mut queue = Vec::new();
        for (entry, stamp, selected) in items {
            if token.is_cancelled() {
                return Ok(());
            }
            match Pending::check(&self.media, entry, stamp, selected) {
                Ok(Some(item)) => queue.push(item),
                Ok(None) => {
                    status.reused += 1;
                    status.ready += 1;
                }
                Err(e) => {
                    if !mounted(&self.media) {
                        return Ok(());
                    }
                    tracing::warn!("Unable to check offline photo: {e}");
                    status.failed += 1;
                }
            }
            status.checked += 1;
            if last.elapsed() >= Duration::from_millis(160) {
                publish(*status);
                last = Instant::now();
            }
        }
        publish(*status);
        super::scheduling::run(
            queue,
            self.priority.clone(),
            &self.media,
            token,
            status,
            publish,
        )
    }
}
