//! A bounded decode pool. Interactive requests jump ahead of queued RAWs;
//! a running codec finishes its current frame before taking the next one.
use super::{
    AppState, CancellationToken, OfflineProgress, StateError,
    preparation::{Pending, RESERVE, mounted},
};
use nokt_raw::{DecoderRegistry, media::CameraMedia, sidecar::local_data_dir};
use nokt_types::PhotoId;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default, Debug)]
pub(super) struct Priority(Arc<Mutex<VecDeque<PhotoId>>>);
impl Priority {
    pub(super) fn promote(&self, id: PhotoId) {
        if let Ok(mut recent) = self.0.lock() {
            recent.retain(|k| *k != id);
            recent.push_front(id);
            recent.truncate(12);
        }
    }
    fn pop(&self, q: &mut VecDeque<Pending>) -> Option<Pending> {
        loop {
            let id = self.0.lock().ok().and_then(|mut rec| rec.pop_front());
            let Some(id) = id else { return q.pop_front() };
            if let Some(idx) = q.iter().position(|item| item.entry.id == id) {
                return q.remove(idx);
            }
        }
    }
}
impl AppState {
    pub(crate) fn prioritize_photo(&self, id: PhotoId) {
        if let Some(card) = &self.card {
            card.priority.promote(id);
        }
    }
}
enum Outcome {
    Ready,
    Failed,
    LowSpace,
    Stopped,
    Error(std::io::Error),
}

pub(super) fn run(
    mut pending: Vec<Pending>,
    priority: Priority,
    media: &CameraMedia,
    token: &CancellationToken,
    status: &mut OfflineProgress,
    publish: &mut impl FnMut(OfflineProgress),
) -> Result<(), StateError> {
    let workers = thread::available_parallelism()
        .map_or(1, |n| (n.get() / 4).clamp(1, 4))
        .min(pending.len());
    if workers == 0 {
        return Ok(());
    }
    pending.sort_by_key(|item| item.rank);
    let queue = Mutex::new(VecDeque::from(pending));
    let root = local_data_dir()?;
    let stop = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel();
    thread::scope(|scope| -> Result<(), StateError> {
        for n in 0..workers {
            let (tx, queue, root, priority, stop) = (tx.clone(), &queue, &root, &priority, &stop);
            thread::Builder::new()
                .name(format!("nokt-offline-{n}"))
                .spawn_scoped(scope, move || {
                    let registry = DecoderRegistry::default();
                    while !token.is_cancelled() && !stop.load(Ordering::Acquire) {
                        let Some(item) = queue.lock().ok().and_then(|mut q| priority.pop(&mut q))
                        else {
                            break;
                        };
                        let outcome = match fs2::available_space(root) {
                            Err(err) => Outcome::Error(err),
                            Ok(free) if free < RESERVE + (workers as u64) * 64 * 1024 * 1024 => {
                                Outcome::LowSpace
                            }
                            _ if !mounted(media) => Outcome::Stopped,
                            _ => match item.build(media, &registry, token) {
                                Ok(()) if !token.is_cancelled() => Outcome::Ready,
                                _ if token.is_cancelled() || !mounted(media) => Outcome::Stopped,
                                Err(err) => {
                                    tracing::warn!("Unable to prepare preview: {err}");
                                    Outcome::Failed
                                }
                                _ => Outcome::Stopped,
                            },
                        };
                        if !matches!(outcome, Outcome::Ready | Outcome::Failed) {
                            stop.store(true, Ordering::Release);
                        }
                        if tx.send(outcome).is_err() {
                            break;
                        }
                    }
                })?;
        }
        drop(tx);
        let mut last = Instant::now();
        for result in rx {
            match result {
                Outcome::Ready => status.ready += 1,
                Outcome::Failed => status.failed += 1,
                Outcome::LowSpace => status.low_space = true,
                Outcome::Stopped => {}
                Outcome::Error(err) => return Err(err.into()),
            }
            if !token.is_cancelled() && last.elapsed() >= Duration::from_millis(150) {
                publish(*status);
                last = Instant::now();
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::OpenRequest;

    #[test]
    fn current_shot_preempts_saved_favorites_then_normal_queue_resumes()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("DCIM");
        std::fs::create_dir(&root)?;
        for i in 0..4 {
            image::RgbImage::new(8 + i, 7).save(root.join(format!("{i}.png")))?;
        }
        let t = CancellationToken::new();
        let mut scan = OpenRequest::Path(root).scan(&t).ok_or("scan")??;
        let task = scan.take_offline_task().ok_or("prep")?;
        let mut state = AppState::default();
        state.open_workspace(scan)?;
        let favorite = state.entries()[0].id;
        let current = state.entries()[2].id;
        state.mark(6);
        state.save_active_sidecar()?;
        let mut queue = VecDeque::new();
        for (photo, stamp, selected) in task.items {
            let item = Pending::check(&task.media, photo, stamp, selected)?.ok_or("not pending")?;
            assert_eq!(item.rank, if item.entry.id == favorite { 0 } else { 2 });
            queue.push_back(item);
        }
        state.select_index(2)?;
        assert_eq!(
            task.priority.pop(&mut queue).ok_or("current")?.entry.id,
            current
        );
        assert_eq!(
            task.priority.pop(&mut queue).ok_or("favorite")?.entry.id,
            favorite
        );
        assert_eq!(queue.len(), 2);
        Ok(())
    }
}
