use super::*;
use serde_json::json;

fn run(vote: &str, final_vote: Option<&str>) -> Result<Harness, Box<dyn std::error::Error>> {
    let mut h = setup()?;
    let study = contract(
        Some(json!({"exposure":{"add":0.25},"contrast":{"add":35},"tint":{"add":10}})),
        concat!(
            "landscape|dreamlike,chrome,depth,left,right,amber,blue|",
            "quiet,muted,palette,top,bottom,neutral,cool|",
            "intimate,negative,rolloff,center,left,warm,green"
        ),
    );
    let draft = |n: f32| {
        contract(
            Some(json!({"exposure":{"add":n}})),
            "private draft reasoning",
        )
    };
    let mut a = draft(0.1);
    a["alternatives"] = json!([draft(0.2), draft(0.3)]);
    for body in [
        study,
        a,
        contract(Some(json!({"exposure":{"add":0.1}})), vote),
    ] {
        h.transport.push(chat_ok(&body, 0, false));
    }
    if final_vote == Some("critique_timeout") {
        h.transport.push(StubReply::Error(AiError::Timeout));
    } else if final_vote.is_some() {
        let mut check = contract(Some(json!({"exposure":{"add":0.1}})), "more light");
        check["winner"] = json!("B");
        h.transport.push(chat_ok(&check, 0, false));
    }
    if final_vote == Some("timeout") {
        h.transport.push(StubReply::Error(AiError::Timeout));
    } else if let Some(v) = final_vote.filter(|v| *v != "critique_timeout") {
        h.transport.push(chat_ok(&contract(None, v), 0, false));
    }
    let mut req = telemetry_request("  ");
    req.mode = AiTurnMode::GradeWithVision;
    req.enable_refine_review = true;
    req.confirmation = h.state.ai_send_confirmation(true);
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    Ok(h)
}

#[test]
fn free_prints_use_corrected_base_and_isolated_votes() -> TestResult {
    // Request 1: input, C, A, B. Pair: winner, finish.
    let h = run("D|best separation", Some("B|better light"))?;
    assert_eq!(h.state.ai_session_view().messages[1].text, "better light");
    let bodies = h.transport.request_bodies();
    assert_eq!(bodies.len(), 5);
    assert!(bodies[0].contains("STUDY only"));
    assert!(bodies[1].contains("Positive film") && bodies[1].contains("distant haze"));
    assert!(!bodies[1].contains("lit cheek"));
    assert!(bodies[1].contains("A: dreamlike") && bodies[1].contains("Light: amber, shade: blue"));
    assert!(bodies[1].contains("B: quiet") && bodies[1].contains("C: intimate"));
    assert!(!bodies[1].contains("C — Tonal print"));
    assert!(
        bodies[3].contains("INTENT CHECK")
            && bodies[3].contains("B: ")
            && bodies[3].contains("quiet")
            && bodies[3].contains("private draft reasoning")
    );
    for s in [&bodies[2], &bodies[4]] {
        assert!(s.contains("BLIND PRINT REVIEW") && s.contains("data:image/jpeg"));
        assert!(
            !s.contains("private draft reasoning")
                && !s.contains("dreamlike")
                && !s.contains("Light: amber")
                && !s.contains("Telemetry")
                && !s.contains("Current open parameters")
                && !s.contains("editable_masks")
        );
    }
    let p = h.state.render_snapshot().effective_params;
    assert!((p.exposure - 0.55).abs() < 0.001);
    assert_eq!(p.contrast, 0.);
    assert_eq!(p.tint, 0.);
    Ok(())
}

#[test]
fn original_can_win_and_drafts_remain_editable() -> TestResult {
    let mut h = run("A|preserve light", None)?;
    assert_eq!(h.transport.request_count(), 3);
    let view = h
        .state
        .ai_session_view()
        .proposal
        .ok_or("missing proposal")?;
    assert!(view.has_refined_variant && !view.can_apply);
    assert_eq!(h.state.render_snapshot().effective_params.exposure, 0.);
    assert!(
        h.state
            .select_ai_proposal_variant(AiProposalVariant::Second)
    );
    assert!(h.state.apply_active_ai_proposal()?);
    assert!((h.state.live_params().exposure - 0.45).abs() < 0.001);
    assert!(h.state.undo().is_some());
    Ok(())
}

#[test]
fn tie_rejection_or_invalid_verification_retains_blind_winner() -> TestResult {
    for verdict in ["T|close", "A|old", "invalid", "timeout", "critique_timeout"] {
        let h = run("B|depth", Some(verdict))?;
        assert!((h.state.render_snapshot().effective_params.exposure - 0.55).abs() < 0.001);
    }
    let h = run("invalid", None)?;
    assert!(
        h.state
            .ai_session_view()
            .proposal
            .ok_or("missing proposal")?
            .refine_status_note
            .is_some()
    );
    Ok(())
}

#[test]
fn single_valid_draft_still_competes_against_input() -> TestResult {
    let mut h = setup()?;
    for reply in [
        contract(None, "food|muted|palette"),
        contract(Some(json!({"contrast":{"add":6}})), "only candidate"),
        contract(None, "A|cleaner light"),
    ] {
        h.transport.push(chat_ok(&reply, 0, false));
    }
    let mut req = telemetry_request("");
    req.mode = AiTurnMode::GradeWithVision;
    req.enable_refine_review = true;
    req.confirmation = h.state.ai_send_confirmation(true);
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    assert_eq!(h.transport.request_count(), 3);
    assert!(h.transport.request_bodies()[2].contains("Two prints"));
    let view = h.state.ai_session_view();
    let proposal = view.proposal.ok_or("proposal")?;
    assert!(!proposal.has_alternatives && proposal.has_refined_variant && !proposal.can_apply);
    assert_eq!(view.messages[1].text, proposal.explanation);
    Ok(())
}

#[test]
fn runner_up_must_beat_original_after_selecting_bold_and_reworking_mask() -> TestResult {
    let mut h = setup()?;
    let mut a = contract(
        Some(
            json!({"exposure":{"add":0.2},"masks":[{"alias":"light","kind":"radial_gradient","adjustments":{"exposure":{"set":1.0}}}]}),
        ),
        "sidelight",
    );
    a["alternatives"] = json!([
        contract(Some(json!({"contrast":{"add":8}})), "b"),
        contract(Some(json!({"tint":{"add":4}})), "c")
    ]);
    let mut critique = contract(
        Some(
            json!({"masks":[{"alias":"light","kind":"radial_gradient","adjustments":{"exposure":{"add":0.2}}}],"tone_curve":{"midtones":{"add":6}},"split_toning":{"highlights_saturation":{"add":7}}}),
        ),
        "lift the lit plane",
    );
    critique["winner"] = json!("C");
    for reply in [
        contract(Some(json!({"exposure":{"add":0.3}})), "detail|muted|sculpt"),
        a,
        contract(None, "A,C|best depth"),
        critique,
        contract(None, "B|richer light"),
    ] {
        h.transport.push(chat_ok(&reply, 0, false));
    }
    let mut req = telemetry_request("");
    req.mode = AiTurnMode::GradeWithVision;
    req.enable_refine_review = true;
    req.confirmation = h.state.ai_send_confirmation(true);
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    assert_eq!(h.transport.request_count(), 5);
    assert!(h.transport.request_bodies()[3].contains("already beat this idea"));
    let p = h.state.render_snapshot().effective_params;
    assert!((p.exposure - 0.59).abs() < 0.001);
    assert_eq!(p.masks.len(), 1);
    assert!((p.masks[0].adjustments.exposure - 1.65).abs() < 0.001);
    assert_eq!(p.tone_curve.midtones, 6.);
    assert_eq!(p.split_toning.highlights_saturation, 7.);
    assert!(h.state.apply_active_ai_proposal()?);
    assert!(h.state.undo().is_some());
    assert!(h.state.live_params().masks.is_empty());
    Ok(())
}

#[test]
fn runner_up_losing_verification_keeps_original() -> TestResult {
    let h = run("A,D|texture", Some("T|close"))?;
    assert_eq!(h.transport.request_count(), 5);
    assert!(h.transport.request_bodies()[3].contains("already beat this idea"));
    assert_eq!(h.state.render_snapshot().effective_params.exposure, 0.);
    Ok(())
}
