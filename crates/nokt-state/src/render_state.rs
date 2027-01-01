//! Unified render snapshot consumed by L5 rendering entry points.

use std::sync::Arc;

use nokt_color::lut::CubeLut;
use nokt_types::{CompareBaseline, CompareMode, EditParams};

use crate::AppState;

/// Single source of truth for everything L5 needs to submit one canvas frame.
///
/// Replaces panel-specific reads of `live_params()` so AI proposals are never lost on split
/// drags, tab switches, viewport rebuilds or decode callbacks.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderStateSnapshot {
    /// Effective parameters to render: blended AI preview when active, otherwise live manual.
    pub effective_params: EditParams,
    /// AI pre-intervention baseline (`proposal.base`) while an active proposal exists.
    pub ai_base_params: Option<EditParams>,
    pub active_lut: Option<Arc<CubeLut>>,
    pub ai_preview_active: bool,
    pub has_active_ai_proposal: bool,
    pub compare_mode: CompareMode,
    pub compare_baseline: CompareBaseline,
    pub split_position: f32,
    pub embedded_preview: bool,
    pub active_mask_index: Option<usize>,
    pub show_mask_overlay: bool,
}

impl AppState {
    /// Updates which baseline Before/Split comparison displays.
    pub fn set_compare_baseline(&mut self, baseline: CompareBaseline) -> CompareBaseline {
        self.compare_baseline = baseline;
        self.compare_baseline
    }

    /// Returns the active comparison baseline.
    #[must_use]
    pub const fn compare_baseline(&self) -> CompareBaseline {
        self.compare_baseline
    }

    /// L5 notifies when a crop/slider/mask drag gesture starts or ends.
    pub fn set_interactive_gesture_active(&mut self, active: bool) {
        self.interactive_gesture_active = active;
    }

    /// Returns whether an interactive drag gesture is currently in progress.
    #[must_use]
    pub const fn interactive_gesture_active(&self) -> bool {
        self.interactive_gesture_active
    }

    /// Produces the single unified canvas snapshot for all L5 rendering entry points.
    #[must_use]
    pub fn render_snapshot(&self) -> RenderStateSnapshot {
        let (proposal, live) = self.ai_current_proposal_and_live();
        let (effective_params, ai_base_params, ai_preview_active, has_active_ai_proposal) =
            crate::ai::session::resolve_overlay(proposal.as_ref(), &live);
        let active_lut = effective_params
            .lut_path
            .as_ref()
            .and_then(|path| self.lut_cache.get(path))
            .cloned();
        RenderStateSnapshot {
            effective_params,
            ai_base_params,
            active_lut,
            ai_preview_active,
            has_active_ai_proposal,
            compare_mode: self.compare_mode,
            compare_baseline: self.compare_baseline,
            split_position: self.split_position,
            embedded_preview: self.uses_embedded_preview(),
            active_mask_index: self.active_mask_index,
            show_mask_overlay: self.show_mask_overlay,
        }
    }
}
