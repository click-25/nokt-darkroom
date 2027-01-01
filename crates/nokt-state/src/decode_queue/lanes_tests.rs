use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nokt_raw::{RawDecoder, RawError};
use nokt_types::ImageFormat;

use super::*;

struct BlockingSlowMockDecoder {
    entered_slow: Mutex<Option<mpsc::Sender<()>>>,
    release_slow: Mutex<Option<mpsc::Receiver<()>>>,
}

impl RawDecoder for BlockingSlowMockDecoder {
    fn name(&self) -> &'static str {
        "blocking-slow-mock"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::NikonNef
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        let rgba = vec![128_u8; 16 * 16 * 4];
        Ok(Some(LinearImageF16::from_srgb_rgba8(16, 16, &rgba)?))
    }

    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains("heavy"))
        {
            if let Ok(mut guard) = self.entered_slow.lock()
                && let Some(tx) = guard.take()
            {
                let _ = tx.send(());
            }
            if let Ok(mut guard) = self.release_slow.lock()
                && let Some(rx) = guard.take()
            {
                let _ = rx.recv_timeout(Duration::from_secs(5));
            }
        }
        let rgba = vec![200_u8; 64 * 32 * 4];
        LinearImageF16::from_srgb_rgba8(64, 32, &rgba)
    }
}

#[test]
fn fast_lane_delivers_embedded_preview_while_slow_lane_is_blocked()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let heavy = dir.path().join("heavy_45mp.nef");
    let next = dir.path().join("next_photo.nef");
    std::fs::write(&heavy, b"stub")?;
    std::fs::write(&next, b"stub")?;

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();

    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(BlockingSlowMockDecoder {
        entered_slow: Mutex::new(Some(entered_tx)),
        release_slow: Mutex::new(Some(release_rx)),
    }));

    let wakeups = Arc::new(AtomicUsize::new(0));
    let wakeups_ref = Arc::clone(&wakeups);
    let queue = DecodeQueue::with_wakeup(
        Arc::new(registry),
        32,
        Arc::new(move || {
            wakeups_ref.fetch_add(1, Ordering::SeqCst);
        }),
    );

    let e_heavy = PhotoEntry::from_path(heavy).ok_or("missing heavy entry")?;
    let e_next = PhotoEntry::from_path(next).ok_or("missing next entry")?;

    // Start heavy decode and wait until Slow Lane is actively blocked inside decode_linear.
    let _ = queue.request_decode(&e_heavy);
    entered_rx.recv_timeout(Duration::from_secs(3))?;

    // Switch immediately to next_photo while Slow Lane is still busy on heavy_45mp!
    let gen_next = queue.request_decode(&e_next);

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got_fast_preview = false;
    while Instant::now() < deadline {
        for ev in queue.drain_latest_events() {
            if let DecodeEvent::EmbeddedPreviewReady {
                generation,
                photo_id,
                ..
            } = ev
            {
                assert_eq!(generation, gen_next);
                assert_eq!(photo_id, e_next.id);
                got_fast_preview = true;
            }
        }
        if got_fast_preview {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(
        got_fast_preview,
        "Fast Lane must deliver embedded preview even while Slow Lane is blocked on previous photo"
    );
    assert!(wakeups.load(Ordering::SeqCst) >= 1);

    // Unblock slow lane and verify downscaled ScreenLinearReady (max_edge = 32 -> 32x16).
    let _ = release_tx.send(());
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got_scaled_linear = None;
    while Instant::now() < deadline {
        for ev in queue.drain_latest_events() {
            if let DecodeEvent::ScreenLinearReady {
                generation,
                photo_id,
                image,
                ..
            } = ev
            {
                assert_eq!(generation, gen_next);
                assert_eq!(photo_id, e_next.id);
                got_scaled_linear = Some(image);
            }
        }
        if got_scaled_linear.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let img = got_scaled_linear.ok_or("missing scaled screen linear image")?;
    assert_eq!(img.dimensions.width, 32);
    assert_eq!(img.dimensions.height, 16);
    Ok(())
}

#[test]
fn dropping_queue_does_not_block_on_in_flight_slow_decode() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    let heavy = dir.path().join("heavy_neighbor.nef");
    std::fs::write(&heavy, b"stub")?;

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();

    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(BlockingSlowMockDecoder {
        entered_slow: Mutex::new(Some(entered_tx)),
        release_slow: Mutex::new(Some(release_rx)),
    }));
    let queue = DecodeQueue::with_wakeup(Arc::new(registry), 32, Arc::new(|| {}));
    let entry = PhotoEntry::from_path(heavy).ok_or("missing heavy entry")?;
    let _ = queue.request_decode(&entry);
    entered_rx.recv_timeout(Duration::from_secs(3))?;

    let started = Instant::now();
    drop(queue);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "dropping decode queue blocked on in-flight slow decode"
    );
    let _ = release_tx.send(());
    Ok(())
}
