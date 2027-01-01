//! Opt-in live model smoke test. Synthetic input and an isolated loopback server only.
use super::*;

#[test]
#[ignore = "requires an installed local visual model and Ollama on loopback port 21439"]
fn local_vision_review_followup_gpu() -> Result<(), Box<dyn std::error::Error>> {
    let model = std::env::var("NOKT_TEST_OLLAMA_MODEL")?;
    let ws = TempWorkspace::new("ollama_vision")?;
    let mut state = configure_local_model(
        ws.path(),
        "http://127.0.0.1:21439",
        AiProtocol::OllamaNative,
        &model,
    )?;
    let image = state.active_cached_preview().ok_or("source missing")?;
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let render = |s: &AppState| {
        nokt_gpu::export_rgba(
            &ctx,
            &pipeline,
            image.dimensions,
            &image.pixels,
            &s.render_snapshot().effective_params,
        )
    };
    let original = render(&state)?;
    let mut last = original.clone();
    for (i, instruction) in [
        "Brighten by exactly 0.5 EV. Change exposure only.",
        "Keep the previous edit but reduce exposure by 0.2 EV. Change nothing else.",
    ]
    .iter()
    .enumerate()
    {
        let start = Instant::now();
        state.send_ai_prompt(AiSendRequest {
            instruction: instruction.to_string(),
            mode: AiTurnMode::GradeWithVision,
            enable_refine_review: i == 0,
            ..Default::default()
        })?;
        assert!(wait_for(&mut state, Duration::from_secs(125), |s| !s
            .ai_session_view()
            .is_busy));
        let view = state.ai_session_view();
        assert_eq!(view.phase, AiRequestPhase::Idle);
        let proposal = view.proposal.ok_or("missing proposal")?;
        let ev = state.render_snapshot().effective_params.exposure;
        let now = render(&state)?;
        eprintln!(
            "turn {i} {:?}, EV={ev}, RGB={:?}, reviewed={}, note={:?}",
            start.elapsed(),
            &now[..3],
            proposal.has_refined_variant,
            proposal.refine_status_note
        );
        assert_ne!(&last[..3], &now[..3]);
        assert!((ev - [0.5, 0.3][i]).abs() < 0.01);
        last = now;
    }
    assert!(state.apply_active_ai_proposal()?);
    assert!(state.undo().is_some());
    assert_eq!(render(&state)?, original);
    state.shutdown_ai();
    Ok(())
}
