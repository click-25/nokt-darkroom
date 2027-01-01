//! Per-photo AI session storage, LRU capacity, and proposal state.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use nokt_ai::prompt::HistoryTurn;
use nokt_types::{EditParams, PhotoId};

use crate::ai::types::{AiMessageRole, AiMessageView, AiRequestPhase};

/// Hard cap on retained photo sessions (LRU eviction skips actively previewing proposals).
pub(crate) const MAX_SESSIONS: usize = 32;
/// Soft total text budget across retained sessions.
pub(crate) const MAX_SESSION_BYTES: usize = 256 * 1024;
/// Maximum completed turns included in one model request.
pub(crate) const MAX_HISTORY_TURNS: usize = 6;
/// Maximum assistant/user messages retained per session for display.
pub(crate) const MAX_SESSION_MESSAGES: usize = 80;

/// Session isolation key: photo × configuration (revision) × model.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SessionKey {
    pub photo_id: PhotoId,
    pub profile_id: String,
    pub profile_revision: u64,
    pub model_id: String,
}

/// Refinement outcome note suitable for localization in the view layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RefineNote {
    Timeout,
    Refused(String),
    Failed(String),
    NoChanges,
}

#[must_use]
pub(crate) fn localize_refine_note(note: &RefineNote, zh: bool) -> String {
    match note {
        RefineNote::Timeout => {
            if zh {
                "精细复核超时，仍可使用初次方案。".into()
            } else {
                "Refinement review timed out; the initial proposal is still usable.".into()
            }
        }
        RefineNote::Refused(detail) => {
            if zh {
                format!("精细复核被拒绝，仍可使用初次方案。{detail}")
            } else {
                format!(
                    "Refinement review was refused; the initial proposal is still usable. {detail}"
                )
            }
        }
        RefineNote::Failed(detail) => {
            if zh {
                format!("精细复核失败，仍可使用初次方案。{detail}")
            } else {
                format!("Refinement review failed; the initial proposal is still usable. {detail}")
            }
        }
        RefineNote::NoChanges => {
            if zh {
                "精细复核未提出额外改动，保留初次方案。".into()
            } else {
                "Refinement review suggested no further changes; keeping the initial proposal."
                    .into()
            }
        }
    }
}

pub(crate) use super::proposal::{Candidate, ProposalState};

fn next_session_id() -> String {
    static SEED: OnceLock<u64> = OnceLock::new();
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seed = *SEED.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ u64::from(std::process::id()).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    });
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("ses_nokt_{seed:016x}_{seq:08x}")
}

/// One photo/configuration/model conversation.
#[derive(Debug, Clone)]
pub(crate) struct PhotoSession {
    pub session_id: String,
    pub messages: Vec<AiMessageView>,
    pub history_turns: Vec<HistoryTurn>,
    pub last_history_proposal: Option<u64>,
    pub active_proposal: Option<ProposalState>,
    pub previous_proposal: Option<ProposalState>,
    pub phase: AiRequestPhase,
    pub streaming_text: String,
    pub proposal_revision: u64,
    pub last_used: u64,
}

impl Default for PhotoSession {
    fn default() -> Self {
        Self {
            session_id: next_session_id(),
            messages: Vec::new(),
            history_turns: Vec::new(),
            last_history_proposal: None,
            active_proposal: None,
            previous_proposal: None,
            phase: AiRequestPhase::Idle,
            streaming_text: String::new(),
            proposal_revision: 0,
            last_used: 0,
        }
    }
}

impl PhotoSession {
    pub(super) fn install_turn(&mut self, proposal: ProposalState, user_text: String) {
        let is_review = self
            .active_proposal
            .as_ref()
            .is_some_and(|old| old.id == proposal.id);
        if !is_review {
            if let Some(old) = self.active_proposal.take()
                && !old.stale
            {
                self.previous_proposal = Some(old);
            }
            self.push_message(
                AiMessageRole::Assistant,
                proposal.active_explanation().to_owned(),
                false,
            );
            self.push_history_turn(user_text, proposal.active_explanation().to_owned());
            self.last_history_proposal = Some(proposal.id);
        } else if proposal.refined.is_some() {
            let decision = proposal.active_explanation();
            if let Some(message) = self.messages.last_mut()
                && message.role == AiMessageRole::Assistant
                && !message.is_error
            {
                message.text = decision.to_owned();
            }
            if let Some(turn) = self.history_turns.last_mut()
                && turn.user == user_text
            {
                turn.assistant = decision.to_owned();
            }
        }
        self.active_proposal = Some(proposal);
        self.bump_proposal_revision();
    }

    pub fn push_message(&mut self, role: AiMessageRole, text: impl Into<String>, is_error: bool) {
        self.messages.push(AiMessageView {
            role,
            text: text.into(),
            is_error,
        });
        if self.messages.len() > MAX_SESSION_MESSAGES {
            let excess = self.messages.len() - MAX_SESSION_MESSAGES;
            self.messages.drain(..excess);
        }
    }

    pub fn push_history_turn(&mut self, user: String, assistant: String) {
        self.last_history_proposal = None;
        self.history_turns.push(HistoryTurn { user, assistant });
        if self.history_turns.len() > MAX_HISTORY_TURNS {
            let excess = self.history_turns.len() - MAX_HISTORY_TURNS;
            self.history_turns.drain(..excess);
        }
    }

    // The original chat still shows the reviewer's verdict. Only the model's
    // conversation context records which alternative the photographer applied.
    pub fn record_applied_choice(&mut self) {
        if let Some(p) = &self.active_proposal
            && p.alternatives.is_some()
            && self.last_history_proposal == Some(p.id)
            && let Some(turn) = self.history_turns.last_mut()
        {
            turn.assistant = format!(
                "[Applied by photographer at {:.0}% strength in this turn] {}",
                p.strength * 100.0,
                p.active_explanation()
            );
        }
    }

    pub fn bump_proposal_revision(&mut self) -> u64 {
        self.proposal_revision = self.proposal_revision.saturating_add(1);
        self.proposal_revision
    }

    /// Marks all proposals stale and exits preview. Returns true if a preview was active.
    pub fn invalidate_proposals(&mut self) -> bool {
        let mut preview_was_active = false;
        for proposal in [&mut self.active_proposal, &mut self.previous_proposal]
            .into_iter()
            .flatten()
        {
            if proposal.preview_enabled && !proposal.stale {
                preview_was_active = true;
            }
            proposal.stale = true;
            proposal.preview_enabled = false;
        }
        preview_was_active
    }

    #[must_use]
    pub fn has_previewing_proposal(&self) -> bool {
        let check =
            |p: &Option<ProposalState>| p.as_ref().is_some_and(|p| !p.stale && p.preview_enabled);
        check(&self.active_proposal) || check(&self.previous_proposal)
    }

    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        let messages: usize = self.messages.iter().map(|m| m.text.len()).sum();
        let history: usize = self
            .history_turns
            .iter()
            .map(|t| t.user.len() + t.assistant.len())
            .sum();
        let proposals: usize = [&self.active_proposal, &self.previous_proposal]
            .into_iter()
            .flatten()
            .map(|p| p.text_bytes())
            .sum();
        messages + history + proposals + self.streaming_text.len()
    }
}

/// Bounded LRU session store keyed by photo × profile revision × model.
#[derive(Debug, Default)]
pub(crate) struct SessionStore {
    sessions: HashMap<SessionKey, PhotoSession>,
    order: VecDeque<SessionKey>,
    tick: u64,
}

impl SessionStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    fn move_to_back(&mut self, key: &SessionKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            let _ = self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    pub fn touch(&mut self, key: &SessionKey) {
        let tick = self.next_tick();
        if let Some(session) = self.sessions.get_mut(key) {
            session.last_used = tick;
        }
        self.move_to_back(key);
    }

    pub fn get(&self, key: &SessionKey) -> Option<&PhotoSession> {
        self.sessions.get(key)
    }

    pub fn get_mut(&mut self, key: &SessionKey) -> Option<&mut PhotoSession> {
        self.touch(key);
        self.sessions.get_mut(key)
    }

    pub fn get_or_create(&mut self, key: &SessionKey) -> &mut PhotoSession {
        let tick = self.next_tick();
        if !self.sessions.contains_key(key) {
            self.sessions.insert(key.clone(), PhotoSession::default());
            self.order.push_back(key.clone());
        } else {
            self.move_to_back(key);
        }
        let session = self.sessions.entry(key.clone()).or_default();
        session.last_used = tick;
        session
    }

    pub fn remove(&mut self, key: &SessionKey) -> Option<PhotoSession> {
        self.order.retain(|k| k != key);
        self.sessions.remove(key)
    }

    pub fn retain_photos(&mut self, live: &HashSet<PhotoId>) {
        self.sessions.retain(|key, _| live.contains(&key.photo_id));
        self.order.retain(|key| live.contains(&key.photo_id));
    }

    /// Removes all sessions for one photo (used by `clear_ai_session`).
    pub fn remove_photo(&mut self, photo_id: PhotoId) {
        self.sessions.retain(|key, _| key.photo_id != photo_id);
        self.order.retain(|key| key.photo_id != photo_id);
    }

    /// Snapshot of session keys (used for capacity/settlement operations).
    #[must_use]
    pub fn keys(&self) -> Vec<SessionKey> {
        self.sessions.keys().cloned().collect()
    }

    /// Marks all sessions for `photo_id` stale and exits preview.
    pub fn invalidate_photo(&mut self, photo_id: PhotoId) -> bool {
        let mut changed = false;
        for (key, session) in &mut self.sessions {
            if key.photo_id == photo_id && session.invalidate_proposals() {
                changed = true;
            }
        }
        changed
    }

    /// Enforces session count and total text byte limits without evicting previewing proposals.
    pub fn enforce_capacity(&mut self, protected_key: Option<&SessionKey>) {
        loop {
            let total_bytes: usize = self.sessions.values().map(PhotoSession::approx_bytes).sum();
            if self.sessions.len() <= MAX_SESSIONS && total_bytes <= MAX_SESSION_BYTES {
                break;
            }
            let mut victim: Option<SessionKey> = None;
            for key in &self.order {
                if Some(key) == protected_key {
                    continue;
                }
                let Some(session) = self.sessions.get(key) else {
                    continue;
                };
                if session.has_previewing_proposal() {
                    continue;
                }
                victim = Some(key.clone());
                break;
            }
            let Some(victim) = victim else {
                break;
            };
            let _ = self.remove(&victim);
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.len()
    }
}

/// Resolves the effective render parameters and AI baseline for the active session.
#[must_use]
pub(crate) fn resolve_overlay(
    proposal: Option<&ProposalState>,
    live: &EditParams,
) -> (EditParams, Option<EditParams>, bool, bool) {
    let Some(proposal) = proposal else {
        return (live.clone(), None, false, false);
    };
    if proposal.stale {
        return (live.clone(), None, false, true);
    }
    let base = Some(proposal.base.clone());
    if proposal.preview_enabled {
        (proposal.blended_effective(), base, true, true)
    } else {
        (live.clone(), base, false, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(photo: u64, profile: &str, model: &str) -> SessionKey {
        SessionKey {
            photo_id: PhotoId::from_raw(photo),
            profile_id: profile.into(),
            profile_revision: 1,
            model_id: model.into(),
        }
    }

    fn proposal(preview: bool) -> ProposalState {
        use crate::ai::types::AiProposalVariant;
        ProposalState {
            id: 1,
            base: EditParams::neutral(),
            initial: Candidate {
                outcome: nokt_ai::patch::PatchOutcome {
                    target: EditParams {
                        exposure: 1.0,
                        ..EditParams::neutral()
                    },
                    new_masks: vec![],
                    next_temp_id: 5,
                    clamped_fields: vec![],
                    curve_replaced: false,
                },
                quality: vec![],
                explanation: "x".into(),
            },
            alternatives: None,
            refined: None,
            active_variant: AiProposalVariant::Initial,
            strength: 0.5,
            preview_enabled: preview,
            stale: false,
            usage: None,
            refine_note: None,
            source_revision: 0,
            edit_revision: 0,
        }
    }

    #[test]
    fn capacity_eviction_skips_previewing_proposals_and_preserves_lru() {
        let mut store = SessionStore::new();
        for i in 0..MAX_SESSIONS {
            let k = key(i as u64 + 1, "p", "m");
            store.get_or_create(&k);
            store.enforce_capacity(None);
        }
        // Mark the oldest session as actively previewing a proposal: it must not be evicted.
        let oldest = key(1, "p", "m");
        store.get_or_create(&oldest);
        if let Some(session) = store.get_mut(&oldest) {
            session.active_proposal = Some(proposal(true));
        }
        // Touch a new session beyond capacity; a non-previewing victim should be evicted instead.
        let new_key = key(1000, "p", "m");
        store.get_or_create(&new_key);
        store.enforce_capacity(Some(&new_key));
        assert!(
            store.get(&oldest).is_some(),
            "previewing proposal must not be evicted"
        );
        assert!(store.get(&new_key).is_some());
        assert!(store.len() <= MAX_SESSIONS);

        // If every session is previewing, over-capacity is temporarily allowed.
        for i in 0..MAX_SESSIONS + 3 {
            let k = key(2000 + i as u64, "p", "m");
            store.get_or_create(&k);
            if let Some(s) = store.get_mut(&k) {
                s.active_proposal = Some(proposal(true));
            }
        }
        let protected_key = key(2000, "p", "m");
        store.enforce_capacity(Some(&protected_key));
        assert!(store.get(&protected_key).is_some());
    }

    #[test]
    fn invalidation_marks_active_and_previous_stale_and_exits_preview() {
        let mut session = PhotoSession {
            active_proposal: Some(proposal(true)),
            previous_proposal: Some(proposal(true)),
            ..PhotoSession::default()
        };
        assert!(session.invalidate_proposals());
        let Some(active) = session.active_proposal.as_ref() else {
            return;
        };
        let Some(previous) = session.previous_proposal.as_ref() else {
            return;
        };
        assert!(active.stale && !active.preview_enabled);
        assert!(previous.stale && !previous.preview_enabled);
        assert!(!session.invalidate_proposals());
        assert!(!session.has_previewing_proposal());
    }

    #[test]
    fn resolve_overlay_matches_state_table() {
        let live = EditParams {
            exposure: 0.2,
            ..EditParams::neutral()
        };
        let mut p = proposal(true);
        let (eff, base, preview, has) = resolve_overlay(Some(&p), &live);
        assert!(preview && has && base.is_some());
        assert!((eff.exposure - 0.5).abs() < 1e-4);
        p.preview_enabled = false;
        let (eff, base, preview, has) = resolve_overlay(Some(&p), &live);
        assert!(!preview && has && base.is_some());
        assert_eq!(eff, live);
        p.stale = true;
        let (eff, base, preview, has) = resolve_overlay(Some(&p), &live);
        assert!(!preview && has && base.is_none());
        assert_eq!(eff, live);
        let (eff, base, preview, has) = resolve_overlay(None, &live);
        assert!(!preview && !has && base.is_none());
        assert_eq!(eff, live);
    }
}
