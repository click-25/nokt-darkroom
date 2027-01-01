//! Curve, HSL, and split-toning patch parsers.

use nokt_types::HslChannel;
use serde_json::Value;

use crate::error::AiError;
use crate::patch::types::{HslComponent, MAX_CURVE_POINTS, PatchOp, SplitField, ToneZone};

use super::{as_object, check_keys, finite_number, invalid, parse_num_op};

pub(super) fn parse_tone_curve(value: &Value, ops: &mut Vec<PatchOp>) -> Result<(), AiError> {
    let map = as_object(value, "tone_curve")?;
    check_keys(
        map,
        &["blacks", "shadows", "midtones", "highlights", "whites"],
        "tone_curve",
    )?;
    for (key, zone) in [
        ("blacks", ToneZone::Blacks),
        ("shadows", ToneZone::Shadows),
        ("midtones", ToneZone::Midtones),
        ("highlights", ToneZone::Highlights),
        ("whites", ToneZone::Whites),
    ] {
        let Some(v) = map.get(key) else {
            continue;
        };
        if v.is_null() {
            continue;
        }
        if let Some(op) = parse_num_op(v, &format!("tone_curve.{key}"))? {
            ops.push(PatchOp::ToneCurve { zone, op });
        }
    }
    Ok(())
}

fn is_identity_master_curve(points: &[[f32; 2]]) -> bool {
    let curve = nokt_color::ToneCurve::from_points(
        points
            .iter()
            .map(|&[x, y]| nokt_color::ControlPoint::new(x, y))
            .collect(),
    );
    curve.is_identity()
}

/// Reconciles `tone_curve` and `master_curve` when a model emits both in one patch.
///
/// Both fields have already been structurally validated. If `master_curve` is a neutral identity
/// diagonal, the 5-zone `tone_curve` ops are kept; otherwise `master_curve` takes precedence,
/// matching `DevelopUniforms` and preventing double-applied curves.
pub(super) fn resolve_curve_ops(
    ops: &mut Vec<PatchOp>,
    tone_curve_ops: Vec<PatchOp>,
    master_curve_points: Option<Vec<[f32; 2]>>,
) {
    match (tone_curve_ops.is_empty(), master_curve_points) {
        (true, None) => {}
        (false, None) => ops.extend(tone_curve_ops),
        (true, Some(points)) => ops.push(PatchOp::MasterCurve { points }),
        (false, Some(points)) => {
            if is_identity_master_curve(&points) {
                ops.extend(tone_curve_ops);
            } else {
                ops.push(PatchOp::MasterCurve { points });
            }
        }
    }
}

pub(super) fn parse_master_curve(value: &Value) -> Result<Option<Vec<[f32; 2]>>, AiError> {
    let map = as_object(value, "master_curve")?;
    check_keys(map, &["set"], "master_curve")?;
    let Some(set) = map.get("set") else {
        return Ok(None);
    };
    if set.is_null() {
        return Ok(None);
    }
    let Some(items) = set.as_array() else {
        return Err(invalid("master_curve.set must be an array of points"));
    };
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() < 2 || items.len() > MAX_CURVE_POINTS {
        return Err(invalid(format!(
            "master_curve must contain 2..={MAX_CURVE_POINTS} points"
        )));
    }
    let mut points: Vec<[f32; 2]> = Vec::with_capacity(items.len());
    let mut previous_x: Option<f32> = None;
    for item in items {
        let Some(pair) = item.as_array() else {
            return Err(invalid("master_curve point must be [x, y]"));
        };
        if pair.len() != 2 {
            return Err(invalid(
                "master_curve point must contain exactly two numbers",
            ));
        }
        let x = finite_number(&pair[0], "master_curve x")?;
        let y = finite_number(&pair[1], "master_curve y")?;
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err(invalid("master_curve coordinates must be in [0, 1]"));
        }
        if let Some(prev) = previous_x
            && x <= prev
        {
            return Err(invalid(
                "master_curve x coordinates must be strictly increasing",
            ));
        }
        previous_x = Some(x);
        points.push([x, y]);
    }
    Ok(Some(points))
}

pub(super) fn parse_hsl(value: &Value, ops: &mut Vec<PatchOp>) -> Result<(), AiError> {
    let map = as_object(value, "hsl")?;
    const BANDS: [(&str, HslChannel); 8] = [
        ("red", HslChannel::Red),
        ("orange", HslChannel::Orange),
        ("yellow", HslChannel::Yellow),
        ("green", HslChannel::Green),
        ("aqua", HslChannel::Aqua),
        ("blue", HslChannel::Blue),
        ("purple", HslChannel::Purple),
        ("magenta", HslChannel::Magenta),
    ];
    let allowed: Vec<&str> = BANDS.iter().map(|(name, _)| *name).collect();
    check_keys(map, &allowed, "hsl")?;
    for (name, channel) in BANDS {
        let Some(band_value) = map.get(name) else {
            continue;
        };
        if band_value.is_null() {
            continue;
        }
        let band = as_object(band_value, &format!("hsl.{name}"))?;
        let band_allowed = ["hue", "saturation", "luminance"];
        check_keys(band, &band_allowed, &format!("hsl.{name}"))?;
        for (key, component) in [
            ("hue", HslComponent::Hue),
            ("saturation", HslComponent::Saturation),
            ("luminance", HslComponent::Luminance),
        ] {
            let Some(v) = band.get(key) else {
                continue;
            };
            if v.is_null() {
                continue;
            }
            if let Some(op) = parse_num_op(v, &format!("hsl.{name}.{key}"))? {
                ops.push(PatchOp::Hsl {
                    band: channel,
                    component,
                    op,
                });
            }
        }
    }
    Ok(())
}

pub(super) fn parse_split_toning(value: &Value, ops: &mut Vec<PatchOp>) -> Result<(), AiError> {
    let map = as_object(value, "split_toning")?;
    let allowed: Vec<&str> = SplitField::ALL.iter().map(|f| f.key()).collect();
    check_keys(map, &allowed, "split_toning")?;
    for field in SplitField::ALL {
        let Some(v) = map.get(field.key()) else {
            continue;
        };
        if v.is_null() {
            continue;
        }
        if let Some(op) = parse_num_op(v, &format!("split_toning.{}", field.key()))? {
            ops.push(PatchOp::SplitToning { field, op });
        }
    }
    Ok(())
}
