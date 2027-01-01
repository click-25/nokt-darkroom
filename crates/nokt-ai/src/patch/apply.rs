//! Deterministic application of validated patches to turn-input parameters.

mod masks;

use std::collections::HashMap;

use nokt_types::{EditParams, HslBand, SplitToningParams, ToneCurveParams};

use crate::error::AiError;
use crate::patch::types::{
    HslComponent, PatchApplyInput, PatchDocument, PatchOp, PatchOutcome, ScalarField, SplitField,
    ToneZone,
};

use masks::apply_mask_op;

pub(super) struct Tracker {
    clamped: Vec<String>,
}

impl Tracker {
    fn new() -> Self {
        Self {
            clamped: Vec::new(),
        }
    }

    pub(super) fn clamp_field(
        &mut self,
        raw: f32,
        min: f32,
        max: f32,
        key: &str,
    ) -> Result<f32, AiError> {
        if !raw.is_finite() {
            return Err(AiError::InvalidPatch(format!(
                "{key} produced a non-finite value"
            )));
        }
        let span = (max - min).abs();
        let margin = span + 1.0;
        if raw < min - margin || raw > max + margin {
            return Err(AiError::InvalidPatch(format!(
                "{key} value is out of the plausible range"
            )));
        }
        if raw < min || raw > max {
            self.clamped.push(key.to_owned());
            return Ok(raw.clamp(min, max));
        }
        Ok(raw)
    }

    pub(super) fn mark(&mut self, key: &str) {
        self.clamped.push(key.to_owned());
    }
}

fn scalar_bounds(field: ScalarField) -> (f32, f32) {
    match field {
        ScalarField::Exposure => (nokt_types::EXPOSURE_MIN, nokt_types::EXPOSURE_MAX),
        ScalarField::Temperature => (nokt_types::TEMPERATURE_MIN, nokt_types::TEMPERATURE_MAX),
        ScalarField::Tint
        | ScalarField::Contrast
        | ScalarField::Highlights
        | ScalarField::Shadows
        | ScalarField::Whites
        | ScalarField::Blacks
        | ScalarField::Vibrance
        | ScalarField::Saturation
        | ScalarField::Vignette => (nokt_types::SLIDER_MIN, nokt_types::SLIDER_MAX),
    }
}

fn scalar_current(params: &EditParams, field: ScalarField) -> f32 {
    match field {
        ScalarField::Exposure => params.exposure,
        ScalarField::Temperature => params.temperature,
        ScalarField::Tint => params.tint,
        ScalarField::Contrast => params.contrast,
        ScalarField::Highlights => params.highlights,
        ScalarField::Shadows => params.shadows,
        ScalarField::Whites => params.whites,
        ScalarField::Blacks => params.blacks,
        ScalarField::Vibrance => params.vibrance,
        ScalarField::Saturation => params.saturation,
        ScalarField::Vignette => params.vignette,
    }
}

fn scalar_write(params: &mut EditParams, field: ScalarField, value: f32) {
    match field {
        ScalarField::Exposure => params.exposure = value,
        ScalarField::Temperature => params.temperature = value,
        ScalarField::Tint => params.tint = value,
        ScalarField::Contrast => params.contrast = value,
        ScalarField::Highlights => params.highlights = value,
        ScalarField::Shadows => params.shadows = value,
        ScalarField::Whites => params.whites = value,
        ScalarField::Blacks => params.blacks = value,
        ScalarField::Vibrance => params.vibrance = value,
        ScalarField::Saturation => params.saturation = value,
        ScalarField::Vignette => params.vignette = value,
    }
}

fn zone_current(curve: ToneCurveParams, zone: ToneZone) -> f32 {
    match zone {
        ToneZone::Blacks => curve.blacks,
        ToneZone::Shadows => curve.shadows,
        ToneZone::Midtones => curve.midtones,
        ToneZone::Highlights => curve.highlights,
        ToneZone::Whites => curve.whites,
    }
}

fn zone_write(curve: &mut ToneCurveParams, zone: ToneZone, value: f32) {
    match zone {
        ToneZone::Blacks => curve.blacks = value,
        ToneZone::Shadows => curve.shadows = value,
        ToneZone::Midtones => curve.midtones = value,
        ToneZone::Highlights => curve.highlights = value,
        ToneZone::Whites => curve.whites = value,
    }
}

fn hsl_component(band: &mut HslBand, component: HslComponent) -> &mut f32 {
    match component {
        HslComponent::Hue => &mut band.hue,
        HslComponent::Saturation => &mut band.saturation,
        HslComponent::Luminance => &mut band.luminance,
    }
}

fn split_current(split: SplitToningParams, field: SplitField) -> f32 {
    match field {
        SplitField::ShadowsHue => split.shadows_hue,
        SplitField::ShadowsSaturation => split.shadows_saturation,
        SplitField::MidtonesHue => split.midtones_hue,
        SplitField::MidtonesSaturation => split.midtones_saturation,
        SplitField::HighlightsHue => split.highlights_hue,
        SplitField::HighlightsSaturation => split.highlights_saturation,
        SplitField::ShadowsLuminance => split.shadows_luminance,
        SplitField::MidtonesLuminance => split.midtones_luminance,
        SplitField::HighlightsLuminance => split.highlights_luminance,
        SplitField::Balance => split.balance,
    }
}

fn split_write(split: &mut SplitToningParams, field: SplitField, value: f32) {
    match field {
        SplitField::ShadowsHue => split.shadows_hue = value,
        SplitField::ShadowsSaturation => split.shadows_saturation = value,
        SplitField::MidtonesHue => split.midtones_hue = value,
        SplitField::MidtonesSaturation => split.midtones_saturation = value,
        SplitField::HighlightsHue => split.highlights_hue = value,
        SplitField::HighlightsSaturation => split.highlights_saturation = value,
        SplitField::ShadowsLuminance => split.shadows_luminance = value,
        SplitField::MidtonesLuminance => split.midtones_luminance = value,
        SplitField::HighlightsLuminance => split.highlights_luminance = value,
        SplitField::Balance => split.balance = value,
    }
}

fn split_bounds(field: SplitField) -> (f32, f32) {
    match field {
        SplitField::ShadowsHue | SplitField::MidtonesHue | SplitField::HighlightsHue => {
            (0.0, 360.0)
        }
        SplitField::ShadowsSaturation
        | SplitField::MidtonesSaturation
        | SplitField::HighlightsSaturation => (0.0, 100.0),
        _ => (nokt_types::SLIDER_MIN, nokt_types::SLIDER_MAX),
    }
}

/// Applies a validated patch to the turn input, producing the target parameters.
pub fn apply_patch(
    patch: &PatchDocument,
    input: &PatchApplyInput<'_>,
) -> Result<PatchOutcome, AiError> {
    let mut target = input.input_params.clone().clamped();
    if patch.is_empty() {
        return Ok(PatchOutcome {
            target,
            new_masks: input.existing_new_masks.to_vec(),
            next_temp_id: input.next_temp_id,
            clamped_fields: Vec::new(),
            curve_replaced: false,
        });
    }
    let mut tracker = Tracker::new();
    let mut curve_replaced = false;
    let mut masks_layers = target.masks.clone();
    let mut descriptors = input.existing_new_masks.to_vec();
    let mut next_id = input.next_temp_id;
    let had_free_curve = input.input_params.master_curve.len() >= 2;
    let had_zone_curve = !input.input_params.tone_curve.is_identity();

    for op in &patch.ops {
        match op {
            PatchOp::Scalar { field, op } => {
                let key = field.key();
                let (min, max) = scalar_bounds(*field);
                let raw = op.apply(scalar_current(&target, *field));
                let value = tracker.clamp_field(raw, min, max, key)?;
                scalar_write(&mut target, *field, value);
            }
            PatchOp::Monochrome { value } => {
                target.monochrome = *value;
            }
            PatchOp::ToneCurve { zone, op } => {
                if had_free_curve && !curve_replaced {
                    curve_replaced = true;
                }
                let key = format!("tone_curve.{}", zone.key());
                let raw = op.apply(zone_current(target.tone_curve, *zone));
                let value = tracker.clamp_field(
                    raw,
                    nokt_types::SLIDER_MIN,
                    nokt_types::SLIDER_MAX,
                    &key,
                )?;
                zone_write(&mut target.tone_curve, *zone, value);
            }
            PatchOp::MasterCurve { points } => {
                if had_free_curve || had_zone_curve {
                    curve_replaced = true;
                }
                let is_identity = nokt_color::ToneCurve::from_points(
                    points
                        .iter()
                        .map(|&[x, y]| nokt_color::ControlPoint::new(x, y))
                        .collect(),
                )
                .is_identity();
                if is_identity {
                    target.master_curve.clear();
                } else {
                    target.master_curve = points.clone();
                }
            }
            PatchOp::Hsl {
                band,
                component,
                op,
            } => {
                let key = format!("hsl.{}.{}", hsl_band_key(*band), component.key());
                let current = *hsl_component(target.hsl.get_mut(*band), *component);
                let raw = op.apply(current);
                let value = tracker.clamp_field(
                    raw,
                    nokt_types::SLIDER_MIN,
                    nokt_types::SLIDER_MAX,
                    &key,
                )?;
                *hsl_component(target.hsl.get_mut(*band), *component) = value;
            }
            PatchOp::SplitToning { field, op } => {
                let key = format!("split_toning.{}", field.key());
                let (min, max) = split_bounds(*field);
                let raw = op.apply(split_current(target.split_toning, *field));
                let value = tracker.clamp_field(raw, min, max, &key)?;
                split_write(&mut target.split_toning, *field, value);
            }
            PatchOp::Mask(mask_op) => {
                apply_mask_op(
                    mask_op,
                    &mut descriptors,
                    &mut masks_layers,
                    &mut next_id,
                    input.coordinate_context,
                    &mut tracker,
                )?;
            }
        }
    }

    // Resolve curve mutual exclusion after all ops: a master_curve op clears the zone curve and
    // a tone_curve op clears the free curve.
    let touched_tone_curve = patch
        .ops
        .iter()
        .any(|op| matches!(op, PatchOp::ToneCurve { .. }));
    let touched_master_curve = patch
        .ops
        .iter()
        .any(|op| matches!(op, PatchOp::MasterCurve { .. }));
    if touched_master_curve {
        target.tone_curve = ToneCurveParams::identity();
    } else if touched_tone_curve {
        target.master_curve.clear();
    }
    if patch.mentions_masks() {
        target.masks = masks_layers;
    }
    target = target.clamped();

    let mut clamped_fields = tracker.clamped;
    clamped_fields.sort();
    clamped_fields.dedup();
    let mut seen_aliases = HashMap::new();
    descriptors.retain(|descriptor| seen_aliases.insert(descriptor.alias.clone(), ()).is_none());
    Ok(PatchOutcome {
        target,
        new_masks: descriptors,
        next_temp_id: next_id,
        clamped_fields,
        curve_replaced,
    })
}

fn hsl_band_key(band: nokt_types::HslChannel) -> &'static str {
    match band {
        nokt_types::HslChannel::Red => "red",
        nokt_types::HslChannel::Orange => "orange",
        nokt_types::HslChannel::Yellow => "yellow",
        nokt_types::HslChannel::Green => "green",
        nokt_types::HslChannel::Aqua => "aqua",
        nokt_types::HslChannel::Blue => "blue",
        nokt_types::HslChannel::Purple => "purple",
        nokt_types::HslChannel::Magenta => "magenta",
    }
}

#[cfg(test)]
mod tests;
