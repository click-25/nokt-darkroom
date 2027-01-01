//! Background prompt execution: telemetry/snapshot, protocol turn, patch apply, quality, refine.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::candidates::CandidateBuilder;
use super::refinement::{RefineFailure, RefineInput, run_refinement};
use nokt_ai::config::{AiModelCapabilities, AiOutputMode, AiProfile};
use nokt_ai::engine::{TurnRequest, TurnStatus, send_candidates, send_turn};
use nokt_ai::error::AiError;

use nokt_ai::patch::types::NewMaskDescriptor;
use nokt_ai::prompt::{ExifSummary, HistoryTurn, QuickAction, TurnMode};

use nokt_ai::transport::CancelFn;
use nokt_ai::vision::SNAPSHOT_JPEG_QUALITY;
use nokt_ai::vision::snapshot::render_snapshot_cancellable;
use nokt_ai::vision::stats::{TelemetryInput, compute_telemetry_cancellable};
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::PreviewRequest;
use nokt_raw::LinearImageF16;
use nokt_types::{EditParams, PhotoId};

use crate::ai::queues::{AiBgContext, CompletedTurn, InternalEvent};
use crate::ai::session::{ProposalState, RefineNote};
use crate::ai::settings_util::resolve_profile_secret;
use crate::ai::types::AiProposalVariant;
use crate::decode_queue::CancellationToken;

/// Captured versions used to validate late worker results and proposal applicability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestContext {
    pub photo_id: PhotoId,
    pub workspace_generation: u64,
    pub edit_revision: u64,
    pub source_revision: u64,
    pub proposal_revision: u64,
    pub profile_id: String,
    pub profile_revision: u64,
    pub model_id: String,
}

/// Complete immutable job description for one AI turn (owns `Arc` image/LUT, never copies pixels).
pub(crate) struct PromptJob {
    pub ctx: Arc<AiBgContext>,
    pub request_id: u64,
    pub proposal_id: u64,
    pub session_id: String,
    pub context: RequestContext,
    pub profile: AiProfile,
    pub model_id: String,
    pub capabilities: AiModelCapabilities,
    pub preferred_output_mode: AiOutputMode,
    pub turn_mode: TurnMode,
    pub quick_action: Option<QuickAction>,
    pub(super) reference: Option<Arc<super::reference::PinnedReference>>,
    pub zh: bool,
    pub free_grade: bool,
    pub instruction: String,
    pub start_from_neutral: bool,
    pub enable_refine_review: bool,
    pub base: EditParams,
    pub turn_input: EditParams,
    pub existing_new_masks: Vec<NewMaskDescriptor>,
    pub next_temp_id: u32,
    pub history: Vec<HistoryTurn>,
    pub max_history_turns: u8,
    pub exif_enabled: bool,
    pub photo_path: PathBuf,
    pub image: Arc<LinearImageF16>,
    pub lut: Option<Arc<CubeLut>>,
    pub long_edge: u32,
    pub streaming: bool,
    pub cancel: CancellationToken,
}

struct Prepared {
    telemetry: nokt_ai::vision::TelemetryStats,
    reference: Option<nokt_ai::vision::StyleReference>,
    snapshot: Option<nokt_ai::vision::VisionSnapshot>,
    exif: Option<ExifSummary>,
}

impl PromptJob {
    pub fn run(self) {
        let request_id = self.request_id;
        let protocol = self.profile.protocol;
        let model_id = self.model_id.clone();
        let ctx = Arc::clone(&self.ctx);
        let result = self.run_inner().map(Box::new);
        if let Err(ref err) = result
            && !matches!(err, AiError::Cancelled)
        {
            tracing::warn!(
                request_id,
                protocol = ?protocol,
                model = %model_id,
                category = err.category(),
                error = %err,
                "AI grading request failed"
            );
        }
        ctx.sink
            .push(InternalEvent::Finished { request_id, result });
    }

    fn prepare(&self, cancel_handle: &CancelFn) -> Result<Prepared, AiError> {
        let Self {
            ctx,
            image,
            turn_input,
            turn_mode,
            reference,
            lut,
            long_edge,
            exif_enabled,
            photo_path,
            ..
        } = self;
        let include_vision = turn_mode.includes_vision();
        let lut_ref = lut.as_deref();
        let telemetry = compute_telemetry_cancellable(
            &TelemetryInput {
                dimensions: image.dimensions,
                working_space: image.working_space,
                pixels: &image.pixels,
                params: turn_input,
                lut: lut_ref,
                include_luma_grid: include_vision,
            },
            ctx.peak.get(image, turn_input),
            &**cancel_handle,
        )?;
        ctx.peak
            .store(image, turn_input, telemetry.peak_ev_relative_to_1_0);
        let reference = reference
            .as_ref()
            .filter(|_| *turn_mode == TurnMode::GradeWithVision)
            .map(|r| {
                nokt_ai::vision::StyleReference::render(&r.preview(*long_edge), &**cancel_handle)
            })
            .transpose()?;
        let snapshot = if include_vision {
            let preview = PreviewRequest {
                dimensions: image.dimensions,
                working_space: image.working_space,
                pixels: &image.pixels,
                params: turn_input,
                lut: lut_ref,
                max_long_edge: *long_edge,
            };
            Some(match &reference {
                Some(r) => nokt_ai::vision::render_pair(&preview, r, &**cancel_handle)?,
                None => {
                    render_snapshot_cancellable(&preview, SNAPSHOT_JPEG_QUALITY, &**cancel_handle)?
                }
            })
        } else {
            None
        };
        let exif = if *exif_enabled {
            read_exif_summary(photo_path)
        } else {
            None
        };
        Ok(Prepared {
            telemetry,
            reference,
            snapshot,
            exif,
        })
    }

    fn run_inner(self) -> Result<CompletedTurn, AiError> {
        let token = self.cancel.clone();
        let cancel_handle: CancelFn = Arc::new(move || token.is_cancelled());
        let timeout =
            Duration::from_secs(u64::from(self.profile.timeout_for(&self.model_id).max(1)));
        let deadline = Instant::now() + timeout;
        if self.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let secret = resolve_profile_secret(&self.profile, &self.ctx.secrets)?;
        let Prepared {
            telemetry,
            reference,
            snapshot,
            exif,
        } = self.prepare(&cancel_handle)?;
        let request_id = self.request_id;
        let PromptJob {
            ctx,
            proposal_id,
            session_id,
            profile,
            model_id,
            capabilities,
            preferred_output_mode,
            turn_mode,
            quick_action,
            zh,
            free_grade,
            instruction,
            start_from_neutral,
            enable_refine_review,
            base,
            turn_input,
            existing_new_masks,
            next_temp_id,
            history,
            max_history_turns,
            image,
            lut,
            long_edge,
            streaming,
            cancel,
            context,
            ..
        } = self;
        let lut_ref = lut.as_deref();
        let aliases: Vec<String> = existing_new_masks.iter().map(|m| m.alias.clone()).collect();

        let studio = free_grade
            && enable_refine_review
            && matches!(
                preferred_output_mode,
                AiOutputMode::Auto | AiOutputMode::PlainJsonText | AiOutputMode::JsonMode
            );
        let mut developed = None;
        let mut intents = Default::default();
        let response = {
            let sink = Arc::clone(&ctx.sink);
            let mut on_delta = move |text: &str| {
                sink.push(InternalEvent::StreamDelta {
                    request_id,
                    text: text.to_owned(),
                });
            };
            let sink_status = Arc::clone(&ctx.sink);
            let mut on_status = move |status: TurnStatus| {
                sink_status.push(InternalEvent::Phase {
                    request_id,
                    phase: crate::ai::queues::InternalEvent::phase_from_status(status),
                });
            };
            let mut request = TurnRequest {
                profile: &profile,
                model_id: &model_id,
                secret: secret.as_ref(),
                session_id: Some(&session_id),
                instruction: &instruction,
                quick_action,
                mode: turn_mode,
                start_from_neutral,
                telemetry: Some(&telemetry),
                current_params: &turn_input,
                exif: exif.as_ref(),
                history: &history,
                editable_mask_aliases: &aliases,
                max_history_turns,
                style_reference: reference.as_ref().map(|r| r.stats()),
                image_jpeg: snapshot.as_ref().map(|s| s.jpeg.as_slice()),
                preferred_output_mode,
                capabilities: &capabilities,
                streaming,
                deadline,
                transport: ctx.transport.as_ref(),
                cancel: &cancel_handle,
                on_delta: &mut on_delta,
                on_status: &mut on_status,
            };
            if studio {
                let mut prints = nokt_ai::engine::studio::develop(
                    &mut request,
                    &PreviewRequest {
                        dimensions: image.dimensions,
                        working_space: image.working_space,
                        pixels: &image.pixels,
                        params: &turn_input,
                        lut: lut_ref,
                        max_long_edge: long_edge,
                    },
                )?;
                developed = Some(prints.base);
                intents = prints.intents;
                prints.response.usage =
                    super::refinement::merge_usage(prints.study_usage, prints.response.usage);
                prints.response
            } else if enable_refine_review {
                send_candidates(&mut request)?
            } else {
                send_turn(&mut request)?
            }
        };

        let explanation = response.reply.explanation.clone();
        let usage = response.usage.clone();
        let output_mode_used = response.output_mode_used;
        tracing::info!(
            request_id,
            protocol = ?profile.protocol,
            model = %model_id,
            output_mode = ?output_mode_used,
            from_tool = response.from_tool,
            has_patch = response.reply.patch.is_some(),
            "AI turn completed"
        );
        if turn_mode.is_diagnose() || response.reply.patch.is_none() {
            return Ok(CompletedTurn {
                explanation,
                proposal: None,
            });
        }
        let mut baseline = None;
        let (initial, alternatives) = CandidateBuilder {
            image: &image,
            turn_input: developed.as_ref().unwrap_or(&turn_input),
            existing_new_masks: &existing_new_masks,
            next_temp_id,
            base: &base,
            lut_ref,
            cancel_handle: &cancel_handle,
        }
        .build(&response, &mut baseline)?;
        if initial.outcome.target.approx_eq(&base, 1e-4) {
            return Ok(CompletedTurn {
                explanation,
                proposal: None,
            });
        }
        let mut proposal = ProposalState {
            id: proposal_id,
            base,
            initial,
            alternatives,
            refined: None,
            active_variant: AiProposalVariant::Initial,
            strength: 1.0,
            preview_enabled: true,
            stale: false,
            usage,
            refine_note: None,
            source_revision: context.source_revision,
            edit_revision: context.edit_revision,
        };
        if enable_refine_review {
            ctx.sink.push(InternalEvent::InitialReady {
                request_id,
                proposal: Box::new(proposal.clone()),
            });
            match run_refinement(
                &ctx,
                RefineInput {
                    profile: &profile,
                    model_id: &model_id,
                    secret: secret.as_ref(),
                    session_id: &session_id,
                    capabilities: &capabilities,
                    first: &response,
                    reference: reference.as_ref(),
                    original: &instruction,
                    quick_action,
                    zh,
                    creative: developed.as_ref().map(|base| (base, &intents)),
                    existing_masks: &existing_new_masks,
                    next_temp_id,
                    before: &turn_input,
                    peak: telemetry.peak_ev_relative_to_1_0,
                    initial: &proposal.initial,
                    alternatives: proposal.alternatives.as_deref(),
                    baseline: &mut baseline,
                    turn_mode,
                    base: &proposal.base,
                    history: &history,
                    max_history_turns,
                    exif: exif.as_ref(),
                    image: &image,
                    lut: lut_ref,
                    long_edge,
                    streaming,
                    deadline,
                    cancel_handle: &cancel_handle,
                    cancel: &cancel,
                    request_id,
                },
            ) {
                Ok(Some(refined)) => refined.install(&mut proposal),
                Ok(None) => proposal.refine_note = Some(RefineNote::NoChanges),
                Err(RefineFailure::Cancelled) => return Err(AiError::Cancelled),
                Err(RefineFailure::Note(note)) => proposal.refine_note = Some(note),
            }
        }
        let explanation = proposal.active_explanation().to_owned();
        Ok(CompletedTurn {
            explanation,
            proposal: Some(proposal),
        })
    }
}

fn read_exif_summary(path: &std::path::Path) -> Option<ExifSummary> {
    let metadata = nokt_raw::read_exif_metadata(path).ok()?;
    let summary = ExifSummary {
        iso: metadata.iso,
        shutter_sec: metadata.exposure_time_sec,
        aperture: metadata.aperture_f_number,
        focal_length_mm: metadata.focal_length_mm,
    };
    (!summary.is_empty()).then_some(summary)
}
