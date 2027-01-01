//! Read-only AI session view, proposal view and outbound preview assembly for L5.

use nokt_ai::quality::QualityHint;
use nokt_types::{CompareBaseline, CompareMode, PhotoId};

use crate::AppState;
use crate::ai::diff::{build_diffs, localize_quality_hints};
use crate::ai::session::{ProposalState, localize_refine_note};
use crate::ai::settings_api::validate_runtime_fields;
use crate::ai::types::{
    AiMessageView, AiOutboundPreview, AiProposalView, AiQualityHint, AiRequestPhase, AiSendBlocker,
    AiSessionView, AiTurnMode,
};

fn proposal_is_stale(state: &AppState, proposal: &ProposalState, photo_id: PhotoId) -> bool {
    proposal.stale
        || proposal.source_revision != state.ai.source_revision(photo_id)
        || proposal.edit_revision != state.ai.edit_revision(photo_id)
}

fn build_proposal_view(
    state: &AppState,
    proposal: &ProposalState,
    photo_id: PhotoId,
    zh: bool,
) -> AiProposalView {
    let stale = proposal_is_stale(state, proposal, photo_id);
    let live = &state.live_params;
    let effective = if stale {
        live.clone()
    } else {
        proposal.effective(live)
    };
    let target = proposal.active_target();
    let (descriptors, _) = proposal.active_descriptors();
    let clamped = proposal.active_clamped_fields();
    let (mut primary, mut all) = if stale {
        (Vec::new(), Vec::new())
    } else {
        build_diffs(&proposal.base, &effective, descriptors, clamped, zh)
    };
    if !stale && proposal.active_curve_replaced() {
        for diff in all.iter_mut().chain(primary.iter_mut()) {
            if diff.key == "master_curve" || diff.key == "tone_curve" {
                diff.is_curve_replacement = true;
            }
        }
    }
    let has_diff = !stale && !proposal.base.approx_eq(&effective, 1e-4);
    let quality: &[QualityHint] = if stale {
        &[]
    } else {
        proposal.active_quality()
    };
    let quality_hints: Vec<AiQualityHint> = localize_quality_hints(quality, zh);
    let refine_status_note = proposal
        .refine_note
        .as_ref()
        .map(|note| localize_refine_note(note, zh));
    let usage_summary = proposal.usage.as_ref().and_then(|usage| usage.summary(zh));
    AiProposalView {
        id: proposal.id,
        strength: proposal.strength,
        preview_enabled: proposal.preview_enabled && !stale,
        is_stale: stale,
        can_apply: !stale && proposal.preview_enabled && has_diff,
        can_save_snapshot: !stale && has_diff,
        has_effective_diff: has_diff,
        monochrome_switches_at_half: proposal.base.monochrome != target.monochrome,
        active_variant: proposal.active_variant,
        has_refined_variant: proposal.has_refined_variant(),
        has_alternatives: proposal.alternatives.is_some(),
        refine_status_note,
        primary_diffs: std::mem::take(&mut primary),
        all_diffs: std::mem::take(&mut all),
        quality_hints,
        usage_summary,
        explanation: proposal.active_explanation().to_owned(),
    }
}

fn confirmed_remote(
    state: &AppState,
    profile_id: &str,
    endpoint: &nokt_ai::endpoint::EndpointInfo,
) -> bool {
    state
        .ai
        .confirmed_remote_vision
        .contains(&(profile_id.to_owned(), endpoint.normalized.clone()))
}

impl AppState {
    /// Builds the complete read-only UI view of the current photo's AI session.
    #[must_use]
    pub fn ai_session_view(&self) -> AiSessionView {
        let zh = self.locale == nokt_types::UiLocale::ZhCn;
        let photo_id = self.active_entry().map(|e| e.id);
        let blocker = self.ai_send_blocker();
        let profile = self.ai_active_profile();
        let model_id = profile.as_ref().and_then(Self::ai_active_model);
        let profile_view = profile.as_ref().and_then(|profile| {
            self.ai
                .settings_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.profile(&profile.id))
        });
        let endpoint = profile.as_ref().and_then(|profile| {
            validate_runtime_fields(
                profile.protocol,
                &profile.base_url,
                profile.endpoint_mode,
                &profile.route,
                profile.auth,
                &profile.custom_header_name,
            )
            .ok()
        });
        let endpoint_class = endpoint.as_ref().map(|info| info.class);
        let target_host = endpoint
            .as_ref()
            .map(|info| info.host.clone())
            .unwrap_or_default();
        let capabilities = match (profile.as_ref(), model_id.as_deref()) {
            (Some(profile), Some(model)) => self.ai_effective_capabilities(profile, model),
            _ => Default::default(),
        };
        let vision_usable = capabilities.vision.is_usable() && capabilities.image_limit != Some(0);
        let text_usable = capabilities.text.is_usable();
        let key = self.ai_current_session_key();
        let session = key.as_ref().and_then(|key| self.ai.sessions.get(key));
        let (
            phase,
            streaming_text,
            messages,
            proposal_view,
            can_restore_previous,
            needs_followup_choice,
            has_session,
        ) = match session {
            Some(session) => {
                let messages: Vec<AiMessageView> = session.messages.clone();
                let proposal_view = match (&session.active_proposal, photo_id) {
                    (Some(proposal), Some(photo_id)) => {
                        Some(build_proposal_view(self, proposal, photo_id, zh))
                    }
                    _ => None,
                };
                let active_usable = session
                    .active_proposal
                    .as_ref()
                    .filter(|p| photo_id.is_some_and(|id| !proposal_is_stale(self, p, id)));
                let needs_followup = active_usable.is_some_and(|p| {
                    !p.preview_enabled
                        || (self.compare_mode != CompareMode::After
                            && self.compare_baseline == CompareBaseline::Original)
                });
                let can_restore = session.previous_proposal.as_ref().is_some_and(|previous| {
                    photo_id.is_some_and(|id| !proposal_is_stale(self, previous, id))
                });
                let has_session = !messages.is_empty()
                    || session.active_proposal.is_some()
                    || session.phase.is_busy();
                (
                    session.phase.clone(),
                    session.streaming_text.clone(),
                    messages,
                    proposal_view,
                    can_restore,
                    needs_followup,
                    has_session,
                )
            }
            None => (
                AiRequestPhase::Idle,
                String::new(),
                Vec::new(),
                None,
                false,
                false,
                false,
            ),
        };
        let needs_remote_vision_confirmation = match (&profile, &endpoint, profile_view) {
            (Some(profile), Some(info), Some(_))
                if info.class == nokt_ai::endpoint::AiEndpointClass::RemoteEndpoint =>
            {
                !confirmed_remote(self, &profile.id, info)
            }
            _ => false,
        };
        AiSessionView {
            photo_id,
            profile_id: profile.as_ref().map(|p| p.id.clone()),
            profile_name: profile.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
            model_id,
            endpoint_class,
            target_host,
            is_busy: phase.is_busy(),
            phase,
            streaming_text,
            quick_actions_visible: messages.is_empty() && proposal_view.is_none(),
            messages,
            proposal: proposal_view,
            can_restore_previous,
            needs_followup_choice,
            needs_remote_vision_confirmation,
            send_blocker: blocker,
            has_session,
            configured: profile_view.is_some() && profile.is_some(),
            vision_usable,
            text_usable,
        }
    }

    /// Previews exactly what a send would transmit (data classes, size, EXIF, host, refine).
    #[must_use]
    pub fn preview_ai_outbound(
        &self,
        mode: AiTurnMode,
        start_from_neutral: bool,
        enable_refine_review: bool,
    ) -> AiOutboundPreview {
        let zh = self.locale == nokt_types::UiLocale::ZhCn;
        let blocker = self.ai_send_blocker();
        let profile = self.ai_active_profile();
        let model_id = profile.as_ref().and_then(Self::ai_active_model);
        let global = self
            .ai
            .settings_snapshot
            .as_ref()
            .map(|snapshot| snapshot.global.clone())
            .unwrap_or_default();
        let endpoint = profile.as_ref().and_then(|profile| {
            validate_runtime_fields(
                profile.protocol,
                &profile.base_url,
                profile.endpoint_mode,
                &profile.route,
                profile.auth,
                &profile.custom_header_name,
            )
            .ok()
        });
        let endpoint_class = endpoint.as_ref().map(|info| info.class);
        let target_host = endpoint
            .as_ref()
            .map(|info| info.host.clone())
            .unwrap_or_default();
        let includes_image = mode.includes_vision();
        let capabilities = match (profile.as_ref(), model_id.as_deref()) {
            (Some(profile), Some(model)) => self.ai_effective_capabilities(profile, model),
            _ => Default::default(),
        };
        let long_edge = profile
            .as_ref()
            .and_then(|profile| {
                model_id.as_deref().map(|model| {
                    profile
                        .model(model)
                        .and_then(|m| m.max_image_long_edge)
                        .or(capabilities.image_max_edge)
                        .unwrap_or(global.snapshot_long_edge)
                        .clamp(128, 2048)
                })
            })
            .unwrap_or(global.snapshot_long_edge);
        let image_dimensions = if includes_image {
            self.active_entry()
                .map(|e| e.id)
                .and_then(|id| self.preview_cache.peek(&id))
                .map(|image| image.dimensions)
        } else {
            None
        };
        let reference_name = self.reference_for(mode).map(|r| r.name.clone());
        let needs_confirmation = includes_image
            && endpoint_class == Some(nokt_ai::endpoint::AiEndpointClass::RemoteEndpoint)
            && profile.as_ref().is_some_and(|profile| {
                endpoint.as_ref().is_some_and(|info| {
                    reference_name.is_some() || !confirmed_remote(self, &profile.id, info)
                })
            });
        let blocker = blocker.or_else(|| {
            if includes_image && !capabilities.vision.is_usable() {
                Some(AiSendBlocker::InvalidEndpoint(if zh {
                    "当前模型标记为不支持视觉，请改用仅数据模式。".into()
                } else {
                    "This model is marked as not supporting vision; use telemetry-only mode.".into()
                }))
            } else {
                None
            }
        });
        AiOutboundPreview {
            endpoint_class,
            target_host,
            profile_id: profile.as_ref().map(|p| p.id.clone()),
            profile_name: profile.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
            model_id,
            mode,
            includes_image,
            reference_name,
            image_dimensions,
            snapshot_long_edge: long_edge,
            includes_exif: global.exif_enabled,
            includes_refine_review: enable_refine_review && !mode.is_diagnose(),
            start_from_neutral,
            needs_remote_vision_confirmation: needs_confirmation,
            blocker,
        }
    }
}
