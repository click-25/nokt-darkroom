//! Dual-lane (Fast Preview + Slow Linear) cancellable background decode queue.
//!
//! Architecture:
//! - **Fast lane (`nokt-fast-preview`)**: exclusively extracts embedded RAW JPEG previews in
//!   milliseconds so rapid browsing is NEVER blocked behind a heavy 45MP RAW demosaic.
//! - **Slow lane (`nokt-slow-linear`)**: decodes full scene-linear 16-bit images and downscales
//!   in pure scene-linear space to `preview_max_edge` (default 2560px, ~25-35 MiB/photo) so
//!   `PreviewCache` can hold ~8-10 photos without a single 45MP (~360 MiB) frame evicting everything.
//! - **Event-driven wakeup**: invokes an injected `WakeupCallback` (e.g. Slint's
//!   `invoke_from_event_loop`) whenever new results arrive — zero UI timer polling.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use nokt_raw::{DecoderRegistry, LinearImageF16};
use nokt_types::{PhotoEntry, PhotoId};

/// Default maximum long-edge resolution for interactive screen-level previews (~25-35 MiB/photo).
///
/// Full-resolution 1:1 zoom and file exports decode directly on demand without polluting the
/// bounded LRU preview cache.
pub const DEFAULT_PREVIEW_MAX_EDGE: u32 = 2560;

/// UI-agnostic notification hook invoked by background workers when a decode event is ready.
pub type WakeupCallback = Arc<dyn Fn() + Send + Sync>;

/// Lightweight cooperative cancellation handle shared between UI state and decode workers.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Marks the associated task as cancelled.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Returns `true` if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Result event emitted by the Fast or Slow decode lanes.
#[derive(Debug, Clone)]
pub enum DecodeEvent {
    /// Fast-lane embedded JPEG/thumbnail preview extracted for immediate display.
    EmbeddedPreviewReady {
        generation: u64,
        photo_id: PhotoId,
        image: Arc<LinearImageF16>,
    },
    /// Slow-lane scene-linear 16-bit preview (screen-scaled to `preview_max_edge`) completed.
    ScreenLinearReady {
        camera_match: Option<nokt_types::CameraMatch>,
        generation: u64,
        photo_id: PhotoId,
        image: Arc<LinearImageF16>,
    },
    /// Decode failed with a user-facing diagnostic string.
    Failed {
        generation: u64,
        photo_id: PhotoId,
        error: String,
    },
}

#[derive(Debug)]
enum PreviewLink {
    Send(std::sync::mpsc::SyncSender<Arc<LinearImageF16>>),
    Receive(std::sync::mpsc::Receiver<Arc<LinearImageF16>>),
    None,
}

#[derive(Debug)]
struct PendingJob {
    offline: Option<crate::workspaces::OfflineSource>,
    full: bool,
    link: PreviewLink,
    calibration: nokt_types::CameraCalibration,
    generation: u64,
    photo_id: PhotoId,
    path: PathBuf,
    token: CancellationToken,
}

#[derive(Debug, Default)]
struct SlotState {
    latest_job: Option<PendingJob>,
    shutdown: bool,
}

/// Dual-lane superseding background decode queue (Fast Embedded Preview + Slow Linear Decode).
///
/// Each lane maintains a single superseding slot: rapid arrow-key browsing cancels obsolete work
/// immediately and never allows a slow 45MP RAW demosaic to stall fast embedded previews.
pub struct DecodeQueue {
    generation: Arc<AtomicU64>,
    pub(crate) viewport: crate::viewport_preview::ViewportQueue,
    active_token: Mutex<Option<CancellationToken>>,
    fast_slot: Arc<(Mutex<SlotState>, Condvar)>,
    slow_slot: Arc<(Mutex<SlotState>, Condvar)>,
    events: Arc<Mutex<Vec<DecodeEvent>>>,
    fast_worker: Option<JoinHandle<()>>,
    slow_worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for DecodeQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecodeQueue")
            .field("generation", &self.generation.load(Ordering::SeqCst))
            .finish()
    }
}

impl DecodeQueue {
    /// Spawns Fast & Slow decode workers with default preview resolution (`2560px`) and no-op wakeup.
    #[must_use]
    pub fn new(registry: Arc<DecoderRegistry>) -> Self {
        Self::with_wakeup(registry, DEFAULT_PREVIEW_MAX_EDGE, Arc::new(|| {}))
    }

    /// Spawns Fast & Slow decode workers with explicit `preview_max_edge` and an event-driven
    /// wakeup callback (e.g. bridging to `slint::invoke_from_event_loop` in L5).
    #[must_use]
    pub fn with_wakeup(
        registry: Arc<DecoderRegistry>,
        preview_max_edge: u32,
        wakeup: WakeupCallback,
    ) -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let fast_slot = Arc::new((Mutex::new(SlotState::default()), Condvar::new()));
        let slow_slot = Arc::new((Mutex::new(SlotState::default()), Condvar::new()));
        let events = Arc::new(Mutex::new(Vec::new()));

        let fast_worker = {
            let reg = Arc::clone(&registry);
            let slot = Arc::clone(&fast_slot);
            let ev = Arc::clone(&events);
            let gen_ref = Arc::clone(&generation);
            let wake = Arc::clone(&wakeup);
            thread::Builder::new()
                .name("nokt-fast-preview".into())
                .spawn(move || {
                    Self::fast_worker_loop(reg, slot, ev, gen_ref, preview_max_edge, wake);
                })
                .ok()
        };

        let slow_worker = {
            let reg = Arc::clone(&registry);
            let slot = Arc::clone(&slow_slot);
            let ev = Arc::clone(&events);
            let gen_ref = Arc::clone(&generation);
            let wake = Arc::clone(&wakeup);
            thread::Builder::new()
                .name("nokt-slow-linear".into())
                .spawn(move || {
                    Self::slow_worker_loop(reg, slot, ev, gen_ref, preview_max_edge, wake);
                })
                .ok()
        };

        Self {
            viewport: crate::viewport_preview::ViewportQueue::new(Arc::clone(&generation), wakeup),
            generation,
            active_token: Mutex::new(None),
            fast_slot,
            slow_slot,
            events,
            fast_worker,
            slow_worker,
        }
    }

    /// Cancels any previous decode request and schedules `entry` onto both Fast and Slow lanes.
    ///
    /// Returns the assigned monotonic generation ID.
    pub fn request_decode(&self, entry: &PhotoEntry) -> u64 {
        self.request_calibrated(
            entry,
            nokt_types::CameraCalibration::Reconstruct,
            true,
            false,
        )
    }

    pub(crate) fn request_calibrated(
        &self,
        entry: &PhotoEntry,
        calibration: nokt_types::CameraCalibration,
        fit_preview: bool,
        full: bool,
    ) -> u64 {
        self.schedule(entry, calibration, fit_preview, full, None)
    }

    pub(crate) fn request_offline(
        &self,
        entry: &PhotoEntry,
        calibration: nokt_types::CameraCalibration,
        source: crate::workspaces::OfflineSource,
    ) {
        self.schedule(entry, calibration, false, false, Some(source));
    }

    fn schedule(
        &self,
        entry: &PhotoEntry,
        calibration: nokt_types::CameraCalibration,
        fit_preview: bool,
        full: bool,
        offline: Option<crate::workspaces::OfflineSource>,
    ) -> u64 {
        let next_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let token = CancellationToken::new();

        if let Ok(mut guard) = self.active_token.lock()
            && let Some(prev) = guard.replace(token.clone())
        {
            prev.cancel();
        }

        let (send, receive) = if fit_preview && entry.format.is_raw() {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            (PreviewLink::Send(tx), PreviewLink::Receive(rx))
        } else {
            (PreviewLink::None, PreviewLink::None)
        };
        let make_job = |link| PendingJob {
            offline,
            full,
            link,
            calibration,
            generation: next_gen,
            photo_id: entry.id,
            path: entry.path.clone(),
            token: token.clone(),
        };

        if !full && offline.is_none() {
            let (lock, cvar) = &*self.fast_slot;
            if let Ok(mut state) = lock.lock() {
                state.latest_job = Some(make_job(send));
                cvar.notify_one();
            }
        }
        {
            let (lock, cvar) = &*self.slow_slot;
            if let Ok(mut state) = lock.lock() {
                state.latest_job = Some(make_job(receive));
                cvar.notify_one();
            }
        }

        next_gen
    }

    /// Cancels any in-flight or pending decode jobs across both lanes.
    pub fn cancel_current(&self) {
        let _ = self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.active_token.lock()
            && let Some(prev) = guard.take()
        {
            prev.cancel();
        }
        for slot in [&self.fast_slot, &self.slow_slot] {
            let (lock, _) = &**slot;
            if let Ok(mut state) = lock.lock() {
                state.latest_job = None;
            }
        }
    }

    /// Drains completed events matching the latest active generation (auto-dropping stale ones).
    #[must_use]
    pub fn drain_latest_events(&self) -> Vec<DecodeEvent> {
        let current_gen = self.generation.load(Ordering::SeqCst);
        let Ok(mut guard) = self.events.lock() else {
            return Vec::new();
        };
        let drained: Vec<DecodeEvent> = guard.drain(..).collect();
        drained
            .into_iter()
            .filter(|ev| match ev {
                DecodeEvent::EmbeddedPreviewReady { generation, .. }
                | DecodeEvent::ScreenLinearReady { generation, .. }
                | DecodeEvent::Failed { generation, .. } => *generation == current_gen,
            })
            .collect()
    }

    fn take_next_job(slot: &(Mutex<SlotState>, Condvar)) -> Option<PendingJob> {
        let (lock, cvar) = slot;
        let Ok(mut state) = lock.lock() else {
            return None;
        };
        while state.latest_job.is_none() && !state.shutdown {
            let Ok(next_state) = cvar.wait(state) else {
                return None;
            };
            state = next_state;
        }
        if state.shutdown {
            return None;
        }
        state.latest_job.take()
    }

    fn push_event_if_current(
        events: &Mutex<Vec<DecodeEvent>>,
        generation: &AtomicU64,
        job: &PendingJob,
        event: DecodeEvent,
        wakeup: &WakeupCallback,
    ) {
        if job.token.is_cancelled() || job.generation != generation.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(mut out) = events.lock() {
            out.push(event);
        }
        wakeup();
    }

    fn fast_worker_loop(
        registry: Arc<DecoderRegistry>,
        slot: Arc<(Mutex<SlotState>, Condvar)>,
        events: Arc<Mutex<Vec<DecodeEvent>>>,
        generation: Arc<AtomicU64>,
        preview_max_edge: u32,
        wakeup: WakeupCallback,
    ) {
        while let Some(job) = Self::take_next_job(&slot) {
            if job.token.is_cancelled() || job.generation != generation.load(Ordering::SeqCst) {
                continue;
            }

            if let Ok(Some(preview)) = registry.decode_embedded_preview(&job.path) {
                let preview = Arc::new(preview);
                if let PreviewLink::Send(sender) = &job.link {
                    let _ = sender.try_send(Arc::clone(&preview));
                }
                let scaled = if preview.dimensions.width.max(preview.dimensions.height)
                    <= preview_max_edge
                {
                    preview
                } else {
                    Arc::new(preview.downsample_max_edge(preview_max_edge))
                };
                Self::push_event_if_current(
                    &events,
                    &generation,
                    &job,
                    DecodeEvent::EmbeddedPreviewReady {
                        generation: job.generation,
                        photo_id: job.photo_id,
                        image: scaled,
                    },
                    &wakeup,
                );
            }
        }
    }

    fn slow_worker_loop(
        registry: Arc<DecoderRegistry>,
        slot: Arc<(Mutex<SlotState>, Condvar)>,
        events: Arc<Mutex<Vec<DecodeEvent>>>,
        generation: Arc<AtomicU64>,
        preview_max_edge: u32,
        wakeup: WakeupCallback,
    ) {
        while let Some(job) = Self::take_next_job(&slot) {
            if job.token.is_cancelled() || job.generation != generation.load(Ordering::SeqCst) {
                continue;
            }

            if let Some(source) = job.offline {
                let generation_id = job.generation;
                let photo_id = job.photo_id;
                let event = match source.load(job.calibration) {
                    Ok(preview) => DecodeEvent::ScreenLinearReady {
                        generation: generation_id,
                        photo_id,
                        image: preview.image,
                        camera_match: preview.camera_match,
                    },
                    Err(_) => DecodeEvent::Failed {
                        generation: generation_id,
                        photo_id,
                        error: "Preview unavailable. Reconnect the camera card.".into(),
                    },
                };
                Self::push_event_if_current(&events, &generation, &job, event, &wakeup);
                continue;
            }
            let event = match registry.decoder_for(&job.path).and_then(|decoder| {
                decoder.decode_cancellable(&job.path, job.calibration, &|| {
                    job.token.is_cancelled() || job.generation != generation.load(Ordering::SeqCst)
                })
            }) {
                Ok(linear) => {
                    if job.token.is_cancelled()
                        || job.generation != generation.load(Ordering::SeqCst)
                    {
                        continue;
                    }

                    // Only the slow worker can wait, and only on its own generation.
                    // A missing JPEG drops the sender. Superseded jobs exit promptly.
                    let mut camera_match = None;
                    if let PreviewLink::Receive(rx) = &job.link {
                        for _ in 0..100 {
                            if job.token.is_cancelled() {
                                break;
                            }
                            match rx.recv_timeout(std::time::Duration::from_millis(20)) {
                                Ok(preview) => {
                                    camera_match = linear.match_camera_preview(&preview);
                                    break;
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                            }
                        }
                    }
                    DecodeEvent::ScreenLinearReady {
                        camera_match,
                        generation: job.generation,
                        photo_id: job.photo_id,
                        image: Arc::new(if job.full {
                            linear
                        } else {
                            linear.downsample_max_edge(preview_max_edge)
                        }),
                    }
                }
                Err(err) => DecodeEvent::Failed {
                    generation: job.generation,
                    photo_id: job.photo_id,
                    error: err.to_string(),
                },
            };

            Self::push_event_if_current(&events, &generation, &job, event, &wakeup);
        }
    }
}

impl Drop for DecodeQueue {
    fn drop(&mut self) {
        self.cancel_current();
        for slot in [&self.fast_slot, &self.slow_slot] {
            let (lock, cvar) = &**slot;
            if let Ok(mut state) = lock.lock() {
                state.shutdown = true;
                cvar.notify_all();
            }
        }
        let _ = self.fast_worker.take();
        let _ = self.slow_worker.take();
    }
}

#[cfg(test)]
mod lanes_tests;

#[cfg(test)]
#[path = "decode_queue_tests.rs"]
mod extra_tests;
