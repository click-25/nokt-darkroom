//! Local diff generation (`base` vs `effective`) and localized quality hint formatting.

mod grading;
mod hints;

pub(crate) use hints::localize_quality_hints;

use nokt_ai::patch::NewMaskDescriptor;
use nokt_types::{EditParams, ToneCurveParams};

use crate::ai::types::AiParamDiffItem;

use grading::{hsl_diffs, mask_diffs, split_diffs};

pub(super) const EPS: f32 = 1e-4;

pub(super) fn fmt_signed(v: f32) -> String {
    let rounded = (v * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 0.05 {
        let integer = rounded.round() as i32;
        if integer == 0 {
            "0".into()
        } else {
            format!("{integer:+}")
        }
    } else {
        format!("{rounded:+.1}")
    }
}

pub(super) fn fmt_ev(v: f32) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if rounded == 0.0 {
        "0.00 EV".into()
    } else {
        format!("{rounded:+.2} EV")
    }
}

fn fmt_k(v: f32) -> String {
    format!("{:.0} K", v.round())
}

fn is_clamped(clamped: &[String], key: &str) -> bool {
    clamped.iter().any(|item| item == key)
}

pub(super) fn push_diff(
    diffs: &mut Vec<AiParamDiffItem>,
    field: &str,
    key: &str,
    base_text: String,
    effective_text: String,
    replacement: bool,
    clamped: &[String],
) {
    if base_text == effective_text {
        return;
    }
    diffs.push(AiParamDiffItem {
        field: field.to_owned(),
        key: key.to_owned(),
        base_text,
        effective_text,
        is_curve_replacement: replacement,
        is_boundary_clamped: is_clamped(clamped, key),
    });
}

fn scalar_diffs(
    base: &EditParams,
    effective: &EditParams,
    clamped: &[String],
    zh: bool,
    diffs: &mut Vec<AiParamDiffItem>,
) {
    let scalars: [(&str, &str, &str, f32, f32, u8); 11] = [
        (
            "exposure",
            "曝光",
            "Exposure",
            base.exposure,
            effective.exposure,
            0,
        ),
        (
            "temperature",
            "色温",
            "Temperature",
            base.temperature,
            effective.temperature,
            1,
        ),
        (
            "highlights",
            "高光",
            "Highlights",
            base.highlights,
            effective.highlights,
            2,
        ),
        (
            "shadows",
            "阴影",
            "Shadows",
            base.shadows,
            effective.shadows,
            2,
        ),
        (
            "contrast",
            "对比度",
            "Contrast",
            base.contrast,
            effective.contrast,
            2,
        ),
        (
            "whites",
            "白色色阶",
            "Whites",
            base.whites,
            effective.whites,
            2,
        ),
        (
            "blacks",
            "黑色色阶",
            "Blacks",
            base.blacks,
            effective.blacks,
            2,
        ),
        ("tint", "色调", "Tint", base.tint, effective.tint, 2),
        (
            "vibrance",
            "自然饱和度",
            "Vibrance",
            base.vibrance,
            effective.vibrance,
            2,
        ),
        (
            "saturation",
            "饱和度",
            "Saturation",
            base.saturation,
            effective.saturation,
            2,
        ),
        (
            "vignette",
            "暗角",
            "Vignette",
            base.vignette,
            effective.vignette,
            2,
        ),
    ];
    for (key, zh_label, en_label, a, b, kind) in scalars {
        if (a - b).abs() <= EPS {
            continue;
        }
        let format_value = |v: f32| match kind {
            0 => fmt_ev(v),
            1 => fmt_k(v),
            _ => fmt_signed(v),
        };
        push_diff(
            diffs,
            if zh { zh_label } else { en_label },
            key,
            format_value(a),
            format_value(b),
            false,
            clamped,
        );
    }
}

fn curve_description(curve: &ToneCurveParams, master: &[[f32; 2]], zh: bool) -> String {
    if master.len() >= 2 {
        if zh {
            format!("自由曲线 · {} 点", master.len())
        } else {
            format!("Free curve · {} points", master.len())
        }
    } else if curve.is_identity() {
        if zh {
            "五区曲线（默认）".into()
        } else {
            "Five-zone (default)".into()
        }
    } else if zh {
        format!(
            "五区曲线 · 阴影 {} · 高光 {}",
            fmt_signed(curve.shadows),
            fmt_signed(curve.highlights)
        )
    } else {
        format!(
            "Five-zone · shadows {} · highlights {}",
            fmt_signed(curve.shadows),
            fmt_signed(curve.highlights)
        )
    }
}

fn curve_diffs(
    base: &EditParams,
    effective: &EditParams,
    clamped: &[String],
    zh: bool,
    diffs: &mut Vec<AiParamDiffItem>,
) {
    let base_free = base.master_curve.len() >= 2;
    let eff_free = effective.master_curve.len() >= 2;
    if !base_free && !eff_free {
        let zones: [(&str, &str, &str, f32, f32); 5] = [
            (
                "blacks",
                "曲线 · 黑场",
                "Curve · Blacks",
                base.tone_curve.blacks,
                effective.tone_curve.blacks,
            ),
            (
                "shadows",
                "曲线 · 阴影",
                "Curve · Shadows",
                base.tone_curve.shadows,
                effective.tone_curve.shadows,
            ),
            (
                "midtones",
                "曲线 · 中间调",
                "Curve · Midtones",
                base.tone_curve.midtones,
                effective.tone_curve.midtones,
            ),
            (
                "highlights",
                "曲线 · 高光",
                "Curve · Highlights",
                base.tone_curve.highlights,
                effective.tone_curve.highlights,
            ),
            (
                "whites",
                "曲线 · 白场",
                "Curve · Whites",
                base.tone_curve.whites,
                effective.tone_curve.whites,
            ),
        ];
        for (zone, zh_label, en_label, a, b) in zones {
            if (a - b).abs() <= EPS {
                continue;
            }
            let key = format!("tone_curve.{zone}");
            push_diff(
                diffs,
                if zh { zh_label } else { en_label },
                &key,
                fmt_signed(a),
                fmt_signed(b),
                false,
                clamped,
            );
        }
        return;
    }
    if base_free && eff_free {
        let same = base.master_curve.len() == effective.master_curve.len()
            && base
                .master_curve
                .iter()
                .zip(&effective.master_curve)
                .all(|(a, b)| (a[0] - b[0]).abs() <= EPS && (a[1] - b[1]).abs() <= EPS);
        if !same {
            let a = curve_description(&base.tone_curve, &base.master_curve, zh);
            let b = curve_description(&effective.tone_curve, &effective.master_curve, zh);
            diffs.push(AiParamDiffItem {
                field: if zh {
                    "主曲线".into()
                } else {
                    "Master curve".into()
                },
                key: "master_curve".into(),
                base_text: a,
                effective_text: b,
                is_curve_replacement: false,
                is_boundary_clamped: clamped.iter().any(|k| k.starts_with("tone_curve.")),
            });
        }
        return;
    }
    // Zone curve <-> free curve replacement is explicitly flagged.
    let base_text = curve_description(&base.tone_curve, &base.master_curve, zh);
    let eff_text = curve_description(&effective.tone_curve, &effective.master_curve, zh);
    diffs.push(AiParamDiffItem {
        field: if zh { "影调曲线" } else { "Tone curve" }.into(),
        key: if eff_free {
            "tone_curve"
        } else {
            "master_curve"
        }
        .into(),
        base_text,
        effective_text: eff_text,
        is_curve_replacement: true,
        is_boundary_clamped: clamped
            .iter()
            .any(|k| k.starts_with("tone_curve.") || k.starts_with("master_curve")),
    });
}

/// Builds localized parameter diff lists comparing the pre-AI baseline with the effective state.
pub(crate) fn build_diffs(
    base: &EditParams,
    effective: &EditParams,
    descriptors: &[NewMaskDescriptor],
    clamped_fields: &[String],
    zh: bool,
) -> (Vec<AiParamDiffItem>, Vec<AiParamDiffItem>) {
    let mut all = Vec::new();
    scalar_diffs(base, effective, clamped_fields, zh, &mut all);
    curve_diffs(base, effective, clamped_fields, zh, &mut all);
    if base.monochrome != effective.monochrome {
        let text = |on: bool| match (zh, on) {
            (true, true) => "开".into(),
            (true, false) => "关".into(),
            (false, true) => "On".into(),
            (false, false) => "Off".into(),
        };
        push_diff(
            &mut all,
            if zh { "黑白" } else { "Monochrome" },
            "monochrome",
            text(base.monochrome),
            text(effective.monochrome),
            false,
            clamped_fields,
        );
    }
    hsl_diffs(base, effective, clamped_fields, zh, &mut all);
    split_diffs(
        &base.split_toning,
        &effective.split_toning,
        clamped_fields,
        zh,
        &mut all,
    );
    mask_diffs(base, effective, descriptors, clamped_fields, zh, &mut all);
    let primary = all.iter().take(6).cloned().collect();
    (primary, all)
}

#[cfg(test)]
mod tests;
