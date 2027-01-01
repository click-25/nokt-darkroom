use super::*;

fn detect(root: &Path) -> Result<ConnectedCard> {
    let media = nokt_raw::media::identify(root).ok_or("missing device")?;
    Ok(ConnectedCard::discover(media, &CancellationToken::new()).ok_or("empty card")?)
}

#[test]
fn one_entry_per_card_preserves_the_last_scope_and_pending_new_photos() -> Result {
    let temp = tempfile::tempdir()?;
    let dcim = temp.path().join("DCIM");
    let folder = dcim.join("100ABC");
    let photo = add(&folder, 1)?;
    add(&folder, 2)?;
    let mut state = AppState::default();
    let mut history = WorkspaceHistory::load(&temp.path().join("history.json"))?;
    let mut home = Launcher::default();
    home.connected.push(detect(&dcim)?);
    let first = home.cards().next().ok_or("no card")?;
    assert!(!first.resume_first() && first.last.is_none());
    let device = first.card.id().to_string();
    let request = home.open_card(&device).ok_or("first visit")?;
    let (whole, _) = open(&mut state, request)?;
    history.remember(state.workspace_snapshot(whole.view).ok_or("whole")?);
    let (single, _) = open(&mut state, OpenRequest::Path(photo.clone()))?;
    history.remember(state.workspace_snapshot(single.view).ok_or("photo")?);
    home.history = history.cards();
    assert_eq!(home.history.len(), 2);
    assert_eq!(home.recent().count(), 0);
    let same = home.cards().next().ok_or("known device")?;
    assert!(same.resume_first());
    assert_eq!(same.last.ok_or("last")?.workspace, single);
    home.connected.clear();
    assert!(home.open_card(&device).is_none());
    assert_eq!(home.recent().count(), 1);
    assert_eq!(home.recent().next().ok_or("recent")?.workspace, single);

    let incoming = add(&dcim.join("101ABC"), 3)?;
    home.connected.push(detect(&dcim)?);
    let choice = home.cards().next().ok_or("new photos")?;
    assert!(!choice.resume_first());
    assert_eq!(choice.card.added, 1);
    let resume = choice.last.ok_or("continue")?.workspace.clone();
    let (continued, _) = open(&mut state, OpenRequest::Resume(resume))?;
    assert_eq!(continued.last_photo(), photo);
    assert_eq!(continued.photo_count(), 2);
    assert_eq!(detect(&dcim)?.added, 1);
    let (new, _) = open(&mut state, home.open_card(&device).ok_or("open new")?)?;
    assert_eq!(new.last_photo(), incoming);
    assert_eq!(new.photo_count(), 3);
    assert_eq!(detect(&dcim)?.added, 0);
    history.forget(&single);
    home.connected.clear();
    home.history = history.cards();
    assert_eq!(home.recent().count(), 0);
    assert_eq!(home.history.len(), 2);
    Ok(())
}

#[test]
fn multiple_cards_prefer_incoming_photos_then_the_last_visit() -> Result {
    let temp = tempfile::tempdir()?;
    let a = temp.path().join("A").join("DCIM");
    let b = temp.path().join("B").join("DCIM");
    add(&a, 1)?;
    add(&b, 2)?;
    let mut state = AppState::default();
    let (first, _) = open(&mut state, OpenRequest::Path(a.clone()))?;
    let one = state.workspace_snapshot(first.view).ok_or("first")?;
    let (second, _) = open(&mut state, OpenRequest::Path(b.clone()))?;
    let two = state.workspace_snapshot(second.view).ok_or("second")?;
    let mut home = Launcher {
        history: vec![two, one],
        connected: vec![detect(&a)?, detect(&b)?],
    };
    let preferred = home.cards().next().ok_or("preferred")?;
    assert_eq!(preferred.card.root(), b);
    assert!(preferred.resume_first());
    let device = preferred.card.id().to_string();
    add(&a, 3)?;
    home.connected[0] = detect(&a)?;
    let incoming = home.cards().next().ok_or("incoming")?;
    assert_eq!(incoming.card.root(), a);
    assert!(!incoming.resume_first());
    assert_eq!(home.open_card(&device).ok_or("second card")?.path(), b);
    assert_eq!(home.recent().count(), 0);
    home.connected.pop();
    assert_eq!(home.recent().next().ok_or("recent")?.workspace, second);
    Ok(())
}

#[test]
fn latest_batch_ready_before_old_favorites_even_when_preparation_is_interrupted() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    add(&root, 1)?;
    let mut state = AppState::default();
    let (_, first) = open(&mut state, OpenRequest::Path(root.clone()))?;
    assert_eq!(first.ok_or("baseline")?.initial_progress().new_total, 0);
    state.mark(6);
    state.save_active_sidecar()?;
    let new = add(&root, 2)?;
    let (saved, task) = open(&mut state, OpenRequest::Path(root.clone()))?;
    let token = CancellationToken::new();
    let mut latest = OfflineProgress::default();
    task.ok_or("preparation")?.run(&token, |p| {
        latest = p;
        if p.new_ready == 1 {
            token.cancel();
        }
    })?;
    assert_eq!(
        (latest.new_ready, latest.new_total, latest.new_failed),
        (1, 1, 0)
    );
    assert_eq!((latest.ready, latest.checked, latest.total), (1, 1, 2));
    assert!(!latest.finished);
    let out = temp.path().join("unmounted");
    fs::rename(&root, &out)?;
    let mut off = AppState::default();
    open(&mut off, OpenRequest::Resume(saved.clone()))?;
    assert_eq!(off.entries().len(), 1);
    assert_eq!(off.active_entry().ok_or("active")?.path, new);
    let probe = off.card_probe().ok_or("probe")?;
    assert!(!off.reconnected_to(&probe));
    fs::rename(out, &root)?;
    let (_, task) = open(&mut off, OpenRequest::Resume(saved))?;
    assert!(off.reconnected_to(&probe));
    let status = prepare(task)?;
    assert_eq!(
        (
            status.new_ready,
            status.new_total,
            status.reused,
            status.ready
        ),
        (1, 1, 1, 2)
    );
    Ok(())
}

#[test]
fn failed_new_preview_cannot_be_counted_as_ready_by_an_older_success() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("DCIM");
    add(&root, 1)?;
    let mut state = AppState::default();
    open(&mut state, OpenRequest::Path(root.clone()))?;
    add(&root, 2)?;
    fs::write(root.join("corrupt.png"), b"not an image")?;
    let (_, task) = open(&mut state, OpenRequest::Path(root))?;
    let status = prepare(task)?;
    assert_eq!(
        (status.new_ready, status.new_total, status.new_failed),
        (1, 2, 1)
    );
    assert_eq!((status.ready, status.total, status.failed), (2, 3, 1));
    Ok(())
}
