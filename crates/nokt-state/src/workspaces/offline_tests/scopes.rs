use super::*;

#[test]
fn legacy_subfolder_keeps_selection_and_local_edits_after_cold_offline_reopen() -> Result {
    let dir = tempfile::tempdir()?;
    let dcim = dir.path().join("DCIM");
    let child = dcim.join("100NZ_30");
    // Existing preview folders outlive temp cards. Give this legacy lookup a
    // unique relative name so a second test run doesn't simulate a cloned card.
    let active = child.join(format!(
        "DSC_{}.png",
        nokt_types::PhotoId::from_path(dir.path())
    ));
    fs::rename(add(&child, 31)?, &active)?;
    add(&child, 32)?;
    add(&dcim.join("101NZ_30"), 31)?;
    let mut state = AppState::default();
    let (initial, _) = open(&mut state, OpenRequest::Path(child.clone()))?;
    let index = state
        .entries()
        .iter()
        .position(|e| e.path == active)
        .ok_or("active")?;
    state.select_index(index)?;
    state.mark(4);
    state.save_active_sidecar()?;
    let mut legacy = state.workspace_snapshot(initial.view).ok_or("legacy")?;
    legacy.workspace.origin.card = None;
    legacy.workspace.preferences = LibraryPreferences::default();
    let mut history = store::WorkspaceHistory::load(&dir.path().join("workspaces.json"))?;
    history.remember(legacy.clone());

    let (online, prep) = open(&mut state, OpenRequest::Resume(legacy.workspace.clone()))?;
    assert_eq!(online.card_label(), Some("100NZ_30"));
    assert_eq!(online.preferences, legacy.workspace.preferences);
    assert_eq!(online.last_photo(), active);
    assert_eq!(online.photo_count(), 2);
    assert!(!state.card_probe().ok_or("online")?.changed());
    history.remember(state.workspace_snapshot(online.view).ok_or("upgraded")?);
    assert_eq!(history.cards().len(), 1);
    assert_eq!(prepare(prep)?.ready, 3);
    let (other, _) = open(&mut state, OpenRequest::Path(dcim.join("101NZ_30")))?;
    assert!(!other.same_scope(&online));
    let (whole, _) = open(&mut state, OpenRequest::Path(dcim.clone()))?;
    assert!(!whole.same_scope(&online));
    let mut moved = online.clone();
    let other_mount = dir.path().join("old-mount/DCIM/100NZ_30");
    moved.origin.root = other_mount.clone();
    moved.active = other_mount.join(active.file_name().ok_or("file name")?);
    assert!(moved.same_scope(&online));
    drop(state);
    let removed = dir.path().join("unmounted");
    fs::rename(&dcim, &removed)?;

    let mut off = AppState::default();
    let (at_old_mount, _) = open(&mut off, OpenRequest::Resume(moved))?;
    assert_eq!(at_old_mount.root(), other_mount);
    assert_eq!(at_old_mount.photo_count(), 2);
    wait(&mut off)?;
    assert_eq!(off.marks(off.active_entry().ok_or("active")?.id).0, 4);
    let (resumed, task) = open(&mut off, OpenRequest::Resume(legacy.workspace))?;
    assert!(task.is_none() && off.using_offline_preview());
    assert!(resumed.same_scope(&online));
    assert_eq!(resumed.last_photo(), active);
    assert_eq!(off.grid().len(), 2);
    assert_eq!(off.camera_batches(), &[(0, 2)]);
    assert!(off.entries().iter().all(|e| e.path.starts_with(&child)));
    wait(&mut off)?;
    assert_eq!(off.marks(off.active_entry().ok_or("active")?.id).0, 4);
    off.apply_committed(|p| p.exposure = 0.75);
    off.save_active_sidecar()?;
    let probe = off.card_probe().ok_or("offline")?;
    assert!(!probe.changed());
    fs::rename(&removed, &dcim)?;
    assert!(probe.changed());
    let request = off.reconnect_request(resumed.view).ok_or("reconnect")?;
    let (back, prep) = open(&mut off, request)?;
    assert_eq!(back.root(), child);
    assert_eq!(back.last_photo(), active);
    assert_eq!(off.live_params().exposure, 0.75);
    assert_eq!(prepare(prep)?.reused, 3);
    Ok(())
}

#[test]
fn ambiguous_legacy_copy_cannot_choose_edits_from_another_card() -> Result {
    let dir = tempfile::tempdir()?;
    let mut legacy = None;
    for name in ["first", "second"] {
        let root = dir.path().join(name).join("DCIM");
        let folder = root.join("100COPY");
        add(&folder, 39)?;
        let mut state = AppState::default();
        let (mut row, task) = open(&mut state, OpenRequest::Path(folder))?;
        assert_eq!(prepare(task)?.ready, 1);
        row.origin.card = None;
        legacy = Some(row);
        drop(state);
        fs::rename(&root, root.with_file_name("removed"))?;
    }
    assert!(matches!(
        OpenRequest::Resume(legacy.ok_or("legacy")?).scan(&CancellationToken::new()),
        Some(Err(StateError::CardPreviewMissing))
    ));
    Ok(())
}

#[test]
fn unprepared_or_swapped_legacy_card_does_not_open_an_unrelated_photo() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let folder = root.join("100NZ_30");
    add(&folder, 55)?;
    let mut state = AppState::default();
    let (saved, _) = open(&mut state, OpenRequest::Path(folder.clone()))?;
    let mut legacy = saved.clone();
    legacy.origin.card = None;
    fs::rename(&root, dir.path().join("removed"))?;
    for workspace in [saved, legacy.clone()] {
        assert!(matches!(
            OpenRequest::Resume(workspace).scan(&CancellationToken::new()),
            Some(Err(StateError::CardPreviewMissing))
        ));
    }
    let replacement = add(&folder, 55)?;
    image::RgbImage::new(100, 71).save(replacement)?;
    assert!(matches!(
        OpenRequest::Resume(legacy).scan(&CancellationToken::new()),
        Some(Err(StateError::CardPreviewMissing))
    ));
    Ok(())
}

#[test]
fn direct_photo_keeps_develop_and_sibling_scope_across_batches_and_offline() -> Result {
    let dir = tempfile::tempdir()?;
    let dcim = dir.path().join("DCIM");
    let folder = dcim.join("100TEST");
    let active = add(&folder, 71)?;
    add(&folder, 72)?;
    add(&folder.join("nested"), 73)?;
    add(&dcim.join("101TEST"), 74)?;
    let mut state = AppState::default();
    let (single, task) = open(&mut state, OpenRequest::Path(active.clone()))?;
    assert!(!single.view.library);
    assert_eq!(single.last_photo(), active);
    assert_eq!(single.photo_count(), 2);
    assert_eq!(prepare(task)?.ready, 4);
    add(&folder, 75)?;
    add(&dcim.join("101TEST"), 76)?;
    let (resumed, task) = open(&mut state, OpenRequest::Resume(single.clone()))?;
    assert_eq!(resumed.last_photo(), active);
    assert_eq!(state.camera_batches(), &[(1, 1), (0, 2)]);
    assert_eq!(prepare(task)?.reused, 4);
    let batch = state.camera_request(Some(0)).ok_or("batch")?;
    let (added, _) = open(&mut state, batch)?;
    assert_eq!(added.photo_count(), 1);
    assert_eq!(added.root(), folder);
    let (recursive, _) = open(&mut state, OpenRequest::Path(folder.clone()))?;
    assert_eq!(recursive.photo_count(), 4);
    assert!(!recursive.same_scope(&single));
    drop(state);
    fs::rename(&dcim, dir.path().join("unmounted"))?;
    let mut off = AppState::default();
    let (reopened, _) = open(&mut off, OpenRequest::Resume(single))?;
    assert_eq!(reopened.last_photo(), active);
    assert!(!reopened.view.library);
    assert_eq!(off.entries().len(), 3);
    wait(&mut off)?;
    let batch = off.camera_request(Some(0)).ok_or("offline batch")?;
    let (added, _) = open(&mut off, batch)?;
    assert_eq!(added.photo_count(), 1);
    assert_eq!(added.root(), folder);
    assert_eq!(added.last_photo(), folder.join("frame75.png"));
    Ok(())
}
