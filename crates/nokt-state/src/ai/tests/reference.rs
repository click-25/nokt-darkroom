use super::*;
use serde_json::json;

fn vision() -> AiSendRequest {
    AiSendRequest {
        mode: AiTurnMode::GradeWithVision,
        ..Default::default()
    }
}

#[test]
fn free_grade_and_pin_require_separate_consent_and_no_file_name() -> TestResult {
    let mut h = setup()?;
    let mut free = vision();
    free.confirmation = h.state.ai_send_confirmation(true);
    h.transport.push(chat_ok(&contract(None, "ok"), 0, false));
    h.state.send_ai_prompt(free)?;
    wait_idle(&mut h.state)?;
    let body = &h.transport.request_bodies()[0];
    assert!(!body.contains("SIDE-BY-SIDE"));
    assert!(body.contains("自由调色") || body.contains("Choose a photographic style"));
    h.state.pin_ai_reference()?;
    let preview = h
        .state
        .preview_ai_outbound(AiTurnMode::GradeWithVision, false, false);
    assert!(preview.needs_remote_vision_confirmation);
    assert_eq!(preview.reference_name.as_deref(), Some("a.png"));
    assert!(matches!(
        h.state.send_ai_prompt(vision()),
        Err(AiActionError::RemoteVisionConfirmationRequired)
    ));
    let mut stale = vision();
    stale.confirmation = h.state.ai_send_confirmation(true);
    h.state.clear_ai_reference();
    h.state.pin_ai_reference()?;
    assert!(matches!(
        h.state.send_ai_prompt(stale),
        Err(AiActionError::InvalidArgument(_))
    ));
    assert_eq!(h.transport.request_count(), 1);
    let mut req = vision();
    req.confirmation = h.state.ai_send_confirmation(true);
    h.transport.push(chat_ok(
        &contract(Some(json!({"contrast":{"add":4}})), "matched"),
        0,
        false,
    ));
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    let body = &h.transport.request_bodies()[1];
    assert!(body.contains("SIDE-BY-SIDE") && body.contains("Reference only"));
    assert!(!body.contains("a.png"));
    assert!(matches!(
        h.state.send_ai_prompt(vision()),
        Err(AiActionError::RemoteVisionConfirmationRequired)
    ));
    h.state.clear_ai_reference();
    assert!(
        h.state
            .preview_ai_outbound(AiTurnMode::GradeWithVision, false, false)
            .reference_name
            .is_none()
    );
    Ok(())
}

#[test]
fn reference_is_frozen_and_excluded_from_data_and_diagnosis() -> TestResult {
    let mut h = setup()?;
    h.state.pin_ai_reference()?;
    let pin = h.state.ai.reference.clone().ok_or("pin")?;
    let before = pin.preview(768).params.exposure;
    h.state.live_params.exposure = 1.0;
    assert_eq!(pin.preview(768).params.exposure, before);
    for mode in [
        AiTurnMode::GradeTelemetryOnly,
        AiTurnMode::DiagnoseTelemetryOnly,
        AiTurnMode::DiagnoseWithVision,
    ] {
        assert!(
            h.state
                .preview_ai_outbound(mode, false, false)
                .reference_name
                .is_none()
        );
        let mut req = telemetry_request("analyze");
        req.mode = mode;
        req.confirmation = h.state.ai_send_confirmation(true);
        h.transport.push(chat_ok(&contract(None, "ok"), 0, false));
        h.state.send_ai_prompt(req)?;
        wait_idle(&mut h.state)?;
    }
    assert!(
        h.transport
            .request_bodies()
            .iter()
            .all(|s| !s.contains("SIDE-BY-SIDE") && !s.contains("Reference only"))
    );
    Ok(())
}

#[test]
fn cannot_pin_embedded_or_transient_edits() -> TestResult {
    let mut h = setup_with_name("x.nef", true)?;
    assert!(!h.state.can_pin_ai_reference());
    assert!(matches!(
        h.state.pin_ai_reference(),
        Err(AiActionError::SourceNotReady)
    ));
    h.state.set_interactive_gesture_active(true);
    assert!(matches!(
        h.state.pin_ai_reference(),
        Err(AiActionError::InteractiveGestureActive)
    ));
    Ok(())
}
