//! Local parametric mask patch parsing and strict kind/geometry validation.

use std::collections::HashSet;

use nokt_types::MaskKind;
use serde_json::Value;

use crate::error::AiError;
use crate::patch::types::{
    MAX_PATCH_MASKS, MaskAdjustmentField, MaskGeometryField, MaskPatchOp, NumOp, PatchOp,
};

use super::{as_object, check_keys, invalid, parse_bool_set, parse_num_op, sanitize_key};

fn mask_geometry_field(key: &str) -> Option<MaskGeometryField> {
    Some(match key {
        "start_x" => MaskGeometryField::StartX,
        "start_y" => MaskGeometryField::StartY,
        "end_x" => MaskGeometryField::EndX,
        "end_y" => MaskGeometryField::EndY,
        "center_x" => MaskGeometryField::CenterX,
        "center_y" => MaskGeometryField::CenterY,
        "radius_x" => MaskGeometryField::RadiusX,
        "radius_y" => MaskGeometryField::RadiusY,
        "rotation" => MaskGeometryField::Rotation,
        "feather" => MaskGeometryField::Feather,
        "luma_min" => MaskGeometryField::LumaMin,
        "luma_max" => MaskGeometryField::LumaMax,
        _ => return None,
    })
}

fn geometry_keys_for(kind: MaskKind) -> &'static [&'static str] {
    match kind {
        MaskKind::LinearGradient => &["start_x", "start_y", "end_x", "end_y"],
        MaskKind::RadialGradient => &[
            "center_x", "center_y", "radius_x", "radius_y", "rotation", "feather",
        ],
        MaskKind::LuminanceRange => &["luma_min", "luma_max", "feather"],
        MaskKind::Brush | MaskKind::ColorRange | MaskKind::Semantic => &[],
    }
}

fn parse_alias(value: &Value) -> Result<String, AiError> {
    let Some(alias) = value.as_str() else {
        return Err(invalid("mask.alias must be a string"));
    };
    let alias = alias.trim().to_ascii_lowercase();
    if alias.is_empty() || alias.len() > 32 {
        return Err(invalid("mask.alias must be 1..=32 characters"));
    }
    if !alias
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(invalid(
            "mask.alias may only contain letters, digits, '_' and '-'",
        ));
    }
    Ok(alias)
}

fn is_zero_num_op(op: NumOp) -> bool {
    match op {
        NumOp::Add(v) | NumOp::Set(v) => v.abs() <= 1e-6,
    }
}

pub(super) fn parse_masks(value: &Value, ops: &mut Vec<PatchOp>) -> Result<(), AiError> {
    let Some(items) = value.as_array() else {
        return Err(invalid("masks must be an array"));
    };
    if items.is_empty() {
        return Ok(());
    }
    if items.len() > MAX_PATCH_MASKS {
        return Err(invalid(format!(
            "masks may contain at most {MAX_PATCH_MASKS} entries per patch"
        )));
    }
    let mut aliases = HashSet::new();
    for item in items {
        let mask = parse_mask(item)?;
        if !aliases.insert(mask.alias.clone()) {
            return Err(invalid(format!("duplicate mask alias '{}'", mask.alias)));
        }
        ops.push(PatchOp::Mask(mask));
    }
    Ok(())
}

fn parse_mask(value: &Value) -> Result<MaskPatchOp, AiError> {
    let map = as_object(value, "mask")?;
    let Some(alias_value) = map.get("alias") else {
        return Err(invalid("mask.alias is required"));
    };
    let alias = parse_alias(alias_value)?;
    let Some(kind_value) = map.get("kind") else {
        return Err(invalid("mask.kind is required"));
    };
    let Some(kind_str) = kind_value.as_str() else {
        return Err(invalid("mask.kind must be a string"));
    };
    let kind = match kind_str {
        "linear_gradient" => MaskKind::LinearGradient,
        "radial_gradient" => MaskKind::RadialGradient,
        "luminance_range" => MaskKind::LuminanceRange,
        other => {
            return Err(invalid(format!(
                "unsupported mask kind '{}'",
                sanitize_key(other)
            )));
        }
    };
    let geometry_keys = geometry_keys_for(kind);
    let all_geometry = [
        "start_x", "start_y", "end_x", "end_y", "center_x", "center_y", "radius_x", "radius_y",
        "rotation", "feather", "luma_min", "luma_max",
    ];
    let mut allowed: Vec<&str> = vec!["alias", "kind", "inverted", "opacity", "adjustments"];
    allowed.extend_from_slice(&all_geometry);
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(format!(
                "unknown field '{}' in mask",
                sanitize_key(key)
            )));
        }
    }
    let mut geometry = Vec::new();
    let mut first_nonzero_invalid: Option<&str> = None;
    for key in all_geometry {
        let Some(v) = map.get(key) else {
            continue;
        };
        if v.is_null() {
            continue;
        }
        let Some(num_op) = parse_num_op(v, &format!("mask.{alias}.{key}"))? else {
            continue;
        };
        if !geometry_keys.contains(&key) {
            // Strict schemas require every geometry key on a mask object; tolerate filler values
            // for other mask kinds whenever this mask specifies valid geometry of its own (or the
            // filler itself is zero), while still rejecting genuine kind/geometry mismatches.
            if first_nonzero_invalid.is_none() && !is_zero_num_op(num_op) {
                first_nonzero_invalid = Some(key);
            }
            continue;
        }
        let Some(field) = mask_geometry_field(key) else {
            continue;
        };
        geometry.push((field, num_op));
    }
    if geometry.is_empty()
        && let Some(key) = first_nonzero_invalid
    {
        return Err(invalid(format!(
            "geometry field '{key}' is not valid for mask kind '{kind_str}'"
        )));
    }
    let mut adjustments = Vec::new();
    if let Some(value) = map.get("adjustments")
        && !value.is_null()
    {
        let adj_map = as_object(value, "mask.adjustments")?;
        let allowed_adj: Vec<&str> = MaskAdjustmentField::ALL.iter().map(|f| f.key()).collect();
        check_keys(adj_map, &allowed_adj, "mask.adjustments")?;
        for field in MaskAdjustmentField::ALL {
            let Some(v) = adj_map.get(field.key()) else {
                continue;
            };
            if v.is_null() {
                continue;
            }
            if let Some(op) = parse_num_op(v, &format!("mask.{alias}.adjustments.{}", field.key()))?
            {
                adjustments.push((field, op));
            }
        }
    }
    let inverted = match map.get("inverted") {
        Some(v) if !v.is_null() => parse_bool_set(v, "mask.inverted")?,
        _ => None,
    };
    let opacity = match map.get("opacity") {
        Some(v) if !v.is_null() => parse_num_op(v, "mask.opacity")?,
        _ => None,
    };
    if geometry.is_empty() && adjustments.is_empty() && inverted.is_none() && opacity.is_none() {
        return Err(invalid(
            "mask must specify at least one geometry, adjustment, opacity or inverted field",
        ));
    }
    Ok(MaskPatchOp {
        alias,
        kind,
        inverted,
        opacity,
        geometry,
        adjustments,
    })
}
