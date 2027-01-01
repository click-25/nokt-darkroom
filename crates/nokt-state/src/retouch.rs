//! Photo-local spot edits. Pointer coordinates arrive in normalized, unwarped source space.
use crate::AppState;
use nokt_types::{EditParams, FilmGrain, MAX_REPAIR_SPOTS, RepairSpot, VignetteShape};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishParameter {
    VignetteMidpoint,
    VignetteFeather,
    VignetteRoundness,
    GrainAmount,
    GrainSize,
    GrainRoughness,
    DefringePurple,
    DefringeGreen,
}

impl FinishParameter {
    pub(super) fn apply(self, p: &mut EditParams, value: Option<f32>) {
        let (slot, neutral) = match self {
            Self::VignetteMidpoint => (
                &mut p.vignette_shape.midpoint,
                VignetteShape::default().midpoint,
            ),
            Self::VignetteFeather => (
                &mut p.vignette_shape.feather,
                VignetteShape::default().feather,
            ),
            Self::VignetteRoundness => (&mut p.vignette_shape.roundness, 0.),
            Self::GrainAmount => (&mut p.grain.amount, 0.),
            Self::GrainSize => (&mut p.grain.size, FilmGrain::default().size),
            Self::GrainRoughness => (&mut p.grain.roughness, FilmGrain::default().roughness),
            Self::DefringePurple => (&mut p.defringe.purple, 0.),
            Self::DefringeGreen => (&mut p.defringe.green, 0.),
        };
        *slot = value.unwrap_or(neutral);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepairHandle {
    pub index: usize,
    pub source: bool,
}

impl AppState {
    /// Select the active donor or a destination pin. Clicking elsewhere creates a spot and
    /// starts dragging its donor. A click without a drag uses an adjacent sample.
    pub fn begin_repair(
        &mut self,
        active: Option<usize>,
        draft: RepairSpot,
        aspect: f32,
        hit_radius: f32,
    ) -> Option<RepairHandle> {
        let mut spot = draft.clamped();
        let aspect = aspect.clamp(0.01, 100.);
        let spots = &self.live_params().repairs;
        let hit = |p: [f32; 2]| {
            let dx = (p[0] - spot.center[0]) * aspect;
            let dy = p[1] - spot.center[1];
            dx * dx + dy * dy <= hit_radius * hit_radius
        };
        if let Some(index) = active
            && spots.get(index).is_some_and(|s| hit(s.source))
        {
            return Some(RepairHandle {
                index,
                source: true,
            });
        }
        if let Some(index) = spots.iter().rposition(|s| hit(s.center)) {
            return Some(RepairHandle {
                index,
                source: false,
            });
        }
        if spots.len() >= MAX_REPAIR_SPOTS {
            return None;
        }
        let index = spots.len();
        let axis = usize::from(aspect < 1.);
        let distance = (spot.radius * 2.8).max(0.04).max(hit_radius * 2.5) / aspect.max(1.);
        let center = spot.center[axis];
        spot.source = spot.center;
        spot.source[axis] = if center <= 0.5 {
            (center + distance).min(1. - spot.radius / aspect.max(1.))
        } else {
            (center - distance).max(spot.radius / aspect.max(1.))
        };
        self.update_live(|p| p.repairs.push(spot));
        Some(RepairHandle {
            index,
            source: true,
        })
    }

    pub fn move_repair_live(&mut self, handle: RepairHandle, point: [f32; 2]) {
        if handle.index >= self.live_params().repairs.len() {
            return;
        }
        self.update_live(|p| {
            let s = &mut p.repairs[handle.index];
            if handle.source {
                s.source = point;
            } else {
                s.center = point;
            }
        });
    }

    pub fn set_repair_style_live(&mut self, index: usize, style: RepairSpot) {
        if index >= self.live_params().repairs.len() {
            return;
        }
        self.update_live(|p| {
            let spot = &mut p.repairs[index];
            spot.mode = style.mode;
            spot.radius = style.radius;
            spot.feather = style.feather;
            spot.opacity = style.opacity;
        });
    }

    pub fn remove_repair(&mut self, index: usize) {
        if index < self.live_params().repairs.len() {
            self.apply_committed(|p| {
                p.repairs.remove(index);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_types::{RepairMode, SyncGroups, apply_sync_groups};

    #[test]
    fn edit_repair_in_source_space_and_undo_without_copying_to_other_photos()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut s = AppState::default();
        let draft = RepairSpot::default();
        let handle = s
            .begin_repair(None, draft, 1.5, 0.01)
            .ok_or("missing repair")?;
        assert!(handle.source);
        assert_ne!(s.live_params().repairs[0].source, draft.center);
        s.move_repair_live(handle, [0.7, 0.6]);
        s.move_repair_live(handle, [0.8, 0.3]);
        assert!(s.commit_live_edit());
        assert!(s.modified_groups().detail);
        let edited = s.live_params().clone();
        assert_eq!(edited.repairs[0].source, [0.8, 0.3]);
        assert_eq!(
            s.begin_repair(
                Some(0),
                RepairSpot {
                    center: [0.8, 0.3],
                    ..draft
                },
                1.5,
                0.01
            ),
            Some(handle)
        );
        let dest = s
            .begin_repair(Some(0), draft, 1.5, 0.01)
            .ok_or("missing center")?;
        assert!(!dest.source);
        s.move_repair_live(dest, [0.45, 0.55]);
        s.set_repair_style_live(
            0,
            RepairSpot {
                radius: 1.,
                opacity: -5.,
                mode: RepairMode::Clone,
                ..draft
            },
        );
        assert!(s.commit_live_edit());
        let spot = s.live_params().repairs[0];
        assert_eq!(
            (spot.center, spot.radius, spot.opacity, spot.mode),
            ([0.45, 0.55], 0.25, 0., RepairMode::Clone)
        );
        let neutral = EditParams::neutral();
        assert_eq!(
            apply_sync_groups(&edited, &neutral, SyncGroups::all()),
            neutral
        );
        assert_eq!(
            apply_sync_groups(&neutral, &edited, SyncGroups::all()),
            edited
        );
        s.remove_repair(0);
        assert!(s.live_params().repairs.is_empty());
        s.undo();
        assert_eq!(s.live_params().repairs[0], spot);
        s.undo();
        assert_eq!(*s.live_params(), edited);
        s.undo();
        assert!(!s.modified_groups().detail);
        s.redo();
        assert_eq!(*s.live_params(), edited);
        Ok(())
    }

    #[test]
    fn multiple_spots_keep_their_styles_and_move_independently()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut s = AppState::default();
        let first = s
            .begin_repair(None, RepairSpot::default(), 1., 0.01)
            .ok_or("first")?;
        s.move_repair_live(first, [0.52, 0.40]);
        s.commit_live_edit();
        let original = s.live_params().repairs[0];
        let draft = RepairSpot {
            center: [0.2, 0.3],
            mode: RepairMode::Clone,
            radius: 0.06,
            ..Default::default()
        };
        let second = s.begin_repair(Some(0), draft, 1., 0.01).ok_or("second")?;
        s.move_repair_live(second, [0.15, 0.8]);
        s.commit_live_edit();
        assert_eq!(s.live_params().repairs[0], original);
        let copy = s.live_params().repairs[1];
        assert_eq!(
            (copy.radius, copy.mode, copy.source),
            (0.06, RepairMode::Clone, [0.15, 0.8])
        );
        let pin = s
            .begin_repair(Some(1), original, 1., 0.01)
            .ok_or("first pin")?;
        assert_eq!(
            pin,
            RepairHandle {
                index: 0,
                source: false
            }
        );
        s.move_repair_live(pin, [0.9, 0.9]);
        s.commit_live_edit();
        assert_eq!(s.live_params().repairs[1], copy);
        s.remove_repair(0);
        assert_eq!(s.live_params().repairs, vec![copy]);
        s.undo();
        s.undo();
        assert_eq!(s.live_params().repairs, vec![original, copy]);
        Ok(())
    }

    #[test]
    fn repair_defaults_clamp_and_capacity_is_explicit() {
        let mut s = AppState::default();
        let draft = RepairSpot {
            center: [0.01, 0.9],
            radius: f32::NAN,
            ..Default::default()
        };
        assert!(s.begin_repair(None, draft, 0.6, 0.01).is_some());
        let spot = s.live_params().repairs[0];
        assert_eq!(spot.radius, RepairSpot::default().radius);
        assert!(spot.source[1] < spot.center[1]);
        s.update_live(|p| p.repairs = vec![spot; MAX_REPAIR_SPOTS + 1]);
        assert_eq!(s.live_params().repairs.len(), MAX_REPAIR_SPOTS);
        assert_eq!(s.begin_repair(None, RepairSpot::default(), 0.6, 0.01), None);
    }
}
