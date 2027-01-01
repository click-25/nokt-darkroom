//! Cancellable background thumbnail worker queue for visual filmstrip & contact sheet grid.
//!
//! Runs strictly off the UI thread on its own low-priority worker so decoding thumbnails for a
//! visible filmstrip/grid slice NEVER blocks main-canvas RAW decoding or interactive grading.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use nokt_raw::{DecoderRegistry, ThumbnailRgba8};
use nokt_types::{PhotoEntry, PhotoId};

use crate::{WakeupCallback, workspaces::OfflineSource};

type Job = (u64, PhotoEntry, Option<OfflineSource>);

/// Default maximum long-edge pixels for filmstrip & grid thumbnails (~76 KiB RGBA8 each).
pub const DEFAULT_THUMBNAIL_MAX_EDGE: u32 = 240;

/// Ready upright thumbnail emitted by the background thumbnail worker.
#[derive(Debug, Clone)]
pub struct ThumbnailEvent {
    pub generation: u64,
    pub photo_id: PhotoId,
    pub thumbnail: Arc<ThumbnailRgba8>,
}

#[derive(Debug, Default)]
struct QueueInner {
    generation: u64,
    pending: VecDeque<Job>,
    active: Option<(u64, PhotoId)>,
    shutdown: bool,
}

/// Cancellable single-worker background thumbnail queue.
pub struct ThumbnailQueue {
    generation: Arc<AtomicU64>,
    inner: Arc<(Mutex<QueueInner>, Condvar)>,
    events: Arc<Mutex<Vec<ThumbnailEvent>>>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ThumbnailQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThumbnailQueue")
            .field("generation", &self.generation.load(Ordering::SeqCst))
            .finish()
    }
}

impl ThumbnailQueue {
    /// Spawns a background thumbnail worker wired to an event-driven wakeup callback.
    #[must_use]
    pub fn with_wakeup(
        registry: Arc<DecoderRegistry>,
        max_edge: u32,
        wakeup: WakeupCallback,
    ) -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let inner = Arc::new((Mutex::new(QueueInner::default()), Condvar::new()));
        let events = Arc::new(Mutex::new(Vec::new()));

        let worker = {
            let gen_ref = Arc::clone(&generation);
            let inner_ref = Arc::clone(&inner);
            let ev_ref = Arc::clone(&events);
            thread::Builder::new()
                .name("nokt-thumb-worker".into())
                .spawn(move || {
                    Self::worker_loop(registry, max_edge, gen_ref, inner_ref, ev_ref, wakeup);
                })
                .ok()
        };

        Self {
            generation,
            inner,
            events,
            worker,
        }
    }

    /// Replaces any queued thumbnail jobs with `entries` (prioritized in slice order).
    pub fn replace_batch(&self, entries: Vec<PhotoEntry>) {
        self.replace_sources(entries.into_iter().map(|e| (e, None)).collect());
    }

    pub(crate) fn replace_sources(&self, entries: Vec<(PhotoEntry, Option<OfflineSource>)>) {
        let (lock, cvar) = &*self.inner;
        if let Ok(mut state) = lock.lock() {
            let current = self.generation.load(Ordering::SeqCst);
            state.generation = current;
            state.pending.clear();
            let active_id = state
                .active
                .and_then(|(job_gen, id)| (job_gen == current).then_some(id));
            for (entry, source) in entries {
                if Some(entry.id) != active_id {
                    state.pending.push_back((current, entry, source));
                }
            }
            if active_id.is_none() && !state.pending.is_empty() {
                cvar.notify_one();
            }
        }
    }

    /// Cancels all pending thumbnail jobs.
    pub fn cancel(&self) {
        let (lock, _) = &*self.inner;
        if let Ok(mut state) = lock.lock() {
            let next_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            state.generation = next_gen;
            state.pending.clear();
            state.active = None;
        }
    }

    /// Drains all completed thumbnail events ready to be cached and uploaded to the UI model.
    #[must_use]
    pub fn drain_events(&self) -> Vec<ThumbnailEvent> {
        let current = self.generation.load(Ordering::SeqCst);
        let Ok(mut guard) = self.events.lock() else {
            return Vec::new();
        };
        guard
            .drain(..)
            .filter(|event| event.generation == current)
            .collect()
    }

    fn take_next(inner: &(Mutex<QueueInner>, Condvar)) -> Option<Job> {
        let (lock, cvar) = inner;
        let Ok(mut state) = lock.lock() else {
            return None;
        };
        loop {
            if state.shutdown {
                return None;
            }
            while let Some((job_gen, entry, source)) = state.pending.pop_front() {
                if job_gen == state.generation {
                    state.active = Some((job_gen, entry.id));
                    return Some((job_gen, entry, source));
                }
            }
            let Ok(next) = cvar.wait(state) else {
                return None;
            };
            state = next;
        }
    }

    fn worker_loop(
        registry: Arc<DecoderRegistry>,
        max_edge: u32,
        generation: Arc<AtomicU64>,
        inner: Arc<(Mutex<QueueInner>, Condvar)>,
        events: Arc<Mutex<Vec<ThumbnailEvent>>>,
        wakeup: WakeupCallback,
    ) {
        let (lock, _) = &*inner;
        while let Some((job_gen, entry, source)) = Self::take_next(&inner) {
            if job_gen != generation.load(Ordering::SeqCst) {
                continue;
            }
            let decoded = match source {
                Some(s) => s.thumbnail().ok(),
                None => registry
                    .decoder_for(&entry.path)
                    .and_then(|d| {
                        d.thumbnail_cancellable(&entry.path, max_edge, &|| {
                            job_gen != generation.load(Ordering::SeqCst)
                        })
                    })
                    .ok()
                    .flatten(),
            };
            let mut should_wake = false;
            if let Some(thumb) = decoded
                && job_gen == generation.load(Ordering::SeqCst)
                && let Ok(mut guard) = events.lock()
            {
                let was_empty = guard.is_empty();
                guard.push(ThumbnailEvent {
                    generation: job_gen,
                    photo_id: entry.id,
                    thumbnail: Arc::new(thumb),
                });
                should_wake = was_empty;
            }
            if let Ok(mut state) = lock.lock()
                && state.active == Some((job_gen, entry.id))
            {
                state.active = None;
            }
            if should_wake {
                wakeup();
            }
        }
    }
}

impl Drop for ThumbnailQueue {
    fn drop(&mut self) {
        self.cancel();
        let (lock, cvar) = &*self.inner;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn replace_batch_preserves_generation_and_skips_active_job()
    -> Result<(), Box<dyn std::error::Error>> {
        let queue = ThumbnailQueue::with_wakeup(
            Arc::new(DecoderRegistry::default_v01()),
            32,
            Arc::new(|| {}),
        );
        let generation = queue.generation.load(Ordering::SeqCst);
        let first = PhotoEntry::from_path(PathBuf::from("first.png")).ok_or("missing first")?;
        let second = PhotoEntry::from_path(PathBuf::from("second.png")).ok_or("missing second")?;
        let second_id = second.id;
        if let Ok(mut state) = queue.inner.0.lock() {
            state.active = Some((generation, first.id));
        }
        queue.replace_batch(vec![first, second]);
        assert_eq!(queue.generation.load(Ordering::SeqCst), generation);
        let pending = if let Ok(state) = queue.inner.0.lock() {
            state
                .pending
                .front()
                .map(|(job_gen, entry, _)| (*job_gen, entry.id))
        } else {
            None
        };
        let (job_generation, photo_id) = pending.ok_or("missing pending job")?;
        assert_eq!(job_generation, generation);
        assert_eq!(photo_id, second_id);
        Ok(())
    }

    #[test]
    fn drain_events_discards_superseded_generations() {
        let queue = ThumbnailQueue::with_wakeup(
            Arc::new(DecoderRegistry::default_v01()),
            32,
            Arc::new(|| {}),
        );
        let thumbnail = Arc::new(ThumbnailRgba8 {
            dimensions: nokt_types::ImageDimensions::new(1, 1),
            rgba8: vec![0; 4],
        });
        queue.cancel();
        let current = queue.generation.load(Ordering::SeqCst);
        if let Ok(mut events) = queue.events.lock() {
            events.push(ThumbnailEvent {
                generation: current.saturating_sub(1),
                photo_id: PhotoId::from_raw(1),
                thumbnail: Arc::clone(&thumbnail),
            });
            events.push(ThumbnailEvent {
                generation: current,
                photo_id: PhotoId::from_raw(2),
                thumbnail,
            });
        }
        let drained = queue.drain_events();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].generation, current);
        assert_eq!(drained[0].photo_id, PhotoId::from_raw(2));
    }

    struct ThumbnailDecoder;

    impl nokt_raw::RawDecoder for ThumbnailDecoder {
        fn name(&self) -> &'static str {
            "thumbnail-test"
        }

        fn supports(&self, format: nokt_types::ImageFormat) -> bool {
            format == nokt_types::ImageFormat::NikonNef
        }

        fn decode_embedded_preview(
            &self,
            _path: &std::path::Path,
        ) -> Result<Option<nokt_raw::LinearImageF16>, nokt_raw::RawError> {
            Ok(None)
        }

        fn decode_linear(
            &self,
            _path: &std::path::Path,
        ) -> Result<nokt_raw::LinearImageF16, nokt_raw::RawError> {
            nokt_raw::LinearImageF16::from_srgb_rgba8(1, 1, &[0, 0, 0, 255])
        }

        fn decode_thumbnail(
            &self,
            _path: &std::path::Path,
            max_edge: u32,
        ) -> Result<Option<ThumbnailRgba8>, nokt_raw::RawError> {
            Ok(Some(ThumbnailRgba8 {
                dimensions: nokt_types::ImageDimensions::new(max_edge, 2),
                rgba8: [7_u8, 8, 9, 255].repeat(max_edge as usize * 2),
            }))
        }
    }

    #[test]
    fn worker_decodes_batch_emits_events_and_wakes_once_per_empty_transition()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::atomic::AtomicUsize;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir()?;
        let first_path = dir.path().join("first.nef");
        let second_path = dir.path().join("second.nef");
        std::fs::write(&first_path, b"stub")?;
        std::fs::write(&second_path, b"stub")?;
        let first = PhotoEntry::from_path(first_path).ok_or("missing first")?;
        let second = PhotoEntry::from_path(second_path).ok_or("missing second")?;
        let expected_ids = [first.id, second.id];

        let mut registry = DecoderRegistry::default_v01();
        registry.register_front(Box::new(ThumbnailDecoder));
        let wakeups = Arc::new(AtomicUsize::new(0));
        let wake_ref = Arc::clone(&wakeups);
        let queue = ThumbnailQueue::with_wakeup(
            Arc::new(registry),
            48,
            Arc::new(move || {
                wake_ref.fetch_add(1, Ordering::SeqCst);
            }),
        );
        queue.replace_batch(vec![first, second]);

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut received = Vec::new();
        while Instant::now() < deadline && received.len() < 2 {
            received.extend(queue.drain_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(received.len(), 2);
        assert!(wakeups.load(Ordering::SeqCst) >= 1);
        for event in received {
            assert_eq!(event.generation, queue.generation.load(Ordering::SeqCst));
            assert!(expected_ids.contains(&event.photo_id));
            assert_eq!(event.thumbnail.dimensions.width, 48);
            assert_eq!(event.thumbnail.dimensions.height, 2);
            assert_eq!(event.thumbnail.rgba8.len(), 48 * 2 * 4);
        }
        assert!(queue.drain_events().is_empty());
        Ok(())
    }
}
