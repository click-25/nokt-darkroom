//! Local parametric mask patch application and source-coordinate layer synthesis.

use nokt_types::{MAX_MASKS, MaskAdjustments, MaskKind, MaskLayer};

use crate::error::AiError;
use crate::patch::coords::{PatchCoordinateContext, map_linear_endpoint, map_radial_to_source};
use crate::patch::types::{
    FinalMaskGeometry, MaskAdjustmentField, MaskGeometryField, MaskPatchOp, NewMaskDescriptor,
};

use super::Tracker;

fn geometry_current(geom: FinalMaskGeometry, field: MaskGeometryField) -> f32 {
    match field {
        MaskGeometryField::StartX => geom.start_x,
        MaskGeometryField::StartY => geom.start_y,
        MaskGeometryField::EndX => geom.end_x,
        MaskGeometryField::EndY => geom.end_y,
        MaskGeometryField::CenterX => geom.center_x,
        MaskGeometryField::CenterY => geom.center_y,
        MaskGeometryField::RadiusX => geom.radius_x,
        MaskGeometryField::RadiusY => geom.radius_y,
        MaskGeometryField::Rotation => geom.rotation,
        MaskGeometryField::Feather => geom.feather,
        MaskGeometryField::LumaMin => geom.luma_min,
        MaskGeometryField::LumaMax => geom.luma_max,
    }
}

fn geometry_write(geom: &mut FinalMaskGeometry, field: MaskGeometryField, value: f32) {
    match field {
        MaskGeometryField::StartX => geom.start_x = value,
        MaskGeometryField::StartY => geom.start_y = value,
        MaskGeometryField::EndX => geom.end_x = value,
        MaskGeometryField::EndY => geom.end_y = value,
        MaskGeometryField::CenterX => geom.center_x = value,
        MaskGeometryField::CenterY => geom.center_y = value,
        MaskGeometryField::RadiusX => geom.radius_x = value,
        MaskGeometryField::RadiusY => geom.radius_y = value,
        MaskGeometryField::Rotation => geom.rotation = value,
        MaskGeometryField::Feather => geom.feather = value,
        MaskGeometryField::LumaMin => geom.luma_min = value,
        MaskGeometryField::LumaMax => geom.luma_max = value,
    }
}

fn geometry_bounds(field: MaskGeometryField) -> (f32, f32) {
    match field {
        MaskGeometryField::StartX
        | MaskGeometryField::StartY
        | MaskGeometryField::EndX
        | MaskGeometryField::EndY => (-0.5, 1.5),
        MaskGeometryField::CenterX | MaskGeometryField::CenterY => (0.0, 1.0),
        MaskGeometryField::RadiusX | MaskGeometryField::RadiusY => {
            (nokt_types::RADIAL_RADIUS_MIN, nokt_types::RADIAL_RADIUS_MAX)
        }
        MaskGeometryField::Rotation => (-180.0, 180.0),
        MaskGeometryField::Feather | MaskGeometryField::LumaMin | MaskGeometryField::LumaMax => {
            (0.0, 100.0)
        }
    }
}

fn adjustment_ref(adjustments: &mut MaskAdjustments, field: MaskAdjustmentField) -> &mut f32 {
    match field {
        MaskAdjustmentField::Exposure => &mut adjustments.exposure,
        MaskAdjustmentField::Contrast => &mut adjustments.contrast,
        MaskAdjustmentField::Highlights => &mut adjustments.highlights,
        MaskAdjustmentField::Shadows => &mut adjustments.shadows,
        MaskAdjustmentField::TempShift => &mut adjustments.temp_shift,
        MaskAdjustmentField::TintShift => &mut adjustments.tint_shift,
        MaskAdjustmentField::Saturation => &mut adjustments.saturation,
    }
}

fn adjustment_bounds(field: MaskAdjustmentField) -> (f32, f32) {
    match field {
        MaskAdjustmentField::Exposure => (nokt_types::EXPOSURE_MIN, nokt_types::EXPOSURE_MAX),
        _ => (nokt_types::SLIDER_MIN, nokt_types::SLIDER_MAX),
    }
}

pub(super) fn apply_mask_op(
    op: &MaskPatchOp,
    descriptors: &mut Vec<NewMaskDescriptor>,
    masks_layers: &mut Vec<MaskLayer>,
    next_id: &mut u32,
    context: Option<&PatchCoordinateContext>,
    tracker: &mut Tracker,
) -> Result<(), AiError> {
    let Some(context) = context else {
        return Err(AiError::LocalMaskUnsupported(
            "missing image geometry context for local mask".into(),
        ));
    };
    let existing_index = descriptors.iter().position(|d| d.alias == op.alias);
    let is_new = existing_index.is_none();
    let mut descriptor = if let Some(index) = existing_index {
        let existing = &descriptors[index];
        if existing.kind != op.kind {
            return Err(AiError::InvalidPatch(format!(
                "mask alias '{}' cannot change kind",
                op.alias
            )));
        }
        existing.clone()
    } else {
        let id = allocate_mask_id(next_id, masks_layers)?;
        NewMaskDescriptor {
            alias: op.alias.clone(),
            id,
            kind: op.kind,
            inverted: false,
            opacity: 100.0,
            final_geometry: FinalMaskGeometry::defaults_for(op.kind),
            adjustments: MaskAdjustments::neutral(),
        }
    };
    if let Some(value) = op.inverted {
        descriptor.inverted = value;
    }
    if let Some(num_op) = op.opacity {
        let key = format!("masks.{}.opacity", op.alias);
        let raw = num_op.apply(descriptor.opacity);
        descriptor.opacity = tracker.clamp_field(raw, 0.0, 100.0, &key)?;
    }
    for &(field, num_op) in &op.geometry {
        let key = format!("masks.{}.{}", op.alias, field.key());
        let (min, max) = geometry_bounds(field);
        let raw = num_op.apply(geometry_current(descriptor.final_geometry, field));
        let value = tracker.clamp_field(raw, min, max, &key)?;
        geometry_write(&mut descriptor.final_geometry, field, value);
    }
    if descriptor.kind == MaskKind::LuminanceRange
        && descriptor.final_geometry.luma_min > descriptor.final_geometry.luma_max
    {
        descriptor.final_geometry.luma_max = descriptor.final_geometry.luma_min;
        tracker.mark(&format!("masks.{}.luma_max", op.alias));
    }
    for &(field, num_op) in &op.adjustments {
        let key = format!("masks.{}.{}", op.alias, field.key());
        let (min, max) = adjustment_bounds(field);
        let current = *adjustment_ref(&mut descriptor.adjustments, field);
        let raw = num_op.apply(current);
        let value = tracker.clamp_field(raw, min, max, &key)?;
        *adjustment_ref(&mut descriptor.adjustments, field) = value;
    }
    let layer = build_source_layer(&descriptor, context, tracker)?;
    match masks_layers
        .iter()
        .position(|layer| layer.id == descriptor.id)
    {
        Some(index) => masks_layers[index] = layer,
        None => {
            if masks_layers.len() >= MAX_MASKS {
                return Err(AiError::InvalidPatch(format!(
                    "local mask limit reached (maximum {MAX_MASKS})"
                )));
            }
            masks_layers.push(layer);
        }
    }
    if is_new {
        descriptors.push(descriptor);
    } else if let Some(index) = existing_index {
        descriptors[index] = descriptor;
    }
    Ok(())
}

fn allocate_mask_id(next_id: &mut u32, layers: &[MaskLayer]) -> Result<u32, AiError> {
    for _ in 0..=MAX_MASKS + 1 {
        let candidate = *next_id;
        if candidate == 0 || candidate == u32::MAX {
            return Err(AiError::InvalidPatch(
                "temporary mask ID space exhausted".into(),
            ));
        }
        *next_id = (*next_id).saturating_add(1);
        if !layers.iter().any(|layer| layer.id == candidate) {
            return Ok(candidate);
        }
    }
    Err(AiError::InvalidPatch(
        "could not allocate a unique temporary mask ID".into(),
    ))
}

fn build_source_layer(
    descriptor: &NewMaskDescriptor,
    context: &PatchCoordinateContext,
    tracker: &mut Tracker,
) -> Result<MaskLayer, AiError> {
    let g = descriptor.final_geometry;
    let mut layer = MaskLayer::new_default(descriptor.id, descriptor.kind);
    layer.inverted = descriptor.inverted;
    layer.opacity = descriptor.opacity;
    layer.adjustments = descriptor.adjustments;
    match descriptor.kind {
        MaskKind::LinearGradient => {
            let start = map_linear_endpoint(context, [g.start_x, g.start_y])?;
            let end = map_linear_endpoint(context, [g.end_x, g.end_y])?;
            let fields = [
                (start[0], "start_x", &mut layer.start_x),
                (start[1], "start_y", &mut layer.start_y),
                (end[0], "end_x", &mut layer.end_x),
                (end[1], "end_y", &mut layer.end_y),
            ];
            for (raw, name, slot) in fields {
                let key = format!("masks.{}.{name}", descriptor.alias);
                *slot = tracker.clamp_field(raw, -0.5, 1.5, &key)?;
            }
        }
        MaskKind::RadialGradient => {
            let mapped = map_radial_to_source(
                context,
                [g.center_x, g.center_y],
                g.radius_x,
                g.radius_y,
                g.rotation,
            )?;
            let mut apply = |raw: f32, min: f32, max: f32, name: &str, slot: &mut f32| {
                let key = format!("masks.{}.{name}", descriptor.alias);
                match tracker.clamp_field(raw, min, max, &key) {
                    Ok(value) => {
                        *slot = value;
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            };
            apply(mapped.center_x, 0.0, 1.0, "center_x", &mut layer.center_x)?;
            apply(mapped.center_y, 0.0, 1.0, "center_y", &mut layer.center_y)?;
            apply(
                mapped.radius_x,
                nokt_types::RADIAL_RADIUS_MIN,
                nokt_types::RADIAL_RADIUS_MAX,
                "radius_x",
                &mut layer.radius_x,
            )?;
            apply(
                mapped.radius_y,
                nokt_types::RADIAL_RADIUS_MIN,
                nokt_types::RADIAL_RADIUS_MAX,
                "radius_y",
                &mut layer.radius_y,
            )?;
            layer.rotation = mapped.rotation.clamp(-180.0, 180.0);
            layer.feather = g.feather;
        }
        MaskKind::LuminanceRange => {
            layer.luma_min = g.luma_min;
            layer.luma_max = g.luma_max;
            layer.feather = g.feather;
        }
        MaskKind::Brush | MaskKind::ColorRange | MaskKind::Semantic => {
            return Err(AiError::InvalidPatch(
                "only parametric gradient and luminance masks are patchable".into(),
            ));
        }
    }
    Ok(layer.clamped())
}
