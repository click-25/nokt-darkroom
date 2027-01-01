//! Resolve the effective baseline, privacy choices and model for an immutable send.
use super::{
    AiActionError, AiQuickAction, AiSendRequest, AiTurnMode, session::SessionKey,
    settings_api::validate_runtime_fields,
};
use crate::AppState;
use crate::ai::settings_util::localize_ai_error;
use nokt_ai::{
    config::{AiModelCapabilities, AiProfile},
    endpoint::{AiEndpointClass, EndpointInfo},
    patch::NewMaskDescriptor,
    prompt::HistoryTurn,
};
use nokt_types::{CompareBaseline, CompareMode, EditParams, ToneCurveParams};
use std::sync::Arc;
/// Resets only open global fields, preserving As-Shot reference and protected fields/masks.
#[must_use]
pub(crate) fn reset_open_fields(params: &EditParams) -> EditParams {
    EditParams {
        // Open fields reset to neutral.
        temperature: params.reference_temperature,
        tint: 0.0,
        exposure: 0.0,
        contrast: 0.0,
        highlights: 0.0,
        shadows: 0.0,
        whites: 0.0,
        blacks: 0.0,
        vibrance: 0.0,
        saturation: 0.0,
        monochrome: false,
        tone_curve: ToneCurveParams::identity(),
        master_curve: Vec::new(),
        hsl: nokt_types::HslParams::neutral(),
        split_toning: nokt_types::SplitToningParams::neutral(),
        vignette: 0.0,
        // Protected fields and original masks stay untouched.
        channels: params.channels.clone(),
        vignette_shape: params.vignette_shape,
        grain: params.grain,
        defringe: params.defringe,
        repairs: params.repairs.clone(),
        detail: params.detail,
        optics: params.optics,
        geometry: params.geometry,
        crop: params.crop,
        pending_reference: params.pending_reference,
        calibration: params.calibration,
        profile: params.profile,
        camera_match: params.camera_match,
        reference_temperature: params.reference_temperature,
        masks: params.masks.clone(),
        lut_path: params.lut_path.clone(),
        lut_intensity: params.lut_intensity,
    }
    .clamped()
}

fn normalized_mode(request: &AiSendRequest) -> AiTurnMode {
    if request.quick_action == Some(AiQuickAction::DiagnoseOnly) {
        if request.mode.includes_vision() {
            AiTurnMode::DiagnoseWithVision
        } else {
            AiTurnMode::DiagnoseTelemetryOnly
        }
    } else {
        request.mode
    }
}

fn effective_user_text(request: &AiSendRequest) -> Result<String, AiActionError> {
    let instruction = request.instruction.trim();
    let count = instruction.chars().count();
    if count > 4000 {
        return Err(AiActionError::InstructionTooLong);
    }
    match (request.quick_action, instruction.is_empty()) {
        (Some(action), true) => Ok(action.instruction().to_owned()),
        (Some(action), false) => Ok(format!("{}\n\n{}", action.instruction(), instruction)),
        (None, false) => Ok(instruction.to_owned()),
        (None, true) => Err(AiActionError::EmptyInstruction),
    }
}

pub(crate) struct SendPlan {
    pub(super) reference: Option<Arc<super::reference::PinnedReference>>,
    pub session_key: SessionKey,
    pub profile: AiProfile,
    pub model_id: String,
    pub capabilities: AiModelCapabilities,
    pub mode: AiTurnMode,
    pub quick_action: Option<AiQuickAction>,
    pub free_grade: bool,
    pub instruction: String,
    pub start_from_neutral: bool,
    pub enable_refine_review: bool,
    pub base: EditParams,
    pub turn_input: EditParams,
    pub existing_masks: Vec<NewMaskDescriptor>,
    pub next_temp_id: u32,
    pub history: Vec<HistoryTurn>,
    pub long_edge: u32,
    pub exif_enabled: bool,
    pub photo_path: std::path::PathBuf,
    pub user_text: String,
    pub endpoint: EndpointInfo,
}

fn proposal_revisions_match(
    state: &AppState,
    proposal: &crate::ai::session::ProposalState,
    photo_id: nokt_types::PhotoId,
) -> bool {
    !proposal.stale
        && proposal.source_revision == state.ai.source_revision(photo_id)
        && proposal.edit_revision == state.ai.edit_revision(photo_id)
}

impl AppState {
    pub(super) fn plan_send(
        &self,
        profile: &AiProfile,
        model_id: &str,
        capabilities: &AiModelCapabilities,
        request: &AiSendRequest,
        session_key: SessionKey,
    ) -> Result<SendPlan, AiActionError> {
        let zh = self.locale == nokt_types::UiLocale::ZhCn;
        let endpoint = validate_runtime_fields(
            profile.protocol,
            &profile.base_url,
            profile.endpoint_mode,
            &profile.route,
            profile.auth,
            &profile.custom_header_name,
        )
        .map_err(|err| AiActionError::Endpoint(localize_ai_error(&err, zh)))?;
        let mode = normalized_mode(request);
        let reference = self.reference_for(mode).cloned();
        let (instruction, user_text) = if mode == AiTurnMode::GradeWithVision
            && request.quick_action.is_none()
            && request.instruction.trim().is_empty()
        {
            let brief = super::reference::automatic_brief(zh, reference.is_some());
            (brief, brief.to_owned())
        } else {
            (request.instruction.trim(), effective_user_text(request)?)
        };
        if !capabilities.text.is_usable() {
            return Err(AiActionError::TextUnsupported);
        }
        if mode.includes_vision()
            && (!capabilities.vision.is_usable() || capabilities.image_limit == Some(0))
        {
            return Err(AiActionError::VisionUnsupported);
        }
        let photo = self
            .active_entry()
            .cloned()
            .ok_or(AiActionError::NoActivePhoto)?;
        if photo.id != session_key.photo_id {
            return Err(AiActionError::NoActivePhoto);
        }
        let session = self.ai.sessions.get(&session_key);
        let usable_proposal = session
            .and_then(|s| s.active_proposal.as_ref())
            .filter(|p| proposal_revisions_match(self, p, session_key.photo_id));
        if let Some(proposal) = usable_proposal {
            let needs_choice = !proposal.preview_enabled
                || (self.compare_mode != CompareMode::After
                    && self.compare_baseline == CompareBaseline::Original);
            if needs_choice && request.followup_base.is_none() && !request.start_from_neutral {
                return Err(AiActionError::FollowUpChoiceRequired);
            }
        }
        if mode.includes_vision() && endpoint.class == AiEndpointClass::RemoteEndpoint {
            let confirmed = self
                .ai
                .confirmed_remote_vision
                .contains(&(profile.id.clone(), endpoint.normalized.clone()));
            if (!confirmed || reference.is_some())
                && !request.confirmation.as_ref().is_some_and(|c| c.remote)
            {
                return Err(AiActionError::RemoteVisionConfirmationRequired);
            }
        }
        let committed = self.active_history().current().clone();
        let fresh_temp = self
            .next_mask_id
            .max(
                committed
                    .masks
                    .iter()
                    .map(|m| m.id)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1),
            )
            .max(1);
        let base;
        let turn_input;
        let mut existing_masks = Vec::new();
        let mut next_temp_id = fresh_temp;
        if request.start_from_neutral {
            base = committed.clone();
            turn_input = reset_open_fields(&committed);
        } else {
            match request.followup_base {
                Some(crate::ai::types::AiFollowUpBaseChoice::RestartFromCommitted) => {
                    base = committed.clone();
                    turn_input = committed.clone();
                }
                Some(crate::ai::types::AiFollowUpBaseChoice::ContinueCurrentProposal) => {
                    if let Some(proposal) = usable_proposal {
                        base = proposal.base.clone();
                        turn_input = proposal.blended_effective();
                        let (descriptors, next_id) = proposal.active_descriptors();
                        existing_masks = descriptors.to_vec();
                        next_temp_id = next_id;
                    } else {
                        base = committed.clone();
                        turn_input = committed.clone();
                    }
                }
                None => {
                    if let Some(proposal) = usable_proposal {
                        base = proposal.base.clone();
                        turn_input = proposal.blended_effective();
                        let (descriptors, next_id) = proposal.active_descriptors();
                        existing_masks = descriptors.to_vec();
                        next_temp_id = next_id;
                    } else {
                        base = committed.clone();
                        turn_input = committed.clone();
                    }
                }
            }
        }
        let global = self
            .ai
            .settings_snapshot
            .as_ref()
            .map(|snapshot| snapshot.global.clone())
            .unwrap_or_default();
        let long_edge = profile
            .model(model_id)
            .and_then(|model| model.max_image_long_edge)
            .or(capabilities.image_max_edge)
            .unwrap_or(global.snapshot_long_edge)
            .clamp(128, 2048);
        let mut history = session
            .map(|session| session.history_turns.clone())
            .unwrap_or_default();
        // A manual pick can differ from the first message. Keep chat intact while
        // describing the actual selected baseline to the next vision turn.
        if mode.includes_vision()
            && !request.start_from_neutral
            && !matches!(
                request.followup_base,
                Some(crate::ai::types::AiFollowUpBaseChoice::RestartFromCommitted)
            )
            && let Some(proposal) = usable_proposal
            && proposal.alternatives.is_some()
            && let Some(last) = history.last_mut()
            && session.and_then(|s| s.last_history_proposal) == Some(proposal.id)
        {
            last.assistant = proposal.active_explanation().to_owned();
        }
        Ok(SendPlan {
            session_key,
            profile: profile.clone(),
            model_id: model_id.to_owned(),
            capabilities: capabilities.clone(),
            mode,
            quick_action: request.quick_action,
            reference,
            free_grade: mode == AiTurnMode::GradeWithVision
                && request.quick_action.is_none()
                && request.instruction.trim().is_empty()
                && self.ai.reference.is_none(),
            instruction: instruction.to_owned(),
            start_from_neutral: request.start_from_neutral,
            enable_refine_review: request.enable_refine_review,
            base,
            turn_input,
            existing_masks,
            next_temp_id,
            history,
            long_edge,
            exif_enabled: global.exif_enabled,
            photo_path: photo.path.clone(),
            user_text,
            endpoint,
        })
    }
}
