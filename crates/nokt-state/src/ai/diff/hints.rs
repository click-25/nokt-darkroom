//! Localized formatting of L2 AI quality hints for the proposal card.

use nokt_ai::quality::{QualityHint, QualityHintKind, QualityHintSeverity};

use crate::ai::types::{AiQualityHint, AiQualityHintSeverity};

use super::fmt_ev;

/// Localizes L2 quality hints for the proposal card.
pub(crate) fn localize_quality_hints(hints: &[QualityHint], zh: bool) -> Vec<AiQualityHint> {
    hints
        .iter()
        .map(|hint| {
            let severity = match hint.severity {
                QualityHintSeverity::Info => AiQualityHintSeverity::Info,
                QualityHintSeverity::Warning => AiQualityHintSeverity::Warning,
            };
            let percent = (hint.value * 100.0).round().clamp(0.0, 100.0) as i32;
            let text = match hint.kind {
                QualityHintKind::HighlightClipping => {
                    if zh {
                        format!("高光溢出风险：约 {percent}% 像素接近或达到高光上限。")
                    } else {
                        format!(
                            "Highlight clipping risk: about {percent}% of pixels are clipped or near white."
                        )
                    }
                }
                QualityHintKind::ShadowCrush => {
                    if zh {
                        format!("暗部压黑风险：约 {percent}% 像素接近纯黑，暗部层次可能丢失。")
                    } else {
                        format!(
                            "Shadow crush risk: about {percent}% of pixels are near black; shadow detail may be lost."
                        )
                    }
                }
                QualityHintKind::ChannelClipping => {
                    let channel = match (zh, hint.channel) {
                        (true, Some(0)) => "红色通道",
                        (true, Some(1)) => "绿色通道",
                        (true, Some(2)) => "蓝色通道",
                        (false, Some(0)) => "Red channel",
                        (false, Some(1)) => "Green channel",
                        (false, Some(2)) => "Blue channel",
                        (true, _) => "某个颜色通道",
                        (false, _) => "A color channel",
                    };
                    if zh {
                        format!("{channel}高光裁切风险：约 {percent}% 像素达到上限。")
                    } else {
                        format!(
                            "{channel} clipping risk: about {percent}% of pixels reached the limit."
                        )
                    }
                }
                QualityHintKind::ColorCast => {
                    if zh {
                        "低饱和区域可能出现轻微色偏，请留意中性色。".into()
                    } else {
                        "Low-saturation areas may show a slight color cast; check neutral tones."
                            .into()
                    }
                }
                QualityHintKind::ParamsAtLimit => {
                    if zh {
                        "部分调整已触及边界并发生裁切。".into()
                    } else {
                        "One or more adjustments reached their limits and were clamped.".into()
                    }
                }
                QualityHintKind::LargeExposureShift => {
                    if zh {
                        format!(
                            "整体曝光变化较大（{}），请确认是否符合拍摄意图。",
                            fmt_ev(hint.value)
                        )
                    } else {
                        format!(
                            "Large global exposure change ({}); confirm it matches your intent.",
                            fmt_ev(hint.value)
                        )
                    }
                }
            };
            AiQualityHint { severity, text }
        })
        .collect()
}
