use std::sync::mpsc;
use std::time::Duration;

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;
type WriterNotification = Result<(), String>;
type WriterHandle = (
    mpsc::Receiver<WriterNotification>,
    std::thread::JoinHandle<()>,
);

fn start_channel_writer(state: &mut AppState) -> Result<WriterHandle, Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let handle = state.start_writer(move |result| {
        let _ = tx.send(result);
    })?;
    Ok((rx, handle))
}

#[test]
fn writer_notifies_manual_saves_while_autosave_writes_silently() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("photo.png");
    image::RgbImage::new(8, 8).save(&path)?;

    let mut state = AppState::default();
    state.open_path(&path)?;
    let (rx, handle) = start_channel_writer(&mut state)?;

    state.set_exposure_live(1.25);
    assert!(state.commit_live_edit());
    state.save_now();
    let notification = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(notification, Ok(()));
    let saved = nokt_raw::read_sidecar(&path)?.ok_or("missing sidecar")?;
    assert_eq!(saved.params.exposure, 1.25);

    state.set_crop([0.1, 0.0, 0.0, 0.0]);
    state.stop_writer();
    handle.join().map_err(|_| "writer panicked")?;
    assert!(matches!(
        rx.try_recv(),
        Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected)
    ));
    let autosaved = nokt_raw::read_sidecar(&path)?.ok_or("missing autosave")?;
    assert_eq!(autosaved.params.crop, [0.1, 0.0, 0.0, 0.0]);

    state.set_crop([0.3, 0.0, 0.0, 0.0]);
    state.save_now();
    let after_stop = nokt_raw::read_sidecar(&path)?.ok_or("missing sidecar")?;
    assert_eq!(after_stop.params.crop, [0.1, 0.0, 0.0, 0.0]);
    Ok(())
}

#[test]
fn writer_reports_io_failure_and_recovers_for_later_saves() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("photo.png");
    image::RgbImage::new(8, 8).save(&path)?;

    let mut state = AppState::default();
    state.open_path(&path)?;
    let sidecar_path = nokt_raw::sidecar_path_for(&path)?;
    std::fs::create_dir_all(&sidecar_path)?;
    let (rx, handle) = start_channel_writer(&mut state)?;

    state.set_exposure_live(0.5);
    assert!(state.commit_live_edit());
    state.save_now();
    // Both the autosave and the manual save fail while the target is a directory.
    for _ in 0..2 {
        let failed = rx.recv_timeout(Duration::from_secs(5))?;
        let message = failed.err().ok_or("expected failure notification")?;
        assert!(message.contains("photo.png"), "{message}");
        assert!(message.contains("·"), "{message}");
    }

    std::fs::remove_dir(&sidecar_path)?;
    state.set_exposure_live(1.5);
    assert!(state.commit_live_edit());
    state.save_now();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5))?, Ok(()));
    state.stop_writer();
    handle.join().map_err(|_| "writer panicked")?;
    let saved = nokt_raw::read_sidecar(&path)?.ok_or("missing sidecar")?;
    assert_eq!(saved.params.exposure, 1.5);
    Ok(())
}

#[test]
fn pending_reference_is_tracked_for_raw_until_linear_decode_is_ready() -> TestResult {
    let dir = tempfile::tempdir()?;
    let raw_path = dir.path().join("capture.nef");
    let plain_path = dir.path().join("plain.png");
    std::fs::write(&raw_path, b"stub raw")?;
    image::RgbImage::new(8, 8).save(&plain_path)?;

    let mut raw_state = AppState::default();
    raw_state.open_path(&raw_path)?;
    let raw_id = raw_state.active_entry().ok_or("missing raw")?.id;
    let (raw_rx, raw_handle) = start_channel_writer(&mut raw_state)?;
    raw_state.save_now();
    assert_eq!(raw_rx.recv_timeout(Duration::from_secs(5))?, Ok(()));
    let first = nokt_raw::read_sidecar(&raw_path)?.ok_or("missing raw sidecar")?;
    assert!(first.params.pending_reference);

    raw_state.linear_ready_ids.insert(raw_id);
    raw_state.set_exposure_live(0.75);
    assert!(raw_state.commit_live_edit());
    raw_state.stop_writer();
    raw_handle.join().map_err(|_| "writer panicked")?;
    let ready = nokt_raw::read_sidecar(&raw_path)?.ok_or("missing raw sidecar")?;
    assert!(!ready.params.pending_reference);
    assert_eq!(ready.params.exposure, 0.75);

    let mut plain_state = AppState::default();
    plain_state.open_path(&plain_path)?;
    let (plain_rx, plain_handle) = start_channel_writer(&mut plain_state)?;
    plain_state.save_now();
    assert_eq!(plain_rx.recv_timeout(Duration::from_secs(5))?, Ok(()));
    plain_state.stop_writer();
    plain_handle.join().map_err(|_| "writer panicked")?;
    let plain = nokt_raw::read_sidecar(&plain_path)?.ok_or("missing plain sidecar")?;
    assert!(!plain.params.pending_reference);
    Ok(())
}

#[test]
fn detached_source_still_saves_and_same_path_replacement_is_independent() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("DSC001.nef");
    std::fs::write(&path, b"original")?;
    let mut state = AppState::default();
    state.open_path(&path)?;
    let original = nokt_raw::sidecar_path_for(&path)?;
    // Swap the directory entry, never truncate a RAW still mapped by a decoder.
    let offline = tempfile::tempdir()?;
    let detached = offline.path().join("first.nef");
    std::fs::rename(&path, &detached)?;
    let (rx, worker) = start_channel_writer(&mut state)?;
    state.mark(5);
    state.save_now();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5))?, Ok(()));
    state.stop_writer();
    worker.join().map_err(|_| "save worker panicked")?;
    assert!(original.exists());
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    std::fs::write(&path, b"replaced")?;
    state.open_path(&path)?;
    let id = state.active_entry().ok_or("no photo")?.id;
    assert_eq!(state.marks(id).0, 0);
    assert_eq!(read_sidecar(&path)?, None);
    state.mark(2);
    state.save_active_sidecar()?;
    std::fs::rename(&path, offline.path().join("second.nef"))?;
    std::fs::rename(detached, &path)?;
    state.open_path(&path)?;
    assert_eq!(state.marks(id).0, 5);
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}
