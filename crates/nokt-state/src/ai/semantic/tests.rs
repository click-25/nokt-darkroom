use std::time::{Duration, Instant};

use nokt_types::{MaskKind, PhotoEntry};

use super::*;
use crate::ai::tests::{TestResult, insert_ready_source, pump_until};

fn queue_fake_request() -> Result<(AppState, Arc<SelectionToken>), Box<dyn std::error::Error>> {
    let mut app = AppState::default();
    let a = PhotoEntry::from_path("selection-a.png".into()).ok_or("a")?;
    let b = PhotoEntry::from_path("selection-b.png".into()).ok_or("b")?;
    let photo_id = a.id;
    app.load_scanned_entries(vec![a, b], 0)?;
    insert_ready_source(&mut app, photo_id)?;
    let token = Arc::new(SelectionToken::default());
    app.ai.semantic.active = Some(Request {
        id: 42,
        photo_id,
        workspace: app.ai.workspace_generation,
        source: app.ai.source_revision(photo_id),
        edit: app.ai.edit_revision(photo_id),
        target: SemanticTarget::Sky,
        token: Arc::clone(&token),
    });
    Ok((app, token))
}

fn finish(app: &AppState, id: u64) -> TestResult {
    let mask = SemanticMask::new(2, 2, vec![255, 240, 0, 127]).ok_or("mask")?;
    app.ai.ctx.sink.push(InternalEvent::SemanticFinished {
        task_id: id,
        result: Ok(mask),
    });
    Ok(())
}

#[test]
fn result_installs_exactly_once_and_is_undoable() -> TestResult {
    let (mut app, _) = queue_fake_request()?;
    assert!(!app.can_select_semantic());
    finish(&app, 41)?;
    assert!(app.poll_ai_events().is_empty());
    assert!(app.semantic_selection_busy());
    finish(&app, 42)?;
    finish(&app, 42)?;
    assert!(matches!(
        app.poll_ai_events().as_slice(),
        [AiUiEvent::SemanticSelectionFinished { applied: true }]
    ));
    assert!(app.can_select_semantic());
    let layer = app.active_mask().ok_or("layer")?;
    assert_eq!(layer.kind, MaskKind::Semantic);
    assert_eq!(layer.name, "天空");
    assert_eq!(
        layer.semantic.as_ref().ok_or("matte")?.alpha(),
        &[255, 240, 0, 127]
    );
    assert!(app.show_mask_overlay());
    assert!(app.undo().ok_or("undo")?.masks.is_empty());
    assert_eq!(app.redo().ok_or("redo")?.masks.len(), 1);
    Ok(())
}

#[test]
fn stale_results_cannot_land_after_switch_edit_redecode_or_cancel() -> TestResult {
    for case in 0..5 {
        let (mut app, token) = queue_fake_request()?;
        finish(&app, 42)?;
        match case {
            0 => {
                app.select_index(1)?;
                app.select_index(0)?;
            }
            1 => app.set_exposure_live(0.25),
            2 => app.ai_handle_source_ready(app.active_entry().ok_or("photo")?.id),
            3 => app.cancel_semantic_selection(),
            _ => app.shutdown_ai(),
        }
        assert!(token.is_cancelled());
        assert!(app.poll_ai_events().is_empty());
        assert!(app.live_params().masks.is_empty());
        assert!(!app.semantic_selection_busy());
    }
    Ok(())
}

#[test]
fn failures_are_actionable_and_missing_source_never_runs_inference() -> TestResult {
    let (mut app, _) = queue_fake_request()?;
    app.ai.ctx.sink.push(InternalEvent::SemanticFinished {
        task_id: 42,
        result: Err(SelectionError::MissingModel("skyseg.onnx")),
    });
    assert!(matches!(
        app.poll_ai_events().as_slice(),
        [AiUiEvent::SemanticSelectionFinished { applied: false }]
    ));
    assert!(
        app.semantic_selection_error()
            .ok_or("message")?
            .contains("skyseg.onnx")
    );
    app.set_locale(UiLocale::En);
    assert!(
        app.semantic_selection_error()
            .ok_or("message")?
            .contains("NOKT_SEMANTIC_MODEL_DIR")
    );
    app.linear_ready_ids.clear();
    assert!(matches!(
        app.select_semantic(SemanticTarget::Sky),
        Err(AiActionError::SourceNotReady)
    ));
    assert!(app.ai.semantic.worker.is_none());
    assert!(app.live_params().masks.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires installed U²-Netp + SkySeg and NOKT_TEST_SEGMENTATION_PHOTO"]
fn real_models_select_subject_background_and_sky() -> TestResult {
    let photo = std::env::var("NOKT_TEST_SEGMENTATION_PHOTO")?;
    let mut app = AppState::default();
    let entry = PhotoEntry::from_path(photo.into()).ok_or("photo")?;
    app.load_scanned_entries(vec![entry], 0)?;
    let start = Instant::now();
    while !app.can_select_semantic() {
        let events = app.poll_decode_events();
        if start.elapsed() > Duration::from_secs(30) {
            return Err(format!("Decode timeout: {events:?}").into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    app.select_semantic(SemanticTarget::Sky)?;
    app.cancel_semantic_selection();
    for target in [
        SemanticTarget::Subject,
        SemanticTarget::Background,
        SemanticTarget::Sky,
    ] {
        let start = Instant::now();
        app.select_semantic(target)?;
        let events = pump_until(
            &mut app,
            |s| !s.semantic_selection_busy(),
            Duration::from_secs(60),
        )?;
        if let Some(error) = app.semantic_selection_error() {
            return Err(format!("{target:?}: {error}").into());
        }
        assert!(matches!(
            events.as_slice(),
            [AiUiEvent::SemanticSelectionFinished { applied: true }]
        ));
        let matte = app
            .active_mask()
            .and_then(|m| m.semantic.as_ref())
            .ok_or("active matte")?;
        assert_eq!(matte.size(), [320, 320]);
        let count = matte.alpha().iter().filter(|&&v| v >= 128).count();
        assert!(count > 0 && count < matte.alpha().len());
        println!(
            "{target:?} {count}/{} in {:?}",
            matte.alpha().len(),
            start.elapsed()
        );
    }
    let masks = &app.live_params().masks;
    assert_eq!(masks.len(), 3);
    let foreground = masks[0].semantic.as_ref().ok_or("subject")?;
    let background = masks[1].semantic.as_ref().ok_or("background")?;
    assert!(
        foreground
            .alpha()
            .iter()
            .zip(background.alpha())
            .all(|(a, b)| a.abs_diff(255 - b) <= 1)
    );
    assert_eq!(app.undo().ok_or("undo")?.masks.len(), 2);
    assert_eq!(app.redo().ok_or("redo")?.masks.len(), 3);
    Ok(())
}
