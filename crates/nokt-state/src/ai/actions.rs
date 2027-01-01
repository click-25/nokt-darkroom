//! Proposal operations: strength/preview/variant, apply, snapshot, restore, discard.

use crate::AppState;
use crate::ai::session::{ProposalState, SessionKey};
use crate::ai::types::{AiActionError, AiProposalVariant, AiRequestPhase};
use crate::history::EditOrigin;

impl AppState {
    fn current_key_for_proposal(&self) -> Result<SessionKey, AiActionError> {
        if self.active_entry().is_none() {
            return Err(AiActionError::NoActivePhoto);
        }
        self.ai_current_session_key()
            .ok_or(AiActionError::NoActiveProposal)
    }

    fn interrupt_inflight_for_session(&mut self, key: &SessionKey) {
        if self
            .ai
            .active_request
            .as_ref()
            .is_some_and(|active| &active.session_key == key)
            && let Some(active) = self.ai.active_request.take()
        {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(key, AiRequestPhase::Stopped);
        }
        if self
            .ai
            .pending_request
            .as_ref()
            .is_some_and(|pending| &pending.session_key == key)
        {
            self.ai.pending_request = None;
            self.ai
                .settle_cancelled_session(key, AiRequestPhase::Stopped);
        }
        if self
            .ai
            .pending_local_grade
            .as_ref()
            .is_some_and(|pending| &pending.session_key == key)
        {
            self.ai.pending_local_grade = None;
            self.ai
                .settle_cancelled_session(key, AiRequestPhase::Stopped);
        }
    }

    /// Updates temporary proposal strength (`0.0..=1.0`); never writes history.
    pub fn set_ai_proposal_strength(&mut self, strength: f32) -> bool {
        if !strength.is_finite() {
            return false;
        }
        let Ok(key) = self.current_key_for_proposal() else {
            return false;
        };
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        let clamped = strength.clamp(0.0, 1.0);
        let changed = {
            let Some(session) = self.ai.sessions.get_mut(&key) else {
                return false;
            };
            let Some(proposal) = session.active_proposal.as_mut() else {
                return false;
            };
            if proposal.stale
                || proposal.source_revision != source_rev
                || proposal.edit_revision != edit_rev
            {
                return false;
            }
            let changed = (proposal.strength - clamped).abs() > 1e-6;
            if changed {
                proposal.strength = clamped;
            }
            changed
        };
        if changed {
            self.interrupt_inflight_for_session(&key);
            if let Some(session) = self.ai.sessions.get_mut(&key) {
                session.bump_proposal_revision();
            }
        }
        true
    }

    /// Toggles whether the proposal preview is reflected on the canvas.
    pub fn set_ai_proposal_preview(&mut self, enabled: bool) -> bool {
        let Ok(key) = self.current_key_for_proposal() else {
            return false;
        };
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        let changed = {
            let Some(session) = self.ai.sessions.get_mut(&key) else {
                return false;
            };
            let Some(proposal) = session.active_proposal.as_mut() else {
                return false;
            };
            if proposal.stale
                || proposal.source_revision != source_rev
                || proposal.edit_revision != edit_rev
            {
                return false;
            }
            let changed = proposal.preview_enabled != enabled;
            proposal.preview_enabled = enabled;
            changed
        };
        if changed {
            self.interrupt_inflight_for_session(&key);
            if let Some(session) = self.ai.sessions.get_mut(&key) {
                session.bump_proposal_revision();
            }
        }
        true
    }

    /// Switches between the initial proposal and the refined variant when available.
    pub fn select_ai_proposal_variant(&mut self, variant: AiProposalVariant) -> bool {
        let Ok(key) = self.current_key_for_proposal() else {
            return false;
        };
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        let changed = {
            let Some(session) = self.ai.sessions.get_mut(&key) else {
                return false;
            };
            let Some(proposal) = session.active_proposal.as_mut() else {
                return false;
            };
            if !revisions_match_static(proposal, source_rev, edit_rev) {
                return false;
            }
            if proposal.get(variant).is_none() {
                return false;
            }
            let changed = proposal.active_variant != variant;
            proposal.active_variant = variant;
            changed
        };
        if changed {
            self.interrupt_inflight_for_session(&key);
            if let Some(session) = self.ai.sessions.get_mut(&key) {
                session.bump_proposal_revision();
            }
        }
        true
    }

    /// Restores the previous proposal version (swap with current active proposal).
    pub fn restore_previous_ai_proposal(&mut self) -> bool {
        let Ok(key) = self.current_key_for_proposal() else {
            return false;
        };
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        self.interrupt_inflight_for_session(&key);
        let Some(session) = self.ai.sessions.get_mut(&key) else {
            return false;
        };
        let Some(mut previous) = session.previous_proposal.take() else {
            return false;
        };
        if !revisions_match_static(&previous, source_rev, edit_rev) {
            return false;
        }
        previous.preview_enabled = true;
        previous.stale = false;
        let old_active = session.active_proposal.replace(previous);
        session.previous_proposal = old_active.filter(|proposal| !proposal.stale);
        session.bump_proposal_revision();
        true
    }

    /// Applies the proposal as one undoable `AI Grade` step (one autosave; 0% is a no-op).
    pub fn apply_active_ai_proposal(&mut self) -> Result<bool, AiActionError> {
        let key = self.current_key_for_proposal()?;
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        let (stale, preview_enabled, effective) = {
            let Some(session) = self.ai.sessions.get(&key) else {
                return Err(AiActionError::NoActiveProposal);
            };
            let Some(proposal) = session.active_proposal.as_ref() else {
                return Err(AiActionError::NoActiveProposal);
            };
            let stale = !revisions_match_static(proposal, source_rev, edit_rev);
            (
                stale,
                proposal.preview_enabled,
                proposal.blended_effective(),
            )
        };
        if stale {
            if let Some(session) = self.ai.sessions.get_mut(&key) {
                let _ = session.invalidate_proposals();
            }
            return Err(AiActionError::ProposalStale);
        }
        if !preview_enabled {
            return Err(AiActionError::PreviewDisabled);
        }
        let committed = self.active_history().current().clone();
        if effective.approx_eq(&committed, 1e-4) {
            return Ok(false);
        }
        self.interrupt_inflight_for_session(&key);
        self.clear_active_preset();
        self.live_params = effective.clone();
        let changed = self
            .active_history_mut()
            .commit_with_origin(effective, EditOrigin::AiGrade);
        if !changed {
            return Ok(false);
        }
        self.sync_next_mask_id();
        self.clamp_active_mask_selection();
        self.ai.bump_edit_revision(key.photo_id);
        let _ = self.ai.sessions.invalidate_photo(key.photo_id);
        if let Some(session) = self.ai.sessions.get_mut(&key) {
            session.record_applied_choice();
            session.active_proposal = None;
            session.previous_proposal = None;
            session.bump_proposal_revision();
            session.phase = AiRequestPhase::Idle;
            session.streaming_text.clear();
        }
        self.refresh_grade_section();
        self.autosave();
        Ok(true)
    }

    /// Persists an explicit effective snapshot alongside the original committed edits (no history change).
    pub fn save_active_ai_proposal_snapshot(&mut self) -> Result<usize, AiActionError> {
        let key = self.current_key_for_proposal()?;
        let source_rev = self.ai.source_revision(key.photo_id);
        let edit_rev = self.ai.edit_revision(key.photo_id);
        let (stale, effective) = {
            let Some(session) = self.ai.sessions.get(&key) else {
                return Err(AiActionError::NoActiveProposal);
            };
            let Some(proposal) = session.active_proposal.as_ref() else {
                return Err(AiActionError::NoActiveProposal);
            };
            let stale = !revisions_match_static(proposal, source_rev, edit_rev);
            let effective = if stale {
                self.live_params.clone()
            } else {
                proposal.effective(&self.live_params)
            };
            (stale, effective)
        };
        if stale {
            if let Some(session) = self.ai.sessions.get_mut(&key) {
                let _ = session.invalidate_proposals();
            }
            return Err(AiActionError::ProposalStale);
        }
        let committed = self.active_history().current().clone();
        if effective.approx_eq(&committed, 1e-4) {
            return Ok(0);
        }
        let ai_label = if self.locale == nokt_types::UiLocale::ZhCn {
            "AI 调色"
        } else {
            "AI Grade"
        };
        self.library
            .entry(key.photo_id)
            .or_default()
            .snapshots
            .push(nokt_types::PhotoSnapshot::named(ai_label, effective));
        self.autosave();
        Ok(1)
    }

    /// Discards the current proposal (and its restorable previous version) without touching history.
    pub fn discard_active_ai_proposal(&mut self) -> bool {
        let Ok(key) = self.current_key_for_proposal() else {
            return false;
        };
        let has_active = self
            .ai
            .sessions
            .get(&key)
            .is_some_and(|session| session.active_proposal.is_some());
        if !has_active {
            return false;
        }
        self.interrupt_inflight_for_session(&key);
        if let Some(session) = self.ai.sessions.get_mut(&key) {
            session.active_proposal = None;
            session.previous_proposal = None;
            session.bump_proposal_revision();
            if session.phase.is_busy() {
                session.phase = AiRequestPhase::Idle;
            }
            session.streaming_text.clear();
        }
        true
    }
}

fn revisions_match_static(proposal: &ProposalState, source_rev: u64, edit_rev: u64) -> bool {
    !proposal.stale && proposal.source_revision == source_rev && proposal.edit_revision == edit_rev
}
