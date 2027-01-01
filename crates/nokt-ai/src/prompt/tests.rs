use super::*;
use nokt_types::HslChannel;

fn sample_params() -> EditParams {
    let mut p = EditParams::neutral();
    p.exposure = 0.5;
    p.hsl.get_mut(HslChannel::Blue).saturation = -20.0;
    p
}

#[test]
fn telemetry_only_prompt_never_includes_history_or_image_marker() -> Result<(), AiError> {
    let params = sample_params();
    let history = vec![HistoryTurn {
        user: "previous secret image description".into(),
        assistant: "assistant image-based answer".into(),
    }];
    let prompt = build_prompt(&PromptInput {
        instruction: "make it brighter",
        quick_action: None,
        mode: TurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &history,
        editable_mask_aliases: &[],
        max_history_turns: 6,
    })?;
    assert!(!prompt.user.contains("secret image description"));
    assert!(!prompt.user.contains("assistant image-based answer"));
    assert!(prompt.user.contains("No image is attached"));
    assert!(prompt.user.contains("telemetry only"));
    assert!(prompt.system.contains("Protected fields"));
    Ok(())
}

#[test]
fn vision_prompt_includes_bounded_history_and_quick_action() -> Result<(), AiError> {
    let params = sample_params();
    let history: Vec<HistoryTurn> = (0..8)
        .map(|i| HistoryTurn {
            user: format!("turn {i}"),
            assistant: format!("answer {i}"),
        })
        .collect();
    let prompt = build_prompt(&PromptInput {
        instruction: "",
        quick_action: Some(QuickAction::AutoBalance),
        mode: TurnMode::GradeWithVision,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &history,
        editable_mask_aliases: &["sky".into()],
        max_history_turns: 6,
    })?;
    assert!(prompt.user.contains("Balance this photo automatically"));
    assert_eq!(prompt.history.len(), 6);
    assert_eq!(prompt.history[0].user, "turn 2");
    assert_eq!(prompt.history[5].user, "turn 7");
    assert!(!prompt.user.contains("turn 0"));
    assert!(prompt.system.contains("sky"));
    assert!(prompt.user.contains("Current open parameters"));
    assert!(prompt.user.contains("A fresh JPEG snapshot"));
    Ok(())
}

#[test]
fn empty_instruction_without_quick_action_and_overlong_input_are_rejected() {
    let params = EditParams::neutral();
    let empty = build_prompt(&PromptInput {
        instruction: "   ",
        quick_action: None,
        mode: TurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
    });
    assert!(empty.is_err());
    let long = "a".repeat(MAX_INSTRUCTION_CHARS + 1);
    let over = build_prompt(&PromptInput {
        instruction: &long,
        quick_action: None,
        mode: TurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
    });
    assert!(over.is_err());
}

#[test]
fn diagnose_prompt_forbids_patch_and_exif_only_includes_selected_fields() -> Result<(), AiError> {
    let params = EditParams::neutral();
    let exif = ExifSummary {
        iso: Some(400),
        ..ExifSummary::default()
    };
    let prompt = build_prompt(&PromptInput {
        instruction: "diagnose",
        quick_action: None,
        mode: TurnMode::DiagnoseWithVision,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: Some(&exif),
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
    })?;
    assert!(prompt.system.contains("DIAGNOSE ONLY"));
    assert!(prompt.user.contains("\"iso\":400"));
    assert!(!prompt.user.contains("GPS"));
    assert!(!prompt.user.contains("shutter_sec"));
    Ok(())
}

#[test]
fn open_params_only_emits_active_curve_representation() {
    let mut params = EditParams::neutral();
    params.tone_curve.shadows = -20.0;
    params.master_curve = vec![[0.0, 0.05], [0.5, 0.52], [1.0, 0.95]];
    let json = open_params_json(&params);
    assert!(json.get("master_curve").is_some());
    assert!(json.get("tone_curve").is_none());
}

#[test]
fn open_keys_match_patch_and_reveal_inactive_wheel_angles() -> Result<(), AiError> {
    use crate::patch::parse_model_reply_value;
    let mut params = sample_params();
    params.split_toning.shadows_hue = 234.0;
    let current = open_params_json(&params);
    assert_eq!(current["split_toning"]["shadows_hue"], 234.0);
    assert_eq!(current["split_toning"]["highlights_hue"], 42.0);
    let mut patch = serde_json::Map::new();
    for (key, value) in current.as_object().into_iter().flatten() {
        if value.is_number() {
            patch.insert(key.clone(), json!({"set": value}));
        }
    }
    assert!(patch.contains_key("temperature") && patch.contains_key("exposure"));
    parse_model_reply_value(
        &json!({"version":1,"explanation":"test","patch":patch}),
        true,
    )?;
    Ok(())
}
