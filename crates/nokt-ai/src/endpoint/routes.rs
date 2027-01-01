//! Protocol-specific URL construction, path normalization, and cloud routing helpers.

use url::Url;

use crate::config::{AiEndpointMode, AiProfile, AiProtocol, AiRouteOptions, AzureStyle};
use crate::error::AiError;
use crate::presets::preset_by_id;

use super::{
    EndpointInfo, is_opencode_host, require_field, validate_endpoint_url, validate_route_fields,
};

/// Percent-encodes one path segment (RFC 3986 unreserved characters stay literal).
#[must_use]
pub fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(*byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Joins a base URL with a relative path, preserving any reverse-proxy prefix.
#[must_use]
pub fn join_url(base: &str, relative: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        relative.trim_start_matches('/')
    )
}

fn ensure_versioned_path(base: &str, version: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    let suffix = format!("/{version}");
    if trimmed.ends_with(&suffix) {
        trimmed.to_owned()
    } else {
        join_url(trimmed, version)
    }
}

/// Resolves bare OpenCode gateway bases (e.g. `https://opencode.ai/inference/go`) to the
/// protocol-specific v1 path without mutating the profile's stored credential binding.
fn resolve_opencode_base(info: &EndpointInfo, protocol: AiProtocol) -> String {
    if !is_opencode_host(&info.host) {
        return info.normalized.clone();
    }
    let suffix = match protocol {
        AiProtocol::OpenAiChat | AiProtocol::OpenAiResponses => "openai/v1",
        AiProtocol::AnthropicMessages => "anthropic/v1",
        _ => return info.normalized.clone(),
    };
    let Ok(parsed) = Url::parse(&info.normalized) else {
        return info.normalized.clone();
    };
    let path = parsed.path().trim_end_matches('/');
    if matches!(path, "/inference/go" | "/inference" | "/zen/go" | "/zen") {
        join_url(&info.normalized, suffix)
    } else {
        info.normalized.clone()
    }
}

/// Normalizes a profile's service base URL, stripping/adding `/openai/v1` exactly once for Azure.
pub fn normalized_profile_base(
    raw_base: &str,
    protocol: AiProtocol,
    endpoint_mode: AiEndpointMode,
) -> Result<(EndpointInfo, Url), AiError> {
    let info = validate_endpoint_url(raw_base, endpoint_mode)?;
    let parsed = Url::parse(raw_base.trim())
        .map_err(|_| AiError::InvalidEndpoint("address is not a valid URL".into()))?;
    if endpoint_mode == AiEndpointMode::FullRequestUrl {
        return Ok((info, parsed));
    }
    let mut normalized = info.normalized.clone();
    if protocol == AiProtocol::AzureOpenAi {
        // Normalization only affects v1 route hints; legacy building strips this suffix itself.
        if parsed.query_pairs().next().is_some() {
            return Err(AiError::InvalidEndpoint(
                "service base URLs must not contain a query string".into(),
            ));
        }
        let trimmed = normalized.trim_end_matches('/').to_owned();
        if trimmed.ends_with("/openai/v1") {
            normalized = trimmed;
        } else if trimmed.ends_with("/openai") {
            normalized = format!("{trimmed}/v1");
        } else {
            normalized = join_url(&trimmed, "openai/v1");
        }
    }
    Ok((
        EndpointInfo {
            normalized: normalized.clone(),
            ..info
        },
        Url::parse(&normalized)
            .map_err(|_| AiError::InvalidEndpoint("address is not a valid URL".into()))?,
    ))
}

/// Derives the model-list URL for a profile, or returns `Err(Unsupported)` when not listable.
pub fn models_list_url(profile: &AiProfile) -> Result<String, AiError> {
    if let Some(explicit) = profile.models_list_url.as_deref() {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            validate_endpoint_url(trimmed, AiEndpointMode::FullRequestUrl)?;
            if profile.auth.requires_secret() {
                let origin = |s: &str| {
                    Url::parse(s.trim())
                        .map(|u| u.origin())
                        .map_err(|_| AiError::InvalidEndpoint("invalid model list origin".into()))
                };
                if origin(trimmed)? != origin(&profile.base_url)? {
                    return Err(AiError::Config(
                        "authenticated model list must use the profile origin".into(),
                    ));
                }
            }
            return Ok(trimmed.to_owned());
        }
    }
    if profile.endpoint_mode == AiEndpointMode::FullRequestUrl {
        return Err(AiError::Unsupported(
            "model-list URL must be configured explicitly when using a complete request URL".into(),
        ));
    }
    let (info, _) =
        normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode)?;
    let base = resolve_opencode_base(&info, profile.protocol);
    match profile.protocol {
        AiProtocol::OpenAiChat | AiProtocol::OpenAiResponses => Ok(join_url(&base, "models")),
        AiProtocol::AnthropicMessages => {
            Ok(join_url(&ensure_versioned_path(&base, "v1"), "models"))
        }
        AiProtocol::GeminiDeveloper => {
            Ok(join_url(&ensure_versioned_path(&base, "v1beta"), "models"))
        }
        AiProtocol::OllamaNative => Ok(join_url(&base, "api/tags")),
        AiProtocol::LmStudioNative => Ok(join_url(&base, "api/v1/models")),
        AiProtocol::AzureOpenAi => Err(AiError::Unsupported(
            "Azure OpenAI deployments are not enumerated; enter the deployment name manually"
                .into(),
        )),
        AiProtocol::BedrockConverse => Err(AiError::Unsupported(
            "Bedrock model IDs are entered manually; model listing is not supported".into(),
        )),
        AiProtocol::VertexAiGemini => Err(AiError::Unsupported(
            "Vertex AI models are entered manually; model listing is not supported".into(),
        )),
    }
}

/// Builds the chat/generation request URL for a profile and model.
pub fn build_request_url(
    profile: &AiProfile,
    model_id: &str,
    streaming: bool,
) -> Result<String, AiError> {
    let model = require_field(model_id, "model ID")?;
    if profile.endpoint_mode == AiEndpointMode::FullRequestUrl {
        let trimmed = profile.base_url.trim();
        validate_endpoint_url(trimmed, AiEndpointMode::FullRequestUrl)?;
        return Ok(trimmed.to_owned());
    }
    let (info, _) =
        normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode)?;
    let base = resolve_opencode_base(&info, profile.protocol);
    match profile.protocol {
        AiProtocol::OpenAiChat => Ok(join_url(&base, "chat/completions")),
        AiProtocol::OpenAiResponses => Ok(join_url(&base, "responses")),
        AiProtocol::AnthropicMessages => {
            Ok(join_url(&ensure_versioned_path(&base, "v1"), "messages"))
        }
        AiProtocol::GeminiDeveloper => {
            let versioned = ensure_versioned_path(&base, "v1beta");
            let method = if streaming {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            Ok(join_url(
                &versioned,
                &format!("models/{}:{method}", encode_segment(model)),
            ))
        }
        AiProtocol::OllamaNative => Ok(join_url(&base, "api/chat")),
        AiProtocol::LmStudioNative => Ok(join_url(&base, "api/v1/chat")),
        AiProtocol::BedrockConverse => Ok(join_url(
            &base,
            &format!("model/{}/converse", encode_segment(model)),
        )),
        AiProtocol::AzureOpenAi => build_azure_url(&base, &profile.route, model),
        AiProtocol::VertexAiGemini => {
            validate_route_fields(AiProtocol::VertexAiGemini, &profile.route)?;
            let project = encode_segment(profile.route.vertex_project.trim());
            let region = encode_segment(profile.route.vertex_region.trim());
            let publisher = encode_segment(profile.route.vertex_publisher.trim());
            let method = if streaming {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            Ok(join_url(
                &base,
                &format!(
                    "v1/projects/{project}/locations/{region}/publishers/{publisher}/models/{}:{method}",
                    encode_segment(model)
                ),
            ))
        }
    }
}

fn build_azure_url(
    base: &str,
    route: &AiRouteOptions,
    deployment: &str,
) -> Result<String, AiError> {
    match route.azure_style {
        AzureStyle::V1Chat => Ok(join_url(&ensure_openai_v1(base), "chat/completions")),
        AzureStyle::V1Responses => Ok(join_url(&ensure_openai_v1(base), "responses")),
        AzureStyle::LegacyChat => {
            let version = require_field(&route.api_version, "api-version")?;
            let mut root = base.trim_end_matches('/').to_owned();
            if let Some(stripped) = root.strip_suffix("/openai/v1") {
                root = stripped.to_owned();
            } else if let Some(stripped) = root.strip_suffix("/openai") {
                root = stripped.to_owned();
            }
            let encoded_deployment = encode_segment(deployment);
            let encoded_version = encode_segment(version);
            Ok(format!(
                "{}/openai/deployments/{encoded_deployment}/chat/completions?api-version={encoded_version}",
                root.trim_end_matches('/')
            ))
        }
    }
}

fn ensure_openai_v1(base: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with("/openai/v1") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/openai") {
        format!("{trimmed}/v1")
    } else {
        join_url(trimmed, "openai/v1")
    }
}

/// Normalizes a preset template into a draft field list; helper for L4/UI consumption.
#[must_use]
pub fn preset_base_url(preset_id: &str) -> Option<&'static str> {
    preset_by_id(preset_id).map(|p| p.base_url)
}
