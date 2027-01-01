use serde::{Deserialize, Serialize};

use super::{EditParams, Geometry, MAX_MASKS, RawProfile, SplitToningParams};

/// Selectable parameter groups for cross-photo Copy / Paste and Batch Sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncGroups {
    /// Temperature and tint (preserves each target's As-Shot `reference_temperature`).
    pub white_balance: bool,
    /// Exposure, contrast, highlights, shadows, whites, blacks, and optical vignette.
    pub tone: bool,
    /// 5-zone tone curve, free-form master curve, and RGB channel curves.
    pub curves: bool,
    /// Vibrance, saturation, monochrome, 8-band HSL, split toning, and creative 3D LUT.
    pub color: bool,
    /// Clarity, texture, dehaze, sharpening, noise reduction, and film grain.
    pub detail: bool,
    /// Chromatic aberration, defringe, optical falloff, distortion, and PTLens profile parameters.
    pub optics: bool,
    /// Crop margins, 90-degree rotation, flip, straighten angle, and perspective tilt.
    pub crop: bool,
    /// All parametric local mask layers.
    pub masks: bool,
}

impl Default for SyncGroups {
    fn default() -> Self {
        Self::default_grade()
    }
}

impl SyncGroups {
    /// Classic global grade selection matching Nokt's original Copy/Paste and Batch Sync
    /// semantics (keeps target white balance, lens optics, crop/geometry, and local masks).
    #[must_use]
    pub const fn default_grade() -> Self {
        Self {
            white_balance: false,
            tone: true,
            curves: true,
            color: true,
            detail: true,
            optics: false,
            crop: false,
            masks: false,
        }
    }

    /// Selects every adjustment group.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            white_balance: true,
            tone: true,
            curves: true,
            color: true,
            detail: true,
            optics: true,
            crop: true,
            masks: true,
        }
    }

    /// Clears all adjustment groups.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            white_balance: false,
            tone: false,
            curves: false,
            color: false,
            detail: false,
            optics: false,
            crop: false,
            masks: false,
        }
    }

    /// Returns `true` if at least one group is selected.
    #[must_use]
    pub const fn any(self) -> bool {
        self.white_balance
            || self.tone
            || self.curves
            || self.color
            || self.detail
            || self.optics
            || self.crop
            || self.masks
    }

    /// Returns `true` if all eight groups are selected.
    #[must_use]
    pub const fn is_all(self) -> bool {
        self.white_balance
            && self.tone
            && self.curves
            && self.color
            && self.detail
            && self.optics
            && self.crop
            && self.masks
    }

    /// Counts how many groups are currently selected (`0..=8`).
    #[must_use]
    pub const fn selected_count(self) -> usize {
        self.white_balance as usize
            + self.tone as usize
            + self.curves as usize
            + self.color as usize
            + self.detail as usize
            + self.optics as usize
            + self.crop as usize
            + self.masks as usize
    }

    /// Computes which sync groups differ from neutral defaults on `params`.
    #[must_use]
    pub fn modified_in(params: &EditParams, _default_profile: RawProfile) -> Self {
        let changed = |v: f32| v.abs() > 1e-4;
        let default_detail = super::Detail::default();
        let default_optics = super::Optics::default();
        let default_geo = Geometry::default();
        Self {
            white_balance: changed(params.temperature - params.reference_temperature)
                || changed(params.tint),
            tone: [
                params.exposure,
                params.contrast,
                params.highlights,
                params.shadows,
                params.whites,
                params.blacks,
                params.vignette,
            ]
            .into_iter()
            .any(changed)
                || params.vignette_shape != Default::default(),
            curves: !params.tone_curve.is_identity()
                || !params.master_curve.is_empty()
                || params.channels.iter().any(|c| !c.is_empty()),
            color: changed(params.vibrance)
                || changed(params.saturation)
                || params.monochrome
                || !params.hsl.is_neutral()
                || !params
                    .split_toning
                    .approx_eq(&SplitToningParams::neutral(), 1e-4)
                || params.lut_path.is_some()
                || changed(params.lut_intensity - 100.0),
            detail: params.detail != default_detail || params.grain != Default::default(),
            optics: params.optics != default_optics
                || params.defringe != Default::default()
                || changed(params.geometry.distortion)
                || params.geometry.lens != default_geo.lens,
            crop: params.crop != [0.0; 4]
                || params.geometry.turns != 0
                || params.geometry.flip_x
                || params.geometry.flip_y
                || changed(params.geometry.angle)
                || changed(params.geometry.horizontal)
                || changed(params.geometry.vertical),
            masks: !params.masks.is_empty(),
        }
    }
}

/// Applies the selected `groups` from `source` onto `target` while always protecting
/// `target`'s camera calibration, rendering profile, camera match, As-Shot anchor and
/// scene-specific repair locations.
#[must_use]
pub fn apply_sync_groups(
    source: &EditParams,
    target: &EditParams,
    groups: SyncGroups,
) -> EditParams {
    let mut out = target.clone();
    if groups.white_balance {
        out.temperature = source.temperature;
        out.tint = source.tint;
    }
    if groups.tone {
        out.exposure = source.exposure;
        out.contrast = source.contrast;
        out.highlights = source.highlights;
        out.shadows = source.shadows;
        out.whites = source.whites;
        out.blacks = source.blacks;
        out.vignette = source.vignette;
        out.vignette_shape = source.vignette_shape;
    }
    if groups.curves {
        out.tone_curve = source.tone_curve;
        out.master_curve = source.master_curve.clone();
        out.channels = source.channels.clone();
    }
    if groups.color {
        out.vibrance = source.vibrance;
        out.saturation = source.saturation;
        out.monochrome = source.monochrome;
        out.hsl = source.hsl;
        out.split_toning = source.split_toning;
        out.lut_path = source.lut_path.clone();
        out.lut_intensity = source.lut_intensity;
    }
    if groups.detail {
        out.detail = source.detail;
        out.grain = source.grain;
    }
    if groups.optics {
        out.optics = source.optics;
        out.defringe = source.defringe;
        out.geometry.distortion = source.geometry.distortion;
        out.geometry.lens = source.geometry.lens;
        out.geometry.lens_tca = source.geometry.lens_tca;
        out.geometry.lens_falloff = source.geometry.lens_falloff;
    }
    if groups.crop {
        out.crop = source.crop;
        out.geometry.turns = source.geometry.turns;
        out.geometry.flip_x = source.geometry.flip_x;
        out.geometry.flip_y = source.geometry.flip_y;
        out.geometry.angle = source.geometry.angle;
        out.geometry.horizontal = source.geometry.horizontal;
        out.geometry.vertical = source.geometry.vertical;
    }
    if groups.masks {
        out.masks = source
            .masks
            .iter()
            .take(MAX_MASKS)
            .enumerate()
            .map(|(i, layer)| {
                let mut cloned = layer.clone();
                cloned.id = (i as u32) + 1;
                cloned
            })
            .collect();
    }
    out.clamped()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CameraCalibration, HslChannel, MaskKind, MaskLayer};

    fn rich_source() -> EditParams {
        let mut p = EditParams::neutral();
        p.calibration = CameraCalibration::Adaptive;
        p.profile = RawProfile::Portrait;
        p.temperature = 6800.0;
        p.reference_temperature = 5200.0;
        p.tint = 14.0;
        p.exposure = 1.25;
        p.contrast = 22.0;
        p.highlights = -35.0;
        p.shadows = 28.0;
        p.whites = 10.0;
        p.blacks = -12.0;
        p.vignette = -18.0;
        p.tone_curve.midtones = 15.0;
        p.master_curve = vec![[0.0, 0.05], [0.5, 0.58], [1.0, 0.96]];
        p.channels[0] = vec![[0.5, 0.6]];
        p.vibrance = 18.0;
        p.saturation = -8.0;
        p.monochrome = true;
        p.hsl.get_mut(HslChannel::Orange).luminance = 12.0;
        p.split_toning.shadows_hue = 210.0;
        p.split_toning.shadows_saturation = 24.0;
        p.lut_path = Some("film.cube".into());
        p.lut_intensity = 65.0;
        p.detail.clarity = 20.0;
        p.detail.amount = 60.0;
        p.optics.red = 4.0;
        p.optics.falloff = 0.8;
        p.geometry.distortion = -12.0;
        p.geometry.lens = [0.01, -0.02, 0.0, 1.0];
        p.geometry.turns = 1;
        p.geometry.flip_x = true;
        p.geometry.angle = 3.5;
        p.geometry.horizontal = 8.0;
        p.crop = [0.05, 0.1, 0.05, 0.1];
        let mut m = MaskLayer::new_default(99, MaskKind::RadialGradient);
        m.adjustments.exposure = -0.7;
        p.masks = vec![m];
        p.clamped()
    }

    #[test]
    fn default_grade_matches_global_grade_and_preserves_target_anchors() {
        let source = rich_source();
        let target = EditParams {
            calibration: CameraCalibration::Reconstruct,
            profile: RawProfile::Camera,
            temperature: 4300.0,
            reference_temperature: 4300.0,
            tint: -6.0,
            crop: [0.2, 0.0, 0.0, 0.0],
            geometry: Geometry {
                turns: 3,
                ..Geometry::default()
            },
            ..EditParams::neutral()
        };
        let merged = apply_sync_groups(&source, &target, SyncGroups::default_grade());
        assert_eq!(merged.exposure, 1.25);
        assert_eq!(merged.contrast, 22.0);
        assert_eq!(merged.master_curve, source.master_curve);
        assert_eq!(merged.channels, source.channels);
        assert_eq!(merged.vibrance, 18.0);
        assert_eq!(merged.lut_path.as_deref(), Some("film.cube"));
        assert_eq!(merged.detail.clarity, 20.0);
        // Preserved target groups & anchors
        assert_eq!(merged.temperature, 4300.0);
        assert_eq!(merged.reference_temperature, 4300.0);
        assert_eq!(merged.tint, -6.0);
        assert_eq!(merged.crop, [0.2, 0.0, 0.0, 0.0]);
        assert_eq!(merged.geometry.turns, 3);
        assert_eq!(merged.optics.red, 0.0);
        assert!(merged.masks.is_empty());
        assert_eq!(merged.profile, RawProfile::Camera);
        assert_eq!(merged.calibration, CameraCalibration::Reconstruct);
    }

    #[test]
    fn optics_and_crop_split_geometry_fields_cleanly() {
        let source = rich_source();
        let target = EditParams::neutral();

        let optics_only = apply_sync_groups(
            &source,
            &target,
            SyncGroups {
                optics: true,
                ..SyncGroups::none()
            },
        );
        assert_eq!(optics_only.optics, source.optics);
        assert_eq!(optics_only.geometry.distortion, source.geometry.distortion);
        assert_eq!(optics_only.geometry.lens, source.geometry.lens);
        assert_eq!(optics_only.geometry.turns, 0);
        assert_eq!(optics_only.crop, [0.0; 4]);

        let crop_only = apply_sync_groups(
            &source,
            &target,
            SyncGroups {
                crop: true,
                ..SyncGroups::none()
            },
        );
        assert_eq!(crop_only.crop, source.crop);
        assert_eq!(crop_only.geometry.turns, 1);
        assert!(crop_only.geometry.flip_x);
        assert_eq!(crop_only.geometry.angle, 3.5);
        assert_eq!(crop_only.geometry.distortion, 0.0);
        assert_eq!(crop_only.optics, super::super::Optics::default());
    }

    #[test]
    fn white_balance_and_masks_sync_keep_reference_and_renumber_ids() {
        let source = rich_source();
        let target = EditParams::neutral_with_as_shot(3800.0);
        let merged = apply_sync_groups(
            &source,
            &target,
            SyncGroups {
                white_balance: true,
                masks: true,
                ..SyncGroups::none()
            },
        );
        assert_eq!(merged.temperature, 6800.0);
        assert_eq!(merged.tint, 14.0);
        assert_eq!(merged.reference_temperature, 3800.0);
        assert_eq!(merged.masks.len(), 1);
        assert_eq!(merged.masks[0].id, 1);
        assert_eq!(merged.masks[0].adjustments.exposure, -0.7);
    }

    #[test]
    fn modified_in_detects_every_group_accurately() {
        assert!(!SyncGroups::modified_in(&EditParams::neutral(), RawProfile::Linear).any());
        let all_mod = SyncGroups::modified_in(&rich_source(), RawProfile::Linear);
        assert!(all_mod.is_all());
        assert_eq!(all_mod.selected_count(), 8);
    }
}
