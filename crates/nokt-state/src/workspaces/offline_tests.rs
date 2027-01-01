use super::*;
mod imports;
mod launcher;
mod management;
mod scopes;
use crate::{DecodeEvent, ExportScope};
use std::{
    fs,
    time::{Duration, Instant},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn add(root: &Path, index: u8) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    let path = root.join(format!("frame{index}.png"));
    image::RgbImage::from_pixel(80 + u32::from(index), 60, image::Rgb([index, 40, 128]))
        .save(&path)?;
    Ok(path)
}

fn open(state: &mut AppState, request: OpenRequest) -> Result<(Workspace, Option<OfflineTask>)> {
    let t = CancellationToken::new();
    let mut scan = request.scan(&t).ok_or("cancelled")??;
    let task = scan.take_index_task();
    let preparation = scan.take_offline_task();
    let view = state.open_workspace(scan)?;
    if let Some(task) = task {
        state.finish_index(task.run(&t).ok_or("index")??);
    }
    Ok((
        state
            .workspace_snapshot(view)
            .ok_or("no workspace")?
            .workspace,
        preparation,
    ))
}

fn prepare(task: Option<OfflineTask>) -> Result<OfflineProgress> {
    let mut progress = OfflineProgress::default();
    task.ok_or("missing preparation")?
        .run(&CancellationToken::new(), |p| progress = p)?;
    assert!(progress.finished);
    Ok(progress)
}

fn wait(state: &mut AppState) -> Result {
    let start = Instant::now();
    while !state.is_active_linear_ready() {
        for event in state.poll_decode_events() {
            if let DecodeEvent::Failed { error, .. } = event {
                return Err(error.into());
            }
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err("preview timed out".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[test]
fn entire_gallery_offline_including_tiles_marks_batch_and_reconnect() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    for i in 1..=4 {
        add(&root, i)?;
    }
    let mut online = AppState::default();
    let (saved, task) = open(&mut online, OpenRequest::Path(root.clone()))?;
    assert_eq!(prepare(task)?.ready, 4);
    let probe = online.card_probe().ok_or("volume")?;
    let removed = temp.path().join("unmounted");
    fs::rename(&root, &removed)?;
    assert!(probe.changed());
    online.disconnect_card();
    assert!(!online.accepts_probe(&probe));
    assert!(online.export_queue(ExportScope::Current).is_none());
    online.select_index(2)?;
    wait(&mut online)?;
    drop(online);
    let mut state = AppState::default();
    let (reopened, task) = open(&mut state, OpenRequest::Resume(saved))?;
    assert!(task.is_none() && reopened.view.library);
    assert_eq!(state.grid().len(), 4);
    assert!(state.using_offline_preview());
    assert!(state.export_queue(ExportScope::Visible).is_none());
    state.request_thumbnails_for_indices(&[0, 1, 2, 3]);
    let start = Instant::now();
    let mut count = 0;
    while count < 4 && start.elapsed() < Duration::from_secs(5) {
        count += state.poll_thumbnail_events().len();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(count, 4);
    for index in [0, 3, 1, 2] {
        state.select_index(index)?;
    }
    wait(&mut state)?;
    let active = state.active_entry().ok_or("active")?.clone();
    let width = state
        .active_cached_preview()
        .ok_or("preview")?
        .dimensions
        .width;
    assert_eq!(
        width,
        image::image_dimensions(removed.join(&active.file_name))?.0
    );
    let writer = state.start_writer(|_| {})?;
    state.mark(5);
    assert!(!state.is_graded(active.id));
    state.apply_committed(|p| p.exposure = 1.25);
    state.toggle_target(0);
    state.toggle_target(3);
    let batch = state.batch().prepare(&CancellationToken::new())?;
    assert_eq!(state.apply_batch(batch), 2);
    assert_eq!(
        state
            .entries()
            .iter()
            .map(|e| state.is_graded(e.id))
            .collect::<Vec<_>>(),
        [true, false, true, true]
    );
    state.stop_writer();
    writer.join().map_err(|_| "writer")?;
    let current = state
        .workspace_snapshot(reopened.view)
        .ok_or("snapshot")?
        .workspace;
    let reconnect = state.card_probe().ok_or("probe")?;
    fs::rename(&removed, &root)?;
    assert!(reconnect.changed());
    let (_, task) = open(&mut state, OpenRequest::Resume(current.clone()))?;
    assert!(!state.using_offline_preview());
    assert!(state.export_job().is_some());
    assert_eq!(state.marks(active.id).0, 5);
    assert_eq!(state.live_params().exposure, 1.25);
    assert_eq!(prepare(task)?.reused, 4);
    let mut clean = AppState::default();
    open(&mut clean, OpenRequest::Resume(current))?;
    assert_eq!(clean.active_index(), Some(2));
    assert!(!clean.is_graded(clean.entries()[1].id));
    for i in [0, 2, 3] {
        assert!(clean.is_graded(clean.entries()[i].id));
        clean.select_index(i)?;
        assert_eq!(clean.live_params().exposure, 1.25);
    }
    assert_eq!(fs::read_dir(&root)?.count(), 4);
    Ok(())
}

#[test]
fn newest_batch_reuses_older_frames_and_all_remain_accessible() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    add(&root, 1)?;
    add(&root, 2)?;
    let mut state = AppState::default();
    let (_, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    assert_eq!(prepare(task)?.ready, 2);
    add(&root, 3)?;
    let (new, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    assert_eq!(new.batch(), None);
    assert_eq!(state.grid().len(), 1);
    assert_eq!(new.photo_count(), 3);
    let status = prepare(task)?;
    assert_eq!((status.total, status.ready, status.reused), (3, 3, 2));
    fs::rename(&root, temp.path().join("out"))?;
    let mut off = AppState::default();
    open(&mut off, OpenRequest::Resume(new))?;
    assert_eq!(off.entries().len(), 3);
    assert_eq!(off.grid().len(), 1);
    assert_eq!(off.library_sections()[1].count, 2);
    off.toggle_section(1);
    assert_eq!(off.grid().len(), 3);
    off.set_library_grouping(crate::LibraryGrouping::Grade);
    off.apply_committed(|p| p.exposure = 0.7);
    assert_eq!(off.library_sections()[1].count, 1);
    let all = off.camera_request(None).ok_or("all")?;
    open(&mut off, all)?;
    assert_eq!(off.grid().len(), 1);
    assert_eq!(off.library_grouping(), crate::LibraryGrouping::Batch);
    let first = off.camera_request(Some(1)).ok_or("batch")?;
    open(&mut off, first)?;
    assert_eq!(off.grid().len(), 2);
    assert_eq!(off.library_order(), (crate::LibrarySort::CaptureTime, true));
    assert!(off.using_offline_preview());
    Ok(())
}

#[test]
fn cancelled_interrupted_and_corrupt_proxies_can_resume_without_stale_replacements() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    let file = add(&root, 1)?;
    add(&root, 2)?;
    let mut state = AppState::default();
    let (saved, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    let token = CancellationToken::new();
    let mut calls = 0;
    task.ok_or("prep")?.run(&token, |_| {
        calls += 1;
        token.cancel();
    })?;
    assert_eq!(calls, 1);
    let (_, task) = open(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(prepare(task)?.reused, 0);
    let folder = nokt_raw::sidecar::local_data_dir()?
        .join("offline")
        .join(saved.origin.card.as_ref().ok_or("card")?.id.to_string());
    let proxy = folder.join(format!(
        "{}.nkp",
        nokt_types::PhotoId::from_path(Path::new("frame1.png"))
    ));
    fs::write(&proxy, [0xff; 12])?;
    let removed = temp.path().join("removed");
    fs::rename(&root, &removed)?;
    let mut off = AppState::default();
    open(&mut off, OpenRequest::Resume(saved.clone()))?;
    assert_eq!((off.entries().len(), off.camera_total()), (1, 2));
    fs::rename(&removed, &root)?;
    let (_, task) = open(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(prepare(task)?.reused, 1);
    image::RgbImage::new(199, 113).save(&file)?;
    let (_, task) = open(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(prepare(task)?.reused, 1);
    fs::rename(&root, &removed)?;
    let mut off = AppState::default();
    open(&mut off, OpenRequest::Resume(saved))?;
    let pos = off
        .entries()
        .iter()
        .position(|e| e.path == file)
        .ok_or("replaced")?;
    off.select_index(pos)?;
    wait(&mut off)?;
    assert_eq!(
        off.active_cached_preview()
            .ok_or("preview")?
            .dimensions
            .width,
        199
    );
    Ok(())
}
