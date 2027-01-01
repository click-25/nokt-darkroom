//! A proposal owns independent, complete edits for each selectable variant.
use super::{session::RefineNote, types::AiProposalVariant};
use nokt_ai::{
    patch::{NewMaskDescriptor, PatchOutcome},
    providers::UsageInfo,
    quality::QualityHint,
};
use nokt_types::EditParams;

#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub outcome: PatchOutcome,
    pub quality: Vec<QualityHint>,
    pub explanation: String,
}
/// Temporary AI grading proposal (non-destructive, never written to Sidecar until applied).
#[derive(Debug, Clone)]
pub(crate) struct ProposalState {
    pub id: u64,
    pub base: EditParams,
    pub initial: Candidate,
    pub alternatives: Option<Box<[Candidate; 2]>>,
    pub refined: Option<Box<Candidate>>,
    pub active_variant: AiProposalVariant,
    pub strength: f32,
    pub preview_enabled: bool,
    pub stale: bool,
    pub usage: Option<UsageInfo>,
    pub refine_note: Option<RefineNote>,
    pub source_revision: u64,
    pub edit_revision: u64,
}

impl ProposalState {
    pub fn get(&self, v: AiProposalVariant) -> Option<&Candidate> {
        match v {
            AiProposalVariant::Initial => Some(&self.initial),
            AiProposalVariant::Second => self.alternatives.as_ref().map(|a| &a[0]),
            AiProposalVariant::Third => self.alternatives.as_ref().map(|a| &a[1]),
            AiProposalVariant::Refined => self.refined.as_deref(),
        }
    }
    fn active(&self) -> &Candidate {
        self.get(self.active_variant).unwrap_or(&self.initial)
    }
    pub fn text_bytes(&self) -> usize {
        self.initial.explanation.len()
            + self
                .alternatives
                .as_ref()
                .map_or(0, |a| a[0].explanation.len() + a[1].explanation.len())
            + self.refined.as_ref().map_or(0, |r| r.explanation.len())
    }
    pub fn has_refined_variant(&self) -> bool {
        self.refined.is_some()
    }
    pub fn active_target(&self) -> &EditParams {
        &self.active().outcome.target
    }
    pub fn active_explanation(&self) -> &str {
        let text = &self.active().explanation;
        if text.trim().is_empty() {
            &self.initial.explanation
        } else {
            text
        }
    }
    pub fn active_descriptors(&self) -> (&[NewMaskDescriptor], u32) {
        let p = &self.active().outcome;
        (&p.new_masks, p.next_temp_id)
    }
    pub fn active_clamped_fields(&self) -> &[String] {
        &self.active().outcome.clamped_fields
    }
    pub fn active_curve_replaced(&self) -> bool {
        self.active().outcome.curve_replaced
    }
    pub fn active_quality(&self) -> &[QualityHint] {
        &self.active().quality
    }
    /// Effective parameters of the active variant at the current strength (ignores preview toggle).
    #[must_use]
    pub fn blended_effective(&self) -> EditParams {
        nokt_color::blend_edit_params(&self.base, self.active_target(), self.strength)
    }

    /// Effective parameters according to the state table: preview off returns live/committed.
    #[must_use]
    pub fn effective(&self, live: &EditParams) -> EditParams {
        if self.stale {
            return live.clone();
        }
        if self.preview_enabled {
            self.blended_effective()
        } else {
            live.clone()
        }
    }
}
