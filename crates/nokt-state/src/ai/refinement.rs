//! Review validated candidates, preserving editable fallbacks.
mod blind;
use std::sync::Arc;
use std::time::Instant;

use nokt_ai::config::{AiModelCapabilities, AiProfile};
use nokt_ai::engine::{
    Comparison, ReviewContext, TurnRequest, TurnResponse, TurnStatus, send_review,
};
use nokt_ai::error::AiError;
use nokt_ai::patch::apply_patch;
use nokt_ai::patch::coords::PatchCoordinateContext;
use nokt_ai::patch::types::PatchApplyInput;
use nokt_ai::prompt::{ExifSummary, HistoryTurn, QuickAction, TurnMode};
use nokt_ai::providers::UsageInfo;
use nokt_ai::quality::{QualityInput, assess_with_baseline};
use nokt_ai::secrets::SecretValue;
use nokt_ai::transport::CancelFn;
use nokt_ai::vision::SNAPSHOT_JPEG_QUALITY;
use nokt_ai::vision::snapshot::render_snapshot_cancellable;
use nokt_ai::vision::stats::{TelemetryInput, compute_telemetry_cancellable};
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::PreviewRequest;
use nokt_raw::LinearImageF16;
use nokt_types::EditParams;

use crate::ai::queues::{AiBgContext, InternalEvent};
use crate::ai::session::{Candidate, ProposalState, RefineNote};

use crate::ai::types::AiProposalVariant;
use crate::decode_queue::CancellationToken;

pub(super) struct RefinedOutcome {
    note: Option<RefineNote>,
    candidate: Candidate,
    usage: Option<UsageInfo>,
}

pub(super) enum RefineFailure {
    Cancelled,
    Note(RefineNote),
}

pub(super) struct RefineInput<'a> {
    pub(super) profile: &'a AiProfile,
    pub(super) model_id: &'a str,
    pub(super) secret: Option<&'a SecretValue>,
    pub(super) session_id: &'a str,
    pub(super) capabilities: &'a AiModelCapabilities,
    pub(super) reference: Option<&'a nokt_ai::vision::StyleReference>,
    pub(super) first: &'a TurnResponse,
    pub(super) original: &'a str,
    pub(super) quick_action: Option<QuickAction>,
    pub(super) zh: bool,
    pub(super) creative: Option<(&'a EditParams, &'a [Option<String>; 3])>,
    pub(super) existing_masks: &'a [nokt_ai::patch::NewMaskDescriptor],
    pub(super) next_temp_id: u32,
    pub(super) before: &'a EditParams,
    pub(super) peak: f32,
    pub(super) initial: &'a Candidate,
    pub(super) alternatives: Option<&'a [Candidate; 2]>,
    pub(super) baseline: &'a mut Option<nokt_ai::quality::QualityBaseline>,
    pub(super) turn_mode: TurnMode,
    pub(super) base: &'a EditParams,
    pub(super) history: &'a [HistoryTurn],
    pub(super) max_history_turns: u8,
    pub(super) exif: Option<&'a ExifSummary>,
    pub(super) image: &'a LinearImageF16,
    pub(super) lut: Option<&'a CubeLut>,
    pub(super) long_edge: u32,
    pub(super) streaming: bool,
    pub(super) deadline: Instant,
    pub(super) cancel_handle: &'a CancelFn,
    pub(super) cancel: &'a CancellationToken,
    pub(super) request_id: u64,
}

struct ReviewMaterial<'a> {
    stats: nokt_ai::vision::TelemetryStats,
    snapshot: Option<nokt_ai::vision::VisionSnapshot>,
    aliases: Vec<String>,
    comparison: Option<Comparison<'a>>,
}

fn review_material<'a>(
    input: &RefineInput<'a>,
    looks: Option<[&'a nokt_ai::patch::PatchOutcome; 3]>,
    target: &EditParams,
) -> Result<ReviewMaterial<'a>, RefineFailure> {
    let mut comparison = None;
    let include_vision = input.turn_mode.includes_vision();
    let target_telemetry = compute_telemetry_cancellable(
        &TelemetryInput {
            dimensions: input.image.dimensions,
            working_space: input.image.working_space,
            pixels: &input.image.pixels,
            params: target,
            lut: input.lut,
            include_luma_grid: include_vision,
        },
        Some(input.peak),
        &**input.cancel_handle,
    )
    .map_err(review_error)?;
    let result_snapshot = if include_vision {
        let preview = PreviewRequest {
            dimensions: input.image.dimensions,
            working_space: input.image.working_space,
            pixels: &input.image.pixels,
            params: target,
            lut: input.lut,
            max_long_edge: input.long_edge,
        };
        Some(
            match (looks, input.reference) {
                (Some(looks), _) => nokt_ai::vision::render_sheet(
                    &preview,
                    looks.map(|l| &l.target),
                    input.reference,
                    &**input.cancel_handle,
                )
                .map(|(shot, measurements)| {
                    comparison = Some(Comparison {
                        outcomes: looks,
                        measurements,
                    });
                    shot
                }),
                (None, Some(reference)) => {
                    nokt_ai::vision::render_pair(&preview, reference, &**input.cancel_handle)
                }
                (None, None) => render_snapshot_cancellable(
                    &preview,
                    SNAPSHOT_JPEG_QUALITY,
                    &**input.cancel_handle,
                ),
            }
            .map_err(review_error)?,
        )
    } else {
        None
    };
    let aliases: Vec<String> = input
        .initial
        .outcome
        .new_masks
        .iter()
        .filter(|m| {
            input
                .alternatives
                .is_none_or(|alts| alts.iter().all(|a| a.outcome.new_masks.contains(m)))
        })
        .map(|m| m.alias.clone())
        .collect();

    Ok(ReviewMaterial {
        stats: target_telemetry,
        snapshot: result_snapshot,
        aliases,
        comparison,
    })
}

pub(super) fn run_refinement(
    ctx: &Arc<AiBgContext>,
    mut input: RefineInput<'_>,
) -> Result<Option<RefinedOutcome>, RefineFailure> {
    if input.cancel.is_cancelled() {
        return Err(RefineFailure::Cancelled);
    }
    if input
        .deadline
        .saturating_duration_since(Instant::now())
        .is_zero()
    {
        return Err(RefineFailure::Note(RefineNote::Timeout));
    }
    if let Some((base, intents)) = input.creative {
        return blind::review(ctx, &mut input, base, intents);
    }
    let looks = input
        .alternatives
        .map(|[b, c]| [&input.initial.outcome, &b.outcome, &c.outcome]);
    let target = if looks.is_some() {
        input.before
    } else {
        &input.initial.outcome.target
    };
    let ReviewMaterial {
        stats: target_telemetry,
        snapshot: result_snapshot,
        aliases,
        comparison,
    } = review_material(&input, looks, target)?;
    let response = {
        let sink = Arc::clone(&ctx.sink);
        let request_id = input.request_id;
        let mut on_delta = move |text: &str| {
            sink.push(InternalEvent::StreamDelta {
                request_id,
                text: text.to_owned(),
            });
        };
        let mut on_status = |_status: TurnStatus| {};
        let mut request = TurnRequest {
            profile: input.profile,
            model_id: input.model_id,
            secret: input.secret,
            session_id: Some(input.session_id),
            instruction: input.original,
            quick_action: input.quick_action,
            mode: input.turn_mode,
            start_from_neutral: false,
            telemetry: Some(&target_telemetry),
            current_params: target,
            exif: input.exif,
            history: input.history,
            editable_mask_aliases: &aliases,
            max_history_turns: input.max_history_turns,
            style_reference: input.reference.map(|r| r.stats()),
            image_jpeg: result_snapshot.as_ref().map(|s| s.jpeg.as_slice()),
            preferred_output_mode: input.first.output_mode_used,
            capabilities: input.capabilities,
            streaming: input.streaming,
            deadline: input.deadline,
            transport: ctx.transport.as_ref(),
            cancel: input.cancel_handle,
            on_delta: &mut on_delta,
            on_status: &mut on_status,
        };
        match send_review(
            &mut request,
            ReviewContext {
                first: input.first,
                before: input.before,
                hints: &input.initial.quality,
                looks: comparison,
            },
        ) {
            Ok(reply) => reply,
            Err(AiError::Cancelled) => {
                if input.cancel.is_cancelled() {
                    return Err(RefineFailure::Cancelled);
                }
                return Err(RefineFailure::Note(RefineNote::Failed(
                    "request cancelled".into(),
                )));
            }
            Err(AiError::Timeout) => {
                return Err(RefineFailure::Note(RefineNote::Timeout));
            }
            Err(AiError::Refused(reason)) => {
                return Err(RefineFailure::Note(RefineNote::Refused(reason)));
            }
            Err(other) => {
                return Err(RefineFailure::Note(RefineNote::Failed(other.to_string())));
            }
        }
    };
    finish_review(&mut input, response)
}

fn finish_review(
    input: &mut RefineInput<'_>,
    response: TurnResponse,
) -> Result<Option<RefinedOutcome>, RefineFailure> {
    let chosen = match (response.winner, input.alternatives) {
        (Some(1), Some([b, _])) => b,
        (Some(2), Some([_, c])) => c,
        _ => input.initial,
    };
    finish_candidate(input, response, chosen)
}

fn finish_candidate(
    input: &mut RefineInput<'_>,
    response: TurnResponse,
    chosen: &Candidate,
) -> Result<Option<RefinedOutcome>, RefineFailure> {
    let mut candidate = chosen.clone();
    if let Some(patch) = response.reply.patch.as_ref().filter(|p| !p.is_empty()) {
        let old = &chosen.outcome;
        let context = PatchCoordinateContext::from_params(input.image.dimensions, &old.target);
        let mut outcome = apply_patch(
            patch,
            &PatchApplyInput {
                input_params: &old.target,
                coordinate_context: Some(&context),
                existing_new_masks: &old.new_masks,
                next_temp_id: old.next_temp_id,
            },
        )
        .map_err(review_error)?;
        outcome.curve_replaced |= old.curve_replaced;
        outcome
            .clamped_fields
            .extend_from_slice(&old.clamped_fields);
        candidate.outcome = outcome;
    }
    if !candidate
        .outcome
        .target
        .approx_eq(&chosen.outcome.target, 1e-4)
        || input.creative.is_some()
    {
        let outcome = &candidate.outcome;
        candidate.quality = assess_with_baseline(
            &QualityInput {
                dimensions: input.image.dimensions,
                working_space: input.image.working_space,
                pixels: &input.image.pixels,
                base: input.base,
                effective: &outcome.target,
                lut: input.lut,
                clamped_fields: &outcome.clamped_fields,
            },
            input.baseline,
            &**input.cancel_handle,
        )
        .map_err(review_error)?
        .hints;
    }
    if response.winner.is_none()
        && candidate
            .outcome
            .target
            .approx_eq(&chosen.outcome.target, 1e-4)
    {
        return Ok(None);
    }
    if !response.reply.explanation.trim().is_empty() {
        candidate.explanation = response.reply.explanation;
    }
    Ok(Some(RefinedOutcome {
        note: None,
        candidate,
        usage: response.usage,
    }))
}

fn review_error(err: AiError) -> RefineFailure {
    match err {
        AiError::Cancelled => RefineFailure::Cancelled,
        AiError::Timeout => RefineFailure::Note(RefineNote::Timeout),
        AiError::Refused(reason) => RefineFailure::Note(RefineNote::Refused(reason)),
        other => RefineFailure::Note(RefineNote::Failed(other.to_string())),
    }
}
pub(super) fn merge_usage(a: Option<UsageInfo>, b: Option<UsageInfo>) -> Option<UsageInfo> {
    match (a, b) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => {
            let add = |x: Option<u64>, y: Option<u64>| match (x, y) {
                (Some(x), Some(y)) => Some(x.saturating_add(y)),
                (x, None) => x,
                (None, y) => y,
            };
            Some(UsageInfo {
                input_tokens: add(a.input_tokens, b.input_tokens),
                output_tokens: add(a.output_tokens, b.output_tokens),
                total_tokens: add(a.total_tokens, b.total_tokens),
            })
        }
    }
}

impl RefinedOutcome {
    pub(super) fn install(self, proposal: &mut ProposalState) {
        proposal.refine_note = self.note;
        proposal.refined = Some(Box::new(self.candidate));
        proposal.usage = merge_usage(proposal.usage.take(), self.usage);
        proposal.active_variant = AiProposalVariant::Refined;
    }
}
