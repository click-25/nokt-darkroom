//! Dedicated lazy background worker queue executing `Nokt Grade v0.8 MAX` ONNX inference.
//!
//! Strictly UI-free and `wgpu`-free: borrows `Arc<LinearImageF16>` on a single dedicated thread,
//! renders 384px CPU reference previews via `nokt-color::preview_transform` (zero GPU readback),
//! runs `NoktGradeEngine`, and emits standard `ProposalState` results to L4.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use nokt_ai::error::AiError;
use nokt_ai::grade::engine::{GradeJobInput, NoktGradeEngine};
use nokt_ai::grade::{GradeLightMode, GradeOutput, GradeSlot};
use nokt_ai::patch::PatchOutcome;
use nokt_ai::transport::CancelFn;
use nokt_color::lut::CubeLut;
use nokt_color::preview_transform::{PreviewRequest, render_preview_cancellable};
use nokt_raw::LinearImageF16;
use nokt_types::{EditParams, PhotoId};

use crate::ai::local_worker::{LocalJob, LocalQueue};
use crate::ai::prompt_worker::RequestContext;
use crate::ai::queues::{AiBgContext, CompletedTurn, InternalEvent};
use crate::ai::reference::PinnedReference;
use crate::ai::session::{Candidate, ProposalState};
use crate::ai::types::{AiProposalVariant, AiRequestPhase, LocalGradeMetaView};
use crate::decode_queue::CancellationToken;

const GRADE_PREVIEW_EDGE: u32 = 384;

/// Complete immutable job executed on the dedicated `nokt-grade-v08` worker thread.
pub(crate) struct LocalGradeJob {
    pub ctx: Arc<AiBgContext>,
    pub request_id: u64,
    pub proposal_id: u64,
    pub context: RequestContext,
    pub base: EditParams,
    pub next_mask_id: u32,
    pub is_raw: bool,
    pub image: Arc<LinearImageF16>,
    pub lut: Option<Arc<CubeLut>>,
    pub(super) reference: Option<Arc<PinnedReference>>,
    pub reference_revision: u64,
    pub slot: GradeSlot,
    pub use_reference: bool,
    pub light_mode: GradeLightMode,
    pub light_strength: f32,
    pub zh: bool,
    pub cancel: CancellationToken,
}

pub(crate) type LocalGradeQueue = LocalQueue<LocalGradeJob>;

impl LocalJob for LocalGradeJob {
    type Engine = Option<(u64, NoktGradeEngine)>;
    const WORKER_NAME: &'static str = "nokt-grade-v08";

    fn cancel(self) {
        self.cancel.cancel();
    }

    fn fail(self, error: AiError) {
        self.ctx.sink.push(InternalEvent::Finished {
            request_id: self.request_id,
            result: Err(error),
        });
    }

    fn run(self, engine_slot: &mut Self::Engine) {
        let request_id = self.request_id;
        let ctx = Arc::clone(&self.ctx);
        let outcome = self.run_inner(engine_slot);
        match outcome {
            Ok((turn, meta)) => {
                ctx.sink
                    .push(InternalEvent::LocalGradeMeta { request_id, meta });
                ctx.sink.push(InternalEvent::Finished {
                    request_id,
                    result: Ok(Box::new(turn)),
                });
            }
            Err(err) => {
                if !matches!(err, AiError::Cancelled) {
                    tracing::warn!(request_id, error = %err, "Nokt Grade v0.8 inference failed");
                }
                ctx.sink.push(InternalEvent::Finished {
                    request_id,
                    result: Err(err),
                });
            }
        }
    }
}

impl LocalGradeJob {
    fn run_inner(
        self,
        engine_slot: &mut Option<(u64, NoktGradeEngine)>,
    ) -> Result<(CompletedTurn, LocalGradeMetaView), AiError> {
        let token = self.cancel.clone();
        let cancel_fn: CancelFn = Arc::new(move || token.is_cancelled());
        if cancel_fn() {
            return Err(AiError::Cancelled);
        }

        let current_epoch = nokt_ai::onnx::model_epoch();
        if engine_slot
            .as_ref()
            .is_some_and(|(loaded_epoch, _)| *loaded_epoch != current_epoch)
        {
            *engine_slot = None;
        }
        if engine_slot.is_none() {
            self.ctx.sink.push(InternalEvent::Phase {
                request_id: self.request_id,
                phase: AiRequestPhase::Connecting,
            });
            let loaded = NoktGradeEngine::load_default()?;
            *engine_slot = Some((current_epoch, loaded));
        }
        if cancel_fn() {
            return Err(AiError::Cancelled);
        }

        self.ctx.sink.push(InternalEvent::Phase {
            request_id: self.request_id,
            phase: AiRequestPhase::Generating,
        });

        let neutral_params = neutral_grading_view(&self.base);
        let neutral_preview = render_preview_cancellable(
            &PreviewRequest {
                dimensions: self.image.dimensions,
                working_space: self.image.working_space,
                pixels: &self.image.pixels,
                params: &neutral_params,
                lut: None,
                max_long_edge: GRADE_PREVIEW_EDGE,
            },
            &*cancel_fn,
        )
        .map_err(|e| match e {
            nokt_color::preview_transform::PreviewError::Cancelled => AiError::Cancelled,
            other => AiError::Io(format!("preview render failed: {other}")),
        })?;

        let ref_rendered = if self.use_reference
            && let Some(pinned) = self.reference.as_ref()
        {
            let prev = render_preview_cancellable(&pinned.preview(GRADE_PREVIEW_EDGE), &*cancel_fn)
                .map_err(|e| match e {
                    nokt_color::preview_transform::PreviewError::Cancelled => AiError::Cancelled,
                    other => AiError::Io(format!("reference preview failed: {other}")),
                })?;
            let ref_key = hash_reference_key(self.reference_revision, &pinned.name);
            Some((
                ref_key,
                prev.rgb8,
                prev.dimensions.width as usize,
                prev.dimensions.height as usize,
            ))
        } else {
            None
        };

        let cache_key = hash_photo_cache_key(
            self.context.photo_id,
            self.context.source_revision,
            &neutral_params,
        );
        let has_camera_match = self
            .base
            .camera_match
            .as_ref()
            .is_some_and(|m| m.is_valid());
        let aspect = neutral_preview.dimensions.width as f32
            / neutral_preview.dimensions.height.max(1) as f32;

        let engine = engine_slot
            .as_mut()
            .map(|(_, engine)| engine)
            .ok_or_else(|| AiError::Config("Nokt Grade v0.8 engine unavailable".into()))?;

        let image_ref = &self.image;
        let lut_ref = self.lut.as_deref();
        let ref_tuple = ref_rendered
            .as_ref()
            .map(|(k, buf, w, h)| (*k, buf.as_slice(), *w, *h));

        let input = GradeJobInput {
            cache_key,
            neutral_rgb8: &neutral_preview.rgb8,
            neutral_w: neutral_preview.dimensions.width as usize,
            neutral_h: neutral_preview.dimensions.height as usize,
            base_params: &self.base,
            next_mask_id: self.next_mask_id,
            is_raw: self.is_raw,
            has_camera_match,
            aspect,
            slot: self.slot,
            use_reference: self.use_reference && ref_tuple.is_some(),
            reference: ref_tuple,
            light_mode: self.light_mode,
            light_strength: self.light_strength,
            zh: self.zh,
        };

        let output = match engine.run_grade(&input, &cancel_fn, |post_global_params| {
            let post = render_preview_cancellable(
                &PreviewRequest {
                    dimensions: image_ref.dimensions,
                    working_space: image_ref.working_space,
                    pixels: &image_ref.pixels,
                    params: post_global_params,
                    lut: lut_ref,
                    max_long_edge: GRADE_PREVIEW_EDGE,
                },
                &*cancel_fn,
            )
            .map_err(|e| match e {
                nokt_color::preview_transform::PreviewError::Cancelled => AiError::Cancelled,
                other => AiError::Io(format!("post-global preview failed: {other}")),
            })?;
            Ok((
                post.rgb8,
                post.dimensions.width as usize,
                post.dimensions.height as usize,
            ))
        }) {
            Ok(out) => out,
            Err(err) => {
                if !matches!(err, AiError::Cancelled) {
                    // Drop potentially broken session and switch to CPU fallback for clean retry.
                    *engine_slot = None;
                    nokt_ai::onnx::activate_cpu_fallback();
                }
                return Err(err);
            }
        };

        let explanation = format_grade_explanation(
            self.slot,
            self.use_reference && ref_rendered.is_some(),
            self.light_mode,
            &output,
            self.zh,
        );
        let meta = LocalGradeMetaView {
            route_tag: output.route_tag.clone(),
            discretion: output.discretion,
            effective_light_strength: output.effective_light_strength,
            active_masks: output.active_masks,
            backend: output.backend.clone(),
            elapsed_ms: output.elapsed_ms,
            cache_hit: output.cache_hit,
        };

        let candidate = Candidate {
            outcome: PatchOutcome {
                target: output.target,
                new_masks: output.new_masks,
                next_temp_id: output.next_temp_id,
                clamped_fields: Vec::new(),
                curve_replaced: false,
            },
            quality: Vec::new(),
            explanation: explanation.clone(),
        };
        let proposal = ProposalState {
            id: self.proposal_id,
            base: self.base,
            initial: candidate,
            alternatives: None,
            refined: None,
            active_variant: AiProposalVariant::Initial,
            strength: 1.0,
            preview_enabled: true,
            stale: false,
            usage: None,
            refine_note: None,
            source_revision: self.context.source_revision,
            edit_revision: self.context.edit_revision,
        };

        Ok((
            CompletedTurn {
                explanation,
                proposal: Some(proposal),
            },
            meta,
        ))
    }
}

fn neutral_grading_view(base: &EditParams) -> EditParams {
    let mut neutral = EditParams::neutral_with_as_shot(base.reference_temperature);
    neutral.calibration = base.calibration;
    neutral.profile = base.profile;
    neutral.camera_match = base.camera_match;
    neutral.geometry = base.geometry;
    neutral.crop = base.crop;
    neutral.optics = base.optics;
    neutral.clamped()
}

fn hash_photo_cache_key(photo_id: PhotoId, source_rev: u64, neutral: &EditParams) -> u64 {
    let mut h = DefaultHasher::new();
    photo_id.as_u64().hash(&mut h);
    source_rev.hash(&mut h);
    neutral.reference_temperature.to_bits().hash(&mut h);
    (neutral.calibration as u8).hash(&mut h);
    (neutral.profile as u8).hash(&mut h);
    for c in neutral.crop {
        c.to_bits().hash(&mut h);
    }
    neutral.geometry.turns.hash(&mut h);
    neutral.geometry.flip_x.hash(&mut h);
    neutral.geometry.flip_y.hash(&mut h);
    neutral.geometry.angle.to_bits().hash(&mut h);
    h.finish()
}

fn hash_reference_key(ref_rev: u64, name: &str) -> u64 {
    let mut h = DefaultHasher::new();
    0xA5A5_5A5A_u64.hash(&mut h);
    ref_rev.hash(&mut h);
    name.hash(&mut h);
    h.finish()
}

fn format_grade_explanation(
    slot: GradeSlot,
    used_reference: bool,
    light_mode: GradeLightMode,
    out: &GradeOutput,
    zh: bool,
) -> String {
    let style_name = if used_reference {
        if zh {
            "参考图跨图仿色"
        } else {
            "Reference Style Match"
        }
    } else {
        slot.label(zh)
    };
    let route_desc = match out.route_tag.as_str() {
        "v08_raw_slot0_global" => {
            if zh {
                "v0.8 真 RAW 全局"
            } else {
                "v0.8 True-RAW global"
            }
        }
        "v07_dark_global" => {
            if zh {
                "暗调艺术全局"
            } else {
                "Low-key artistic global"
            }
        }
        "v07_transfer" => {
            if zh {
                "4 头空间交叉注意力仿色"
            } else {
                "4-head spatial cross-attention"
            }
        }
        _ => {
            if zh {
                "零遗忘大师流派"
            } else {
                "Zero-forgetting style slot"
            }
        }
    };
    let light_desc = if light_mode == GradeLightMode::Off {
        if zh {
            "局部蒙版已关闭".to_owned()
        } else {
            "Local masks off".to_owned()
        }
    } else if out.active_masks == 0 {
        if zh {
            format!("酌情静默（{:.2} · 0 蒙版）", out.discretion)
        } else {
            format!("Discreet silence ({:.2} · 0 masks)", out.discretion)
        }
    } else if zh {
        format!(
            "局部塑光 {:.2} · {} 个可编辑蒙版",
            out.effective_light_strength, out.active_masks
        )
    } else {
        format!(
            "Local light {:.2} · {} editable masks",
            out.effective_light_strength, out.active_masks
        )
    };
    if zh {
        format!(
            "{style_name} · {route_desc} · {light_desc}（{} · {}ms）",
            out.backend, out.elapsed_ms
        )
    } else {
        format!(
            "{style_name} · {route_desc} · {light_desc} ({} · {}ms)",
            out.backend, out.elapsed_ms
        )
    }
}
