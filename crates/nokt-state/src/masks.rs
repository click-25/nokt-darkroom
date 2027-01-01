use super::*;
mod groups;

impl AppState {
    // --- Parametric Local Mask Actions ---

    /// Returns the index of the currently selected mask layer, if any.
    #[must_use]
    pub const fn active_mask_index(&self) -> Option<usize> {
        self.active_mask_index
    }

    /// Returns a reference to the active [`MaskLayer`], if any.
    #[must_use]
    pub fn active_mask(&self) -> Option<&MaskLayer> {
        self.active_mask_index
            .and_then(|idx| self.live_params.masks.get(idx))
    }

    /// Returns whether ruby-red mask coverage overlay is enabled.
    #[must_use]
    pub const fn show_mask_overlay(&self) -> bool {
        self.show_mask_overlay
    }

    /// Toggles ruby-red mask coverage overlay visibility.
    pub fn toggle_mask_overlay(&mut self) -> bool {
        self.show_mask_overlay = !self.show_mask_overlay;
        self.show_mask_overlay
    }

    /// Adds a new parametric mask of `kind` (up to [`MAX_MASKS`]) and selects it (undoable).
    pub fn add_mask(&mut self, kind: MaskKind) -> Option<usize> {
        if kind == MaskKind::Semantic {
            return None;
        }
        self.append_mask(MaskLayer::new_default(0, kind))
    }

    /// Selects a mask layer by index.
    pub fn select_mask(&mut self, index: usize) {
        if index < self.live_params.masks.len() {
            self.active_mask_index = Some(index);
        }
    }

    /// Toggles `enabled` on mask at `index` (undoable).
    pub fn toggle_mask_enabled(&mut self, index: usize) {
        self.apply_committed(|p| {
            if let Some(m) = p.masks.get_mut(index) {
                m.enabled = !m.enabled;
            }
        });
    }

    /// Toggles `inverted` on mask at `index` (undoable).
    pub fn toggle_mask_inverted(&mut self, index: usize) {
        self.apply_committed(|p| {
            if let Some(m) = p.masks.get_mut(index) {
                m.inverted = !m.inverted;
            }
        });
    }

    /// Mutates the currently selected mask live during interactive dragging.
    pub fn update_active_mask_live(&mut self, f: impl FnOnce(&mut MaskLayer)) {
        let Some(idx) = self.active_mask_index else {
            return;
        };
        self.update_live(|p| {
            if let Some(m) = p.masks.get_mut(idx) {
                f(m);
            }
        });
    }

    /// Commits a discrete mutation on the currently selected mask.
    pub fn apply_active_mask_committed(&mut self, f: impl FnOnce(&mut MaskLayer)) {
        let Some(idx) = self.active_mask_index else {
            return;
        };
        self.apply_committed(|p| {
            if let Some(m) = p.masks.get_mut(idx) {
                f(m);
            }
        });
    }

    /// Updates linear gradient start/end endpoints during interactive canvas drag.
    pub fn set_active_mask_linear_live(&mut self, sx: f32, sy: f32, ex: f32, ey: f32) {
        self.update_active_mask_live(|m| {
            m.start_x = sx;
            m.start_y = sy;
            m.end_x = ex;
            m.end_y = ey;
        });
    }

    /// Updates radial mask center during interactive canvas drag.
    pub fn set_active_mask_radial_center_live(&mut self, cx: f32, cy: f32) {
        self.update_active_mask_live(|m| {
            m.center_x = cx;
            m.center_y = cy;
        });
    }

    /// Updates radial mask center, radii, feather, and rotation atomically during canvas drag.
    pub fn set_active_mask_radial_geometry_live(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        feather: f32,
        rotation: f32,
    ) {
        self.update_active_mask_live(|m| {
            m.center_x = cx;
            m.center_y = cy;
            m.radius_x = rx;
            m.radius_y = ry;
            m.feather = feather;
            m.rotation = rotation;
        });
    }

    /// Resets the currently selected mask's local adjustments back to neutral (undoable).
    pub fn reset_active_mask_adjustments(&mut self) {
        if let Some(idx) = self.active_mask_base_index() {
            self.apply_committed(|p| p.masks[idx].adjustments = MaskAdjustments::neutral());
        }
    }

    /// Clears all painted strokes on the active brush mask (single undoable step).
    pub fn clear_active_brush_strokes(&mut self) -> bool {
        let has_strokes = self
            .active_mask()
            .is_some_and(|m| m.kind == MaskKind::Brush && !m.strokes.is_empty());
        if !has_strokes {
            return false;
        }
        self.apply_active_mask_committed(|m| {
            m.strokes.clear();
            m.stroke_radii.clear();
            m.erased.clear();
        });
        true
    }

    /// Nudges the active brush mask tool radius up or down (`[` / `]` shortcuts).
    /// Updates live without pushing per-tap undo entries, since existing strokes keep their own radii.
    pub fn nudge_active_brush_radius(&mut self, increase: bool) -> bool {
        let Some(current) = self
            .active_mask()
            .filter(|m| m.kind == MaskKind::Brush)
            .map(|m| m.radius_x)
        else {
            return false;
        };
        let min_step = nokt_types::BRUSH_RADIUS_MIN * 0.25;
        let next = if increase {
            (current * 1.25)
                .max(current + min_step)
                .min(nokt_types::BRUSH_RADIUS_MAX)
        } else {
            (current / 1.25)
                .min(current - min_step)
                .max(nokt_types::BRUSH_RADIUS_MIN)
        };
        if (next - current).abs() <= 1e-6 {
            return false;
        }
        self.update_active_mask_live(|m| {
            m.radius_x = next;
        });
        true
    }

    pub(super) fn clamp_active_mask_selection(&mut self) {
        let len = self.live_params.masks.len();
        if len == 0 {
            self.active_mask_index = None;
        } else if let Some(idx) = self.active_mask_index
            && idx >= len
        {
            self.active_mask_index = Some(len - 1);
        }
    }

    pub(super) fn sync_next_mask_id(&mut self) {
        let max_id = self
            .live_params
            .masks
            .iter()
            .map(|m| m.id)
            .max()
            .unwrap_or(0);
        self.next_mask_id = self.next_mask_id.max(max_id.saturating_add(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_lifecycle_enforces_limit_overlay_and_stable_ids() {
        let mut state = AppState::default();
        assert!(!state.show_mask_overlay());
        assert!(state.toggle_mask_overlay());
        assert!(state.show_mask_overlay());
        assert!(!state.toggle_mask_overlay());

        assert_eq!(state.add_mask(MaskKind::LinearGradient), Some(0));
        assert!(!state.show_mask_overlay());
        assert_eq!(state.add_mask(MaskKind::Brush), Some(1));
        assert!(state.show_mask_overlay());
        assert_eq!(state.add_mask(MaskKind::ColorRange), Some(2));
        assert_eq!(state.add_mask(MaskKind::RadialGradient), Some(3));
        for i in 4..MAX_MASKS {
            assert_eq!(state.add_mask(MaskKind::Brush), Some(i));
        }
        assert_eq!(state.add_mask(MaskKind::RadialGradient), None);
        assert_eq!(state.live_params().masks.len(), MAX_MASKS);
        let ids: Vec<u32> = state.live_params().masks.iter().map(|m| m.id).collect();
        assert_eq!(ids, (1..=MAX_MASKS as u32).collect::<Vec<_>>());

        state.select_mask(1);
        assert_eq!(state.active_mask_index(), Some(1));
        state.select_mask(MAX_MASKS);
        assert_eq!(state.active_mask_index(), Some(1));

        state.remove_mask(MAX_MASKS);
        assert_eq!(state.live_params().masks.len(), MAX_MASKS);
        for i in (4..MAX_MASKS).rev() {
            state.remove_mask(i);
        }
        state.select_mask(3);
        state.remove_mask(3);
        assert_eq!(state.active_mask_index(), Some(2));
        assert_eq!(state.live_params().masks.len(), 3);

        assert_eq!(state.add_mask(MaskKind::RadialGradient), Some(3));
        assert_eq!(state.live_params().masks[3].id, MAX_MASKS as u32 + 1);

        while !state.live_params().masks.is_empty() {
            state.remove_mask(0);
        }
        assert_eq!(state.active_mask_index(), None);
        assert!(state.active_mask().is_none());
    }

    #[test]
    fn mask_toggles_geometry_and_reset_are_clamped_and_undoable()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        state.add_mask(MaskKind::RadialGradient);

        state.toggle_mask_enabled(0);
        assert!(!state.live_params().masks[0].enabled);
        assert!(state.undo().is_some());
        assert!(state.live_params().masks[0].enabled);

        state.toggle_mask_inverted(0);
        assert!(state.live_params().masks[0].inverted);
        assert!(state.undo().is_some());
        assert!(!state.live_params().masks[0].inverted);
        let position = state.active_history().position();
        state.toggle_mask_enabled(99);
        assert_eq!(state.active_history().position(), position);

        state.preview_adjustment(crate::Adjustment::Mask(crate::MaskParameter::Exposure), 1.5);
        state.commit_live_edit();
        state.reset_active_mask_adjustments();
        assert_eq!(
            state.active_mask().map(|m| m.adjustments.exposure),
            Some(0.0)
        );
        assert!(state.undo().is_some());
        assert_eq!(
            state.active_mask().map(|m| m.adjustments.exposure),
            Some(1.5)
        );

        state.set_active_mask_radial_center_live(2.0, -1.0);
        assert_eq!(
            state.active_mask().map(|m| (m.center_x, m.center_y)),
            Some((1.0, 0.0))
        );
        state.set_active_mask_radial_geometry_live(0.4, 0.6, 0.9, 0.2, 30.0, 270.0);
        {
            let mask = state.active_mask().ok_or("active mask")?;
            assert_eq!((mask.center_x, mask.center_y), (0.4, 0.6));
            assert_eq!((mask.radius_x, mask.radius_y), (0.9, 0.2));
            assert_eq!((mask.feather, mask.rotation), (30.0, 180.0));
        }
        assert!(state.commit_live_edit());
        assert!(state.undo().is_some());
        assert_eq!(state.active_mask().map(|m| m.radius_x), Some(0.30));

        let mut linear = AppState::default();
        linear.add_mask(MaskKind::LinearGradient);
        linear.set_active_mask_linear_live(0.1, 0.2, 0.9, 0.8);
        {
            let mask = linear.active_mask().ok_or("linear mask")?;
            assert_eq!((mask.start_x, mask.start_y), (0.1, 0.2));
            assert_eq!((mask.end_x, mask.end_y), (0.9, 0.8));
        }
        linear.apply_active_mask_committed(|m| m.adjustments.saturation = -40.0);
        assert!(linear.undo().is_some());
        assert_eq!(
            linear.active_mask().map(|m| m.adjustments.saturation),
            Some(0.0)
        );
        Ok(())
    }

    #[test]
    fn mask_operations_without_selection_are_inert() {
        let mut state = AppState::default();
        state.set_active_mask_linear_live(0.1, 0.2, 0.3, 0.4);
        state.set_active_mask_radial_center_live(0.2, 0.3);
        state.set_active_mask_radial_geometry_live(0.1, 0.2, 0.3, 0.4, 5.0, 10.0);
        state.update_active_mask_live(|m| m.opacity = 10.0);
        state.apply_active_mask_committed(|m| m.enabled = false);
        state.reset_active_mask_adjustments();
        assert!(!state.can_undo());
        assert!(!state.show_mask_overlay());
        assert!(state.toggle_mask_overlay());
        assert!(state.show_mask_overlay());
    }

    #[test]
    fn mask_id_sync_and_selection_clamp_follow_loaded_layers() {
        let mut state = AppState::default();
        state.live_params.masks = vec![
            MaskLayer::new_default(7, MaskKind::Brush),
            MaskLayer::new_default(3, MaskKind::RadialGradient),
        ];
        state.next_mask_id = 1;
        state.sync_next_mask_id();
        assert_eq!(state.next_mask_id, 8);
        assert_eq!(state.add_mask(MaskKind::LuminanceRange), Some(2));
        assert_eq!(state.live_params().masks[2].id, 8);

        state.active_mask_index = Some(99);
        state.clamp_active_mask_selection();
        assert_eq!(state.active_mask_index(), Some(2));
        state.live_params.masks.clear();
        state.clamp_active_mask_selection();
        assert_eq!(state.active_mask_index(), None);
    }

    #[test]
    fn brush_radius_nudge_steps_smoothly_down_to_fine_minimum()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        state.add_mask(MaskKind::Brush);
        let history_before = state.active_history().position();
        let mut prev = state.active_mask().ok_or("brush")?.radius_x;
        assert!(prev > nokt_types::BRUSH_RADIUS_MIN);

        let mut steps = 0;
        while state.nudge_active_brush_radius(false) {
            let cur = state.active_mask().ok_or("brush")?.radius_x;
            assert!(cur < prev, "step {steps} must strictly decrease");
            prev = cur;
            steps += 1;
            assert!(steps < 64, "nudge must converge to floor");
        }
        assert!((prev - nokt_types::BRUSH_RADIUS_MIN).abs() <= 1e-6);
        assert!(!state.nudge_active_brush_radius(false));
        assert_eq!(
            state.active_history().position(),
            history_before,
            "repeated brush size nudges must not spam undo history"
        );

        assert!(state.nudge_active_brush_radius(true));
        let raised = state.active_mask().ok_or("brush")?.radius_x;
        assert!(raised > nokt_types::BRUSH_RADIUS_MIN);
        assert!(raised < 0.002, "first step up from floor should stay fine");

        assert!(!state.clear_active_brush_strokes());
        assert!(state.paint([0.2, 0.2, 0.5, 0.5]));
        state.commit_live_edit();
        assert!(state.clear_active_brush_strokes());
        assert!(state.active_mask().ok_or("brush")?.strokes.is_empty());
        assert!(state.active_mask().ok_or("brush")?.stroke_radii.is_empty());
        assert!(state.undo().is_some());
        assert_eq!(state.active_mask().ok_or("brush")?.strokes.len(), 1);
        Ok(())
    }
}
