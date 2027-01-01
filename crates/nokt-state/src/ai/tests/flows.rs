use super::*;
use crate::CancellationToken;
use nokt_types::OutputDepth;

fn exposure_contract(delta: f64, explanation: &str) -> serde_json::Value {
    contract(
        Some(serde_json::json!({"exposure": {"add": delta}})),
        explanation,
    )
}

#[test]
fn multi_turn_follow_up_blends_strength_and_restores_previous_proposal() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "raise one stop"), 0, false));
    h.state
        .send_ai_prompt(telemetry_request("raise one stop"))?;
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal missing")?;
    assert!((proposal.strength - 1.0).abs() < 1e-4);
    assert!(proposal.preview_enabled && proposal.can_apply);
    assert_eq!(view.phase, AiRequestPhase::Idle);
    let snapshot = h.state.render_snapshot();
    assert!(snapshot.ai_preview_active);
    assert!((snapshot.effective_params.exposure - 1.0).abs() < 1e-4);
    assert!(
        snapshot
            .ai_base_params
            .is_some_and(|p| p.exposure.abs() < 1e-4)
    );

    assert!(h.state.set_ai_proposal_strength(0.6));
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.6).abs() < 1e-4);
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal missing")?;
    let exposure_diff = proposal
        .all_diffs
        .iter()
        .find(|diff| diff.key == "exposure")
        .ok_or("exposure diff missing")?;
    assert_eq!(exposure_diff.base_text, "0.00 EV");
    assert_eq!(exposure_diff.effective_text, "+0.60 EV");

    // Follow-up: +0.6 EV effective was visual input, user wants 0.3 EV lower than that.
    h.transport
        .push(chat_ok(&exposure_contract(-0.3, "reduce by 0.3"), 0, false));
    h.state
        .send_ai_prompt(telemetry_request("lower by 0.3 stops"))?;
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("follow-up proposal missing")?;
    assert!(
        (proposal.strength - 1.0).abs() < 1e-4,
        "strength resets to 100%"
    );
    assert!(view.can_restore_previous);
    let snapshot = h.state.render_snapshot();
    assert!(
        (snapshot.effective_params.exposure - 0.3).abs() < 1e-4,
        "new target = blended turn input (+0.6) - 0.3 = +0.3, got {}",
        snapshot.effective_params.exposure
    );
    assert!(
        snapshot
            .ai_base_params
            .is_some_and(|p| p.exposure.abs() < 1e-4)
    );
    let bodies = h.transport.request_bodies();
    let last_body = bodies.last().ok_or("missing request body")?;
    assert!(
        last_body.contains("exposure\\\":0.6"),
        "follow-up prompt must use blended parameters: {last_body}"
    );

    assert!(h.state.restore_previous_ai_proposal());
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.6).abs() < 1e-4);
    Ok(())
}

#[test]
fn manual_edit_marks_proposal_stale_and_blocks_apply_snapshot_and_adjust() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "raise"), 0, false));
    h.state.send_ai_prompt(telemetry_request("raise"))?;
    wait_idle(&mut h.state)?;
    assert!(h.state.ai_session_view().proposal.is_some());

    h.state.set_exposure_live(0.25);
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal missing")?;
    assert!(proposal.is_stale);
    assert!(!proposal.preview_enabled);
    assert!(!proposal.can_apply);
    assert!(!proposal.has_effective_diff);
    let snapshot = h.state.render_snapshot();
    assert!(!snapshot.ai_preview_active);
    assert!((snapshot.effective_params.exposure - 0.25).abs() < 1e-4);
    assert!(snapshot.ai_base_params.is_none());
    assert!(snapshot.has_active_ai_proposal);
    assert!((h.state.live_params().exposure - 0.25).abs() < 1e-4);

    assert!(matches!(
        h.state.apply_active_ai_proposal(),
        Err(AiActionError::ProposalStale)
    ));
    assert!(matches!(
        h.state.save_active_ai_proposal_snapshot(),
        Err(AiActionError::ProposalStale)
    ));
    assert!(!h.state.set_ai_proposal_strength(0.5));
    assert!(!h.state.set_ai_proposal_preview(true));
    assert!(!h.state.set_ai_proposal_preview(false));
    assert!(!h.state.restore_previous_ai_proposal());
    // The stale proposal can still be discarded.
    assert!(h.state.discard_active_ai_proposal());
    assert!(h.state.ai_session_view().proposal.is_none());
    Ok(())
}

#[test]
fn superseded_request_late_result_is_ignored() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "first slow"), 140, true));
    h.state.send_ai_prompt(telemetry_request("first"))?;
    pump_until(
        &mut h.state,
        |_state| h.transport.request_count() >= 1,
        Duration::from_secs(2),
    )?;
    h.transport
        .push(chat_ok(&exposure_contract(0.5, "second fast"), 0, false));
    h.state.send_ai_prompt(telemetry_request("second"))?;
    pump_until(
        &mut h.state,
        |state| {
            let view = state.ai_session_view();
            !view.is_busy
                && view.messages.last().is_some_and(|m| {
                    m.role == AiMessageRole::Assistant && m.text.contains("second")
                })
        },
        Duration::from_secs(5),
    )?;
    // Wait for the superseded slow worker to finish and be drained.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(260) {
        let _ = h.state.poll_ai_events();
        thread::sleep(Duration::from_millis(10));
    }
    let view = h.state.ai_session_view();
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.5).abs() < 1e-4);
    let assistants: Vec<_> = view
        .messages
        .iter()
        .filter(|m| m.role == AiMessageRole::Assistant)
        .collect();
    assert_eq!(assistants.len(), 1);
    assert!(assistants[0].text.contains("second"));
    assert_eq!(
        view.messages
            .iter()
            .filter(|m| m.role == AiMessageRole::User)
            .count(),
        2
    );
    assert_eq!(view.phase, AiRequestPhase::Idle);
    Ok(())
}

#[test]
fn raw_embedded_preview_waits_for_linear_source_and_never_substitutes_jpeg() -> TestResult {
    let mut h = setup_with_name("capture.nef", true)?;
    assert!(h.state.uses_embedded_preview());
    h.transport
        .push(chat_ok(&exposure_contract(0.4, "linear ok"), 0, false));
    let request_id = h.state.send_ai_prompt(telemetry_request("fix raw"))?;
    assert!(request_id > 0);
    let view = h.state.ai_session_view();
    assert_eq!(view.phase, AiRequestPhase::WaitingForLinearRaw);
    assert!(view.is_busy);
    assert_eq!(
        h.transport.request_count(),
        0,
        "must not upload embedded preview"
    );
    assert_eq!(view.messages.len(), 1);

    insert_ready_source(&mut h.state, h.photo_id)?;
    h.state.ai_handle_source_ready(h.photo_id);
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    assert_eq!(view.phase, AiRequestPhase::Idle);
    assert!(view.proposal.is_some());
    assert_eq!(h.transport.request_count(), 1);
    let snapshot = h.state.render_snapshot();
    assert!(!snapshot.embedded_preview);
    assert!((snapshot.effective_params.exposure - 0.4).abs() < 1e-4);

    // Decode failure path: request is cancelled with a clear error and no network call.
    let mut h2 = setup_with_name("capture2.nef", true)?;
    h2.transport
        .push(chat_ok(&exposure_contract(0.4, "never"), 0, false));
    h2.state
        .send_ai_prompt(telemetry_request("wait then fail"))?;
    h2.state
        .ai_handle_source_failed(h2.photo_id, "decode exploded");
    let events = pump_until(
        &mut h2.state,
        |state| matches!(state.ai_session_view().phase, AiRequestPhase::Failed { .. }),
        Duration::from_secs(2),
    )?;
    let view = h2.state.ai_session_view();
    match &view.phase {
        AiRequestPhase::Failed { message } => {
            assert!(message.contains("decode exploded"), "{message}");
        }
        other => return Err(format!("unexpected phase {other:?}").into()),
    }
    assert!(view.proposal.is_none());
    assert!(!view.is_busy);
    assert_eq!(h2.transport.request_count(), 0);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AiUiEvent::Notice { is_error: true, .. }))
    );
    Ok(())
}

#[test]
fn stop_keeps_proposal_and_immediate_resend_ignores_old_events() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(0.8, "initial"), 0, false));
    h.state.send_ai_prompt(telemetry_request("initial"))?;
    wait_idle(&mut h.state)?;
    assert!(h.state.ai_session_view().proposal.is_some());

    h.transport.push(chat_ok(
        &exposure_contract(-0.5, "stopped followup"),
        150,
        true,
    ));
    h.state
        .send_ai_prompt(telemetry_request("will be stopped"))?;
    pump_until(
        &mut h.state,
        |_state| h.transport.request_count() >= 2,
        Duration::from_secs(2),
    )?;
    h.state.stop_ai_request();
    let view = h.state.ai_session_view();
    assert_eq!(view.phase, AiRequestPhase::Stopped);
    assert!(!view.is_busy);
    assert!(view.streaming_text.is_empty());
    let proposal = view.proposal.ok_or("proposal must be kept")?;
    assert!((proposal.strength - 1.0).abs() < 1e-4);
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.8).abs() < 1e-4);

    h.transport
        .push(chat_ok(&exposure_contract(-0.2, "after stop"), 0, false));
    h.state.send_ai_prompt(telemetry_request("after stop"))?;
    pump_until(
        &mut h.state,
        |state| {
            let view = state.ai_session_view();
            !view.is_busy
                && view
                    .messages
                    .iter()
                    .filter(|m| m.role == AiMessageRole::Assistant)
                    .count()
                    == 2
        },
        Duration::from_secs(5),
    )?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(220) {
        let _ = h.state.poll_ai_events();
        thread::sleep(Duration::from_millis(10));
    }
    let view = h.state.ai_session_view();
    assert_eq!(view.phase, AiRequestPhase::Idle);
    let snapshot = h.state.render_snapshot();
    assert!(
        (snapshot.effective_params.exposure - 0.6).abs() < 1e-4,
        "expected +0.8 - 0.2 = +0.6, got {}",
        snapshot.effective_params.exposure
    );
    let assistants: Vec<_> = view
        .messages
        .iter()
        .filter(|m| m.role == AiMessageRole::Assistant)
        .collect();
    assert_eq!(assistants.len(), 2);
    assert!(assistants[1].text.contains("after stop"));

    // Clear removes messages/proposals for the photo and cancels in-flight work.
    h.state.clear_ai_session();
    let view = h.state.ai_session_view();
    assert!(!view.has_session);
    assert!(view.messages.is_empty());
    assert!(view.proposal.is_none());
    assert_eq!(h.state.render_snapshot().effective_params.exposure, 0.0);
    Ok(())
}

#[test]
fn refine_success_provides_two_variants_and_failure_keeps_initial() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "initial pass"), 0, false));
    h.transport
        .push(chat_ok(&exposure_contract(-0.2, "refined pass"), 0, false));
    let mut request = telemetry_request("grade then review");
    request.enable_refine_review = true;
    h.state.send_ai_prompt(request)?;
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal missing")?;
    assert_eq!(view.messages.len(), 2);
    let bodies = h.transport.request_bodies();
    assert!(bodies[1].contains("grade then review"));
    assert!(bodies[1].contains("Local quality warnings"));
    assert!(proposal.has_refined_variant);
    assert_eq!(proposal.active_variant, AiProposalVariant::Refined);
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.8).abs() < 1e-4);
    assert_eq!(h.transport.request_count(), 2);

    assert!(
        h.state
            .select_ai_proposal_variant(AiProposalVariant::Initial)
    );
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 1.0).abs() < 1e-4);
    assert!(
        h.state
            .select_ai_proposal_variant(AiProposalVariant::Refined)
    );
    let snapshot = h.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.8).abs() < 1e-4);

    let mut h2 = setup()?;
    h2.transport
        .push(chat_ok(&exposure_contract(0.5, "initial only"), 0, false));
    h2.transport.push(StubReply::Error(AiError::Timeout));
    let mut request = telemetry_request("grade with failing review");
    request.enable_refine_review = true;
    h2.state.send_ai_prompt(request)?;
    wait_idle(&mut h2.state)?;
    let view = h2.state.ai_session_view();
    let proposal = view.proposal.ok_or("initial proposal must survive")?;
    assert_eq!(proposal.active_variant, AiProposalVariant::Initial);
    assert!(!proposal.has_refined_variant);
    assert!(proposal.can_apply);
    assert!(
        proposal
            .refine_status_note
            .as_deref()
            .is_some_and(|note| note.contains("超时") || note.contains("timed out")),
        "note={:?}",
        proposal.refine_status_note
    );
    assert!(
        !h2.state
            .select_ai_proposal_variant(AiProposalVariant::Refined)
    );
    let snapshot = h2.state.render_snapshot();
    assert!((snapshot.effective_params.exposure - 0.5).abs() < 1e-4);
    Ok(())
}

#[test]
fn apply_is_single_ai_grade_step_zero_percent_noop_and_undo_redo_seek_work() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "raise"), 0, false));
    h.state.send_ai_prompt(telemetry_request("raise"))?;
    wait_idle(&mut h.state)?;
    let sidecar_path = nokt_raw::sidecar_path_for(&h.photo)?;
    assert!(!sidecar_path.exists());

    assert!(h.state.set_ai_proposal_strength(0.0));
    assert!(!h.state.apply_active_ai_proposal()?);
    assert!(!h.state.can_undo());
    assert!(
        !sidecar_path.exists(),
        "0% apply must not write history or disk"
    );
    assert!(h.state.ai_session_view().proposal.is_some());

    assert!(h.state.set_ai_proposal_strength(0.6));
    assert!(!h.state.is_graded(h.photo_id));
    assert!(h.state.apply_active_ai_proposal()?);
    assert!(h.state.is_graded(h.photo_id));
    assert!((h.state.live_params().exposure - 0.6).abs() < 1e-4);
    assert!(h.state.can_undo());
    let descriptions = h.state.active_history().descriptions(true);
    assert_eq!(descriptions.len(), 2);
    assert!(descriptions[1].contains("AI 调色"), "{descriptions:?}");
    assert!(h.state.active_history().current_origin() == crate::history::EditOrigin::AiGrade);
    assert!(h.state.ai_session_view().proposal.is_none());
    let snapshot = h.state.render_snapshot();
    assert!(!snapshot.ai_preview_active);
    assert!((snapshot.effective_params.exposure - 0.6).abs() < 1e-4);
    assert!(!snapshot.has_active_ai_proposal);

    h.flush_writer()?;
    let saved = nokt_raw::read_sidecar(&h.photo)?.ok_or("sidecar missing")?;
    assert_eq!(saved.schema_version, nokt_types::SIDECAR_SCHEMA_VERSION);
    assert!((saved.params.exposure - 0.6).abs() < 1e-4);

    assert!(h.state.undo().is_some());
    assert!(h.state.live_params().exposure.abs() < 1e-4);
    assert!(h.state.active_history().descriptions(true)[1].contains("AI 调色"));
    assert!(h.state.redo().is_some());
    assert!((h.state.live_params().exposure - 0.6).abs() < 1e-4);
    h.state.seek(0);
    assert!(h.state.live_params().exposure.abs() < 1e-4);
    h.state.seek(1);
    assert!((h.state.live_params().exposure - 0.6).abs() < 1e-4);

    // Branch truncation: committing a manual edit from the previous step drops AI future entry.
    assert!(h.state.undo().is_some());
    h.state.apply_committed(|p| p.contrast = 20.0);
    let descriptions = h.state.active_history().descriptions(true);
    assert_eq!(descriptions.len(), 2);
    assert!(!descriptions.iter().any(|d| d.contains("AI 调色")));
    assert_eq!(h.original, std::fs::read(&h.photo)?);
    Ok(())
}

#[test]
fn save_snapshot_then_discard_persists_effective_without_changing_history_or_reopen() -> TestResult
{
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(1.0, "raise"), 0, false));
    h.state.send_ai_prompt(telemetry_request("raise"))?;
    wait_idle(&mut h.state)?;
    assert!(h.state.set_ai_proposal_strength(0.5));
    let history_position = h.state.active_history().position();
    assert_eq!(h.state.save_active_ai_proposal_snapshot()?, 1);
    assert!(!h.state.is_graded(h.photo_id));
    assert_eq!(h.state.active_history().position(), history_position);
    assert!(!h.state.can_undo());
    assert!(h.state.live_params().exposure.abs() < 1e-4);
    let snapshots = h.state.snapshots();
    assert_eq!(snapshots.len(), 1);
    assert!((snapshots[0].params.exposure - 0.5).abs() < 1e-4);
    assert!(h.state.ai_session_view().proposal.is_some());

    assert!(h.state.discard_active_ai_proposal());
    assert!(h.state.ai_session_view().proposal.is_none());
    assert_eq!(h.state.snapshots().len(), 1);
    assert_eq!(h.state.active_history().position(), history_position);

    h.flush_writer()?;
    let sidecar = nokt_raw::read_sidecar(&h.photo)?.ok_or("sidecar missing")?;
    assert_eq!(sidecar.schema_version, nokt_types::SIDECAR_SCHEMA_VERSION);
    assert!(
        sidecar.params.exposure.abs() < 1e-4,
        "committed params persisted"
    );
    assert_eq!(sidecar.library.snapshots.len(), 1);
    assert!((sidecar.library.snapshots[0].params.exposure - 0.5).abs() < 1e-4);

    // Reopen the same photo in a fresh state: committed stays live, snapshot restored.
    let mut reopened = AppState::default();
    reopened.open_path(&h.photo)?;
    assert!(reopened.live_params().exposure.abs() < 1e-4);
    assert_eq!(reopened.snapshots().len(), 1);
    assert!((reopened.snapshots()[0].params.exposure - 0.5).abs() < 1e-4);
    assert_eq!(h.original, std::fs::read(&h.photo)?);
    Ok(())
}

#[test]
fn committed_state_isolated_from_ai_preview_for_save_export_and_batch() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(0.4, "committed base"), 0, false));
    h.state.send_ai_prompt(telemetry_request("base"))?;
    wait_idle(&mut h.state)?;
    assert!(h.state.apply_active_ai_proposal()?);
    assert!((h.state.live_params().exposure - 0.4).abs() < 1e-4);

    // Start a second proposal preview that must not pollute save/export/batch.
    h.transport.push(chat_ok(
        &exposure_contract(1.0, "temporary preview"),
        0,
        false,
    ));
    h.state.send_ai_prompt(telemetry_request("preview only"))?;
    wait_idle(&mut h.state)?;
    let snapshot = h.state.render_snapshot();
    assert!(snapshot.ai_preview_active);
    assert!((snapshot.effective_params.exposure - 1.4).abs() < 1e-4);

    // Regular save writes committed (0.4), not preview (1.4).
    h.state.save_now();
    h.flush_writer()?;
    let sidecar = nokt_raw::read_sidecar(&h.photo)?.ok_or("sidecar missing")?;
    assert!((sidecar.params.exposure - 0.4).abs() < 1e-4);

    // Export job snapshot uses committed parameters.
    let mut exported_exposure = None;
    if let Some(job) = h.state.export_job() {
        let dest = h.dir.path().join("export.png");
        let _ = job.run(
            dest,
            &CancellationToken::new(),
            OutputDepth::Display8,
            |_image, params, _depth| {
                exported_exposure = Some(params.exposure);
                Err(crate::WorkflowError::Format)
            },
        );
    }
    assert_eq!(
        exported_exposure.map(|v| (v - 0.4).abs() < 1e-4),
        Some(true)
    );

    // Batch sync source uses committed parameters for the target photo.
    h.state.toggle_target(1);
    if h.state.target_count() == 1 {
        let batch = h.state.batch();
        let prepared = batch.prepare(&CancellationToken::new())?;
        assert_eq!(h.state.apply_batch(prepared), 1);
        let target_id = h.state.entries().get(1).ok_or("target entry")?.id;
        let target_exposure = h
            .state
            .histories
            .get(&target_id)
            .map(|hist| hist.current().exposure)
            .ok_or("target history")?;
        assert!((target_exposure - 0.4).abs() < 1e-4);
    }
    assert_eq!(h.original, std::fs::read(&h.photo)?);
    Ok(())
}

#[test]
fn mask_limit_and_alias_refinement_protect_existing_masks_and_update_counter() -> TestResult {
    let mut h = setup()?;
    // Commit 31 existing masks into the base edit.
    let mut base = nokt_types::EditParams::neutral();
    for id in 1..=31 {
        base.masks.push(nokt_types::MaskLayer::new_default(
            id,
            nokt_types::MaskKind::RadialGradient,
        ));
    }
    h.state.live_params = base;
    assert!(h.state.commit_live_edit());

    // First proposal adds a 32nd mask via alias.
    let add_mask = contract(
        Some(serde_json::json!({"masks": [{
            "alias": "sky",
            "kind": "linear_gradient",
            "start_y": {"set": 0.1},
            "end_y": {"set": 0.6},
            "adjustments": {"exposure": {"add": -0.5}}
        }]})),
        "darken sky",
    );
    h.transport.push(chat_ok(&add_mask, 0, false));
    h.state.send_ai_prompt(telemetry_request("darken sky"))?;
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal missing")?;
    assert!(
        proposal
            .all_diffs
            .iter()
            .any(|diff| diff.key == "masks.sky"),
        "missing mask diff: {:?}",
        proposal.all_diffs
    );
    let snapshot = h.state.render_snapshot();
    let masks = &snapshot.effective_params.masks;
    assert_eq!(masks.len(), 32);
    let new_mask = masks.last().ok_or("new mask missing")?;
    assert!((new_mask.adjustments.exposure + 0.5).abs() < 1e-4);
    let new_id = new_mask.id;
    assert!(
        new_id > 31,
        "temporary unique mask ID expected, got {new_id}"
    );

    // Follow-up refines the same alias instead of appending a duplicate.
    h.transport.push(chat_ok(
        &contract(
            Some(serde_json::json!({"masks": [{
                "alias": "sky",
                "kind": "linear_gradient",
                "adjustments": {"exposure": {"add": -0.2}}
            }]})),
            "refine sky",
        ),
        0,
        false,
    ));
    h.state
        .send_ai_prompt(telemetry_request("make sky darker"))?;
    wait_idle(&mut h.state)?;
    let snapshot = h.state.render_snapshot();
    let masks = &snapshot.effective_params.masks;
    assert_eq!(
        masks.len(),
        32,
        "alias refinement must not append duplicates"
    );
    let refined = masks.last().ok_or("refined mask missing")?;
    assert_eq!(refined.id, new_id);
    assert!((refined.adjustments.exposure + 0.7).abs() < 1e-4);

    // A patch that would exceed MAX_MASKS fails and keeps the previous valid proposal.
    let previous_proposal_id = h.state.ai_session_view().proposal.map(|p| p.id);
    h.transport.push(chat_ok(
        &contract(
            Some(serde_json::json!({"masks": [{
                "alias": "extra",
                "kind": "luminance_range",
                "luma_min": {"set": 80}
            }]})),
            "add extra",
        ),
        0,
        false,
    ));
    h.state
        .send_ai_prompt(telemetry_request("add another mask"))?;
    wait_idle(&mut h.state)?;
    let view = h.state.ai_session_view();
    assert!(matches!(view.phase, AiRequestPhase::Failed { .. }));
    assert_eq!(view.proposal.map(|p| p.id), previous_proposal_id);

    // Apply persists one AI step and advances the persistent mask ID counter.
    assert!(h.state.apply_active_ai_proposal()?);
    assert_eq!(h.state.live_params().masks.len(), 32);
    assert!(h.state.next_mask_id > new_id);
    Ok(())
}

#[test]
fn vision_turn_confirms_remote_once_and_telemetry_turn_omits_image_and_history() -> TestResult {
    let mut h = setup()?;
    let outbound = h
        .state
        .preview_ai_outbound(AiTurnMode::GradeWithVision, false, false);
    assert!(outbound.includes_image);
    assert!(outbound.image_dimensions.is_some());
    assert_eq!(outbound.snapshot_long_edge, 768);
    assert!(!outbound.includes_exif);
    assert!(outbound.needs_remote_vision_confirmation);

    let mut vision_request = telemetry_request("look at this");
    vision_request.mode = AiTurnMode::GradeWithVision;
    assert!(matches!(
        h.state.send_ai_prompt(vision_request.clone()),
        Err(AiActionError::RemoteVisionConfirmationRequired)
    ));
    assert_eq!(h.transport.request_count(), 0);
    assert!(h.state.ai_session_view().messages.is_empty());

    h.transport.push(chat_ok(
        &exposure_contract(0.2, "vision explanation"),
        0,
        false,
    ));
    vision_request.confirmation = h.state.ai_send_confirmation(true);
    let id = h.state.active_entry().ok_or("missing photo")?.id;
    h.state.ai.bump_source_revision(id);
    assert!(matches!(
        h.state.send_ai_prompt(vision_request.clone()),
        Err(AiActionError::InvalidArgument(_))
    ));
    assert_eq!(h.transport.request_count(), 0);
    vision_request.confirmation = h.state.ai_send_confirmation(true);
    h.state.send_ai_prompt(vision_request)?;
    wait_idle(&mut h.state)?;
    let bodies = h.transport.request_bodies();
    let vision_body = bodies.last().ok_or("body missing")?;
    assert!(vision_body.contains("data:image/jpeg;base64,"));
    assert!(!vision_body.contains("a.png"));
    assert!(!vision_body.contains("Exif"));
    assert!(
        !h.state
            .preview_ai_outbound(AiTurnMode::GradeWithVision, false, false)
            .needs_remote_vision_confirmation
    );
    assert_eq!(h.state.ai_session_view().phase, AiRequestPhase::Idle);

    // Telemetry-only follow-up must not attach an image or forward vision chat history.
    h.transport
        .push(chat_ok(&exposure_contract(0.1, "telemetry turn"), 0, false));
    h.state
        .send_ai_prompt(telemetry_request("adjust without image"))?;
    wait_idle(&mut h.state)?;
    let bodies = h.transport.request_bodies();
    let telemetry_body = bodies.last().ok_or("telemetry body missing")?;
    assert!(!telemetry_body.contains("data:image/jpeg"));
    assert!(!telemetry_body.contains("vision explanation"));
    assert!(!telemetry_body.contains("look at this"));
    Ok(())
}

#[test]
fn stopping_review_keeps_first_pass_applicable() -> TestResult {
    let mut h = setup()?;
    h.transport
        .push(chat_ok(&exposure_contract(0.6, "initial"), 0, false));
    h.transport
        .push(chat_ok(&exposure_contract(-0.2, "late"), 350, true));
    let mut req = telemetry_request("keep shadows");
    req.enable_refine_review = true;
    h.state.send_ai_prompt(req)?;
    pump_until(
        &mut h.state,
        |s| s.ai_session_view().phase == AiRequestPhase::Refining,
        Duration::from_secs(2),
    )?;
    assert!((h.state.render_snapshot().effective_params.exposure - 0.6).abs() < 1e-4);
    h.state.stop_ai_request();
    assert!(h.state.apply_active_ai_proposal()?);
    assert!((h.state.live_params().exposure - 0.6).abs() < 1e-4);
    Ok(())
}

#[test]
fn first_pass_and_review_share_one_format_retry() -> TestResult {
    let mut h = setup()?;
    let rejected = || {
        json_response(
            400,
            serde_json::json!({"error":{"message":"response_format json_schema is not supported"}}),
            0,
        )
    };
    h.transport.push(rejected());
    h.transport
        .push(chat_ok(&exposure_contract(0.4, "initial"), 0, false));
    h.transport.push(rejected());
    let mut req = telemetry_request("cinematic");
    req.enable_refine_review = true;
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    assert_eq!(h.transport.request_count(), 3);
    assert!((h.state.render_snapshot().effective_params.exposure - 0.4).abs() < 1e-4);
    Ok(())
}

#[test]
fn raw_wait_does_not_adopt_new_exif_consent() -> TestResult {
    let mut h = setup_with_name("wait.nef", true)?;
    h.state.send_ai_prompt(telemetry_request("wait for raw"))?;
    h.state
        .ai
        .settings_snapshot
        .as_mut()
        .ok_or("settings missing")?
        .global
        .exif_enabled = true;
    insert_ready_source(&mut h.state, h.photo_id)?;
    h.state.ai_handle_source_ready(h.photo_id);
    assert!(h.state.ai.pending_request.is_none());
    assert!(h.state.ai.active_request.is_none());
    assert_eq!(h.transport.request_count(), 0);
    Ok(())
}
