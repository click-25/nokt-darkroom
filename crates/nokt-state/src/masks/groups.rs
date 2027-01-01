use super::*;
use nokt_types::{MaskOperation, SemanticMask};

impl AppState {
    pub fn add_semantic_mask(&mut self, mask: SemanticMask, name: String) -> Option<usize> {
        let mut layer = MaskLayer::new_default(0, MaskKind::Semantic);
        layer.name = name;
        layer.semantic = Some(mask);
        self.append_mask(layer)
    }

    pub(super) fn append_mask(&mut self, mut layer: MaskLayer) -> Option<usize> {
        let index = self.live_params.masks.len();
        if index >= MAX_MASKS {
            return None;
        }
        layer.id = self.allocate_mask_id();
        if matches!(
            layer.kind,
            MaskKind::Brush | MaskKind::ColorRange | MaskKind::Semantic
        ) {
            self.show_mask_overlay = true;
        }
        self.apply_committed(|p| p.masks.push(layer));
        self.active_mask_index = Some(index);
        Some(index)
    }

    fn allocate_mask_id(&mut self) -> u32 {
        let mut id = self.next_mask_id;
        while self.live_params.masks.iter().any(|m| m.id == id) {
            id = id.wrapping_add(1).max(1);
        }
        self.next_mask_id = id.wrapping_add(1).max(1);
        id
    }

    /// All operands of an adjustment group use the base layer's local controls.
    #[must_use]
    pub fn active_mask_base_index(&self) -> Option<usize> {
        self.live_params
            .masks
            .get(..=self.active_mask_index?)?
            .iter()
            .rposition(|m| m.operation == MaskOperation::Independent)
    }

    pub fn set_mask_operation(&mut self, operation: MaskOperation) {
        if self.active_mask_index.is_some_and(|i| i > 0)
            && self.active_mask().is_some_and(|m| m.operation != operation)
        {
            self.apply_active_mask_committed(|m| m.operation = operation);
            self.show_mask_overlay = true;
        }
    }

    pub fn rename_active_mask(&mut self, name: String) {
        self.apply_active_mask_committed(|m| m.name = name);
    }

    /// Duplicating a base copies its whole group. Duplicating an operand keeps it in the group.
    #[must_use]
    pub fn can_duplicate_mask(&self) -> bool {
        self.duplicate_range().is_some()
    }

    fn duplicate_range(&self) -> Option<std::ops::Range<usize>> {
        let start = self.active_mask_index?;
        let masks = &self.live_params.masks;
        let count = if masks.get(start)?.operation == MaskOperation::Independent {
            1 + masks[start + 1..]
                .iter()
                .take_while(|m| m.operation != MaskOperation::Independent)
                .count()
        } else {
            1
        };
        (masks.len() + count <= MAX_MASKS).then_some(start..start + count)
    }

    pub fn duplicate_active_mask(&mut self) -> Option<usize> {
        let range = self.duplicate_range()?;
        let insert = range.end;
        let mut copies = self.live_params.masks[range].to_vec();
        for copy in &mut copies {
            copy.id = self.allocate_mask_id();
        }
        if let Some(first) = copies.first_mut().filter(|m| !m.name.is_empty()) {
            first.name = format!("{} (2)", first.name.chars().take(60).collect::<String>());
        }
        self.apply_committed(|p| {
            p.masks.splice(insert..insert, copies);
        });
        self.active_mask_index = Some(insert);
        Some(insert)
    }

    /// Promote the first surviving operand when a base is removed, never attach it to
    /// an unrelated group. Preserve the group's adjustment settings on promotion.
    pub fn remove_mask(&mut self, index: usize) {
        if index >= self.live_params.masks.len() {
            return;
        }
        let selected = self.active_mask_index;
        self.apply_committed(|p| {
            let removed = p.masks.remove(index);
            if removed.operation == MaskOperation::Independent
                && let Some(next) = p.masks.get_mut(index)
                && next.operation != MaskOperation::Independent
            {
                next.operation = MaskOperation::Independent;
                next.adjustments = removed.adjustments;
            }
        });
        self.active_mask_index = selected.map(|i| i - usize::from(i > index));
        self.clamp_active_mask_selection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Adjustment, MaskParameter};
    use nokt_types::{SyncGroups, apply_sync_groups};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn grouping_routes_local_edits_and_duplicate_preserves_independent_history() -> TestResult {
        let mut state = AppState::default();
        let matte = SemanticMask::new(2, 1, vec![255, 0]).ok_or("matte")?;
        state.add_semantic_mask(matte, "主体".into());
        state.rename_active_mask("  前景  ".into());
        state.add_mask(MaskKind::Brush);
        state.set_mask_operation(MaskOperation::Subtract);
        assert_eq!(state.active_mask_base_index(), Some(0));
        let exposure = Adjustment::Mask(MaskParameter::Exposure);
        state.preview_adjustment(exposure, 0.3);
        state.preview_adjustment(exposure, 0.7);
        assert!(state.commit_live_edit());
        let p = state.live_params();
        assert_eq!(p.masks[0].adjustments.exposure, 0.7);
        assert!(p.masks[1].adjustments.is_neutral());
        state.reset_adjustment(exposure);
        assert!(state.live_params().masks[0].adjustments.is_neutral());
        state.undo();
        assert_eq!(state.live_params().masks[0].adjustments.exposure, 0.7);
        state.select_mask(0);
        assert_eq!(state.duplicate_active_mask(), Some(2));
        let layers = &state.live_params().masks;
        assert_eq!(layers[0].name, "前景");
        assert_eq!(layers[2].name, "前景 (2)");
        assert_eq!(layers[2].semantic, layers[0].semantic);
        assert_eq!(layers[3].operation, MaskOperation::Subtract);
        assert_ne!(layers[0].id, layers[2].id);
        assert_ne!(layers[1].id, layers[3].id);
        state.remove_mask(2);
        assert_eq!(
            state.live_params().masks[2].operation,
            MaskOperation::Independent
        );
        assert_eq!(state.live_params().masks[2].adjustments.exposure, 0.7);
        state.undo();
        assert_eq!(state.live_params().masks.len(), 4);
        state.undo();
        assert_eq!(state.live_params().masks.len(), 2);
        Ok(())
    }

    #[test]
    fn erased_segments_survive_sync_and_clear_as_one_undoable_edit() -> TestResult {
        let mut state = AppState::default();
        state.add_mask(MaskKind::RadialGradient);
        state.add_mask(MaskKind::Brush);
        state.set_mask_operation(MaskOperation::Add);
        assert!(state.paint([0.1, 0.1, 0.2, 0.2]));
        assert!(state.paint_segment([0.2, 0.2, 0.4, 0.4], true));
        assert!(state.paint_segment([0.4, 0.4, 0.5, 0.5], true));
        assert!(state.paint([0.5, 0.5, 0.6, 0.6]));
        state.commit_live_edit();
        let strokes = state.active_mask().ok_or("no brush")?;
        assert_eq!(strokes.strokes.len(), 3);
        assert_eq!(strokes.erased, vec![false, true]);
        let target = EditParams::neutral_with_as_shot(4200.);
        let applied = apply_sync_groups(
            state.live_params(),
            &target,
            SyncGroups {
                masks: true,
                ..SyncGroups::none()
            },
        );
        assert_eq!(applied.masks, state.live_params().masks);
        assert_eq!(applied.reference_temperature, target.reference_temperature);
        assert!(state.clear_active_brush_strokes());
        assert!(state.active_mask().ok_or("no brush")?.erased.is_empty());
        state.undo();
        assert_eq!(state.live_params().masks, applied.masks);
        Ok(())
    }

    #[test]
    fn advanced_mask_sliders_drag_commit_reset_and_undo() -> TestResult {
        let mut s = AppState::default();
        s.add_mask(MaskKind::LinearGradient);
        for parameter in [
            MaskParameter::Whites,
            MaskParameter::Blacks,
            MaskParameter::Clarity,
            MaskParameter::Texture,
            MaskParameter::Dehaze,
            MaskParameter::HueShift,
        ] {
            let key = Adjustment::Mask(parameter);
            let before = s.active_history().position();
            s.preview_adjustment(key, 15.);
            s.preview_adjustment(key, 50.);
            assert!(s.commit_live_edit());
            assert_eq!(s.active_history().position(), before + 1);
            let edited = s.active_mask().ok_or("mask")?.adjustments;
            assert!(!edited.is_neutral());
            s.reset_adjustment(key);
            assert!(s.active_mask().ok_or("mask")?.adjustments.is_neutral());
            s.undo();
            assert_eq!(s.active_mask().ok_or("mask")?.adjustments, edited);
            s.undo();
            assert!(s.active_mask().ok_or("mask")?.adjustments.is_neutral());
        }
        Ok(())
    }
}
