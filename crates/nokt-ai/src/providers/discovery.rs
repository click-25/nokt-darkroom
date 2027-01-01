//! Model-list discovery and minimal endpoint connectivity probes.

use std::time::Duration;

use serde_json::Value;

use crate::config::{AiOutputMode, AiProfile, AiProtocol};
use crate::endpoint::models_list_url;
use crate::error::AiError;
use crate::transport::{CancelFn, HttpMethod, HttpRequest, HttpTransport, MAX_RESPONSE_BYTES};

use super::{ProviderCall, ensure_success, execute, parse_json_bytes};

/// Executes a model list request and returns deduplicated model IDs.
pub fn list_models(
    profile: &AiProfile,
    auth: Option<(String, String)>,
    transport: &dyn HttpTransport,
    cancel: &CancelFn,
    timeout: Duration,
) -> Result<Vec<String>, AiError> {
    let url = models_list_url(profile)?;
    let mut headers = vec![("accept".to_owned(), "application/json".to_owned())];
    if let Some((name, value)) = auth {
        headers.push((name, value));
    }
    let request = HttpRequest {
        method: HttpMethod::Get,
        url,
        headers,
        body: None,
        timeout,
        max_response_bytes: MAX_RESPONSE_BYTES,
    };
    let response = transport.execute(&request, cancel, &mut |_| {})?;
    ensure_success(response.status, &response.body)?;
    let value = parse_json_bytes(&response.body)?;
    parse_model_list(&value, profile.protocol)
}

fn push_model(models: &mut Vec<String>, candidate: Option<&str>) {
    if let Some(id) = candidate {
        let trimmed = id.trim();
        if !trimmed.is_empty() && trimmed.len() <= 256 && !models.iter().any(|m| m == trimmed) {
            models.push(trimmed.to_owned());
        }
    }
}

pub(super) fn parse_model_list(
    value: &Value,
    protocol: AiProtocol,
) -> Result<Vec<String>, AiError> {
    let mut models = Vec::new();
    let mut visit = |array: &[Value]| {
        for item in array {
            if models.len() >= 500 {
                break;
            }
            match item {
                Value::String(name) => {
                    let name = name.strip_prefix("models/").unwrap_or(name);
                    push_model(&mut models, Some(name));
                }
                Value::Object(map) => {
                    let candidate = map
                        .get("id")
                        .or_else(|| map.get("name"))
                        .or_else(|| map.get("model"))
                        .or_else(|| map.get("key"))
                        .and_then(Value::as_str);
                    if let Some(candidate) = candidate {
                        let candidate = if protocol == AiProtocol::GeminiDeveloper {
                            candidate.strip_prefix("models/").unwrap_or(candidate)
                        } else {
                            candidate
                        };
                        push_model(&mut models, Some(candidate));
                    }
                }
                _ => {}
            }
        }
    };
    if let Some(array) = value.get("data").and_then(Value::as_array) {
        visit(array);
    } else if let Some(array) = value.get("models").and_then(Value::as_array) {
        visit(array);
    } else {
        return Err(AiError::InvalidJson(
            "model list response did not contain a model array".into(),
        ));
    }
    Ok(models)
}

/// Minimal endpoint/auth probe used by capability test 1.
///
/// Protocols with a model-list endpoint use it (no generation charge); cloud routes without
/// listing perform a tiny text-only generation round trip.
pub fn probe_endpoint(
    profile: &AiProfile,
    model_id: &str,
    auth: Option<(String, String)>,
    transport: &dyn HttpTransport,
    cancel: &CancelFn,
    timeout: Duration,
) -> Result<String, AiError> {
    match models_list_url(profile) {
        Ok(_) => {
            let models = list_models(profile, auth, transport, cancel, timeout)?;
            Ok(format!(
                "endpoint and authentication verified; {} models listed",
                models.len()
            ))
        }
        Err(AiError::Unsupported(_)) => {
            let mut delta = |_text: &str| {};
            let mut call = ProviderCall {
                profile,
                model_id,
                auth,
                session_id: Some("ses_nokt_probe"),
                system: "Reply with a short plain-text confirmation.",
                user: "ping",
                history: &[],
                image_jpeg: None,
                output_mode: AiOutputMode::PlainJsonText,
                streaming: false,
                timeout,
                transport,
                cancel,
                on_text_delta: &mut delta,
            };
            let reply = execute(&mut call)?;
            if reply.text.trim().is_empty() {
                return Err(AiError::EmptyOutput);
            }
            Ok("endpoint and authentication verified; tiny text request succeeded".into())
        }
        Err(other) => Err(other),
    }
}
