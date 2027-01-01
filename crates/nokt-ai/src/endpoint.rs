//! Endpoint validation, loopback classification, and secret-binding helpers.
//!
//! Privacy rules:
//! - Plain HTTP is allowed only for validated loopback destinations and bypasses environment
//!   proxies (the transport always disables proxies).
//! - Remote destinations require HTTPS with system trusted certificate verification.
//! - Credentials are never placed in URLs; userinfo and sensitive query parameters are rejected.

mod routes;

pub use routes::{
    build_request_url, encode_segment, join_url, models_list_url, normalized_profile_base,
    preset_base_url,
};

use std::net::IpAddr;

use url::Url;

use crate::config::{
    AiAuthKind, AiEndpointMode, AiProfile, AiProfileDraft, AiProtocol, AiRouteOptions, AzureStyle,
    is_safe_custom_header_name,
};
use crate::error::AiError;

/// Local vs remote endpoint classification shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiEndpointClass {
    /// Validated loopback destination (plain HTTP permitted, proxy bypassed).
    LocalEndpoint,
    /// Non-loopback destination (HTTPS + certificate validation required).
    RemoteEndpoint,
}

/// Validated endpoint metadata (never includes credentials).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointInfo {
    pub class: AiEndpointClass,
    pub host: String,
    pub port: Option<u16>,
    /// Normalized scheme://host[:port]/path with trailing slashes removed (no query/fragment).
    pub normalized: String,
    pub scheme: String,
}

impl EndpointInfo {
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.class == AiEndpointClass::LocalEndpoint
    }
}

fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    lower
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

fn sensitive_query_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "key",
        "token",
        "secret",
        "password",
        "passwd",
        "sig",
        "auth",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Reports whether a host is a syntactic loopback destination.
#[must_use]
pub fn host_is_loopback(host: &str) -> bool {
    is_loopback_host(host)
}

/// Reports whether a host belongs to OpenCode's managed inference gateway (`opencode.ai`).
#[must_use]
pub fn is_opencode_host(host: &str) -> bool {
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    lower == "opencode.ai" || lower.ends_with(".opencode.ai")
}

/// Reports whether a request URL targets OpenCode's managed inference gateway.
#[must_use]
pub fn url_is_opencode(raw_url: &str) -> bool {
    Url::parse(raw_url.trim())
        .ok()
        .and_then(|url| url.host_str().map(is_opencode_host))
        .unwrap_or(false)
}

pub(super) fn require_field<'a>(value: &'a str, label: &str) -> Result<&'a str, AiError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(AiError::Config(format!("missing required field: {label}")))
    } else {
        Ok(trimmed)
    }
}

/// Validates and normalizes a raw endpoint URL.
pub fn validate_endpoint_url(raw: &str, mode: AiEndpointMode) -> Result<EndpointInfo, AiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::InvalidEndpoint("address is empty".into()));
    }
    let url = Url::parse(trimmed)
        .map_err(|_| AiError::InvalidEndpoint("address is not a valid URL".into()))?;
    let scheme = url.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(AiError::InvalidEndpoint(
            "only http:// (loopback) and https:// are supported".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AiError::InvalidEndpoint(
            "credentials must not be embedded in the URL".into(),
        ));
    }
    if url.fragment().is_some() {
        return Err(AiError::InvalidEndpoint(
            "URL fragments are not allowed".into(),
        ));
    }
    for (key, _) in url.query_pairs() {
        if sensitive_query_key(&key) {
            return Err(AiError::InvalidEndpoint(
                "credentials must not be placed in URL query parameters".into(),
            ));
        }
    }
    if mode == AiEndpointMode::BaseUrl && url.query().is_some() {
        return Err(AiError::InvalidEndpoint(
            "service base URLs must not contain a query string".into(),
        ));
    }
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return Err(AiError::InvalidEndpoint("address has no host".into()));
    };
    let local = is_loopback_host(&host);
    if scheme == "http" && !local {
        return Err(AiError::InsecureEndpoint(
            "plain HTTP is only allowed for loopback endpoints".into(),
        ));
    }
    let mut normalized = format!(
        "{}://{}",
        scheme,
        url.host_str().unwrap_or_default().to_ascii_lowercase()
    );
    if let Some(port) = url.port() {
        normalized.push_str(&format!(":{port}"));
    }
    let mut path = url.path().trim_end_matches('/').to_owned();
    if path.is_empty() {
        path = String::new();
    }
    normalized.push_str(&path);
    if normalized.ends_with('/') && normalized.len() > scheme.len() + 3 {
        normalized.pop();
    }
    Ok(EndpointInfo {
        class: if local {
            AiEndpointClass::LocalEndpoint
        } else {
            AiEndpointClass::RemoteEndpoint
        },
        host,
        port: url.port(),
        normalized,
        scheme,
    })
}

/// Validates a custom-header auth configuration and returns the header name.
pub fn custom_auth_header(profile: &AiProfile) -> Result<Option<&str>, AiError> {
    if profile.auth != AiAuthKind::CustomHeader {
        return Ok(None);
    }
    let name = profile.custom_header_name.trim();
    if !is_safe_custom_header_name(name) {
        return Err(AiError::Config(
            "custom authentication header name is empty or restricted".into(),
        ));
    }
    Ok(Some(name))
}

/// Validates all non-secret fields of a draft profile and returns normalized endpoint info.
pub fn validate_profile_draft(draft: &AiProfileDraft) -> Result<EndpointInfo, AiError> {
    if draft.name.trim().is_empty() {
        return Err(AiError::Config("profile name is required".into()));
    }
    if !(crate::config::MIN_TIMEOUT_SECS..=crate::config::MAX_TIMEOUT_SECS)
        .contains(&draft.timeout_secs)
    {
        return Err(AiError::Config(format!(
            "timeout must be between {} and {} seconds",
            crate::config::MIN_TIMEOUT_SECS,
            crate::config::MAX_TIMEOUT_SECS
        )));
    }
    if draft.auth == AiAuthKind::CustomHeader
        && !is_safe_custom_header_name(draft.custom_header_name.trim())
    {
        return Err(AiError::Config(
            "custom authentication header name is empty or restricted".into(),
        ));
    }
    let mut model_ids = std::collections::HashSet::new();
    for model in &draft.models {
        let id = model.id.trim();
        if id.is_empty() {
            return Err(AiError::Config("model ID is required".into()));
        }
        if !model_ids.insert(id.to_owned()) {
            return Err(AiError::Config(format!("duplicate model ID: {id}")));
        }
        if let Some(secs) = model.timeout_secs
            && !(crate::config::MIN_TIMEOUT_SECS..=crate::config::MAX_TIMEOUT_SECS).contains(&secs)
        {
            return Err(AiError::Config(
                "model timeout must be between 10 and 180 seconds".into(),
            ));
        }
    }
    if let Some(url) = draft.models_list_url.as_deref()
        && !url.trim().is_empty()
    {
        validate_endpoint_url(url, AiEndpointMode::FullRequestUrl)?;
    }
    validate_route_fields(draft.protocol, &draft.route)?;
    let (info, _) = normalized_profile_base(&draft.base_url, draft.protocol, draft.endpoint_mode)?;
    Ok(info)
}

/// Validates protocol-specific routing fields.
pub fn validate_route_fields(protocol: AiProtocol, route: &AiRouteOptions) -> Result<(), AiError> {
    match protocol {
        AiProtocol::AzureOpenAi => {
            if route.azure_style == AzureStyle::LegacyChat && route.api_version.trim().is_empty() {
                return Err(AiError::Config(
                    "Azure legacy deployment routes require an explicit api-version".into(),
                ));
            }
            Ok(())
        }
        AiProtocol::VertexAiGemini => {
            let _ = require_field(&route.vertex_project, "Vertex project")?;
            let _ = require_field(&route.vertex_region, "Vertex region")?;
            let _ = require_field(&route.vertex_publisher, "Vertex publisher")?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Stable credential binding for a persisted profile.
pub fn profile_secret_binding(profile: &AiProfile) -> Result<String, AiError> {
    let (info, _) =
        normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode)?;
    Ok(crate::secrets::secret_binding(
        &profile.id,
        &info.normalized,
        profile.protocol.id(),
        profile.auth,
    ))
}

/// Stable credential binding for a validated draft profile with a resolved ID.
#[must_use]
pub fn draft_secret_binding(id: &str, draft: &AiProfileDraft, info: &EndpointInfo) -> String {
    crate::secrets::secret_binding(id, &info.normalized, draft.protocol.id(), draft.auth)
}

/// Converts a parsed URL string into a normalized secret-binding endpoint (no query/fragment).
#[must_use]
pub fn endpoint_binding_string(profile: &AiProfile) -> String {
    let raw = profile.base_url.as_str();
    match Url::parse(raw.trim()) {
        Ok(url) => {
            let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
            let mut out = format!("{}://{}", url.scheme(), host);
            if let Some(port) = url.port() {
                out.push_str(&format!(":{port}"));
            }
            out.push_str(url.path().trim_end_matches('/'));
            out
        }
        Err(_) => raw.trim().trim_end_matches('/').to_owned(),
    }
}

#[cfg(test)]
mod tests;
