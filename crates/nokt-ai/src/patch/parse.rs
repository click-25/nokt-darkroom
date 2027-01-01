//! Strict validated conversion from JSON into the AI grading contract.

mod curves_color;
mod masks;

use serde_json::{Map, Value};

use crate::error::AiError;
use crate::patch::json::parse_strict_json;
use crate::patch::types::{
    AI_CONTRACT_VERSION, MAX_EXPLANATION_CHARS, ModelReply, NumOp, PatchDocument, PatchOp,
    ScalarField,
};

use curves_color::{
    parse_hsl, parse_master_curve, parse_split_toning, parse_tone_curve, resolve_curve_ops,
};
use masks::parse_masks;

pub(super) fn invalid(message: impl Into<String>) -> AiError {
    AiError::InvalidPatch(message.into())
}

pub(super) fn sanitize_key(key: &str) -> String {
    key.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(40)
        .collect()
}

pub(super) fn as_object<'a>(
    value: &'a Value,
    context: &str,
) -> Result<&'a Map<String, Value>, AiError> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{context} must be an object")))
}

pub(super) fn check_keys(
    map: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), AiError> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(format!(
                "unknown field '{}' in {context}",
                sanitize_key(key)
            )));
        }
    }
    Ok(())
}

pub(super) fn finite_number(value: &Value, context: &str) -> Result<f32, AiError> {
    let Some(number) = value.as_f64() else {
        return Err(invalid(format!("{context} must be a number")));
    };
    if !number.is_finite() {
        return Err(invalid(format!("{context} must be finite")));
    }
    let narrowed = number as f32;
    if !narrowed.is_finite() {
        return Err(invalid(format!("{context} is out of range")));
    }
    Ok(narrowed)
}

pub(super) fn parse_num_op(value: &Value, context: &str) -> Result<Option<NumOp>, AiError> {
    let map = as_object(value, context)?;
    check_keys(map, &["add", "set"], context)?;
    let has_add = map.get("add").is_some_and(|v| !v.is_null());
    let has_set = map.get("set").is_some_and(|v| !v.is_null());
    match (has_add, has_set) {
        (true, false) => {
            let Some(v) = map.get("add") else {
                return Err(invalid(format!("{context} is missing add")));
            };
            Ok(Some(NumOp::Add(finite_number(v, context)?)))
        }
        (false, true) => {
            let Some(v) = map.get("set") else {
                return Err(invalid(format!("{context} is missing set")));
            };
            Ok(Some(NumOp::Set(finite_number(v, context)?)))
        }
        (true, true) => Err(invalid(format!(
            "{context} must contain exactly one of add or set"
        ))),
        (false, false) => Ok(None),
    }
}

pub(super) fn parse_bool_set(value: &Value, context: &str) -> Result<Option<bool>, AiError> {
    let map = as_object(value, context)?;
    check_keys(map, &["set"], context)?;
    let Some(set) = map.get("set") else {
        return Ok(None);
    };
    if set.is_null() {
        return Ok(None);
    }
    set.as_bool()
        .map(Some)
        .ok_or_else(|| invalid(format!("{context}.set must be a boolean")))
}

/// Parses and validates a raw model reply text into the domain contract.
pub fn parse_model_reply(text: &str, allow_patch: bool) -> Result<ModelReply, AiError> {
    let value = parse_strict_json(text)?;
    parse_model_reply_value(&value, allow_patch)
}

/// Validates an already-parsed strict JSON envelope.
pub fn parse_model_reply_value(value: &Value, allow_patch: bool) -> Result<ModelReply, AiError> {
    let map = as_object(value, "response")?;
    check_keys(map, &["version", "explanation", "patch"], "response")?;
    let Some(version) = map.get("version") else {
        return Err(invalid("response.version is required"));
    };
    let version_value = version
        .as_u64()
        .or_else(|| version.as_i64().and_then(|v| u64::try_from(v).ok()))
        .ok_or_else(|| invalid("response.version must be an integer"))?;
    if version_value != u64::from(AI_CONTRACT_VERSION) {
        return Err(invalid(format!(
            "unsupported contract version {version_value} (expected {AI_CONTRACT_VERSION})"
        )));
    }
    let Some(explanation_value) = map.get("explanation") else {
        return Err(invalid("response.explanation is required"));
    };
    let explanation = explanation_value
        .as_str()
        .ok_or_else(|| invalid("response.explanation must be a string"))?;
    if explanation.chars().count() > MAX_EXPLANATION_CHARS {
        return Err(invalid("response.explanation exceeds 4096 characters"));
    }
    let Some(patch_value) = map.get("patch") else {
        return Ok(ModelReply {
            version: AI_CONTRACT_VERSION,
            explanation: explanation.trim().to_owned(),
            patch: None,
        });
    };
    if patch_value.is_null() {
        return Ok(ModelReply {
            version: AI_CONTRACT_VERSION,
            explanation: explanation.trim().to_owned(),
            patch: None,
        });
    }
    let patch = parse_patch(patch_value)?;
    if !allow_patch {
        if patch.is_empty() {
            return Ok(ModelReply {
                version: AI_CONTRACT_VERSION,
                explanation: explanation.trim().to_owned(),
                patch: None,
            });
        }
        return Err(invalid("diagnose mode cannot contain a patch"));
    }
    Ok(ModelReply {
        version: AI_CONTRACT_VERSION,
        explanation: explanation.trim().to_owned(),
        patch: if patch.is_empty() { None } else { Some(patch) },
    })
}

const PATCH_KEYS: [&str; 16] = [
    "exposure",
    "temperature",
    "tint",
    "contrast",
    "highlights",
    "shadows",
    "whites",
    "blacks",
    "vibrance",
    "saturation",
    "vignette",
    "monochrome",
    "tone_curve",
    "master_curve",
    "hsl",
    "split_toning",
];
const PATCH_KEYS_WITH_MASKS: [&str; 17] = [
    "exposure",
    "temperature",
    "tint",
    "contrast",
    "highlights",
    "shadows",
    "whites",
    "blacks",
    "vibrance",
    "saturation",
    "vignette",
    "monochrome",
    "tone_curve",
    "master_curve",
    "hsl",
    "split_toning",
    "masks",
];

fn scalar_field(key: &str) -> Option<ScalarField> {
    Some(match key {
        "exposure" => ScalarField::Exposure,
        "temperature" => ScalarField::Temperature,
        "tint" => ScalarField::Tint,
        "contrast" => ScalarField::Contrast,
        "highlights" => ScalarField::Highlights,
        "shadows" => ScalarField::Shadows,
        "whites" => ScalarField::Whites,
        "blacks" => ScalarField::Blacks,
        "vibrance" => ScalarField::Vibrance,
        "saturation" => ScalarField::Saturation,
        "vignette" => ScalarField::Vignette,
        _ => return None,
    })
}

fn parse_patch(value: &Value) -> Result<PatchDocument, AiError> {
    let map = as_object(value, "patch")?;
    check_keys(map, &PATCH_KEYS_WITH_MASKS, "patch")?;
    let mut ops = Vec::new();
    for key in PATCH_KEYS {
        let Some(field) = scalar_field(key) else {
            continue;
        };
        let Some(value) = map.get(key) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if let Some(op) = parse_num_op(value, key)? {
            ops.push(PatchOp::Scalar { field, op });
        }
    }
    if let Some(value) = map.get("monochrome")
        && !value.is_null()
        && let Some(monochrome) = parse_bool_set(value, "monochrome")?
    {
        ops.push(PatchOp::Monochrome { value: monochrome });
    }
    let mut tone_curve_ops = Vec::new();
    if let Some(value) = map.get("tone_curve")
        && !value.is_null()
    {
        parse_tone_curve(value, &mut tone_curve_ops)?;
    }
    let master_curve_points = match map.get("master_curve") {
        Some(value) if !value.is_null() => parse_master_curve(value)?,
        _ => None,
    };
    resolve_curve_ops(&mut ops, tone_curve_ops, master_curve_points);
    if let Some(value) = map.get("hsl")
        && !value.is_null()
    {
        parse_hsl(value, &mut ops)?;
    }
    if let Some(value) = map.get("split_toning")
        && !value.is_null()
    {
        parse_split_toning(value, &mut ops)?;
    }
    if let Some(value) = map.get("masks")
        && !value.is_null()
    {
        parse_masks(value, &mut ops)?;
    }
    Ok(PatchDocument { ops })
}

#[cfg(test)]
mod tests;
