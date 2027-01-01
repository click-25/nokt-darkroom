//! Dispatch, supersede/cancel, RAW linear wait resume, and stop/clear commands.

use std::sync::Arc;

use nokt_ai::config::AiOutputMode;
use nokt_ai::endpoint::AiEndpointClass;
use nokt_raw::LinearImageF16;

use crate::AppState;
use crate::ai::prompt_worker::{PromptJob, RequestContext};
use crate::ai::queues::{InternalEvent, PromptQueue};
use crate::ai::session::SessionKey;
use crate::ai::state::{ActiveRequest, PendingRequest};
use crate::ai::types::{AiActionError, AiMessageRole, AiRequestPhase, AiSendRequest};
use crate::ai::worker_util::localize_action_error;
use crate::decode_queue::CancellationToken;

use super::plan::SendPlan;
impl AppState {
    /// Sends a prompt for the active photo, waiting for linear RAW decode when necessary.
    pub fn send_ai_prompt(&mut self, request: AiSendRequest) -> Result<u64, AiActionError> {
        if let Some(blocker) = self.ai_send_blocker() {
            return Err(Self::send_blocker_to_action_error(blocker));
        }
        let entry = self
            .active_entry()
            .cloned()
            .ok_or(AiActionError::NoActivePhoto)?;
        let profile = self.ai_active_profile().ok_or(AiActionError::NoProfile)?;
        let model_id = Self::ai_active_model(&profile).ok_or(AiActionError::NoModel)?;
        let capabilities = self.ai_effective_capabilities(&profile, &model_id);
        let session_key = SessionKey {
            photo_id: entry.id,
            profile_id: profile.id.clone(),
            profile_revision: profile.revision,
            model_id: model_id.clone(),
        };
        let plan = self.plan_send(
            &profile,
            &model_id,
            &capabilities,
            &request,
            session_key.clone(),
        )?;
        if let Some(c) = request.confirmation.as_ref() {
            self.check_ai_confirmation(c, &plan)?;
        }
        if plan.reference.is_none()
            && plan.mode.includes_vision()
            && plan.endpoint.class == AiEndpointClass::RemoteEndpoint
        {
            self.ai
                .confirmed_remote_vision
                .insert((profile.id.clone(), plan.endpoint.normalized.clone()));
        }
        self.cancel_inflight_for_config_switch();
        let (request_id, proposal_id) = self.ai.next_request_pair();
        {
            let session = self.ai.sessions.get_or_create(&session_key);
            session.push_message(AiMessageRole::User, plan.user_text.clone(), false);
        }
        let cached = self.preview_cache.peek(&entry.id);
        let Some(image) = cached.filter(|_| self.linear_ready_ids.contains(&entry.id)) else {
            let session = self.ai.sessions.get_or_create(&session_key);
            session.phase = AiRequestPhase::WaitingForLinearRaw;
            session.streaming_text.clear();
            self.ai.pending_request = Some(PendingRequest {
                request_id,
                proposal_id,
                session_key,
                photo_id: entry.id,
                workspace_generation: self.ai.workspace_generation,
                profile_id: profile.id,
                profile_revision: profile.revision,
                model_id,
                manual_revision: self.ai.manual_revision(entry.id),
                settings: self
                    .ai
                    .settings_snapshot
                    .as_ref()
                    .map(|s| s.global.clone())
                    .unwrap_or_default(),
                edge: plan.long_edge,
                request,
            });
            return Ok(request_id);
        };
        self.dispatch_plan(plan, proposal_id, request_id, image);
        Ok(request_id)
    }

    fn dispatch_plan(
        &mut self,
        plan: SendPlan,
        proposal_id: u64,
        request_id: u64,
        image: Arc<LinearImageF16>,
    ) {
        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
        }
        let photo_id = plan.session_key.photo_id;
        let session = self.ai.sessions.get_or_create(&plan.session_key);
        session.phase = AiRequestPhase::Preparing;
        session.streaming_text.clear();
        let proposal_revision = session.proposal_revision;
        let session_id = session.session_id.clone();
        let context = RequestContext {
            photo_id,
            workspace_generation: self.ai.workspace_generation,
            edit_revision: self.ai.edit_revision(photo_id),
            source_revision: self.ai.source_revision(photo_id),
            proposal_revision,
            profile_id: plan.profile.id.clone(),
            profile_revision: plan.profile.revision,
            model_id: plan.model_id.clone(),
        };
        let global = self
            .ai
            .settings_snapshot
            .as_ref()
            .map(|snapshot| snapshot.global.clone())
            .unwrap_or_default();
        let output_mode = plan
            .profile
            .model(&plan.model_id)
            .map(|model| model.output_mode)
            .unwrap_or(AiOutputMode::Auto);
        let streaming = plan.profile.streaming;
        let token = CancellationToken::new();
        let lut = self.active_lut();
        let job = PromptJob {
            ctx: Arc::clone(&self.ai.ctx),
            request_id,
            proposal_id,
            session_id,
            context: context.clone(),
            profile: plan.profile,
            model_id: plan.model_id,
            capabilities: plan.capabilities,
            preferred_output_mode: output_mode,
            turn_mode: plan.mode,
            quick_action: plan.quick_action,
            reference: plan.reference,
            zh: self.locale == nokt_types::UiLocale::ZhCn,
            free_grade: plan.free_grade,
            instruction: plan.instruction,
            start_from_neutral: plan.start_from_neutral,
            enable_refine_review: plan.enable_refine_review,
            base: plan.base,
            turn_input: plan.turn_input,
            existing_new_masks: plan.existing_masks,
            next_temp_id: plan.next_temp_id,
            history: plan.history,
            max_history_turns: global.history_turns,
            exif_enabled: plan.exif_enabled,
            photo_path: plan.photo_path,
            image,
            lut,
            long_edge: plan.long_edge,
            streaming,
            cancel: token.clone(),
        };
        self.ai.active_request = Some(ActiveRequest {
            request_id,
            context,
            session_key: plan.session_key.clone(),
            token,
            user_text: plan.user_text,
        });
        let queue = self.ai.prompt_queue.get_or_insert_with(PromptQueue::new);
        queue.submit(job);
        self.ai.sessions.enforce_capacity(Some(&plan.session_key));
    }

    /// Resumes a waiting RAW/decode request once its full linear source is ready.
    pub(crate) fn ai_try_resume_pending(&mut self, photo_id: nokt_types::PhotoId) {
        let Some(pending) = self
            .ai
            .pending_request
            .as_ref()
            .filter(|pending| pending.photo_id == photo_id)
        else {
            return;
        };
        if self.active_entry().map(|entry| entry.id) != Some(photo_id)
            || pending.workspace_generation != self.ai.workspace_generation
            || pending.manual_revision != self.ai.manual_revision(photo_id)
            || !self.linear_ready_ids.contains(&photo_id)
        {
            if let Some(pending) = self.ai.pending_request.take() {
                self.ai
                    .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
            }
            return;
        }
        let Some(profile) = self.ai_active_profile() else {
            return;
        };
        let Some(model_id) = Self::ai_active_model(&profile) else {
            return;
        };
        if pending.profile_id != profile.id
            || pending.profile_revision != profile.revision
            || pending.model_id != model_id
            || self
                .ai
                .settings_snapshot
                .as_ref()
                .is_none_or(|s| s.global != pending.settings)
        {
            if let Some(pending) = self.ai.pending_request.take() {
                self.ai
                    .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
            }
            return;
        }
        let Some(image) = self.preview_cache.peek(&photo_id) else {
            return;
        };
        let Some(pending) = self.ai.pending_request.take() else {
            return;
        };
        let capabilities = self.ai_effective_capabilities(&profile, &model_id);
        match self.plan_send(
            &profile,
            &model_id,
            &capabilities,
            &pending.request,
            pending.session_key.clone(),
        ) {
            Ok(plan) if plan.long_edge != pending.edge => {
                self.ai
                    .settle_cancelled_session(&pending.session_key, AiRequestPhase::Stopped);
            }
            Ok(plan) => {
                if plan.reference.is_none()
                    && plan.mode.includes_vision()
                    && plan.endpoint.class == AiEndpointClass::RemoteEndpoint
                {
                    self.ai
                        .confirmed_remote_vision
                        .insert((profile.id.clone(), plan.endpoint.normalized.clone()));
                }
                self.dispatch_plan(plan, pending.proposal_id, pending.request_id, image);
            }
            Err(err) => {
                let zh = self.locale == nokt_types::UiLocale::ZhCn;
                let message = localize_action_error(&err, zh);
                if let Some(session) = self.ai.sessions.get_mut(&pending.session_key) {
                    session.phase = AiRequestPhase::Failed {
                        message: message.clone(),
                    };
                    session.streaming_text.clear();
                }
                self.ai.ctx.sink.push(InternalEvent::Notice {
                    message,
                    is_error: true,
                });
            }
        }
    }

    /// Immediately stops the in-flight request; late events are discarded, last proposal kept.
    pub fn stop_ai_request(&mut self) {
        let mut key = None;
        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            key = Some(active.session_key);
        }
        if let Some(pending) = self.ai.pending_request.take()
            && key.is_none()
        {
            key = Some(pending.session_key);
        }
        if let Some(pending) = self.ai.pending_local_grade.take()
            && key.is_none()
        {
            key = Some(pending.session_key);
        }
        if key.is_none() {
            key = self.ai_current_session_key();
        }
        if let Some(key) = key
            && let Some(session) = self.ai.sessions.get_mut(&key)
        {
            session.phase = AiRequestPhase::Stopped;
            session.streaming_text.clear();
        }
    }

    /// Clears the active photo's AI session(s) and cancels any in-flight request.
    pub fn clear_ai_session(&mut self) {
        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
        }
        self.ai.pending_request = None;
        self.ai.pending_local_grade = None;
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai.sessions.remove_photo(photo_id);
            self.ai.local_grade_meta.remove(&photo_id);
        } else if let Some(key) = self.ai_current_session_key() {
            let _ = self.ai.sessions.remove(&key);
        }
    }
}
