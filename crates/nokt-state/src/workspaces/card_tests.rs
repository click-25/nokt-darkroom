use super::*;
use crate::{ExportScope, LibrarySort, LinearImageF16};
use nokt_raw::media::identify;
use std::fs;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn photo(folder: &Path, name: &str, size: u32) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let path = folder.join(name);
    image::RgbImage::new(size, 4).save(&path)?;
    Ok(path)
}

fn load(state: &mut AppState, request: OpenRequest) -> Result<Workspace> {
    let token = CancellationToken::new();
    let mut scan = request.scan(&token).ok_or("cancelled")??;
    let task = scan.take_index_task();
    let view = state.open_workspace(scan)?;
    if let Some(task) = task {
        state.finish_index(task.run(&token).ok_or("cancelled")??);
    }
    Ok(state.workspace_snapshot(view).ok_or("snapshot")?.workspace)
}

#[test]
fn separate_batches_survive_reopen_and_do_not_steal_resume_position() -> Result {
    let dir = tempfile::tempdir()?;
    let dcim = dir.path().join("DCIM");
    photo(&dcim.join("100TEST"), "old.jpg", 5)?;
    let active = photo(&dcim.join("100TEST"), "next.jpg", 6)?;
    let mut state = AppState::default();
    let first = load(&mut state, OpenRequest::Path(dcim.clone()))?;
    assert_eq!(first.batch(), None);
    assert_eq!(state.library_order(), (LibrarySort::CaptureTime, true));
    let i = state
        .entries()
        .iter()
        .position(|e| e.path == active)
        .ok_or("missing")?;
    state.select_index(i)?;
    state.mark(5);
    state.save_active_sidecar()?;
    state.filter_rating(4);
    let saved = state
        .workspace_snapshot(first.view)
        .ok_or("snapshot")?
        .workspace;
    let new = photo(&dcim.join("101TEST"), "old.jpg", 7)?;
    let media = identify(&dcim).ok_or("DCIM")?;
    let t = CancellationToken::new();
    for _ in 0..2 {
        assert_eq!(inventory::Inventory::scan(media.clone(), &t)?.added, 1);
    }
    // Continuing an earlier shoot must not consume the incoming batch.
    load(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(inventory::Inventory::scan(media, &t)?.added, 1);
    let all = load(&mut state, OpenRequest::Path(dcim.clone()))?;
    assert_eq!(all.batch(), None);
    assert_eq!(all.photo_count(), 3);
    assert_eq!(all.last_photo(), new);
    assert_eq!(state.grid().len(), 1);
    assert_eq!(state.library_sections()[1].count, 2);
    assert!(state.library_sections()[1].visible.is_empty());
    // Explicit scopes remain separately resumable, even after a later addition.
    let only_new = state.camera_request(Some(0)).ok_or("batch")?;
    let latest = load(&mut state, only_new)?;
    assert_eq!(latest.batch(), Some(1));
    assert_eq!(latest.photo_count(), 1);
    assert_eq!(latest.last_photo(), new);
    assert_eq!(state.minimum_rating(), 0);
    assert!(!latest.same_scope(&saved));
    let mut history = store::WorkspaceHistory::load(&dir.path().join("history.json"))?;
    history.remember(state.workspace_snapshot(latest.view).ok_or("latest")?);
    let resumed = load(&mut state, OpenRequest::Resume(saved))?;
    assert_eq!(resumed.last_photo(), active);
    assert_eq!(resumed.photo_count(), 3);
    assert_eq!(state.minimum_rating(), 4);
    history.remember(state.workspace_snapshot(resumed.view).ok_or("resumed")?);
    assert_eq!(history.cards().len(), 2);
    photo(&dcim, "extra.png", 10)?;
    let next = load(&mut state, OpenRequest::Path(dcim.clone()))?;
    assert_eq!(next.batch(), None);
    assert_eq!(state.library_sections()[1].count, 3);
    assert_eq!(next.last_photo(), dcim.join("extra.png"));
    let back = load(&mut state, OpenRequest::Resume(latest))?;
    assert_eq!(back.last_photo(), new);
    assert_eq!(state.camera_batches(), &[(2, 1), (1, 1), (0, 2)]);
    let all = state.camera_request(None).ok_or("all")?;
    assert_eq!(load(&mut state, all)?.photo_count(), 4);
    assert_eq!(fs::read_dir(dcim.join("100TEST"))?.count(), 2);
    Ok(())
}

#[test]
fn equal_total_with_replacement_is_new_and_cancelled_scan_does_not_advance_baseline() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let path = photo(&root, "a.png", 4)?;
    let mut state = AppState::default();
    load(&mut state, OpenRequest::Path(root.clone()))?;
    state.mark(4);
    state.save_active_sidecar()?;
    let export = state.export_job().ok_or("snapshot")?;
    let before = fs::metadata(&path)?.len();
    photo(&root, "a.png", 300)?;
    assert_ne!(fs::metadata(&path)?.len(), before);
    let target = dir.path().join("wrong.png");
    let result = export.run(
        target.clone(),
        &CancellationToken::new(),
        nokt_types::OutputDepth::Display8,
        |_, _, _| Err(crate::WorkflowError::Render("must not be called".into())),
    );
    assert!(matches!(result, Err(crate::WorkflowError::Unavailable(_))));
    assert!(!target.exists());
    let token = CancellationToken::new();
    token.cancel();
    assert!(OpenRequest::Path(root.clone()).scan(&token).is_none());
    let after = load(&mut state, OpenRequest::Path(root))?;
    assert_eq!(after.batch(), None);
    assert_eq!(state.camera_batches(), &[(1, 1)]);
    assert_eq!(state.library_sections()[0].kind, crate::SectionKind::Latest);
    assert_eq!(state.marks(state.active_entry().ok_or("missing")?.id).0, 0);
    Ok(())
}

#[test]
fn tail_is_not_required_for_first_page_and_does_not_reset_edits() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let path = photo(&root, "a.png", 4)?;
    for i in 0..120 {
        fs::copy(&path, root.join(format!("b{i}.png")))?;
    }
    let token = CancellationToken::new();
    let mut scan = OpenRequest::Path(root).scan(&token).ok_or("scan")??;
    assert!(scan.entries().len() < 121);
    let task = scan.take_index_task().ok_or("tail")?;
    let mut state = AppState::default();
    let view = state.open_workspace(scan)?;
    assert_eq!(
        state
            .workspace_snapshot(view)
            .ok_or("count")?
            .workspace
            .photo_count(),
        121
    );
    let current = state.active_entry().ok_or("empty")?.id;
    state.mark(3);
    state.finish_index(task.run(&token).ok_or("tail")??);
    assert_eq!(state.entries().len(), 121);
    assert_eq!(state.active_entry().ok_or("empty")?.id, current);
    assert_eq!(state.marks(current).0, 3);
    Ok(())
}

#[test]
fn offline_preview_is_linear_and_edits_rejoin_the_original() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let path = photo(&root, "a.png", 4)?;
    let original = fs::read(&path)?;
    let mut state = AppState::default();
    let saved = load(&mut state, OpenRequest::Path(root.clone()))?;
    let id = state.active_entry().ok_or("photo")?.id;
    let mut linear = LinearImageF16::from_srgb_rgba8(4, 4, &[120; 64])?;
    linear.pixels[2][0] = half::f16::from_f32(2.25);
    let image = Arc::new(linear);
    state.preview_cache.insert(id, image.clone());
    state.linear_ready_ids.insert(id);
    let card = state.workspace_snapshot(saved.view).ok_or("snapshot")?;
    proxy::save(&saved, card.preview.as_ref().ok_or("proxy")?)?;
    let removed = dir.path().join("removed");
    fs::rename(&root, &removed)?;
    let mut offline = AppState::default();
    let scan = OpenRequest::Resume(saved.clone())
        .scan(&CancellationToken::new())
        .ok_or("scan")??;
    let view = offline.open_workspace(scan)?;
    assert!(!view.library && offline.using_offline_preview());
    assert!(offline.is_active_linear_ready());
    assert!(offline.workspace_snapshot(view).is_none());
    assert_eq!(
        offline.active_cached_preview().ok_or("cache")?.as_bytes(),
        image.as_bytes()
    );
    assert!(offline.export_queue(ExportScope::Current).is_none());
    offline.apply_committed(|p| p.exposure = 1.25);
    offline.save_active_sidecar()?;
    fs::rename(&removed, &root)?;
    load(&mut offline, OpenRequest::Resume(saved))?;
    assert!(!offline.using_offline_preview());
    assert_eq!(offline.live_params().exposure, 1.25);
    assert!(offline.export_queue(ExportScope::Current).is_some());
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn latest_is_stable_across_reinsertion_edits_filters_and_older_timestamps() -> Result {
    use crate::{LibraryGrouping, SectionKind};
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    photo(&root, "old.jpg", 4)?;
    let mut state = AppState::default();
    load(&mut state, OpenRequest::Path(root.clone()))?;
    assert!(state.library_sections().is_empty());
    let new = photo(&root, "new.jpg", 7)?;
    fs::File::options()
        .write(true)
        .open(&new)?
        .set_modified(std::time::UNIX_EPOCH)?;
    let open = || OpenRequest::Path(root.clone());
    let added = load(&mut state, open())?;
    assert_eq!(added.last_photo(), new);
    assert_eq!(state.library_sections()[0].kind, SectionKind::Latest);
    assert_eq!(state.library_sections()[1].kind, SectionKind::Earlier);
    state.apply_committed(|p| p.exposure = 0.5);
    state.save_active_sidecar()?;
    assert_eq!(state.library_sections()[0].visible, 0..1);
    assert_eq!(state.grid().len(), 1);
    let mut fresh = AppState::default();
    let latest = load(&mut fresh, open())?;
    assert_eq!(latest.last_photo(), new);
    assert!(fresh.is_graded(fresh.active_entry().ok_or("new")?.id));
    assert_eq!(fresh.library_sections(), state.library_sections());
    fresh.toggle_section(1);
    assert_eq!(fresh.grid().len(), 2);
    fresh.select_index(fresh.grid()[1])?;
    fresh.mark(5);
    fresh.toggle_section(1);
    fresh.filter_rating(5);
    assert_eq!(fresh.grid().len(), 1);
    assert_eq!(fresh.entries()[fresh.grid()[0]].file_name, "old.jpg");
    fresh.reset_library_filters();
    fresh.ensure_visible()?;
    fresh.set_library_grouping(LibraryGrouping::Grade);
    assert_eq!(fresh.grid().len(), 2);
    assert_eq!(fresh.library_sections()[0].kind, SectionKind::Ungraded);
    assert_eq!(fresh.library_sections()[1].kind, SectionKind::Graded);
    assert_eq!(fresh.visible_position(), Some(1));
    let saved = fresh
        .workspace_snapshot(latest.view)
        .ok_or("saved")?
        .workspace;
    let bytes = serde_json::to_vec(&saved)?;
    load(
        &mut fresh,
        OpenRequest::Resume(serde_json::from_slice(&bytes)?),
    )?;
    assert_eq!(fresh.library_grouping(), LibraryGrouping::Grade);
    assert_eq!(fresh.visible_position(), Some(1));
    photo(&root, "next.jpg", 9)?;
    load(&mut fresh, open())?;
    assert_eq!(fresh.library_grouping(), LibraryGrouping::Batch);
    assert_eq!(fresh.library_sections()[1].count, 2);
    assert_eq!(fresh.grid().len(), 1);
    assert_eq!(fresh.active_entry().ok_or("next")?.file_name, "next.jpg");
    Ok(())
}
