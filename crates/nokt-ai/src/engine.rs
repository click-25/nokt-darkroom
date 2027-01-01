//! Protocol-neutral turn engine: prompt assembly, output-mode negotiation, streaming, and parsing.

mod skills;
pub mod studio;
use std::time::Instant;

use crate::capabilities::CapabilityCache;
use crate::config::{AiModelCapabilities, AiOutputMode, AiProfile, AiProtocol, AzureStyle};
use crate::error::AiError;
use crate::patch::{ModelReply, parse_model_reply};
use crate::prompt;
use crate::prompt::{
    BuiltPrompt, ExifSummary, HistoryTurn, PromptInput, QuickAction, TurnMode, build_prompt,
};
use crate::providers::{
    ProviderCall, UsageInfo, auth_header_for, execute as execute_provider, list_models,
    probe_endpoint,
};
use crate::secrets::{SecretValue, SecretsManager};
use crate::transport::{CancelFn, HttpTransport};
use crate::vision::stats::TelemetryStats;

pub use crate::providers::probe_endpoint as probe_endpoint_auth;

/// Coarse network/generation status emitted for UI phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStatus {
    Connecting,
    Generating,
}

/// Inputs for one grading/diagnose turn.
pub struct TurnRequest<'a> {
    pub profile: &'a AiProfile,
    pub model_id: &'a str,
    pub secret: Option<&'a SecretValue>,
    /// Optional conversation-scoped session ID (used by gateways such as OpenCode Go).
    pub session_id: Option<&'a str>,
    pub instruction: &'a str,
    pub quick_action: Option<QuickAction>,
    pub mode: TurnMode,
    pub start_from_neutral: bool,
    pub telemetry: Option<&'a TelemetryStats>,
    pub current_params: &'a nokt_types::EditParams,
    pub exif: Option<&'a ExifSummary>,
    pub history: &'a [HistoryTurn],
    pub editable_mask_aliases: &'a [String],
    pub max_history_turns: u8,
    pub style_reference: Option<crate::vision::TileStats>,
    pub image_jpeg: Option<&'a [u8]>,
    /// Explicit output mode override; `Auto` follows the protocol capability priority.
    pub preferred_output_mode: AiOutputMode,
    pub capabilities: &'a AiModelCapabilities,
    pub streaming: bool,
    pub deadline: Instant,
    pub transport: &'a dyn HttpTransport,
    pub cancel: &'a CancelFn,
    pub on_delta: &'a mut dyn FnMut(&str),
    pub on_status: &'a mut dyn FnMut(TurnStatus),
}

/// Validated model reply plus protocol metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnResponse {
    pub alternatives: Option<[ModelReply; 2]>,
    pub winner: Option<usize>,
    pub used_retry: bool,
    pub reply: ModelReply,
    pub usage: Option<UsageInfo>,
    pub output_mode_used: AiOutputMode,
    pub from_tool: bool,
}

/// Protocol-supported output mechanisms in priority order.
#[must_use]
pub fn supported_output_modes(
    protocol: AiProtocol,
    azure_style: AzureStyle,
) -> &'static [AiOutputMode] {
    use AiOutputMode::{JsonMode, NativeStrictSchema, PlainJsonText, StructuredTool};
    match protocol {
        AiProtocol::OpenAiChat => &[NativeStrictSchema, StructuredTool, JsonMode, PlainJsonText],
        AiProtocol::OpenAiResponses => &[NativeStrictSchema, StructuredTool, PlainJsonText],
        AiProtocol::AnthropicMessages => &[NativeStrictSchema, StructuredTool, PlainJsonText],
        AiProtocol::GeminiDeveloper | AiProtocol::VertexAiGemini => {
            &[NativeStrictSchema, StructuredTool, JsonMode, PlainJsonText]
        }
        AiProtocol::OllamaNative => &[NativeStrictSchema, JsonMode, PlainJsonText],
        AiProtocol::LmStudioNative => &[PlainJsonText],
        AiProtocol::BedrockConverse => &[StructuredTool, PlainJsonText],
        AiProtocol::AzureOpenAi => {
            if azure_style == AzureStyle::V1Responses {
                &[NativeStrictSchema, StructuredTool, PlainJsonText]
            } else {
                &[NativeStrictSchema, StructuredTool, JsonMode, PlainJsonText]
            }
        }
    }
}

fn capability_allows(mode: AiOutputMode, caps: &AiModelCapabilities) -> bool {
    match mode {
        AiOutputMode::NativeStrictSchema => caps.strict_schema.is_usable(),
        AiOutputMode::StructuredTool => caps.structured_tool.is_usable(),
        AiOutputMode::JsonMode => caps.json_mode.is_usable(),
        AiOutputMode::Auto | AiOutputMode::PlainJsonText => true,
    }
}

/// Builds the ordered output-mode attempts (preferred first, then fallbacks).
#[must_use]
pub fn output_mode_sequence(
    profile: &AiProfile,
    preferred: AiOutputMode,
    caps: &AiModelCapabilities,
) -> Vec<AiOutputMode> {
    let supported = supported_output_modes(profile.protocol, profile.route.azure_style);
    let available: Vec<AiOutputMode> = supported
        .iter()
        .copied()
        .filter(|mode| capability_allows(*mode, caps))
        .collect();
    let available = if available.is_empty() {
        vec![AiOutputMode::PlainJsonText]
    } else {
        available
    };
    if preferred == AiOutputMode::Auto {
        return available;
    }
    let start = available.iter().position(|mode| *mode == preferred);
    match start {
        Some(index) => {
            let mut ordered = available[index..].to_vec();
            ordered.truncate(2);
            if ordered.len() < 2 && !ordered.contains(&AiOutputMode::PlainJsonText) {
                ordered.push(AiOutputMode::PlainJsonText);
            }
            ordered
        }
        None => {
            // Requested mechanism is unsupported by the protocol; use the best available.
            available.into_iter().take(2).collect()
        }
    }
}

fn resolve_secret(request: &TurnRequest<'_>) -> Option<SecretValue> {
    if let Some(secret) = request.secret {
        return Some(secret.clone());
    }
    request
        .profile
        .env_var_name
        .as_deref()
        .and_then(SecretsManager::env_secret)
}

fn build_turn_prompt(request: &TurnRequest<'_>) -> Result<BuiltPrompt, AiError> {
    build_prompt(&PromptInput {
        instruction: request.instruction,
        quick_action: request.quick_action,
        mode: request.mode,
        start_from_neutral: request.start_from_neutral,
        telemetry: request.telemetry,
        current_params: request.current_params,
        exif: request.exif,
        history: request.history,
        editable_mask_aliases: request.editable_mask_aliases,
        max_history_turns: request.max_history_turns,
    })
}

/// Executes one turn with at most one format-negotiation retry, then parses the strict contract.
pub fn send_turn(request: &mut TurnRequest<'_>) -> Result<TurnResponse, AiError> {
    execute_turn(request, None, false)
}

/// Explore in presentation-neutral JSON without overriding an explicit schema or tool choice.
pub fn send_candidates(request: &mut TurnRequest<'_>) -> Result<TurnResponse, AiError> {
    let explore = request.mode == TurnMode::GradeWithVision
        && matches!(
            request.preferred_output_mode,
            AiOutputMode::Auto | AiOutputMode::PlainJsonText | AiOutputMode::JsonMode
        );
    execute_turn(request, None, explore)
}

pub struct Comparison<'a> {
    pub outcomes: [&'a crate::patch::PatchOutcome; 3],
    pub measurements: [crate::vision::TileStats; 4],
}

/// Carry the original intent and the remaining format negotiation budget into review.
pub struct ReviewContext<'a> {
    pub looks: Option<Comparison<'a>>,
    pub first: &'a TurnResponse,
    pub before: &'a nokt_types::EditParams,
    pub hints: &'a [crate::quality::QualityHint],
}

pub fn send_review(
    request: &mut TurnRequest<'_>,
    review: ReviewContext<'_>,
) -> Result<TurnResponse, AiError> {
    request.preferred_output_mode = review.first.output_mode_used;
    execute_turn(request, Some(review), false)
}

fn execute_turn(
    request: &mut TurnRequest<'_>,
    review: Option<ReviewContext<'_>>,
    explore: bool,
) -> Result<TurnResponse, AiError> {
    let mut prompt = build_turn_prompt(request)?;
    let judge = review.as_ref().is_some_and(|r| r.looks.is_some());
    let reference = request
        .style_reference
        .filter(|_| request.mode == TurnMode::GradeWithVision);
    if let Some(stats) = reference {
        crate::comparison::guide_reference(&mut prompt, stats, judge, explore);
    } else if explore {
        prompt.system.push_str(crate::comparison::DIRECTIONS);
    }
    if explore {
        prompt.system.push_str(crate::comparison::ALTERNATIVES);
    }
    let mut max_attempts = 2;
    if let Some(review) = review {
        if review.first.used_retry {
            max_attempts = 1;
        }
        if let Some(looks) = review.looks {
            crate::comparison::judge_prompt(&mut prompt, looks, reference.is_some());
        } else {
            prompt::append_review(
                &mut prompt.user,
                review.before,
                review.hints,
                &review.first.reply.explanation,
            );
        }
    }
    execute_prompt(
        request,
        prompt,
        explore,
        judge,
        max_attempts,
        request.image_jpeg,
    )
}

fn execute_prompt(
    request: &mut TurnRequest<'_>,
    prompt: BuiltPrompt,
    explore: bool,
    judge: bool,
    max_attempts: usize,
    image: Option<&[u8]>,
) -> Result<TurnResponse, AiError> {
    if request.mode.includes_vision() && !request.capabilities.vision.is_usable() {
        return Err(AiError::Unsupported(
            "this model is marked as not supporting vision; choose telemetry-only mode".into(),
        ));
    }
    if !request.capabilities.text.is_usable() {
        return Err(AiError::Unsupported(
            "this model is marked as not supporting text chat".into(),
        ));
    }
    if request.mode.includes_vision() && image.is_none() {
        return Err(AiError::Config(
            "vision turn requires a fresh snapshot image".into(),
        ));
    }
    request.cancel_check()?;
    let secret = resolve_secret(request);
    let auth = auth_header_for(request.profile, secret.as_ref())?;
    let preferred = if explore && request.preferred_output_mode == AiOutputMode::Auto {
        AiOutputMode::PlainJsonText
    } else {
        request.preferred_output_mode
    };
    let modes = output_mode_sequence(request.profile, preferred, request.capabilities);
    let image = if request.mode.includes_vision() {
        image
    } else {
        None
    };
    let allow_patch = !request.mode.is_diagnose();
    let profile = request.profile;
    let model_id = request.model_id;
    let session_id = request.session_id;
    let streaming = request.streaming;
    let deadline = request.deadline;
    let transport = request.transport;
    let cancel = request.cancel;
    let on_delta: &mut dyn FnMut(&str) = &mut *request.on_delta;
    let on_status: &mut dyn FnMut(TurnStatus) = &mut *request.on_status;
    let mut last_error: Option<AiError> = None;

    for (attempt, mode) in modes.into_iter().enumerate() {
        if attempt >= max_attempts {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(AiError::Timeout);
        }
        on_status(TurnStatus::Connecting);
        let mut emitted = false;
        let mut provider_delta = |text: &str| {
            if !text.is_empty() {
                if !emitted {
                    emitted = true;
                    on_status(TurnStatus::Generating);
                }
                on_delta(text);
            }
        };
        let mut call = ProviderCall {
            profile,
            model_id,
            auth: auth.clone(),
            session_id,
            system: &prompt.system,
            user: &prompt.user,
            history: &prompt.history,
            image_jpeg: image,
            output_mode: mode,
            streaming,
            timeout: remaining,
            transport,
            cancel,
            on_text_delta: &mut provider_delta,
        };
        match execute_provider(&mut call) {
            Ok(reply) => {
                let parsed = if explore || judge {
                    crate::comparison::parse(&reply.text, judge)
                } else {
                    parse_model_reply(&reply.text, allow_patch).map(|reply| {
                        crate::comparison::Parsed {
                            reply,
                            alternatives: None,
                            winner: None,
                        }
                    })
                }
                .inspect_err(|err| {
                    tracing::warn!(
                        protocol = ?profile.protocol,
                        model = %model_id,
                        output_mode = ?mode,
                        from_tool = reply.from_tool,
                        finish_reason = ?reply.finish_reason,
                        category = err.category(),
                        error = %err,
                        "AI reply failed contract validation"
                    );
                })?;
                return Ok(TurnResponse {
                    used_retry: attempt > 0,
                    reply: parsed.reply,
                    alternatives: parsed.alternatives,
                    winner: parsed.winner,
                    usage: reply.usage,
                    output_mode_used: mode,
                    from_tool: reply.from_tool,
                });
            }
            Err(AiError::FormatRejected(message)) => {
                tracing::info!(
                    protocol = ?profile.protocol,
                    model = %model_id,
                    output_mode = ?mode,
                    emitted,
                    "AI output mode rejected by provider"
                );
                if emitted {
                    return Err(AiError::FormatRejected(message));
                }
                last_error = Some(AiError::FormatRejected(message));
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_error.unwrap_or(AiError::FormatRejected(
        "no supported output format could be negotiated".into(),
    )))
}

impl TurnRequest<'_> {
    fn cancel_check(&self) -> Result<(), AiError> {
        if (self.cancel)() {
            Err(AiError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Resolves auth and refreshes a profile's model list.
pub fn refresh_models(
    profile: &AiProfile,
    secret: Option<&SecretValue>,
    transport: &dyn HttpTransport,
    cancel: &CancelFn,
    timeout: std::time::Duration,
) -> Result<Vec<String>, AiError> {
    let secret = secret.cloned().or_else(|| {
        profile
            .env_var_name
            .as_deref()
            .and_then(SecretsManager::env_secret)
    });
    let auth = auth_header_for(profile, secret.as_ref())?;
    list_models(profile, auth, transport, cancel, timeout)
}

/// Resolves auth and probes endpoint/auth connectivity (capability test 1).
pub fn probe_endpoint_with_secret(
    profile: &AiProfile,
    model_id: &str,
    secret: Option<&SecretValue>,
    transport: &dyn HttpTransport,
    cancel: &CancelFn,
    timeout: std::time::Duration,
) -> Result<String, AiError> {
    let secret = secret.cloned().or_else(|| {
        profile
            .env_var_name
            .as_deref()
            .and_then(SecretsManager::env_secret)
    });
    let auth = auth_header_for(profile, secret.as_ref())?;
    probe_endpoint(profile, model_id, auth, transport, cancel, timeout)
}

/// Builds the refinement instruction text used for the single optional review request.
#[must_use]
pub fn refine_instruction(initial_explanation: &str) -> String {
    prompt::refine_instruction(initial_explanation)
}

/// Merges a successful capability observation into the cache for the given key.
pub fn record_capability_observation(
    cache: &mut CapabilityCache,
    key: crate::capabilities::CapabilityKey,
    base: &AiModelCapabilities,
    update: impl FnOnce(&mut AiModelCapabilities),
) {
    cache.record_verified(&key, base, update);
}

#[cfg(test)]
mod tests;
