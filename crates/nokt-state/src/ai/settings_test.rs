//! Three independent, user-triggered capability tests (endpoint/auth, structured, vision).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nokt_ai::config::{AiCapability, AiModelCapabilities, AiOutputMode};
use nokt_ai::engine::{TurnRequest, send_turn};
use nokt_ai::error::AiError;
use nokt_ai::prompt::TurnMode;
use nokt_ai::vision::color_block_test_jpeg;
use nokt_types::EditParams;

use crate::ai::queues::AiBgContext;
use crate::ai::settings_util::{
    capability_key, effective_capabilities, localize_ai_error, resolve_profile_secret,
};
use crate::ai::types::{AiTestKind, AiTestResult};
use crate::ai::worker_util::cancel_fn;
use crate::decode_queue::CancellationToken;

const STRUCTURED_TEST_INSTRUCTION: &str = "Return a valid Nokt grading contract (version 1) with a sparse patch that sets exposure to +0.30 EV and lowers highlights by 15. Respond with only the JSON contract.";

const VISION_TEST_INSTRUCTION: &str = "This is a locally generated random color-block test image with no personal data. Return a valid Nokt grading contract (version 1) with a small exposure adjustment appropriate for this test image, and briefly mention the dominant colors you see in the explanation.";

fn test_result(
    ok: bool,
    zh: bool,
    zh_summary: &str,
    en_summary: &str,
    detail: String,
    latency_ms: u64,
    output_mode: Option<AiOutputMode>,
) -> AiTestResult {
    AiTestResult {
        ok,
        summary: if zh {
            zh_summary.to_owned()
        } else {
            en_summary.to_owned()
        },
        detail,
        latency_ms,
        output_mode,
    }
}

/// Runs one capability test on the settings worker thread.
pub(crate) fn run_test_job(
    ctx: &Arc<AiBgContext>,
    zh: bool,
    task_id: u64,
    profile_id: &str,
    model_id: Option<&str>,
    kind: AiTestKind,
    token: &CancellationToken,
) -> AiTestResult {
    let started = Instant::now();
    let mut result = match run_test_inner(ctx, zh, task_id, profile_id, model_id, kind, token) {
        Ok(result) => result,
        Err(err) => AiTestResult {
            ok: false,
            summary: localize_ai_error(&err, zh),
            detail: String::new(),
            latency_ms: 0,
            output_mode: None,
        },
    };
    result.latency_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    result
}

fn record_caps(
    ctx: &AiBgContext,
    key: Option<nokt_ai::capabilities::CapabilityKey>,
    base: &AiModelCapabilities,
    update: impl FnOnce(&mut AiModelCapabilities),
) {
    if let Some(key) = key
        && let Ok(mut cache) = ctx.capabilities.lock()
    {
        cache.record_verified(&key, base, update);
    }
}

fn mark_mode(caps: &mut AiModelCapabilities, mode: AiOutputMode) {
    caps.text = AiCapability::Verified;
    match mode {
        AiOutputMode::NativeStrictSchema => caps.strict_schema = AiCapability::Verified,
        AiOutputMode::StructuredTool => caps.structured_tool = AiCapability::Verified,
        AiOutputMode::JsonMode => caps.json_mode = AiCapability::Verified,
        _ => {}
    }
}

fn run_test_inner(
    ctx: &Arc<AiBgContext>,
    zh: bool,
    task_id: u64,
    profile_id: &str,
    requested_model: Option<&str>,
    kind: AiTestKind,
    token: &CancellationToken,
) -> Result<AiTestResult, AiError> {
    let file = ctx
        .shared_file
        .lock()
        .map(|guard| guard.clone())
        .map_err(|_| AiError::Config("settings state unavailable".into()))?;
    let Some(profile) = file.profile(profile_id).cloned() else {
        return Err(AiError::Config("profile does not exist".into()));
    };
    let model_id = requested_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| profile.last_model_id.clone())
        .or_else(|| profile.models.first().map(|m| m.id.clone()))
        .ok_or_else(|| AiError::Config("no model selected or configured".into()))?;
    let secret = resolve_profile_secret(&profile, &ctx.secrets)?;
    let capabilities = {
        let cache = ctx
            .capabilities
            .lock()
            .map_err(|_| AiError::Config("capability cache unavailable".into()))?;
        effective_capabilities(&profile, &model_id, &cache)
    };
    let cache_key = capability_key(&profile, &model_id);
    let output_mode = profile
        .model(&model_id)
        .map(|m| m.output_mode)
        .unwrap_or(AiOutputMode::Auto);
    let cancel = cancel_fn(token);
    if token.is_cancelled() {
        return Err(AiError::Cancelled);
    }
    let timeout = Duration::from_secs(u64::from(profile.timeout_for(&model_id).max(1)));
    match kind {
        AiTestKind::EndpointAndAuth => {
            let detail = nokt_ai::engine::probe_endpoint_with_secret(
                &profile,
                &model_id,
                secret.as_ref(),
                ctx.transport.as_ref(),
                &cancel,
                timeout,
            )?;
            let base = capabilities.clone();
            record_caps(ctx, cache_key, &base, |caps| {
                caps.text = AiCapability::Verified;
            });
            Ok(test_result(
                true,
                zh,
                "端点与鉴权验证通过。",
                "Endpoint and authentication verified.",
                detail,
                0,
                None,
            ))
        }
        AiTestKind::StructuredPatch => {
            let deadline = Instant::now() + timeout;
            let neutral = EditParams::neutral();
            let empty_history: [nokt_ai::prompt::HistoryTurn; 0] = [];
            let empty_aliases: [String; 0] = [];
            let mut noop_delta = |_text: &str| {};
            let mut noop_status = |_status: nokt_ai::engine::TurnStatus| {};
            let test_session_id = format!("ses_nokt_test_{task_id:016x}");
            let mut request = TurnRequest {
                profile: &profile,
                model_id: &model_id,
                secret: secret.as_ref(),
                session_id: Some(&test_session_id),
                instruction: STRUCTURED_TEST_INSTRUCTION,
                quick_action: None,
                mode: TurnMode::GradeTelemetryOnly,
                start_from_neutral: false,
                telemetry: None,
                current_params: &neutral,
                exif: None,
                history: &empty_history,
                editable_mask_aliases: &empty_aliases,
                max_history_turns: 6,
                style_reference: None,
                image_jpeg: None,
                preferred_output_mode: output_mode,
                capabilities: &capabilities,
                streaming: false,
                deadline,
                transport: ctx.transport.as_ref(),
                cancel: &cancel,
                on_delta: &mut noop_delta,
                on_status: &mut noop_status,
            };
            let response = send_turn(&mut request)?;
            let mode = response.output_mode_used;
            let has_patch = response
                .reply
                .patch
                .as_ref()
                .is_some_and(|patch| !patch.is_empty());
            if has_patch {
                let base = capabilities.clone();
                record_caps(ctx, cache_key, &base, |caps| mark_mode(caps, mode));
                Ok(test_result(
                    true,
                    zh,
                    "结构化补丁校验通过。",
                    "Structured patch verified.",
                    String::new(),
                    0,
                    Some(mode),
                ))
            } else {
                Ok(test_result(
                    false,
                    zh,
                    "模型返回了有效 JSON，但没有可应用的补丁。",
                    "Model returned valid JSON but no applicable patch.",
                    String::new(),
                    0,
                    Some(mode),
                ))
            }
        }
        AiTestKind::VisionColorPatch => {
            if !capabilities.vision.is_usable() || capabilities.image_limit == Some(0) {
                return Err(AiError::Unsupported(
                    "this model is marked as not supporting vision; telemetry-only mode remains available".into(),
                ));
            }
            let seed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
                ^ task_id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let snapshot = color_block_test_jpeg(seed)?;
            let deadline = Instant::now() + timeout;
            let neutral = EditParams::neutral();
            let empty_history: [nokt_ai::prompt::HistoryTurn; 0] = [];
            let empty_aliases: [String; 0] = [];
            let mut noop_delta = |_text: &str| {};
            let mut noop_status = |_status: nokt_ai::engine::TurnStatus| {};
            let test_session_id = format!("ses_nokt_test_{task_id:016x}");
            let mut request = TurnRequest {
                profile: &profile,
                model_id: &model_id,
                secret: secret.as_ref(),
                session_id: Some(&test_session_id),
                instruction: VISION_TEST_INSTRUCTION,
                quick_action: None,
                mode: TurnMode::GradeWithVision,
                start_from_neutral: false,
                telemetry: None,
                current_params: &neutral,
                exif: None,
                history: &empty_history,
                editable_mask_aliases: &empty_aliases,
                max_history_turns: 6,
                style_reference: None,
                image_jpeg: Some(snapshot.jpeg.as_slice()),
                preferred_output_mode: output_mode,
                capabilities: &capabilities,
                streaming: false,
                deadline,
                transport: ctx.transport.as_ref(),
                cancel: &cancel,
                on_delta: &mut noop_delta,
                on_status: &mut noop_status,
            };
            let response = send_turn(&mut request)?;
            let mode = response.output_mode_used;
            let has_patch = response
                .reply
                .patch
                .as_ref()
                .is_some_and(|patch| !patch.is_empty());
            let has_explanation = !response.reply.explanation.trim().is_empty();
            if has_patch && has_explanation {
                let base = capabilities.clone();
                record_caps(ctx, cache_key, &base, |caps| {
                    mark_mode(caps, mode);
                    caps.vision = AiCapability::Verified;
                });
                Ok(test_result(
                    true,
                    zh,
                    "视觉理解与结构化补丁校验通过。",
                    "Vision understanding and structured patch verified.",
                    String::new(),
                    0,
                    Some(mode),
                ))
            } else {
                Ok(test_result(
                    false,
                    zh,
                    "模型返回了 JSON，但未给出有效的视觉调色补丁。",
                    "Model returned JSON but no valid vision grading patch.",
                    String::new(),
                    0,
                    Some(mode),
                ))
            }
        }
    }
}
