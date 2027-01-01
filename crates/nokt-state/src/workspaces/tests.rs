use super::*;
use crate::{LibraryFlag, LibrarySort};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn open(
    state: &mut AppState,
    request: OpenRequest,
) -> Result<WorkspaceView, Box<dyn std::error::Error>> {
    let scan = request
        .scan(&CancellationToken::new())
        .ok_or("cancelled")??;
    Ok(state.open_workspace(scan)?)
}

#[test]
fn direct_open_rejects_non_photos_even_with_supported_siblings() -> TestResult {
    let root = tempfile::tempdir()?;
    let note = root.path().join("note.txt");
    std::fs::write(&note, b"text")?;
    for name in ["a.jpg", "照片 2.jpg"] {
        image::RgbImage::new(4, 4).save(root.path().join(name))?;
    }
    let mut state = AppState::default();
    let photo = root.path().join("照片 2.jpg");
    open(&mut state, OpenRequest::Path(photo.clone()))?;
    assert_eq!(state.active_entry().map(|e| &e.path), Some(&photo));
    let request = OpenRequest::Path(note);
    assert!(matches!(
        request.scan(&CancellationToken::new()),
        Some(Err(StateError::UnsupportedPhoto(_)))
    ));
    assert_eq!(state.active_entry().map(|e| &e.path), Some(&photo));
    Ok(())
}

#[test]
fn restores_recursive_root_active_photo_filters_order_and_view() -> TestResult {
    let dir = tempfile::tempdir()?;
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested)?;
    for path in [dir.path().join("a.jpg"), nested.join("b.jpg")] {
        image::RgbImage::new(4, 4).save(path)?;
    }
    let mut state = AppState::default();
    let mut view = open(&mut state, OpenRequest::Path(dir.path().into()))?;
    assert!(view.library);
    state.select_index(1)?;
    state.mark(4);
    state.save_active_sidecar()?;
    state.filter_rating(3);
    state.filter_flag(LibraryFlag::HideRejected);
    state.sort_library(LibrarySort::Rating, true);
    state.collapse_pairs(true);
    view.single = true;
    view.scroll = -153.0;
    view.density = 2;
    let saved = state.workspace_snapshot(view).ok_or("workspace")?.workspace;
    assert_eq!(saved.root(), dir.path());
    let mut next = AppState::default();
    let restored = open(&mut next, OpenRequest::Resume(saved))?;
    assert_eq!(restored, view);
    assert_eq!(
        next.active_entry().ok_or("photo")?.path,
        nested.join("b.jpg")
    );
    assert_eq!(next.grid(), &[1]);
    assert_eq!(next.flag_filter(), LibraryFlag::HideRejected);
    assert_eq!(next.minimum_rating(), 3);
    assert!(next.pairs_collapsed());
    assert_eq!(next.library_order(), (LibrarySort::Rating, true));
    Ok(())
}

#[test]
fn single_file_reopen_never_widens_scope_or_depends_on_a_missing_photo() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("a.png");
    std::fs::create_dir(dir.path().join("other"))?;
    image::RgbImage::new(3, 3).save(&photo)?;
    image::RgbImage::new(3, 3).save(dir.path().join("other/nested.png"))?;
    let mut state = AppState::default();
    let view = open(&mut state, OpenRequest::Path(photo.clone()))?;
    assert!(!view.library);
    let workspace = state.workspace_snapshot(view).ok_or("missing")?.workspace;
    std::fs::remove_file(photo)?;
    image::RgbImage::new(3, 3).save(dir.path().join("b.png"))?;
    assert_eq!(
        open(&mut state, OpenRequest::Resume(workspace.clone()))?,
        view
    );
    assert_eq!(state.entries().len(), 1);
    assert_eq!(
        state.active_entry().ok_or("missing photo")?.file_name,
        "b.png"
    );
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(OpenRequest::Resume(workspace).scan(&cancel).is_none());
    Ok(())
}

#[test]
fn history_retains_older_workspaces_and_hides_offline_rows_without_touching_edits() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app/workspaces.json");
    let root = dir.path().join("卡");
    std::fs::create_dir(&root)?;
    let photo = root.join("photo.png");
    image::RgbImage::new(12, 12).save(&photo)?;
    let mut state = AppState::default();
    let view = open(&mut state, OpenRequest::Path(root.clone()))?;
    state.mark(3);
    let edits = state.save_active_sidecar()?.ok_or("edits")?;
    let mut card = state.workspace_snapshot(view).ok_or("missing workspace")?;
    card.cover = Some(Arc::new(ThumbnailRgba8::from_dynamic(
        image::open(&photo)?,
        64,
        1,
    )));
    let mut history = WorkspaceHistory::load(&path)?;
    for i in 0..14 {
        let mut other = card.clone();
        other.workspace.origin.root = dir.path().join(i.to_string());
        history.remember(other);
    }
    assert!(history.remember(card.clone()));
    assert!(!history.remember(card.clone()));
    history.save(&path)?;
    let offline = dir.path().join("detached");
    std::fs::rename(&root, &offline)?;
    let mut recent = WorkspaceHistory::load(&path)?;
    let cards = recent.cards();
    assert_eq!(cards.len(), 15);
    assert_eq!(cards[0].workspace, card.workspace);
    assert_eq!(
        cards[0].cover.as_ref().ok_or("no cover")?.dimensions.width,
        12
    );
    let request = OpenRequest::Resume(cards[0].workspace.clone());
    assert!(matches!(
        request.scan(&CancellationToken::new()),
        Some(Err(StateError::InvalidDirectory(_)))
    ));
    recent.forget(&card.workspace);
    recent.save(&path)?;
    let archive = WorkspaceHistory::load(&path)?.cards();
    assert_eq!(archive.len(), 15);
    assert!(archive[0].info.hidden);
    assert_eq!(archive.iter().filter(|c| !c.info.hidden).count(), 14);
    assert!(edits.exists() && offline.join("photo.png").exists());
    std::fs::write(&path, br#"{"schema_version":2,"recent":[]}"#)?;
    assert!(WorkspaceHistory::load(&path).is_err());
    Ok(())
}
