use super::*;
use serde_json::json;

fn start(h: &mut Harness, review: StubReply) -> TestResult {
    let mut a = contract(Some(json!({"exposure":{"add":0.2}})), "A");
    let b = contract(
        Some(
            json!({"exposure":{"add":0.5},"masks":[{"alias":"sun","kind":"radial_gradient","center_x":{"set":0.5},"center_y":{"set":0.5},"radius_x":{"set":0.3},"radius_y":{"set":0.3},"adjustments":{"contrast":{"add":10}}}]}),
        ),
        "B",
    );
    let c = contract(Some(json!({"exposure":{"add":-0.5}})), "C");
    a["alternatives"] = json!([b, c]);
    h.transport.push(chat_ok(&a, 0, false));
    h.transport.push(review);
    let mut req = telemetry_request("film");
    req.mode = AiTurnMode::GradeWithVision;
    req.enable_refine_review = true;
    req.confirmation = h.state.ai_send_confirmation(true);
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    Ok(())
}

#[test]
fn selected_look_owns_independent_masks_and_relative_finish() -> TestResult {
    let mut h = setup()?;
    let mut judge = contract(
        Some(json!({"exposure":{"add":0.1},"masks":[{
            "alias":"sun","kind":"radial_gradient","adjustments":{"contrast":{"add":-4}}
        }]})),
        "choose B",
    );
    judge["winner"] = json!("B");
    start(&mut h, chat_ok(&judge, 0, false))?;
    let bodies = h.transport.request_bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].contains("alternatives"));
    assert!(bodies[1].contains("TOP RIGHT is A") && bodies[1].contains("data:image/jpeg"));
    let body: serde_json::Value = serde_json::from_str(&bodies[1])?;
    let text = body["messages"][1]["content"][0]["text"]
        .as_str()
        .ok_or("missing review prompt")?;
    let read_tile = |prefix: &str| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let data = text
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .ok_or("missing look")?;
        Ok(serde_json::from_str(data)?)
    };
    let a = read_tile("A: ")?;
    let b = read_tile("B: ")?;
    let c = read_tile("C: ")?;
    assert_eq!(a["editable_masks"], json!([]));
    assert_eq!(c["editable_masks"], json!([]));
    let sun = &b["editable_masks"][0];
    assert_eq!(sun["alias"], "sun");
    assert_eq!(sun["adjustments"]["contrast"], 10.0);
    assert!(sun.get("id").is_none() && sun.get("start_x").is_none());
    assert_ne!(b["tile"]["luma_p10_p50_p90"], c["tile"]["luma_p10_p50_p90"]);
    let v = h.state.ai_session_view();
    assert_eq!(v.messages.len(), 2);
    let p = v.proposal.ok_or("proposal")?;
    assert!(p.has_refined_variant && p.has_alternatives);
    assert_eq!(p.active_variant, AiProposalVariant::Refined);
    for (variant, ev, count) in [
        (AiProposalVariant::Initial, 0.2, 0),
        (AiProposalVariant::Second, 0.5, 1),
        (AiProposalVariant::Third, -0.5, 0),
        (AiProposalVariant::Refined, 0.6, 1),
    ] {
        assert!(h.state.select_ai_proposal_variant(variant));
        let params = h.state.render_snapshot().effective_params;
        assert!((params.exposure - ev).abs() < 1e-4);
        assert_eq!(params.masks.len(), count);
        if let Some(mask) = params.masks.first() {
            let expected = if variant == AiProposalVariant::Refined {
                6.0
            } else {
                10.0
            };
            assert_eq!(mask.adjustments.contrast, expected);
        }
    }
    assert!(h.state.apply_active_ai_proposal()?);
    assert_eq!(h.state.live_params().masks.len(), 1);
    assert!(h.state.undo().is_some());
    assert!(h.state.live_params().masks.is_empty());
    Ok(())
}

#[test]
fn bad_judgement_keeps_all_three_editable() -> TestResult {
    let mut h = setup()?;
    start(
        &mut h,
        chat_ok(
            &json!({"winner":"D","version":1,"patch":null,"explanation":"bad"}),
            0,
            false,
        ),
    )?;
    let p = h.state.ai_session_view().proposal.ok_or("proposal")?;
    assert!(p.has_alternatives && !p.has_refined_variant && p.refine_status_note.is_some());
    assert!(h.state.select_ai_proposal_variant(AiProposalVariant::Third));
    assert!(h.state.set_ai_proposal_strength(0.5));
    assert!((h.state.render_snapshot().effective_params.exposure + 0.25).abs() < 1e-4);
    Ok(())
}

#[test]
fn applied_choice_informs_the_next_turn_without_rewriting_the_chat() -> TestResult {
    let mut h = setup()?;
    start(&mut h, StubReply::Error(AiError::Timeout))?;
    let before = h.state.ai_session_view().messages;
    assert!(h.state.select_ai_proposal_variant(AiProposalVariant::Third));
    assert!(h.state.set_ai_proposal_strength(0.5));
    assert!(h.state.apply_active_ai_proposal()?);
    assert_eq!(h.state.ai_session_view().messages, before);
    h.transport.push(chat_ok(&contract(None, "ok"), 0, false));
    let mut req = telemetry_request("");
    req.mode = AiTurnMode::GradeWithVision;
    h.state.send_ai_prompt(req)?;
    wait_idle(&mut h.state)?;
    let bodies = h.transport.request_bodies();
    assert!(
        bodies
            .last()
            .is_some_and(|s| s.contains("Applied by photographer at 50% strength in this turn] C"))
    );
    Ok(())
}
