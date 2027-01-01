use super::*;
use crate::workspaces::ImportError;
use nokt_types::OutputDepth;

fn import(state: &AppState, target: &Path) -> Result {
    let t = CancellationToken::new();
    state
        .import_task()
        .ok_or("missing import")?
        .run(target, &t, &t, |_| {})?;
    Ok(())
}

#[test]
fn export_snapshot_also_protects_sibling_copies_imported_after_opening_picker() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    add(&root, 1)?;
    add(&root, 2)?;
    let mut state = AppState::default();
    open(&mut state, OpenRequest::Path(root))?;
    let queue = state.export_queue(ExportScope::Current).ok_or("queue")?;
    let other = state
        .entries()
        .iter()
        .find(|e| Some(e.path.as_path()) != queue.single_source_path())
        .ok_or("other")?;
    import(&state, dir.path())?;
    let (copy, _) = state.imported_source(other.id).ok_or("copy")?;
    let before = fs::read(copy)?;
    let report = queue.run_with_options(
        copy.to_owned(),
        &CancellationToken::new(),
        &nokt_types::ExportOptions {
            conflict: nokt_types::ExportConflictPolicy::Overwrite,
            ..Default::default()
        },
        |_, _, _, _| {},
        |_, _, _, _| Err(crate::WorkflowError::Size),
    );
    assert!(matches!(
        report.errors.as_slice(),
        [(_, crate::WorkflowError::SourceProtected)]
    ));
    assert_eq!(fs::read(copy)?, before);
    Ok(())
}

#[test]
fn latest_original_and_older_proxy_have_independent_export_access() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let folder = root.join("100CAM");
    add(&folder, 1)?;
    let mut state = AppState::default();
    let (_, first) = open(&mut state, OpenRequest::Path(root.clone()))?;
    prepare(first)?;
    let new = add(&folder, 2)?;
    let (saved, _) = open(&mut state, OpenRequest::Path(root.clone()))?;
    let plan = state.import_status();
    assert!(plan.latest);
    assert_eq!(plan.total, 1);
    assert_eq!(plan.remaining_bytes, fs::metadata(&new)?.len());
    state.apply_committed(|p| p.exposure = 1.25);
    let edit = state.save_active_sidecar()?.ok_or("edit")?;
    import(&state, dir.path())?;
    assert_eq!(state.import_status().done, 1);
    assert!(state.import_task().is_none());
    assert!(state.active_imported());
    let queue = state.export_queue(ExportScope::Current).ok_or("queue")?;
    let copy = queue.single_source_path().ok_or("copy")?;
    assert!(copy.ends_with("100CAM/frame2.png"));
    assert!(!copy.with_file_name("frame1.png").exists());
    assert_eq!(fs::read(copy)?, fs::read(&new)?);
    assert_eq!(fs::read_dir(&folder)?.count(), 2);
    for protected in [copy, new.as_path()] {
        let job = state.export_job().ok_or("original")?;
        assert!(matches!(
            job.run(
                protected.to_owned(),
                &CancellationToken::new(),
                OutputDepth::Display8,
                |_, _, _| Err(crate::WorkflowError::Size)
            ),
            Err(crate::WorkflowError::SourceProtected)
        ));
    }
    wait(&mut state)?;
    let ejected = dir.path().join("removed");
    fs::rename(&root, &ejected)?;
    state.disconnect_card();
    assert!(state.export_job().is_some());
    state.select_index(1)?;
    wait(&mut state)?;
    assert!(!state.active_imported());
    assert!(state.export_job().is_none());
    state.select_index(0)?;
    state.apply_committed(|p| p.exposure = 1.75);
    assert_eq!(state.save_active_sidecar()?, Some(edit));
    drop(state);

    let mut offline = AppState::default();
    let (reopened, task) = open(&mut offline, OpenRequest::Resume(saved))?;
    assert!(task.is_none() && offline.active_imported());
    assert_eq!(reopened.last_photo(), new);
    assert_eq!(offline.entries().len(), 2);
    wait(&mut offline)?;
    offline.toggle_section(1);
    let batch = dir.path().join("batch");
    fs::create_dir(&batch)?;
    let report = offline
        .export_queue(ExportScope::Visible)
        .ok_or("mixed")?
        .run(
            batch,
            &CancellationToken::new(),
            OutputDepth::Display8,
            "jpg",
            |_, _, _, _| {},
            |_, _, _, _| Ok(vec![123; 82 * 60 * 4]),
        );
    assert_eq!(
        (report.total, report.written.len(), report.errors.len()),
        (2, 1, 1)
    );
    assert_eq!(report.errors[0].0, "frame1.png");
    let jpg = dir.path().join("edited.jpg");
    offline.export_job().ok_or("full original")?.run(
        jpg.clone(),
        &CancellationToken::new(),
        OutputDepth::Display8,
        |image, params, _| {
            assert_eq!(params.exposure, 1.75);
            assert_eq!(image.dimensions.width, 82);
            Ok(vec![123; 82 * 60 * 4])
        },
    )?;
    assert_eq!(image::image_dimensions(jpg)?, (82, 60));
    fs::rename(&ejected, &root)?;
    open(&mut offline, OpenRequest::Resume(reopened))?;
    assert_eq!(offline.active_history().current().exposure, 1.75);
    assert!(offline.active_imported() && offline.import_task().is_none());
    Ok(())
}

#[test]
fn clearing_previews_keeps_imported_original_and_edit_key() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    add(&root, 1)?;
    let mut state = AppState::default();
    let (saved, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    prepare(task)?;
    import(&state, temp.path())?;
    let mut history = WorkspaceHistory::load(&temp.path().join("history.json"))?;
    state.apply_committed(|p| p.exposure = -0.5);
    let key = state.save_active_sidecar()?.ok_or("saved")?;
    history.remember(state.workspace_snapshot(saved.view).ok_or("snapshot")?);
    let t = CancellationToken::new();
    history.refresh(&t)?;
    assert!(history.cards()[0].info.bytes > 0);
    history.organize(WorkspaceAction::ClearPreviews(saved.key()), &t)?;
    let info = &history.cards()[0].info;
    assert_eq!((info.imported, info.ready, info.bytes), (1, 1, 0));
    wait(&mut state)?;
    drop(state);
    fs::rename(&root, temp.path().join("removed"))?;
    let mut offline = AppState::default();
    open(&mut offline, OpenRequest::Resume(saved))?;
    wait(&mut offline)?;
    assert!(offline.export_job().is_some());
    assert_eq!(offline.active_history().current().exposure, -0.5);
    assert_eq!(offline.save_active_sidecar()?, Some(key));
    Ok(())
}

#[test]
fn cancelled_session_or_changed_source_cannot_publish_a_copy() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    let file = add(&root, 1)?;
    let mut state = AppState::default();
    open(&mut state, OpenRequest::Path(root.clone()))?;
    wait(&mut state)?;
    let session = CancellationToken::new();
    let t = CancellationToken::new();
    let plan = state.import_task().ok_or("plan")?;
    session.cancel();
    assert!(matches!(
        plan.run(temp.path(), &session, &t, |_| {}),
        Err(ImportError::Cancelled)
    ));
    fs::write(file, b"replaced on simulated card")?;
    assert!(matches!(
        plan.run(temp.path(), &t, &t, |_| {}),
        Err(ImportError::Changed(_))
    ));
    assert_eq!(state.import_status().done, 0);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn cancelling_keeps_verified_files_and_reopening_can_finish_without_proxies() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    add(&root, 1)?;
    add(&root, 2)?;
    let mut state = AppState::default();
    let (saved, _) = open(&mut state, OpenRequest::Path(root.clone()))?;
    let plan = state.import_task().ok_or("first visit")?;
    assert!(!plan.status().latest);
    assert_eq!(plan.status().total, 2);
    let session = CancellationToken::new();
    let stop = CancellationToken::new();
    assert!(matches!(
        plan.run(&root, &session, &stop, |_| {}),
        Err(ImportError::Destination)
    ));
    let result = plan.run(dir.path(), &session, &stop, |p| {
        assert_eq!(p.done, 1);
        stop.cancel();
    });
    assert!(matches!(result, Err(ImportError::Cancelled)));
    assert_eq!(state.import_status().done, 1);
    drop(state);
    let mut state = AppState::default();
    open(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(state.import_status().done, 1);
    import(&state, dir.path())?;
    wait(&mut state)?;
    drop(state);
    fs::rename(&root, dir.path().join("ejected"))?;
    let mut offline = AppState::default();
    open(&mut offline, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(offline.entries().len(), 2);
    assert_eq!(offline.import_status().done, 2);
    assert!(offline.export_queue(ExportScope::Visible).is_some());
    let mut history = WorkspaceHistory::load(&dir.path().join("history.json"))?;
    history.remember(offline.workspace_snapshot(saved.view).ok_or("snapshot")?);
    history.refresh(&session)?;
    let info = &history.cards()[0].info;
    assert_eq!((info.imported, info.ready, info.bytes), (2, 2, 0));
    Ok(())
}

#[test]
fn changed_copy_does_not_replace_an_original_or_enable_offline_export() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let source = add(&root, 3)?;
    let mut state = AppState::default();
    let (saved, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    prepare(task)?;
    import(&state, dir.path())?;
    let queue = state.export_queue(ExportScope::Current).ok_or("queue")?;
    let copy = queue.single_source_path().ok_or("copy")?;
    let mut changed = fs::read(&source)?;
    changed[0] ^= 1;
    fs::write(copy, &changed)?;
    let job = state.export_job().ok_or("snapshot")?;
    let dest = dir.path().join("bad.jpg");
    let t = CancellationToken::new();
    assert!(
        job.run(dest.clone(), &t, OutputDepth::Display8, |_, _, _| Ok(
            Vec::new()
        ))
        .is_err()
    );
    assert!(!dest.exists());
    open(&mut state, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(state.import_status().done, 0);
    let plan = state.import_task().ok_or("retry")?;
    assert!(matches!(
        plan.run(dir.path(), &t, &t, |_| {}),
        Err(ImportError::Conflict(_))
    ));
    assert_eq!(fs::read(copy)?, changed);
    assert_ne!(fs::read(&source)?, changed);
    wait(&mut state)?;
    drop(state);
    fs::rename(&root, dir.path().join("ejected"))?;
    let mut offline = AppState::default();
    open(&mut offline, OpenRequest::Resume(saved))?;
    wait(&mut offline)?;
    assert!(!offline.active_imported());
    assert!(offline.export_job().is_none());
    Ok(())
}
