use crate::AppState;
use nokt_types::{MaskOperation, PhotoId, RawProfile, SplitToningParams};

pub struct ModifiedGroups {
    pub tone: bool,
    pub curves: bool,
    pub color: bool,
    pub masks: bool,
    pub detail: bool,
}

impl AppState {
    /// Library badges follow the current committed grade, including restored sidecars.
    /// Ratings, framing, repairs, and uncommitted previews are independent of grading.
    #[must_use]
    pub fn is_graded(&self, id: PhotoId) -> bool {
        let Some(history) = self.histories.get(&id) else {
            return false;
        };
        let p = history.current();
        // A new RAW requests Camera until decode resolves the match or falls back to Natural.
        let pending_camera = p.profile == RawProfile::Camera && p.camera_match.is_none();
        (!pending_camera && p.profile != p.default_profile())
            || !p.has_neutral_tone_and_color()
            || p.grain.amount > 0.
            || (p.lut_path.is_some() && p.lut_intensity > 0.)
            || p.masks.iter().any(|mask| {
                mask.operation == MaskOperation::Independent
                    && mask.enabled
                    && mask.opacity > 0.
                    && !mask.adjustments.is_neutral()
            })
    }

    /// Compare stored controls, including latent settings like hue at zero saturation.
    pub fn modified_groups(&self) -> ModifiedGroups {
        let p = self.live_params();
        let changed = |v: f32| v.abs() > 1e-4;
        ModifiedGroups {
            tone: p.profile != self.default_profile()
                || p.vignette_shape != Default::default()
                || [
                    p.temperature - p.reference_temperature,
                    p.tint,
                    p.exposure,
                    p.contrast,
                    p.highlights,
                    p.shadows,
                    p.whites,
                    p.blacks,
                    p.vignette,
                ]
                .into_iter()
                .any(changed),
            curves: !p.master_curve.is_empty()
                || !p.tone_curve.is_identity()
                || p.channels.iter().any(|curve| !curve.is_empty()),
            color: changed(p.vibrance)
                || changed(p.saturation)
                || p.monochrome
                || !p.hsl.is_neutral()
                || !p
                    .split_toning
                    .approx_eq(&SplitToningParams::neutral(), 1e-4),
            masks: !p.masks.is_empty(),
            detail: p.detail != Default::default()
                || p.grain != Default::default()
                || p.defringe != Default::default()
                || !p.repairs.is_empty()
                || p.optics != Default::default()
                || p.lut_path.is_some()
                || changed(p.lut_intensity - 100.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Adjustment, EditHistory};
    use nokt_types::{CameraCalibration, CameraMatch, EditParams, MaskKind, MaskLayer, PhotoEntry};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn grade_follows_committed_history_independently_of_marks_and_framing() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("photo.png");
        image::RgbImage::new(4, 4).save(&path)?;
        let mut state = AppState::default();
        state.open_directory(dir.path())?;
        let id = state.active_entry().ok_or("photo")?.id;
        assert!(!state.is_graded(id));
        state.mark(5);
        state.mark(6);
        state.set_color_label(nokt_types::ColorLabel::Red);
        state.set_crop([0.1, 0., 0., 0.]);
        state.apply_committed(|p| p.repairs.push(Default::default()));
        state.set_exposure_live(0.5);
        assert!(!state.is_graded(id));
        assert!(state.commit_live_edit());
        assert!(state.is_graded(id));
        let snapshot = state.create_snapshot("bright").ok_or("snapshot")?;
        state.undo();
        assert!(!state.is_graded(id));
        state.redo();
        assert!(state.is_graded(id));
        state.reset_adjustment(Adjustment::Exposure);
        assert!(!state.is_graded(id));
        state.restore_snapshot(snapshot);
        assert!(state.is_graded(id));
        state.reset_edits();
        assert!(!state.is_graded(id));
        assert_eq!(state.marks(id), (5, true, false));
        Ok(())
    }

    #[test]
    fn raw_defaults_are_ungraded_before_and_after_camera_matching() -> TestResult {
        let mut state = AppState::default();
        let id = PhotoEntry::from_path("frame.nef".into()).ok_or("raw")?.id;
        let initial = EditParams {
            calibration: CameraCalibration::Reconstruct,
            profile: RawProfile::Camera,
            pending_reference: true,
            ..Default::default()
        };
        let fit = CameraMatch {
            tone: std::array::from_fn(|i| i as f32 / 32.),
            chroma: [[1., 0., 0.], [0., 1., 0.]],
        };
        for camera in [None, Some(fit)] {
            state
                .histories
                .insert(id, EditHistory::new(initial.clone()));
            assert!(!state.is_graded(id));
            state.anchor_camera(id, 4250., camera);
            assert!(!state.is_graded(id));
            let history = state.histories.get_mut(&id).ok_or("history")?;
            let mut params = history.current().clone();
            params.profile = RawProfile::Portrait;
            history.commit(params);
            assert!(state.is_graded(id));
        }
        Ok(())
    }

    #[test]
    fn only_active_luts_and_local_adjustments_count_as_grades() -> TestResult {
        let mut state = AppState::default();
        let id = PhotoEntry::from_path("frame.jpg".into()).ok_or("photo")?.id;
        let mut params = EditParams {
            lut_path: Some("look.cube".into()),
            lut_intensity: 0.,
            masks: vec![MaskLayer::new_default(1, MaskKind::RadialGradient)],
            ..Default::default()
        };
        let mut graded = |p: &EditParams| {
            state.histories.insert(id, EditHistory::new(p.clone()));
            state.is_graded(id)
        };
        assert!(!graded(&params));
        params.masks[0].adjustments.saturation = 20.;
        assert!(graded(&params));
        params.masks[0].enabled = false;
        assert!(!graded(&params));
        params.lut_intensity = 50.;
        assert!(graded(&params));
        params.lut_path = None;
        assert!(!graded(&params));
        params.monochrome = true;
        assert!(graded(&params));
        Ok(())
    }

    #[test]
    fn markers_follow_live_values_undo_and_latent_parameters() {
        let mut state = AppState::default();
        let initial = state.modified_groups();
        assert!(
            !initial.tone && !initial.curves && !initial.color && !initial.masks && !initial.detail
        );
        state.preview_adjustment(Adjustment::SplitBalance, 42.);
        state.preview_adjustment(Adjustment::Exposure, 1.);
        state.preview_adjustment(Adjustment::DetailRadius, 2.);
        let flags = state.modified_groups();
        assert!(flags.color && flags.tone && flags.detail);
        assert!(!flags.curves && !flags.masks);
        state.commit_live_edit();
        state.undo();
        let flags = state.modified_groups();
        assert!(!flags.color && !flags.tone && !flags.detail);
        state.redo();
        assert!(state.modified_groups().color);
    }
}
