//! AppState commands, view builders, and RAW-wait dispatch for offline `Nokt Grade v0.8 MAX`.

use std::sync::Arc;

use nokt_ai::grade::GradeLightMode;
use nokt_raw::LinearImageF16;
use nokt_types::{PhotoId, UiLocale};

use crate::AppState;
use crate::ai::local_grade_worker::{LocalGradeJob, LocalGradeQueue};
use crate::ai::prompt_worker::RequestContext;
use crate::ai::session::SessionKey;
use crate::ai::state::ActiveRequest;
use crate::ai::types::{
    AiActionError, AiPanelMode, AiRequestPhase, LocalGradeRequest, LocalGradeView,
};
use crate::decode_queue::CancellationToken;

/// Sentinel profile ID isolating local offline `Nokt Grade v0.8 MAX` sessions from LLM profiles.
pub(crate) const LOCAL_GRADE_PROFILE_ID: &str = "__nokt_local_grade__";
/// Sentinel model ID for `Nokt Grade v0.8 MAX` sessions.
pub(crate) const LOCAL_GRADE_MODEL_ID: &str = "nokt-grade-v0.8-max";

/// Queued local-grade request waiting for linear RAW decode completion.
pub(crate) struct PendingLocalGrade {
    pub request_id: u64,
    pub proposal_id: u64,
    pub session_key: SessionKey,
    pub photo_id: PhotoId,
    pub workspace_generation: u64,
    pub manual_revision: u64,
    pub request: LocalGradeRequest,
}

impl AppState {
    /// Switches the active AI panel mode between offline `Nokt Grade v0.8` and LLM Assistant.
    pub fn set_ai_panel_mode(&mut self, mode: AiPanelMode) {
        if self.ai.panel_mode != mode {
            self.ai.panel_mode = mode;
        }
    }

    /// Returns the current AI panel mode.
    #[must_use]
    pub const fn ai_panel_mode(&self) -> AiPanelMode {
        self.ai.panel_mode
    }

    /// Updates the selected `Light Pilot v0.2` local sculpting mode in state.
    pub fn set_local_grade_light_mode(&mut self, mode: GradeLightMode) {
        self.ai.local_grade_light_mode = mode;
    }

    /// Updates the `Light Pilot v0.2` local sculpting strength (`0.0 ..= 1.5`) in state.
    pub fn set_local_grade_light_strength(&mut self, strength: f32) {
        if strength.is_finite() {
            self.ai.local_grade_light_strength = strength.clamp(0.0, 1.5);
        }
    }

    /// Returns the current offline `Nokt Grade v0.8 MAX` UI view snapshot.
    #[must_use]
    pub fn local_grade_view(&self) -> LocalGradeView {
        let status = self.ai.grade_bundle.clone().unwrap_or_default();
        let has_photo = self.active_entry().is_some();
        let has_reference = self.ai.reference.is_some();
        let reference_name = self
            .ai
            .reference
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let last_meta = self
            .active_entry()
            .and_then(|entry| self.ai.local_grade_meta.get(&entry.id).cloned());
        LocalGradeView {
            bundle_ready: status.ready,
            bundle_dir: status
                .bundle_dir
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            missing_files: status.missing_files,
            selected_slot: self.ai.local_grade_slot,
            light_mode: self.ai.local_grade_light_mode,
            light_strength: self.ai.local_grade_light_strength,
            can_run: status.ready && has_photo && !self.interactive_gesture_active(),
            has_reference,
            reference_name,
            last_meta,
        }
    }

    /// Runs offline `Nokt Grade v0.8 MAX` on the active photo (waits for linear RAW decode if needed).
    pub fn run_local_grade(&mut self, req: LocalGradeRequest) -> Result<u64, AiActionError> {
        if self.interactive_gesture_active() {
            return Err(AiActionError::InteractiveGestureActive);
        }
        let entry = self
            .active_entry()
            .cloned()
            .ok_or(AiActionError::NoActivePhoto)?;
        let status = self.ai.grade_bundle.clone().unwrap_or_default();
        if !status.ready {
            return Err(AiActionError::NotConfigured);
        }
        if req.use_reference && self.ai.reference.is_none() {
            return Err(AiActionError::InvalidArgument(
                "pin a reference photo first".into(),
            ));
        }

        self.ai.panel_mode = AiPanelMode::LocalGrade;
        self.ai.local_grade_slot = req.slot;
        self.ai.local_grade_light_mode = req.light_mode;
        self.ai.local_grade_light_strength = req.light_strength.clamp(0.0, 1.5);

        let session_key = SessionKey {
            photo_id: entry.id,
            profile_id: LOCAL_GRADE_PROFILE_ID.to_owned(),
            profile_revision: 1,
            model_id: LOCAL_GRADE_MODEL_ID.to_owned(),
        };

        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
        }
        self.ai.pending_request = None;
        self.ai.pending_local_grade = None;

        let (request_id, proposal_id) = self.ai.next_request_pair();
        let cached = self.preview_cache.peek(&entry.id);
        let Some(image) = cached.filter(|_| self.linear_ready_ids.contains(&entry.id)) else {
            let session = self.ai.sessions.get_or_create(&session_key);
            session.phase = AiRequestPhase::WaitingForLinearRaw;
            session.streaming_text.clear();
            self.ai.pending_local_grade = Some(PendingLocalGrade {
                request_id,
                proposal_id,
                session_key,
                photo_id: entry.id,
                workspace_generation: self.ai.workspace_generation,
                manual_revision: self.ai.manual_revision(entry.id),
                request: req,
            });
            return Ok(request_id);
        };

        self.dispatch_local_grade(
            entry.id,
            entry.format.is_raw(),
            session_key,
            proposal_id,
            request_id,
            image,
            req,
        );
        Ok(request_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_local_grade(
        &mut self,
        photo_id: PhotoId,
        is_raw: bool,
        session_key: SessionKey,
        proposal_id: u64,
        request_id: u64,
        image: Arc<LinearImageF16>,
        req: LocalGradeRequest,
    ) {
        let session = self.ai.sessions.get_or_create(&session_key);
        session.phase = AiRequestPhase::Preparing;
        session.streaming_text.clear();
        let proposal_revision = session.proposal_revision;

        let context = RequestContext {
            photo_id,
            workspace_generation: self.ai.workspace_generation,
            edit_revision: self.ai.edit_revision(photo_id),
            source_revision: self.ai.source_revision(photo_id),
            proposal_revision,
            profile_id: LOCAL_GRADE_PROFILE_ID.to_owned(),
            profile_revision: 1,
            model_id: LOCAL_GRADE_MODEL_ID.to_owned(),
        };

        let base = self.active_history().current().clone();
        let next_mask_id = base
            .masks
            .iter()
            .map(|m| m.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let token = CancellationToken::new();
        let zh = self.locale == UiLocale::ZhCn;
        let user_text = if req.use_reference {
            if zh {
                "Nokt Grade v0.8 · 参考仿色".to_owned()
            } else {
                "Nokt Grade v0.8 · Reference Match".to_owned()
            }
        } else {
            format!("Nokt Grade v0.8 · {}", req.slot.label(zh))
        };

        let job = LocalGradeJob {
            ctx: Arc::clone(&self.ai.ctx),
            request_id,
            proposal_id,
            context: context.clone(),
            base,
            next_mask_id,
            is_raw,
            image,
            lut: self.active_lut(),
            reference: self.ai.reference.clone(),
            reference_revision: self.ai.reference_revision,
            slot: req.slot,
            use_reference: req.use_reference,
            light_mode: req.light_mode,
            light_strength: req.light_strength.clamp(0.0, 1.5),
            zh,
            cancel: token.clone(),
        };

        self.ai.active_request = Some(ActiveRequest {
            request_id,
            context,
            session_key: session_key.clone(),
            token,
            user_text,
        });
        let queue = self
            .ai
            .local_grade_queue
            .get_or_insert_with(LocalGradeQueue::new);
        queue.submit(job);
        self.ai.sessions.enforce_capacity(Some(&session_key));
    }

    /// Resumes a pending local-grade job once the active photo's full linear RAW source arrives.
    pub(crate) fn ai_try_resume_pending_local_grade(&mut self, photo_id: PhotoId) {
        let Some(pending) = self
            .ai
            .pending_local_grade
            .as_ref()
            .filter(|p| p.photo_id == photo_id)
        else {
            return;
        };
        let Some(entry) = self.active_entry().filter(|e| e.id == photo_id).cloned() else {
            if let Some(pending) = self.ai.pending_local_grade.take() {
                self.ai
                    .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
            }
            return;
        };
        if pending.workspace_generation != self.ai.workspace_generation
            || pending.manual_revision != self.ai.manual_revision(photo_id)
            || !self.linear_ready_ids.contains(&photo_id)
        {
            if let Some(pending) = self.ai.pending_local_grade.take() {
                self.ai
                    .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
            }
            return;
        }
        let Some(image) = self.preview_cache.peek(&photo_id) else {
            return;
        };
        let Some(pending) = self.ai.pending_local_grade.take() else {
            return;
        };
        self.dispatch_local_grade(
            entry.id,
            entry.format.is_raw(),
            pending.session_key,
            pending.proposal_id,
            pending.request_id,
            image,
            pending.request,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::{Candidate, ProposalState};
    use crate::ai::types::{AiPanelMode, AiProposalVariant};
    use nokt_ai::patch::PatchOutcome;
    use nokt_types::{MaskKind, MaskLayer, PhotoEntry};
    use std::path::PathBuf;

    #[test]
    fn local_grade_mode_isolates_proposals_and_supports_strength_and_apply_undo()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        let entry = PhotoEntry::from_path(PathBuf::from("test_v08.jpg")).ok_or("entry")?;
        let photo_id = entry.id;
        let _ = state.load_scanned_entries(vec![entry], 0)?;
        state.set_ai_panel_mode(AiPanelMode::LocalGrade);
        assert_eq!(state.ai_panel_mode(), AiPanelMode::LocalGrade);

        let key = state
            .ai_current_session_key()
            .ok_or("local grade key should exist without LLM profile")?;
        assert_eq!(key.profile_id, LOCAL_GRADE_PROFILE_ID);

        let base = state.live_params().clone();
        let mut target = base.clone();
        target.exposure = 0.8;
        let mut mask = MaskLayer::new_default(1, MaskKind::RadialGradient);
        mask.opacity = 80.0;
        mask.adjustments.exposure = 0.6;
        target.masks.push(mask);

        let proposal = ProposalState {
            id: 1,
            base: base.clone(),
            initial: Candidate {
                outcome: PatchOutcome {
                    target: target.clone(),
                    new_masks: Vec::new(),
                    next_temp_id: 2,
                    clamped_fields: Vec::new(),
                    curve_replaced: false,
                },
                quality: Vec::new(),
                explanation: "v0.8 test".into(),
            },
            alternatives: None,
            refined: None,
            active_variant: AiProposalVariant::Initial,
            strength: 0.5,
            preview_enabled: true,
            stale: false,
            usage: None,
            refine_note: None,
            source_revision: state.ai.source_revision(photo_id),
            edit_revision: state.ai.edit_revision(photo_id),
        };
        state
            .ai
            .sessions
            .get_or_create(&key)
            .install_turn(proposal, "test".into());

        let snap = state.render_snapshot();
        assert!(snap.ai_preview_active);
        assert!((snap.effective_params.exposure - 0.4).abs() < 1e-4);
        assert_eq!(snap.effective_params.masks.len(), 1);
        assert!((snap.effective_params.masks[0].opacity - 40.0).abs() < 1e-4);

        let applied = state.apply_active_ai_proposal()?;
        assert!(applied);
        assert!((state.live_params().exposure - 0.4).abs() < 1e-4);
        assert_eq!(state.live_params().masks.len(), 1);

        assert!(state.undo().is_some());
        assert!(state.live_params().exposure.abs() < 1e-4);
        assert!(state.live_params().masks.is_empty());
        Ok(())
    }
}
