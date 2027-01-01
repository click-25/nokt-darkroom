//! HSL, split-toning, and local mask parameter diff formatting.

use nokt_ai::patch::NewMaskDescriptor;
use nokt_types::{EditParams, HslChannel, MaskLayer, SplitToningParams};

use crate::ai::types::AiParamDiffItem;

use super::{EPS, fmt_ev, fmt_signed, push_diff};

fn band_label(band: HslChannel, zh: bool) -> &'static str {
    match (zh, band) {
        (true, HslChannel::Red) => "红色",
        (true, HslChannel::Orange) => "橙色",
        (true, HslChannel::Yellow) => "黄色",
        (true, HslChannel::Green) => "绿色",
        (true, HslChannel::Aqua) => "青色",
        (true, HslChannel::Blue) => "蓝色",
        (true, HslChannel::Purple) => "紫色",
        (true, HslChannel::Magenta) => "品红",
        (false, HslChannel::Red) => "Red",
        (false, HslChannel::Orange) => "Orange",
        (false, HslChannel::Yellow) => "Yellow",
        (false, HslChannel::Green) => "Green",
        (false, HslChannel::Aqua) => "Aqua",
        (false, HslChannel::Blue) => "Blue",
        (false, HslChannel::Purple) => "Purple",
        (false, HslChannel::Magenta) => "Magenta",
    }
}

fn band_key(band: HslChannel) -> &'static str {
    match band {
        HslChannel::Red => "red",
        HslChannel::Orange => "orange",
        HslChannel::Yellow => "yellow",
        HslChannel::Green => "green",
        HslChannel::Aqua => "aqua",
        HslChannel::Blue => "blue",
        HslChannel::Purple => "purple",
        HslChannel::Magenta => "magenta",
    }
}

pub(super) fn hsl_diffs(
    base: &EditParams,
    effective: &EditParams,
    clamped: &[String],
    zh: bool,
    diffs: &mut Vec<AiParamDiffItem>,
) {
    for band in HslChannel::ALL {
        let a = base.hsl.get(band);
        let b = effective.hsl.get(band);
        let components = [
            ("hue", "色相", "Hue", a.hue, b.hue),
            (
                "saturation",
                "饱和度",
                "Saturation",
                a.saturation,
                b.saturation,
            ),
            ("luminance", "明度", "Luminance", a.luminance, b.luminance),
        ];
        for (component, zh_label, en_label, x, y) in components {
            if (x - y).abs() <= 0.05 {
                continue;
            }
            let key = format!("hsl.{}.{component}", band_key(band));
            let label = if zh {
                format!("HSL · {} {}", band_label(band, true), zh_label)
            } else {
                format!("HSL · {} {}", band_label(band, false), en_label)
            };
            push_diff(
                diffs,
                &label,
                &key,
                fmt_signed(x),
                fmt_signed(y),
                false,
                clamped,
            );
        }
    }
}

pub(super) fn split_diffs(
    base: &SplitToningParams,
    effective: &SplitToningParams,
    clamped: &[String],
    zh: bool,
    diffs: &mut Vec<AiParamDiffItem>,
) {
    let fields: [(&str, &str, &str, f32, f32, bool); 10] = [
        (
            "shadows_hue",
            "阴影色相",
            "Shadow hue",
            base.shadows_hue,
            effective.shadows_hue,
            true,
        ),
        (
            "shadows_saturation",
            "阴影饱和度",
            "Shadow saturation",
            base.shadows_saturation,
            effective.shadows_saturation,
            false,
        ),
        (
            "midtones_hue",
            "中间调色相",
            "Midtone hue",
            base.midtones_hue,
            effective.midtones_hue,
            true,
        ),
        (
            "midtones_saturation",
            "中间调饱和度",
            "Midtone saturation",
            base.midtones_saturation,
            effective.midtones_saturation,
            false,
        ),
        (
            "highlights_hue",
            "高光色相",
            "Highlight hue",
            base.highlights_hue,
            effective.highlights_hue,
            true,
        ),
        (
            "highlights_saturation",
            "高光饱和度",
            "Highlight saturation",
            base.highlights_saturation,
            effective.highlights_saturation,
            false,
        ),
        (
            "shadows_luminance",
            "阴影明度",
            "Shadow luminance",
            base.shadows_luminance,
            effective.shadows_luminance,
            false,
        ),
        (
            "midtones_luminance",
            "中间调明度",
            "Midtone luminance",
            base.midtones_luminance,
            effective.midtones_luminance,
            false,
        ),
        (
            "highlights_luminance",
            "高光明度",
            "Highlight luminance",
            base.highlights_luminance,
            effective.highlights_luminance,
            false,
        ),
        (
            "balance",
            "分级平衡",
            "Grading balance",
            base.balance,
            effective.balance,
            false,
        ),
    ];
    for (key, zh_label, en_label, a, b, is_hue) in fields {
        if (a - b).abs() <= 0.05 {
            continue;
        }
        let format = |v: f32| {
            if is_hue {
                format!("{:.0}°", v.round())
            } else {
                fmt_signed(v)
            }
        };
        push_diff(
            diffs,
            if zh { zh_label } else { en_label },
            &format!("split_toning.{key}"),
            format(a),
            format(b),
            false,
            clamped,
        );
    }
}

fn adjustment_summary(layer: &MaskLayer, zh: bool) -> Vec<String> {
    let a = layer.adjustments;
    let mut parts = Vec::new();
    if a.exposure.abs() > EPS {
        parts.push(if zh {
            format!("曝光 {}", fmt_ev(a.exposure))
        } else {
            format!("Exposure {}", fmt_ev(a.exposure))
        });
    }
    for (value, zh_label, en_label) in [
        (a.contrast, "对比度", "Contrast"),
        (a.highlights, "高光", "Highlights"),
        (a.shadows, "阴影", "Shadows"),
        (a.temp_shift, "温度", "Temp"),
        (a.tint_shift, "色调", "Tint"),
        (a.saturation, "饱和度", "Saturation"),
    ] {
        if value.abs() > 0.05 {
            let label = if zh { zh_label } else { en_label };
            parts.push(format!("{label} {}", fmt_signed(value)));
        }
    }
    if parts.is_empty() {
        parts.push(if zh {
            "局部调整".into()
        } else {
            "Local adjustments".into()
        });
    }
    parts
}

pub(super) fn mask_diffs(
    base: &EditParams,
    effective: &EditParams,
    descriptors: &[NewMaskDescriptor],
    clamped: &[String],
    zh: bool,
    diffs: &mut Vec<AiParamDiffItem>,
) {
    for mask in &effective.masks {
        if base.masks.iter().any(|existing| existing.id == mask.id) {
            continue;
        }
        let alias = descriptors
            .iter()
            .find(|d| d.id == mask.id)
            .map(|d| d.alias.as_str());
        let label = match (zh, alias) {
            (true, Some(alias)) => format!("蒙版 · {alias}"),
            (false, Some(alias)) => format!("Mask · {alias}"),
            (true, None) => "新增蒙版".into(),
            (false, None) => "New mask".into(),
        };
        let key = match alias {
            Some(alias) => format!("masks.{alias}"),
            None => format!("masks.{}", mask.id),
        };
        let opacity = if zh {
            format!("不透明度 {:.0}%", mask.opacity)
        } else {
            format!("Opacity {:.0}%", mask.opacity)
        };
        let adjustments = adjustment_summary(mask, zh);
        let effective_text = format!("{opacity} · {}", adjustments.join(" · "));
        let prefix = format!("{key}.");
        let clamped_mask = clamped
            .iter()
            .any(|item| item == &key || item.starts_with(&prefix));
        diffs.push(AiParamDiffItem {
            field: label,
            key,
            base_text: if zh { "无".into() } else { "None".into() },
            effective_text,
            is_curve_replacement: false,
            is_boundary_clamped: clamped_mask,
        });
    }
}
