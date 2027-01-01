//! Hide candidate identities and independently verify any proposed finishing edit.
use super::*;
use nokt_ai::patch::PatchOutcome;
use nokt_ai::{
    engine::studio::{Vote, critique, vote},
    vision::{StyleReference, render_pair, render_sheet},
};

fn ask<T>(
    ctx: &AiBgContext,
    input: &RefineInput<'_>,
    jpeg: &[u8],
    send: impl FnOnce(&mut TurnRequest<'_>) -> Result<T, AiError>,
) -> Result<T, RefineFailure> {
    if Instant::now() >= input.deadline {
        return Err(RefineFailure::Note(RefineNote::Timeout));
    }
    let mut req = TurnRequest {
        profile: input.profile,
        model_id: input.model_id,
        secret: input.secret,
        session_id: None,
        instruction: input.original,
        quick_action: None,
        mode: input.turn_mode,
        start_from_neutral: false,
        telemetry: None,
        current_params: input.before,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 0,
        style_reference: None,
        image_jpeg: Some(jpeg),
        preferred_output_mode: input.first.output_mode_used,
        capabilities: input.capabilities,
        streaming: input.streaming,
        deadline: input.deadline,
        transport: ctx.transport.as_ref(),
        cancel: input.cancel_handle,
        on_delta: &mut |_| {},
        on_status: &mut |_| {},
    };
    send(&mut req).map_err(review_error)
}

fn source(input: &RefineInput<'_>, response: TurnResponse) -> RefinedOutcome {
    RefinedOutcome {
        note: None,
        candidate: Candidate {
            explanation: if input.zh {
                format!("盲审保留本轮起点。{}", response.reply.explanation)
            } else {
                format!(
                    "Blind review kept the starting image. {}",
                    response.reply.explanation
                )
            },
            quality: Vec::new(),
            outcome: PatchOutcome {
                target: input.before.clone(),
                new_masks: input.existing_masks.to_vec(),
                next_temp_id: input.next_temp_id,
                clamped_fields: vec![],
                curve_replaced: false,
            },
        },
        usage: response.usage,
    }
}

fn preview<'a>(input: &RefineInput<'a>, params: &'a EditParams) -> PreviewRequest<'a> {
    PreviewRequest {
        dimensions: input.image.dimensions,
        working_space: input.image.working_space,
        pixels: &input.image.pixels,
        params,
        lut: input.lut,
        max_long_edge: input.long_edge,
    }
}

pub(super) fn review(
    ctx: &AiBgContext,
    input: &mut RefineInput<'_>,
    base: &EditParams,
    intents: &[Option<String>; 3],
) -> Result<Option<RefinedOutcome>, RefineFailure> {
    let Some([b, c]) = input.alternatives else {
        let (approved, v) = verify(ctx, input, input.before, &input.initial.outcome.target)?;
        return if approved {
            let mut candidate = input.initial.clone();
            candidate.explanation = v.reply.explanation;
            Ok(Some(RefinedOutcome {
                candidate,
                note: None,
                usage: v.usage,
            }))
        } else {
            Ok(Some(source(input, v)))
        };
    };
    let drafts = [input.initial, b, c];
    let mut order = [0, 1, 2, 3];
    // Cycle all permutations to avoid permanently favoring one sheet location.
    let dims = input.image.dimensions;
    let mut n =
        (input.request_id % 24 + u64::from(dims.width / 100) + u64::from(dims.height / 100)) % 24;
    for i in (1..4).rev() {
        order.swap(i, (n % (i as u64 + 1)) as usize);
        n /= i as u64 + 1;
    }
    let [first, a, b, c] = order.map(|i| drafts.get(i).map_or(input.before, |v| &v.outcome.target));
    let (sheet, _) = render_sheet(
        &preview(input, first),
        [a, b, c],
        None,
        &**input.cancel_handle,
    )
    .map_err(review_error)?;
    let Vote {
        response,
        runner_up,
    } = ask(ctx, input, &sheet.jpeg, |req| vote(req, &sheet.jpeg, false))?;
    let Some(winner) = response.winner.and_then(|i| order.get(i)).copied() else {
        return Ok(None);
    };
    let (mut retained, index) = if let Some(&chosen) = drafts.get(winner) {
        let mut candidate = chosen.clone();
        candidate.explanation = response.reply.explanation;
        (
            RefinedOutcome {
                candidate,
                note: None,
                usage: response.usage,
            },
            winner,
        )
    } else {
        let original = source(input, response);
        let Some(&index) = runner_up.and_then(|i| order.get(i)) else {
            return Ok(Some(original));
        };
        (original, index)
    };
    if let Some(&chosen) = drafts.get(index) {
        match challenge(
            ctx,
            input,
            base,
            chosen,
            intents[index].as_deref(),
            &mut retained,
        ) {
            Ok(()) => {}
            Err(RefineFailure::Cancelled) => return Err(RefineFailure::Cancelled),
            Err(RefineFailure::Note(note)) => retained.note = Some(note),
        }
    }
    Ok(Some(retained))
}

fn bracket(base: &EditParams, draft: &Candidate, bold: bool) -> Candidate {
    let mut candidate = draft.clone();
    let out = &mut candidate.outcome;
    out.target = nokt_color::blend::print_bracket(base, &out.target, bold);
    for desc in &mut out.new_masks {
        if let Some(mask) = out.target.masks.iter().find(|m| m.id == desc.id) {
            desc.adjustments = mask.adjustments;
            desc.opacity = mask.opacity;
        }
    }
    candidate
}

// The first vote remains authoritative until the new render wins a fresh comparison.
fn challenge(
    ctx: &AiBgContext,
    input: &mut RefineInput<'_>,
    base: &EditParams,
    draft: &Candidate,
    intent: Option<&str>,
    retained: &mut RefinedOutcome,
) -> Result<(), RefineFailure> {
    let soft = bracket(base, draft, false);
    let bold = bracket(base, draft, true);
    let mut variants = [&soft, draft, &bold];
    variants.rotate_left((input.request_id.saturating_sub(1) % 3) as usize);
    let outcomes = variants.map(|v| &v.outcome);
    let (sheet, measurements) = render_sheet(
        &preview(input, input.before),
        outcomes.map(|o| &o.target),
        None,
        &**input.cancel_handle,
    )
    .map_err(review_error)?;
    let response = ask(ctx, input, &sheet.jpeg, |req| {
        critique(
            req,
            Comparison {
                outcomes,
                measurements,
            },
            intent,
            &draft.explanation,
            retained
                .candidate
                .outcome
                .target
                .approx_eq(input.before, 1e-4),
        )
    })?;
    retained.usage = merge_usage(retained.usage.take(), response.usage.clone());
    let Some(&selected) = response.winner.and_then(|i| variants.get(i)) else {
        return Ok(());
    };
    let Some(proposed) = finish_candidate(input, response, selected)? else {
        return Ok(());
    };
    let original = &retained.candidate.outcome.target;
    let revised = &proposed.candidate.outcome.target;
    if revised.approx_eq(original, 1e-4)
        || (original.approx_eq(input.before, 1e-4)
            && revised.approx_eq(&draft.outcome.target, 1e-4))
    {
        return Ok(());
    }
    let (approved, decision) = verify(ctx, input, original, revised)?;
    retained.usage = merge_usage(retained.usage.take(), decision.usage);
    if approved {
        retained.candidate = proposed.candidate;
        if !decision.reply.explanation.is_empty() {
            retained.candidate.explanation = decision.reply.explanation;
        }
    }
    Ok(())
}

fn verify(
    ctx: &AiBgContext,
    input: &RefineInput<'_>,
    winner: &EditParams,
    finish: &EditParams,
) -> Result<(bool, TurnResponse), RefineFailure> {
    let slot = (input.request_id % 2) as usize;
    let pair = if slot == 0 {
        [finish, winner]
    } else {
        [winner, finish]
    };
    let cancel = &**input.cancel_handle;
    let right = StyleReference::render(&preview(input, pair[1]), cancel).map_err(review_error)?;
    let shot = render_pair(&preview(input, pair[0]), &right, cancel).map_err(review_error)?;
    let v = ask(ctx, input, &shot.jpeg, |req| vote(req, &shot.jpeg, true))?.response;
    Ok((v.winner == Some(slot), v))
}
