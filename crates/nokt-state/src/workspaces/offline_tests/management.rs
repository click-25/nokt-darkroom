use super::*;

fn groups(h: &WorkspaceHistory) -> Vec<WorkspaceCard> {
    h.cards()
        .into_iter()
        .filter(|r| r.workspace.is_shoot())
        .collect()
}

fn date_inventory(saved: &Workspace) -> Result {
    let path = nokt_raw::sidecar::local_data_dir()?
        .join("cards")
        .join(format!("{}.json", saved.card_id().ok_or("card")?));
    let mut j: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    for record in j["photos"]
        .as_object_mut()
        .ok_or("missing inventory")?
        .values_mut()
    {
        let day = if record["relative"]
            .as_str()
            .is_some_and(|s| s.ends_with("frame4.png"))
        {
            12
        } else {
            11
        };
        record["metadata"] =
            serde_json::json!({"captured_at":format!("2026:11:{day} 10:10:00"),"orientation":1});
    }
    fs::write(path, serde_json::to_vec(&j)?)?;
    Ok(())
}

#[test]
fn shooting_days_and_batches_can_be_organized_and_reopened_without_card() -> Result {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history.json");
    let root = dir.path().join("DCIM");
    for n in 1..=4 {
        add(&root, n)?;
    }
    let mut state = AppState::default();
    let (saved, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    assert_eq!(prepare(task)?.ready, 4);
    date_inventory(&saved)?;
    let t = CancellationToken::new();
    let mut history = WorkspaceHistory::load(&path)?;
    history.remember(state.workspace_snapshot(saved.view).ok_or("snapshot")?);
    assert!(history.refresh(&t)?);
    let shots = groups(&history);
    assert_eq!(shots.len(), 2);
    assert_eq!(shots[0].info.dates, "2026-11-12");
    assert_eq!(shots[1].info.ready, 3);
    let older = shots[1].workspace.clone();
    let (online, _) = open(&mut state, OpenRequest::Resume(older.clone()))?;
    assert_eq!(online.photo_count(), 3);
    assert!(online.same_scope(&older));
    assert!(state.camera_batches().is_empty());
    add(&root, 5)?;
    let (_, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    assert_eq!(prepare(task)?.reused, 4);
    assert!(history.refresh(&t)?);
    let updated = groups(&history);
    assert_eq!(updated.len(), 3);
    assert_eq!(updated[0].workspace.photo_count(), 1);
    assert_eq!(updated[0].info.ready, 1);
    let whole = &history.cards()[0];
    assert_eq!(whole.workspace.photo_count(), 5);
    assert_eq!(whole.info.ready, 5);
    assert!(!history.refresh(&t)?);
    history.organize(WorkspaceAction::Rename(older.key(), "Trip".into()), &t)?;
    history.organize(WorkspaceAction::Split(older.key(), 1), &t)?;
    let split = groups(&history);
    assert_eq!(split.len(), 4);
    assert_eq!(split[2].workspace.photo_count(), 1);
    assert_eq!(split[3].workspace.photo_count(), 2);
    history.organize(
        WorkspaceAction::Merge(split[2].workspace.key(), split[3].workspace.key()),
        &t,
    )?;
    let combined = groups(&history)[2].workspace.clone();
    history.organize(WorkspaceAction::Rename(combined.key(), "Autumn".into()), &t)?;
    assert!(!history.refresh(&t)?);
    history.save(&path)?;
    let mut history = WorkspaceHistory::load(&path)?;
    assert!(!history.refresh(&t)?);
    let row = groups(&history)[2].clone();
    assert_eq!(row.info.title, "Autumn");
    assert_eq!(row.info.ready, 3);
    assert!(row.info.bytes > 0);
    drop(state);
    fs::rename(&root, dir.path().join("removed"))?;
    let mut offline = AppState::default();
    let (w, task) = open(&mut offline, OpenRequest::Resume(row.workspace))?;
    assert!(task.is_none() && offline.using_offline_preview());
    assert_eq!(w.photo_count(), 3);
    assert_eq!(offline.entries().len(), 3);
    wait(&mut offline)?;
    history.remember(offline.workspace_snapshot(w.view).ok_or("offline")?);
    assert_eq!(history.cards()[0].info.title, "Autumn");
    Ok(())
}

#[test]
fn relink_requires_unique_verified_sources_and_retains_edits_and_export_guards() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let copy = dir.path().join("photos");
    fs::create_dir(&copy)?;
    for i in 1..=3 {
        let p = add(&root, i)?;
        fs::copy(&p, copy.join(p.file_name().ok_or("name")?))?;
    }
    let mut state = AppState::default();
    let (saved, prep) = open(&mut state, OpenRequest::Path(root.clone()))?;
    prepare(prep)?;
    state.mark(4);
    state.apply_committed(|p| p.exposure = 1.25);
    state.save_active_sidecar()?;
    drop(state);
    fs::rename(&root, dir.path().join("removed"))?;
    let t = CancellationToken::new();
    let request = || OpenRequest::Relink(saved.clone(), copy.clone());
    let dup = copy.join("extra");
    fs::create_dir(&dup)?;
    fs::copy(copy.join("frame1.png"), dup.join("frame1.png"))?;
    assert!(matches!(
        request().scan(&t),
        Some(Err(StateError::RelinkMismatch {
            matched: 2,
            total: 3
        }))
    ));
    fs::rename(&dup, dir.path().join("extra"))?;
    let mut linked = AppState::default();
    let (w, prep) = open(&mut linked, request())?;
    assert!(prep.is_none() && !linked.using_offline_preview());
    assert_eq!(w.linked_folder(), Some(copy.as_path()));
    assert_eq!(w.last_photo(), saved.last_photo());
    assert_eq!(linked.live_params().exposure, 1.25);
    let e = linked.active_entry().ok_or("active")?.clone();
    assert!(e.path.starts_with(&copy));
    assert_eq!(linked.marks(e.id).0, 4);
    linked.apply_committed(|p| p.exposure = 0.5);
    linked.save_active_sidecar()?;
    drop(linked);
    let mut reopened = AppState::default();
    open(&mut reopened, OpenRequest::Resume(w.clone()))?;
    assert_eq!(reopened.live_params().exposure, 0.5);
    let job = reopened.export_job().ok_or("no export")?;
    drop(reopened);
    fs::rename(&e.path, dir.path().join("original.png"))?;
    image::RgbImage::new(99, 5).save(&e.path)?;
    assert!(matches!(
        request().scan(&t),
        Some(Err(StateError::RelinkMismatch { .. }))
    ));
    let target = dir.path().join("bad.png");
    assert!(matches!(
        job.run(
            target,
            &t,
            nokt_types::OutputDepth::Display8,
            |_, _, _| Err(crate::WorkflowError::Render("unexpected render".into()))
        ),
        Err(crate::WorkflowError::Unavailable(_))
    ));
    let mut fallback = AppState::default();
    open(&mut fallback, OpenRequest::Resume(w))?;
    assert!(fallback.using_offline_preview());
    assert_eq!(fallback.live_params().exposure, 0.5);
    Ok(())
}

#[test]
fn clear_only_owned_previews_keeps_originals_and_parameters_and_can_rebuild() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("DCIM");
    let photo = add(&root, 7)?;
    let original = fs::read(&photo)?;
    let mut s = AppState::default();
    let (w, task) = open(&mut s, OpenRequest::Path(root.clone()))?;
    prepare(task)?;
    s.mark(5);
    let local = s.save_active_sidecar()?.ok_or("edit")?;
    let bytes = fs::read(&local)?;
    let mut h = WorkspaceHistory::load(&dir.path().join("history.json"))?;
    h.remember(s.workspace_snapshot(w.view).ok_or("snapshot")?);
    let t = CancellationToken::new();
    h.refresh(&t)?;
    assert_eq!(h.cards()[0].info.ready, 1);
    h.organize(WorkspaceAction::ClearPreviews(w.key()), &t)?;
    assert_eq!(h.cards()[0].info.ready, 0);
    assert_eq!(fs::read(photo)?, original);
    assert_eq!(fs::read(local)?, bytes);
    let (_, prep) = open(&mut s, OpenRequest::Resume(w))?;
    assert_eq!(prepare(prep)?.reused, 0);
    Ok(())
}
