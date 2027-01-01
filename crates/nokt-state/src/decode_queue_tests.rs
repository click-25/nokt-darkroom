use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nokt_raw::{LinearImageF16, RawDecoder, RawError};
use nokt_types::{CameraCalibration, ImageFormat, PhotoEntry};

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct ScriptedDecoder;

impl RawDecoder for ScriptedDecoder {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::NikonNef
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        Ok(None)
    }

    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains("fail"))
        {
            return Err(RawError::DecodeFailed("mock failure".into()));
        }
        LinearImageF16::from_srgb_rgba8(64, 32, &[160_u8; 64 * 32 * 4])
    }
}

fn wait_for(
    queue: &DecodeQueue,
    mut matches: impl FnMut(&DecodeEvent) -> bool,
) -> Result<Vec<DecodeEvent>, Box<dyn std::error::Error>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let events = queue.drain_latest_events();
        if events.iter().any(&mut matches) {
            return Ok(events);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("timed out waiting for decode event".into())
}

#[test]
fn failures_and_full_resolution_requests_emit_matching_events() -> TestResult {
    let dir = tempfile::tempdir()?;
    let fail = dir.path().join("fail.nef");
    let good = dir.path().join("good.nef");
    std::fs::write(&fail, b"stub")?;
    std::fs::write(&good, b"stub")?;
    let fail_entry = PhotoEntry::from_path(fail).ok_or("missing fail entry")?;
    let good_entry = PhotoEntry::from_path(good).ok_or("missing good entry")?;

    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(ScriptedDecoder));
    let wakeups = Arc::new(AtomicUsize::new(0));
    let wake_ref = Arc::clone(&wakeups);
    let queue = DecodeQueue::with_wakeup(
        Arc::new(registry),
        32,
        Arc::new(move || {
            wake_ref.fetch_add(1, Ordering::SeqCst);
        }),
    );

    let fail_gen =
        queue.request_calibrated(&fail_entry, CameraCalibration::Reconstruct, false, false);
    let events = wait_for(&queue, |event| {
        matches!(event, DecodeEvent::Failed { generation, photo_id, .. }
            if *generation == fail_gen && *photo_id == fail_entry.id)
    })?;
    assert!(events.iter().any(|event| {
        matches!(event, DecodeEvent::Failed { error, .. } if error.contains("mock failure"))
    }));

    let full_gen = queue.request_calibrated(&good_entry, CameraCalibration::Adaptive, false, true);
    let full_events = wait_for(&queue, |event| {
        matches!(event, DecodeEvent::ScreenLinearReady { generation, photo_id, .. }
            if *generation == full_gen && *photo_id == good_entry.id)
    })?;
    let full_image = full_events
        .iter()
        .find_map(|event| match event {
            DecodeEvent::ScreenLinearReady {
                generation, image, ..
            } if *generation == full_gen => Some(Arc::clone(image)),
            _ => None,
        })
        .ok_or("missing full event")?;
    assert_eq!(full_image.dimensions.width, 64);
    assert_eq!(full_image.dimensions.height, 32);
    assert!(
        !full_events
            .iter()
            .any(|event| matches!(event, DecodeEvent::EmbeddedPreviewReady { .. }))
    );

    let preview_gen =
        queue.request_calibrated(&good_entry, CameraCalibration::Adaptive, false, false);
    let preview_events = wait_for(&queue, |event| {
        matches!(event, DecodeEvent::ScreenLinearReady { generation, photo_id, .. }
            if *generation == preview_gen && *photo_id == good_entry.id)
    })?;
    let preview_image = preview_events
        .iter()
        .find_map(|event| match event {
            DecodeEvent::ScreenLinearReady {
                generation, image, ..
            } if *generation == preview_gen => Some(Arc::clone(image)),
            _ => None,
        })
        .ok_or("missing preview event")?;
    assert_eq!(preview_image.dimensions.width, 32);
    assert_eq!(preview_image.dimensions.height, 16);
    assert!(wakeups.load(Ordering::SeqCst) >= 2);
    Ok(())
}

struct BlockingDecoder {
    entered: Mutex<Option<mpsc::Sender<()>>>,
    finished: mpsc::Sender<()>,
    release: Mutex<Option<mpsc::Receiver<()>>>,
}

impl RawDecoder for BlockingDecoder {
    fn name(&self) -> &'static str {
        "blocking"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::NikonNef
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        Ok(None)
    }

    fn decode_linear(&self, _path: &Path) -> Result<LinearImageF16, RawError> {
        if let Ok(mut guard) = self.entered.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(());
        }
        if let Ok(mut guard) = self.release.lock()
            && let Some(rx) = guard.take()
        {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        let _ = self.finished.send(());
        LinearImageF16::from_srgb_rgba8(8, 8, &[100_u8; 8 * 8 * 4])
    }
}

#[test]
fn cancel_current_suppresses_inflight_result_and_propagates_token() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("blocked.nef");
    std::fs::write(&path, b"stub")?;
    let entry = PhotoEntry::from_path(path).ok_or("missing entry")?;
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(BlockingDecoder {
        entered: Mutex::new(Some(entered_tx)),
        finished: finished_tx,
        release: Mutex::new(Some(release_rx)),
    }));
    let queue = DecodeQueue::with_wakeup(Arc::new(registry), 32, Arc::new(|| {}));
    let token = CancellationToken::new();
    let clone = token.clone();
    assert!(!clone.is_cancelled());
    token.cancel();
    assert!(clone.is_cancelled());

    let generation = queue.request_calibrated(&entry, CameraCalibration::Legacy, false, false);
    assert!(generation > 0);
    entered_rx.recv_timeout(Duration::from_secs(5))?;
    queue.cancel_current();
    let _ = release_tx.send(());
    finished_rx.recv_timeout(Duration::from_secs(5))?;
    std::thread::sleep(Duration::from_millis(20));
    let events = queue.drain_latest_events();
    assert!(events.is_empty(), "cancelled job leaked events: {events:?}");
    Ok(())
}
