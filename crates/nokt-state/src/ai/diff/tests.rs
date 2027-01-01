use super::*;
use crate::ai::types::AiQualityHintSeverity;
use nokt_ai::quality::{QualityHint, QualityHintKind, QualityHintSeverity};
use nokt_types::{HslChannel, MaskLayer};

#[test]
fn diffs_cover_zone_curve_replacement_and_boundary_marks() -> Result<(), Box<dyn std::error::Error>>
{
    let base = EditParams::neutral();
    let effective = EditParams {
        exposure: 2.0,
        monochrome: true,
        master_curve: vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]],
        ..EditParams::neutral()
    };
    let clamped = vec!["exposure".to_owned()];
    let (primary, all) = build_diffs(&base, &effective, &[], &clamped, true);
    assert!(!primary.is_empty() && primary.len() <= 6);
    let exposure = all.iter().find(|d| d.key == "exposure").ok_or("exposure")?;
    assert_eq!(exposure.field, "曝光");
    assert_eq!(exposure.base_text, "0.00 EV");
    assert_eq!(exposure.effective_text, "+2.00 EV");
    assert!(exposure.is_boundary_clamped);
    let curve = all.iter().find(|d| d.key == "tone_curve").ok_or("curve")?;
    assert!(curve.is_curve_replacement);
    assert_eq!(
        all.iter()
            .find(|d| d.key == "monochrome")
            .map(|d| d.effective_text.as_str()),
        Some("开")
    );
    Ok(())
}

#[test]
fn diffs_include_new_masks_hsl_split_and_localization() -> Result<(), Box<dyn std::error::Error>> {
    let mut base = EditParams::neutral();
    let mut effective = base.clone();
    effective.hsl.get_mut(HslChannel::Blue).saturation = -20.0;
    effective.split_toning.shadows_hue = 220.0;
    effective.split_toning.shadows_saturation = 30.0;
    let mut layer = MaskLayer::new_default(7, nokt_types::MaskKind::LinearGradient);
    layer.opacity = 80.0;
    layer.adjustments.exposure = -0.6;
    effective.masks.push(layer.clone());
    base.masks.clear();
    let descriptor = NewMaskDescriptor {
        alias: "sky".into(),
        id: 7,
        kind: layer.kind,
        inverted: false,
        opacity: 80.0,
        final_geometry: nokt_ai::patch::FinalMaskGeometry::defaults_for(layer.kind),
        adjustments: layer.adjustments,
    };
    let (_, all) = build_diffs(&base, &effective, &[descriptor], &[], false);
    assert!(
        all.iter()
            .any(|d| d.key == "hsl.blue.saturation" && d.field == "HSL · Blue Saturation")
    );
    assert!(
        all.iter()
            .any(|d| d.key == "split_toning.shadows_hue" && d.effective_text == "220°")
    );
    let mask = all
        .iter()
        .find(|d| d.key == "masks.sky")
        .ok_or("mask diff")?;
    assert_eq!(mask.base_text, "None");
    assert!(mask.effective_text.contains("Opacity 80%"));
    assert!(mask.effective_text.contains("-0.60 EV"));
    Ok(())
}

#[test]
fn quality_hints_localize_severity_and_channel() {
    let hints = vec![
        QualityHint {
            severity: QualityHintSeverity::Warning,
            kind: QualityHintKind::ChannelClipping,
            value: 0.2,
            channel: Some(0),
        },
        QualityHint {
            severity: QualityHintSeverity::Info,
            kind: QualityHintKind::LargeExposureShift,
            value: -1.5,
            channel: None,
        },
    ];
    let zh = localize_quality_hints(&hints, true);
    assert_eq!(zh[0].severity, AiQualityHintSeverity::Warning);
    assert!(zh[0].text.contains("红色通道"));
    assert!(zh[1].text.contains("-1.50 EV"));
    let en = localize_quality_hints(&hints, false);
    assert!(en[0].text.contains("Red channel"));
}
