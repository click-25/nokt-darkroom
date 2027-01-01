use super::{AppState, HslChannel, MaskKind, MaskLayer, SplitToningParams};

/// One editable parameter. HSL operations carry the selected channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjustment {
    Temperature,
    Tint,
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    DetailLumaNoise,
    DetailColorNoise,
    DetailAmount,
    DetailRadius,
    DetailDetail,
    DetailMasking,
    OpticsRed,
    OpticsBlue,
    OpticsFalloff,
    Vignette,
    Finish(crate::FinishParameter),
    Clarity,
    Texture,
    Dehaze,
    CurveBlacks,
    CurveShadows,
    CurveMidtones,
    CurveHighlights,
    CurveWhites,
    Vibrance,
    Saturation,
    HslHue(HslChannel),
    HslSat(HslChannel),
    HslLum(HslChannel),
    SplitShdHue,
    SplitShdSat,
    SplitMidHue,
    SplitMidSat,
    SplitHghHue,
    SplitHghSat,
    SplitShdLum,
    SplitMidLum,
    SplitHghLum,
    SplitBalance,
    LutIntensity,
    Mask(MaskParameter),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskParameter {
    Opacity,
    Rx,
    Ry,
    Rotation,
    Feather,
    LumaMin,
    LumaMax,
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Temp,
    Tint,
    Saturation,
    Whites,
    Blacks,
    Clarity,
    Texture,
    Dehaze,
    HueShift,
}

impl AppState {
    /// Preview changes without adding history entries until commit_live_edit.
    pub fn preview_adjustment(&mut self, parameter: Adjustment, value: f32) {
        self.change_adjustment(parameter, Some(value));
    }

    /// Reset one parameter in a single undoable edit.
    pub fn reset_adjustment(&mut self, parameter: Adjustment) {
        if self.change_adjustment(parameter, None) {
            self.commit_live_edit();
        }
    }

    fn change_adjustment(&mut self, parameter: Adjustment, value: Option<f32>) -> bool {
        match parameter {
            Adjustment::Temperature => {
                self.set_temperature_live(value.unwrap_or(self.live_params.reference_temperature))
            }
            Adjustment::Tint => self.set_tint_live(value.unwrap_or(0.0)),
            Adjustment::Exposure => self.set_exposure_live(value.unwrap_or(0.0)),
            Adjustment::Contrast => self.set_contrast_live(value.unwrap_or(0.0)),
            Adjustment::Highlights => self.set_highlights_live(value.unwrap_or(0.0)),
            Adjustment::Shadows => self.set_shadows_live(value.unwrap_or(0.0)),
            Adjustment::Whites => self.set_whites_live(value.unwrap_or(0.0)),
            Adjustment::Blacks => self.set_blacks_live(value.unwrap_or(0.0)),
            Adjustment::DetailLumaNoise => self.update_live(|p| {
                p.detail.luma_noise = value.unwrap_or(nokt_types::Detail::default().luma_noise)
            }),
            Adjustment::DetailColorNoise => self.update_live(|p| {
                p.detail.color_noise = value.unwrap_or(nokt_types::Detail::default().color_noise)
            }),
            Adjustment::DetailAmount => self.update_live(|p| {
                p.detail.amount = value.unwrap_or(nokt_types::Detail::default().amount)
            }),
            Adjustment::DetailRadius => self.update_live(|p| {
                p.detail.radius = value.unwrap_or(nokt_types::Detail::default().radius)
            }),
            Adjustment::DetailDetail => self.update_live(|p| {
                p.detail.detail = value.unwrap_or(nokt_types::Detail::default().detail)
            }),
            Adjustment::DetailMasking => self.update_live(|p| {
                p.detail.masking = value.unwrap_or(nokt_types::Detail::default().masking)
            }),
            Adjustment::OpticsRed => self.update_live(|p| p.optics.red = value.unwrap_or(0.0)),
            Adjustment::OpticsBlue => self.update_live(|p| p.optics.blue = value.unwrap_or(0.0)),
            Adjustment::OpticsFalloff => {
                self.update_live(|p| p.optics.falloff = value.unwrap_or(0.0))
            }
            Adjustment::Vignette => self.set_vignette_live(value.unwrap_or(0.0)),
            Adjustment::Finish(parameter) => self.update_live(|p| parameter.apply(p, value)),
            Adjustment::Clarity => self.update_live(|p| {
                p.detail.clarity = value.unwrap_or(nokt_types::Detail::default().clarity)
            }),
            Adjustment::Texture => self.update_live(|p| {
                p.detail.texture = value.unwrap_or(nokt_types::Detail::default().texture)
            }),
            Adjustment::Dehaze => self.update_live(|p| {
                p.detail.dehaze = value.unwrap_or(nokt_types::Detail::default().dehaze)
            }),
            Adjustment::CurveBlacks => self.set_curve_blacks_live(value.unwrap_or(0.0)),
            Adjustment::CurveShadows => self.set_curve_shadows_live(value.unwrap_or(0.0)),
            Adjustment::CurveMidtones => self.set_curve_midtones_live(value.unwrap_or(0.0)),
            Adjustment::CurveHighlights => self.set_curve_highlights_live(value.unwrap_or(0.0)),
            Adjustment::CurveWhites => self.set_curve_whites_live(value.unwrap_or(0.0)),
            Adjustment::Vibrance => self.set_vibrance_live(value.unwrap_or(0.0)),
            Adjustment::Saturation => self.set_saturation_live(value.unwrap_or(0.0)),
            Adjustment::HslHue(ch) => self.set_hsl_hue_live(ch, value.unwrap_or(0.0)),
            Adjustment::HslSat(ch) => self.set_hsl_saturation_live(ch, value.unwrap_or(0.0)),
            Adjustment::HslLum(ch) => self.set_hsl_luminance_live(ch, value.unwrap_or(0.0)),
            Adjustment::SplitShdHue => self.set_split_shadows_hue_live(
                value.unwrap_or(SplitToningParams::neutral().shadows_hue),
            ),
            Adjustment::SplitShdSat => self.set_split_shadows_sat_live(
                value.unwrap_or(SplitToningParams::neutral().shadows_saturation),
            ),
            Adjustment::SplitMidHue => self.set_split_midtones_hue_live(
                value.unwrap_or(SplitToningParams::neutral().midtones_hue),
            ),
            Adjustment::SplitMidSat => self.set_split_midtones_sat_live(
                value.unwrap_or(SplitToningParams::neutral().midtones_saturation),
            ),
            Adjustment::SplitHghHue => self.set_split_highlights_hue_live(
                value.unwrap_or(SplitToningParams::neutral().highlights_hue),
            ),
            Adjustment::SplitHghSat => self.set_split_highlights_sat_live(
                value.unwrap_or(SplitToningParams::neutral().highlights_saturation),
            ),
            Adjustment::SplitShdLum => self.set_split_shadows_lum_live(
                value.unwrap_or(SplitToningParams::neutral().shadows_luminance),
            ),
            Adjustment::SplitMidLum => self.set_split_midtones_lum_live(
                value.unwrap_or(SplitToningParams::neutral().midtones_luminance),
            ),
            Adjustment::SplitHghLum => self.set_split_highlights_lum_live(
                value.unwrap_or(SplitToningParams::neutral().highlights_luminance),
            ),
            Adjustment::SplitBalance => {
                self.set_split_balance_live(value.unwrap_or(SplitToningParams::neutral().balance))
            }
            Adjustment::LutIntensity => {
                self.update_live(|p| p.lut_intensity = value.unwrap_or(100.0))
            }
            Adjustment::Mask(parameter) => {
                let selected = match parameter {
                    MaskParameter::Opacity
                    | MaskParameter::Rx
                    | MaskParameter::Ry
                    | MaskParameter::Rotation
                    | MaskParameter::Feather
                    | MaskParameter::LumaMin
                    | MaskParameter::LumaMax => self.active_mask_index(),
                    _ => self.active_mask_base_index(),
                };
                let Some(idx) = selected else {
                    return false;
                };
                self.update_live(|p| {
                    if let Some(m) = p.masks.get_mut(idx) {
                        parameter.apply(m, value);
                    }
                });
            }
        }
        true
    }
}

impl MaskParameter {
    fn apply(self, m: &mut MaskLayer, value: Option<f32>) {
        const DEFAULTS: MaskLayer = MaskLayer::new_default(0, MaskKind::LuminanceRange);
        match self {
            MaskParameter::Opacity => {
                m.opacity = value.unwrap_or(DEFAULTS.opacity);
            }
            MaskParameter::Rx => {
                m.radius_x = value
                    .map(|percent| percent / 100.0)
                    .unwrap_or_else(|| MaskLayer::new_default(0, m.kind).radius_x);
            }
            MaskParameter::Ry => {
                m.radius_y = value
                    .map(|percent| percent / 100.0)
                    .unwrap_or(DEFAULTS.radius_y);
            }
            MaskParameter::Rotation => {
                m.rotation = value.unwrap_or(DEFAULTS.rotation);
            }
            MaskParameter::Feather => {
                m.feather = value.unwrap_or(DEFAULTS.feather);
            }
            MaskParameter::LumaMin => {
                m.luma_min = value.unwrap_or(DEFAULTS.luma_min);
                m.luma_max = m.luma_max.max(m.luma_min);
            }
            MaskParameter::LumaMax => {
                m.luma_max = value.unwrap_or(DEFAULTS.luma_max);
                m.luma_min = m.luma_min.min(m.luma_max);
            }
            MaskParameter::Whites => m.adjustments.whites = value.unwrap_or(0.0),
            MaskParameter::Blacks => m.adjustments.blacks = value.unwrap_or(0.0),
            MaskParameter::Clarity => m.adjustments.clarity = value.unwrap_or(0.0),
            MaskParameter::Texture => m.adjustments.texture = value.unwrap_or(0.0),
            MaskParameter::Dehaze => m.adjustments.dehaze = value.unwrap_or(0.0),
            MaskParameter::HueShift => m.adjustments.hue_shift = value.unwrap_or(0.0),
            MaskParameter::Exposure => {
                m.adjustments.exposure = value.unwrap_or(DEFAULTS.adjustments.exposure);
            }
            MaskParameter::Contrast => {
                m.adjustments.contrast = value.unwrap_or(DEFAULTS.adjustments.contrast);
            }
            MaskParameter::Highlights => {
                m.adjustments.highlights = value.unwrap_or(DEFAULTS.adjustments.highlights);
            }
            MaskParameter::Shadows => {
                m.adjustments.shadows = value.unwrap_or(DEFAULTS.adjustments.shadows);
            }
            MaskParameter::Temp => {
                m.adjustments.temp_shift = value.unwrap_or(DEFAULTS.adjustments.temp_shift);
            }
            MaskParameter::Tint => {
                m.adjustments.tint_shift = value.unwrap_or(DEFAULTS.adjustments.tint_shift);
            }
            MaskParameter::Saturation => {
                m.adjustments.saturation = value.unwrap_or(DEFAULTS.adjustments.saturation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_commits_once_and_reset_is_undoable() {
        let mut state = AppState::default();
        state.preview_adjustment(Adjustment::Exposure, 0.5);
        state.preview_adjustment(Adjustment::Exposure, 1.5);
        assert!(!state.can_undo());
        assert!(state.commit_live_edit());
        state.reset_adjustment(Adjustment::Exposure);
        assert_eq!(state.live_params().exposure, 0.0);
        assert!(state.undo().is_some());
        assert_eq!(state.live_params().exposure, 1.5);
        assert!(state.undo().is_some());
        assert!(!state.can_undo());
    }

    #[test]
    fn reset_respects_channel_and_as_shot_temperature() {
        let mut state = AppState::default();
        state.update_live(|p| p.reference_temperature = 4600.0);
        state.preview_adjustment(Adjustment::Temperature, 7000.0);
        state.reset_adjustment(Adjustment::Temperature);
        assert_eq!(state.live_params().temperature, 4600.0);
        state.preview_adjustment(Adjustment::HslHue(HslChannel::Red), 30.0);
        state.preview_adjustment(Adjustment::HslHue(HslChannel::Blue), 20.0);
        state.reset_adjustment(Adjustment::HslHue(HslChannel::Red));
        assert_eq!(state.live_params().hsl.get(HslChannel::Red).hue, 0.0);
        assert_eq!(state.live_params().hsl.get(HslChannel::Blue).hue, 20.0);
    }

    #[test]
    fn mask_radius_uses_percent_and_missing_selection_does_not_commit() {
        let mut state = AppState::default();
        let radius = Adjustment::Mask(MaskParameter::Rx);
        state.preview_adjustment(Adjustment::Exposure, 1.0);
        state.reset_adjustment(radius);
        assert!(!state.can_undo());
        state.add_mask(MaskKind::RadialGradient);
        state.preview_adjustment(radius, 42.0);
        assert_eq!(state.active_mask().map(|m| m.radius_x), Some(0.42));
        state.reset_adjustment(radius);
        assert_eq!(state.active_mask().map(|m| m.radius_x), Some(0.30));
    }
}
