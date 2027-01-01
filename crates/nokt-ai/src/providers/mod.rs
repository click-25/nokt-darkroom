//! Protocol adapters: 7 request formats plus 2 cloud-platform routes.
//!
//! Every adapter receives the same domain prompt/contract and returns a unified reply. None of
//! them maintain an independent grading field list.

mod anthropic;
mod bedrock;
mod discovery;
mod gemini;
mod local;
mod openai;
pub(crate) mod sse;
mod stream;

use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

use crate::config::{AiOutputMode, AiProfile, AiProtocol};
use crate::endpoint::build_request_url;
use crate::error::AiError;
use crate::prompt::HistoryTurn;
use crate::secrets::SecretValue;
use crate::transport::{CancelFn, HttpTransport};

pub use discovery::{list_models, probe_endpoint};
use stream::{NdjsonStreamParser, SseStreamParser, execute_protocol};

/// Token usage reported by a provider, when available.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageInfo {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

impl UsageInfo {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none() && self.output_tokens.is_none() && self.total_tokens.is_none()
    }

    #[must_use]
    pub fn summary(&self, zh: bool) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        if let Some(input) = self.input_tokens {
            parts.push(format!("{} {input}", if zh { "输入" } else { "in" }));
        }
        if let Some(output) = self.output_tokens {
            parts.push(format!("{} {output}", if zh { "输出" } else { "out" }));
        }
        if let Some(total) = self.total_tokens
            && self.input_tokens.is_none()
            && self.output_tokens.is_none()
        {
            parts.push(format!("{} {total}", if zh { "总计" } else { "total" }));
        }
        Some(if zh {
            format!("{} tokens", parts.join(" · "))
        } else {
            format!("{} tokens", parts.join(" / "))
        })
    }
}

/// Unified provider reply before strict contract parsing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderReply {
    /// Raw contract text from visible content or a structured tool argument string.
    pub text: String,
    /// True when `text` came from a structured tool call rather than message content.
    pub from_tool: bool,
    pub usage: Option<UsageInfo>,
    pub finish_reason: Option<String>,
}

/// One fully prepared protocol call.
pub struct ProviderCall<'a> {
    pub profile: &'a AiProfile,
    pub model_id: &'a str,
    /// Resolved auth header `(name, value)`; never logged.
    pub auth: Option<(String, String)>,
    /// Stable conversation-scoped session identifier for gateways that require routing sessions.
    pub session_id: Option<&'a str>,
    pub system: &'a str,
    pub user: &'a str,
    pub history: &'a [HistoryTurn],
    pub image_jpeg: Option<&'a [u8]>,
    pub output_mode: AiOutputMode,
    pub streaming: bool,
    pub timeout: Duration,
    pub transport: &'a dyn HttpTransport,
    pub cancel: &'a CancelFn,
    pub on_text_delta: &'a mut dyn FnMut(&str),
}

/// Resolves the authentication header for a profile and optional secret value.
pub fn auth_header_for(
    profile: &AiProfile,
    secret: Option<&SecretValue>,
) -> Result<Option<(String, String)>, AiError> {
    use crate::config::AiAuthKind;
    if !profile.auth.requires_secret() {
        return Ok(None);
    }
    let Some(secret) = secret.filter(|value| !value.is_empty()) else {
        return Err(AiError::MissingCredential);
    };
    let header = match profile.auth {
        AiAuthKind::None => return Ok(None),
        AiAuthKind::LocalToken | AiAuthKind::Bearer => "Authorization".to_owned(),
        AiAuthKind::XApiKey => "x-api-key".to_owned(),
        AiAuthKind::ApiKey => "api-key".to_owned(),
        AiAuthKind::XGoogApiKey => "x-goog-api-key".to_owned(),
        AiAuthKind::CustomHeader => profile.custom_header_name.trim().to_owned(),
    };
    if header.is_empty() {
        return Err(AiError::Config(
            "custom authentication header name is required".into(),
        ));
    }
    let value = if matches!(profile.auth, AiAuthKind::LocalToken | AiAuthKind::Bearer) {
        format!("Bearer {}", secret.expose())
    } else {
        secret.expose().to_owned()
    };
    Ok(Some((header, value)))
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn jpeg_data_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", b64(jpeg))
}

pub(crate) fn parse_json_bytes(body: &[u8]) -> Result<Value, AiError> {
    serde_json::from_slice(body)
        .map_err(|_| AiError::InvalidJson("provider returned invalid JSON".into()))
}

fn format_rejection(status: u16, body: &[u8]) -> bool {
    if !matches!(status, 400 | 404 | 422) {
        return false;
    }
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    const NEEDLES: [&str; 14] = [
        "response_format",
        "json_schema",
        "json schema",
        "structured output",
        "structured_output",
        "output_config",
        "responseschema",
        "response_schema",
        "text.format",
        "tool_choice",
        "tool choice",
        "unsupported schema",
        "schema is not supported",
        "format is not supported",
    ];
    NEEDLES.iter().any(|needle| text.contains(needle))
}

pub(crate) fn ensure_success(status: u16, body: &[u8]) -> Result<(), AiError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    match status {
        401 | 403 => Err(AiError::Auth { status }),
        429 => Err(AiError::RateLimited { status }),
        300..=399 => Err(AiError::Http {
            status,
            message: "redirects are disabled".into(),
        }),
        400 | 422 if format_rejection(status, body) => Err(AiError::FormatRejected(
            "provider rejected structured output options".into(),
        )),
        _ => Err(AiError::Http {
            status,
            message: safe_provider_error_hint(status, body)
                .unwrap_or_else(|| status_hint(status))
                .into(),
        }),
    }
}

/// Maps well-known provider error types/codes to safe static messages without echoing raw bodies.
fn safe_provider_error_hint(status: u16, body: &[u8]) -> Option<&'static str> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let err = value.get("error")?;
    let kind = err
        .get("type")
        .or_else(|| err.get("code"))
        .and_then(Value::as_str)?;
    match kind {
        "MissingSessionID" => Some("missing required session header (x-opencode-session)"),
        "EntitlementError" => Some("subscription or plan entitlement required for this endpoint"),
        "model_not_found" => Some("model not found or unavailable for this account"),
        "context_length_exceeded" => Some("request exceeds the model context limit"),
        _ if status == 400 && kind.eq_ignore_ascii_case("invalid_request_error") => {
            Some("request rejected; check the model ID and advanced options")
        }
        _ => None,
    }
}

fn status_hint(status: u16) -> &'static str {
    match status {
        400 => "request rejected; check the model and advanced options",
        404 => "endpoint or model not found",
        408 => "request timed out by the provider",
        413 => "request is too large",
        422 => "request could not be processed",
        500..=599 => "provider server error",
        _ => "request failed",
    }
}

/// Dispatches one provider call according to the profile protocol.
pub fn execute(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    match call.profile.protocol {
        AiProtocol::OpenAiChat => openai::execute_chat(call),
        AiProtocol::OpenAiResponses => openai::execute_responses(call),
        AiProtocol::AnthropicMessages => anthropic::execute(call),
        AiProtocol::GeminiDeveloper => gemini::execute(call, false),
        AiProtocol::VertexAiGemini => gemini::execute(call, true),
        AiProtocol::OllamaNative => local::execute_ollama(call),
        AiProtocol::LmStudioNative => local::execute_lmstudio(call),
        AiProtocol::BedrockConverse => bedrock::execute(call),
        AiProtocol::AzureOpenAi => {
            if call.profile.route.azure_style == crate::config::AzureStyle::V1Responses {
                openai::execute_responses(call)
            } else {
                openai::execute_chat(call)
            }
        }
    }
}

/// Builds a protocol request URL for the call's model.
pub(crate) fn call_url(call: &ProviderCall<'_>) -> Result<String, AiError> {
    build_request_url(call.profile, call.model_id, call.streaming)
}

#[cfg(test)]
pub(crate) mod tests;
