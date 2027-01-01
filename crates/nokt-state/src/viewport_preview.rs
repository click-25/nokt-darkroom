//! Adapts decoded and cached previews to a device limit without touching the decode cache.
use crate::{AppState, CancellationToken, LinearImageF16, WakeupCallback};
use nokt_types::ImageDimensions;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    #[error("Invalid viewport texture limit")]
    InvalidLimit,
    #[error("Cannot start preview worker: {0}")]
    Worker(#[from] std::io::Error),
}

/// An image ready for upload. Resolution labels refer to the original, pre-fit preview.
pub struct ViewportPreview {
    pub image: Arc<LinearImageF16>,
    pub source: ImageDimensions,
    pub linear: bool,
}

struct Job {
    generation: u64,
    preview: ViewportPreview,
    limit: u32,
    cancel: CancellationToken,
}

#[derive(Default)]
struct Slot {
    pending: Option<Job>,
    ready: Option<(u64, ViewportPreview)>,
    active: Option<CancellationToken>,
    running: bool,
}

pub(crate) struct ViewportQueue {
    generation: Arc<AtomicU64>,
    slot: Arc<Mutex<Slot>>,
    wake: WakeupCallback,
}

impl ViewportQueue {
    pub(crate) fn new(generation: Arc<AtomicU64>, wake: WakeupCallback) -> Self {
        Self {
            generation,
            slot: Arc::default(),
            wake,
        }
    }

    fn submit(
        &self,
        image: Arc<LinearImageF16>,
        limit: u32,
        linear: bool,
    ) -> Result<Option<ViewportPreview>, PreviewError> {
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = slot.active.take() {
            old.cancel();
        }
        slot.pending = None;
        slot.ready = None;
        if limit == 0 {
            return Err(PreviewError::InvalidLimit);
        }
        let source = image.dimensions;
        let preview = ViewportPreview {
            image,
            source,
            linear,
        };
        if source.width.max(source.height) <= limit {
            return Ok(Some(preview));
        }
        let cancel = CancellationToken::new();
        slot.active = Some(cancel.clone());
        slot.pending = Some(Job {
            generation: self.generation.load(Ordering::Acquire),
            preview,
            limit,
            cancel,
        });
        if !slot.running {
            let queue = Self {
                generation: self.generation.clone(),
                slot: self.slot.clone(),
                wake: self.wake.clone(),
            };
            if let Err(err) = std::thread::Builder::new()
                .name("nokt-viewport-fit".into())
                .spawn(move || queue.run())
            {
                slot.pending = None;
                slot.active = None;
                return Err(err.into());
            }
            slot.running = true;
        }
        Ok(None)
    }

    // One worker per burst. A newer request replaces the entire waiting slot.
    fn run(self) {
        loop {
            let job = {
                let mut slot = self
                    .slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(job) = slot.pending.take() else {
                    slot.running = false;
                    return;
                };
                job
            };
            let cancelled = || {
                job.cancel.is_cancelled()
                    || self.generation.load(Ordering::Acquire) != job.generation
            };
            let Some(fitted) = job
                .preview
                .image
                .downsample_cancellable(job.limit, cancelled)
            else {
                continue;
            };
            {
                let mut slot = self
                    .slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if cancelled() {
                    continue;
                }
                slot.ready = Some((
                    job.generation,
                    ViewportPreview {
                        image: Arc::new(fitted),
                        ..job.preview
                    },
                ));
            }
            (self.wake)();
        }
    }

    fn take(&self) -> Option<ViewportPreview> {
        let (gen_id, preview) = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ready
            .take()?;
        (gen_id == self.generation.load(Ordering::Acquire)).then_some(preview)
    }
}

impl AppState {
    /// Returns immediately with a shared image, or wakes the event loop after background fitting.
    pub fn prepare_viewport_preview(
        &self,
        image: Arc<LinearImageF16>,
        limit: u32,
        linear: bool,
    ) -> Result<Option<ViewportPreview>, PreviewError> {
        self.decode_queue.viewport.submit(image, limit, linear)
    }

    pub fn take_viewport_preview(&self) -> Option<ViewportPreview> {
        self.decode_queue.viewport.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;
    use nokt_types::WorkingColorSpace;
    use std::sync::mpsc;
    use std::time::Duration;

    fn sample() -> Result<Arc<LinearImageF16>, nokt_raw::RawError> {
        Ok(Arc::new(LinearImageF16::new_with_as_shot(
            ImageDimensions::new(400, 200),
            WorkingColorSpace::LinearSrgb,
            Some(4200.0),
            vec![[f16::from_f32(2.0); 4]; 80000],
        )?))
    }

    #[test]
    fn oversized_preview_fits_off_thread_without_changing_cached_source()
    -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = mpsc::channel();
        let queue = ViewportQueue::new(
            Arc::default(),
            Arc::new(move || {
                let _ = tx.send(std::thread::current().id());
            }),
        );
        let original = sample()?;
        assert!(queue.submit(original.clone(), 100, true)?.is_none());
        assert_ne!(
            rx.recv_timeout(Duration::from_secs(5))?,
            std::thread::current().id()
        );
        let frame = queue.take().ok_or("missing fitted image")?;
        assert!(frame.linear);
        assert_eq!(frame.source, ImageDimensions::new(400, 200));
        assert_eq!(frame.source, original.dimensions);
        assert_eq!(frame.image.dimensions, ImageDimensions::new(100, 50));
        assert_eq!(frame.image.as_shot_temperature_k, Some(4200.0));
        assert_eq!(frame.image.pixels[0][0], f16::from_f32(2.0));
        Ok(())
    }

    #[test]
    fn new_photo_discards_completed_fit_and_normal_upload_keeps_arc()
    -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(1));
        let queue = ViewportQueue::new(
            generation.clone(),
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        let original = sample()?;
        assert!(queue.submit(original.clone(), 32, false)?.is_none());
        rx.recv_timeout(Duration::from_secs(5))?;
        generation.fetch_add(1, Ordering::AcqRel);
        assert!(queue.take().is_none());
        let frame = queue
            .submit(original.clone(), 400, true)?
            .ok_or("not immediately available")?;
        assert!(Arc::ptr_eq(&original, &frame.image));
        assert!(matches!(
            queue.submit(original, 0, true),
            Err(PreviewError::InvalidLimit)
        ));
        Ok(())
    }
}
