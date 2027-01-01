//! AppState integration hooks: version bumps, invalidation, decode resume, shutdown.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use nokt_types::{EditParams, PhotoId};

use crate::AppState;
use crate::ai::local_grade::{LOCAL_GRADE_MODEL_ID, LOCAL_GRADE_PROFILE_ID};
use crate::ai::queues::InternalEvent;
use crate::ai::session::{ProposalState, SessionKey};
use crate::ai::types::{AiPanelMode, AiRequestPhase, AiSendBlocker};

impl AppState {
    pub(super) fn ai_source_available(&self) -> bool {
        !self.interactive_gesture_active()
            && self.active_entry().is_some_and(|e| {
                self.linear_ready_ids.contains(&e.id) && self.preview_cache.peek(&e.id).is_some()
            })
    }

    /// Returns the active session's proposal (if any) together with live manual params.
    pub(crate) fn ai_current_proposal_and_live(&self) -> (Option<ProposalState>, EditParams) {
        let live = self.live_params.clone();
        let Some(key) = self.ai_current_session_key() else {
            return (None, live);
        };
        let proposal = self
            .ai
            .sessions
            .get(&key)
            .and_then(|session| session.active_proposal.clone());
        (proposal, live)
    }

    /// Current session key for the active photo/profile/model, if any.
    pub(crate) fn ai_current_session_key(&self) -> Option<SessionKey> {
        let photo_id = self.active_entry()?.id;
        if self.ai.panel_mode == AiPanelMode::LocalGrade {
            return Some(SessionKey {
                photo_id,
                profile_id: LOCAL_GRADE_PROFILE_ID.to_owned(),
                profile_revision: 1,
                model_id: LOCAL_GRADE_MODEL_ID.to_owned(),
            });
        }
        let profile = self.ai_active_profile()?;
        let model_id = Self::ai_active_model(&profile)?;
        Some(SessionKey {
            photo_id,
            profile_id: profile.id,
            profile_revision: profile.revision,
            model_id,
        })
    }

    /// Marks old proposals stale / exits preview when parameters change.
    /// Manual edits also cancel pending RAW-wait requests.
    pub(crate) fn ai_note_params_changed(&mut self, photo_id: PhotoId, manual: bool) {
        self.ai.semantic.invalidate(photo_id);
        self.ai.bump_edit_revision(photo_id);
        if manual {
            self.ai.bump_manual_revision(photo_id);
        }
        let _ = self.ai.sessions.invalidate_photo(photo_id);
        if self
            .ai
            .active_request
            .as_ref()
            .is_some_and(|active| active.context.photo_id == photo_id)
            && let Some(active) = self.ai.active_request.take()
        {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
        }
        if manual
            && self
                .ai
                .pending_request
                .as_ref()
                .is_some_and(|pending| pending.photo_id == photo_id)
            && let Some(pending) = self.ai.pending_request.take()
        {
            self.ai
                .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
        }
        if manual
            && self
                .ai
                .pending_local_grade
                .as_ref()
                .is_some_and(|pending| pending.photo_id == photo_id)
            && let Some(pending) = self.ai.pending_local_grade.take()
        {
            self.ai
                .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
        }
    }

    /// Handles a completed linear source decode for `photo_id`.
    pub(crate) fn ai_handle_source_ready(&mut self, photo_id: PhotoId) {
        self.ai.semantic.invalidate(photo_id);
        self.ai.bump_source_revision(photo_id);
        let _ = self.ai.sessions.invalidate_photo(photo_id);
        if self
            .ai
            .active_request
            .as_ref()
            .is_some_and(|active| active.context.photo_id == photo_id)
            && let Some(active) = self.ai.active_request.take()
        {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
        }
        self.ai_try_resume_pending(photo_id);
        self.ai_try_resume_pending_local_grade(photo_id);
    }

    /// Handles a failed linear decode: a waiting AI request is cancelled, never replaced by a JPEG.
    pub(crate) fn ai_handle_source_failed(&mut self, photo_id: PhotoId, error: &str) {
        let pending_key = self
            .ai
            .pending_request
            .take()
            .filter(|pending| pending.photo_id == photo_id)
            .map(|p| p.session_key)
            .or_else(|| {
                self.ai
                    .pending_local_grade
                    .take()
                    .filter(|pending| pending.photo_id == photo_id)
                    .map(|p| p.session_key)
            });
        let Some(session_key) = pending_key else {
            return;
        };
        let zh = self.locale == nokt_types::UiLocale::ZhCn;
        let message = if zh {
            format!("线性图像解码失败，AI 请求已取消：{error}")
        } else {
            format!("Linear image decode failed; AI request cancelled: {error}")
        };
        if let Some(session) = self.ai.sessions.get_mut(&session_key) {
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

    /// Cancels in-flight requests when switching photos (old session keeps its proposal).
    pub(crate) fn ai_cancel_inflight_for_photo_switch(&mut self) {
        self.cancel_semantic_selection();
        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
        }
        if let Some(pending) = self.ai.pending_request.take() {
            self.ai
                .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
        }
        if let Some(pending) = self.ai.pending_local_grade.take() {
            self.ai
                .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
        }
    }

    /// Workspace/folder reload: bumps generation, cancels all requests, releases old photo sessions.
    pub(crate) fn ai_on_workspace_changed(&mut self, live: &HashSet<PhotoId>) {
        self.ai.workspace_generation = self.ai.workspace_generation.saturating_add(1);
        self.ai_cancel_inflight_for_photo_switch();
        self.ai.sessions.retain_photos(live);
        self.ai.local_grade_meta.retain(|id, _| live.contains(id));
    }

    /// Cancels all AI tasks on window close without blocking the UI thread.
    pub fn shutdown_ai(&mut self) {
        self.ai_cancel_inflight_for_photo_switch();
        self.ai.semantic.shutdown();
        if let Some(queue) = &self.ai.prompt_queue {
            queue.shutdown();
        }
        if let Some(queue) = &self.ai.local_grade_queue {
            queue.shutdown();
        }
        if let Some(queue) = &self.ai.settings_queue {
            queue.shutdown();
        }
        self.ai.ctx.settings_epoch.fetch_add(1, Ordering::SeqCst);
        for token in self.ai.settings_tokens.drain(..) {
            token.cancel();
        }
    }

    pub(crate) fn send_blocker_to_action_error(
        blocker: AiSendBlocker,
    ) -> crate::ai::types::AiActionError {
        use crate::ai::types::AiActionError;
        match blocker {
            AiSendBlocker::NoPhoto => AiActionError::NoActivePhoto,
            AiSendBlocker::NotConfigured => AiActionError::NotConfigured,
            AiSendBlocker::NoProfile => AiActionError::NoProfile,
            AiSendBlocker::NoModel => AiActionError::NoModel,
            AiSendBlocker::MissingSecret => AiActionError::MissingSecret,
            AiSendBlocker::InvalidEndpoint(message) => AiActionError::Endpoint(message),
            AiSendBlocker::InteractiveGestureActive => AiActionError::InteractiveGestureActive,
        }
    }
}
