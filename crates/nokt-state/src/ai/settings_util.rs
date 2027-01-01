//! Shared settings helpers: localized error text, secret state, snapshots, capability lookup.

use std::sync::atomic::Ordering;

use nokt_ai::capabilities::{CapabilityCache, CapabilityKey};
use nokt_ai::config::{AiModelCapabilities, AiProfile, AiSettingsFile};
use nokt_ai::endpoint::{normalized_profile_base, profile_secret_binding};
use nokt_ai::error::AiError;
use nokt_ai::secrets::{SecretValue, SecretsManager};

use crate::ai::queues::AiBgContext;
use crate::ai::types::{AiProfileView, AiSecretState, AiSettingsSnapshot};

/// Formats an `AiError` into a safe, recoverable, localized user-facing message.
pub(crate) fn localize_ai_error(err: &AiError, zh: bool) -> String {
    match err {
        AiError::Config(detail) => {
            if zh {
                format!("配置无效：{detail}")
            } else {
                format!("Invalid configuration: {detail}")
            }
        }
        AiError::InvalidEndpoint(detail) => {
            if zh {
                format!("端点地址无效：{detail}")
            } else {
                format!("Invalid endpoint: {detail}")
            }
        }
        AiError::InsecureEndpoint(detail) => {
            if zh {
                format!("端点安全校验失败：{detail}")
            } else {
                format!("Endpoint security check failed: {detail}")
            }
        }
        AiError::MissingCredential => {
            if zh {
                "缺少该连接所需的密钥，请在 AI 设置中填写。".into()
            } else {
                "Missing credential for this connection; enter it in AI settings.".into()
            }
        }
        AiError::CredentialStore(detail) => {
            if zh {
                format!("系统凭据库不可用：{detail}")
            } else {
                format!("System credential store unavailable: {detail}")
            }
        }
        AiError::Network(detail) => {
            if zh {
                format!("网络错误：{detail}")
            } else {
                format!("Network error: {detail}")
            }
        }
        AiError::Timeout => {
            if zh {
                "请求超时。".into()
            } else {
                "Request timed out.".into()
            }
        }
        AiError::Cancelled => {
            if zh {
                "请求已停止。".into()
            } else {
                "Request cancelled.".into()
            }
        }
        AiError::Auth { status } => {
            if zh {
                format!("认证失败（HTTP {status}），请检查密钥与鉴权方式。")
            } else {
                format!(
                    "Authentication failed (HTTP {status}); check the credential and auth kind."
                )
            }
        }
        AiError::RateLimited { status } => {
            if zh {
                format!("请求过于频繁（HTTP {status}），请稍后重试。")
            } else {
                format!("Rate limited (HTTP {status}); try again later.")
            }
        }
        AiError::Http { status, message } => {
            if zh {
                format!("请求失败（HTTP {status}）：{message}")
            } else {
                format!("Request failed (HTTP {status}): {message}")
            }
        }
        AiError::Refused(detail) => {
            if zh {
                format!("模型拒绝了请求：{detail}")
            } else {
                format!("Model refused the request: {detail}")
            }
        }
        AiError::Truncated(detail) => {
            if zh {
                format!("响应不完整：{detail}")
            } else {
                format!("Response truncated: {detail}")
            }
        }
        AiError::Unsupported(detail) => {
            if zh {
                format!("不支持的能力：{detail}")
            } else {
                format!("Unsupported capability: {detail}")
            }
        }
        AiError::FormatRejected(detail) => {
            if zh {
                format!("结构化输出格式未被接受：{detail}")
            } else {
                format!("Structured output format rejected: {detail}")
            }
        }
        AiError::ResponseTooLarge => {
            if zh {
                "响应超过大小限制。".into()
            } else {
                "Response exceeded the size limit.".into()
            }
        }
        AiError::InvalidJson(detail) => {
            if zh {
                format!("模型返回的 JSON 无法解析：{detail}")
            } else {
                format!("Model returned invalid JSON: {detail}")
            }
        }
        AiError::InvalidPatch(detail) => {
            if zh {
                format!("模型返回的调色补丁无效：{detail}")
            } else {
                format!("Model returned an invalid grading patch: {detail}")
            }
        }
        AiError::LocalMaskUnsupported(detail) => {
            if zh {
                format!("当前几何校正下无法可靠应用局部蒙版：{detail}")
            } else {
                format!(
                    "Local masks cannot be applied reliably with the current geometry: {detail}"
                )
            }
        }
        AiError::Protocol(detail) => {
            if zh {
                format!("协议错误：{detail}")
            } else {
                format!("Protocol error: {detail}")
            }
        }
        AiError::Io(detail) => {
            if zh {
                format!("I/O 错误：{detail}")
            } else {
                format!("I/O error: {detail}")
            }
        }
        AiError::EmptyOutput => {
            if zh {
                "模型没有返回可用内容。".into()
            } else {
                "Model returned no usable output.".into()
            }
        }
    }
}

/// Resolves a profile's credential strictly in background workers.
pub(crate) fn resolve_profile_secret(
    profile: &AiProfile,
    secrets: &SecretsManager,
) -> Result<Option<SecretValue>, AiError> {
    if !profile.auth.requires_secret() {
        return Ok(None);
    }
    if let Some(var) = profile
        .env_var_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return SecretsManager::env_secret(var)
            .map(Some)
            .ok_or(AiError::MissingCredential);
    }
    let binding = profile_secret_binding(profile)?;
    if let Some(secret) = secrets
        .session_secret(&binding)
        .map_err(|e| AiError::CredentialStore(e.to_string()))?
    {
        return Ok(Some(secret));
    }
    if profile.remember_secret
        && let Some(secret) = secrets
            .keyring_secret(&binding)
            .map_err(|e| AiError::CredentialStore(e.to_string()))?
    {
        return Ok(Some(secret));
    }
    Err(AiError::MissingCredential)
}

/// Computes the UI-visible credential state without exposing secret material.
pub(crate) fn secret_state_for(profile: &AiProfile, secrets: &SecretsManager) -> AiSecretState {
    if !profile.auth.requires_secret() {
        return AiSecretState::None;
    }
    if let Some(var) = profile
        .env_var_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return if SecretsManager::env_secret(var).is_some() {
            AiSecretState::Environment(var.to_owned())
        } else {
            AiSecretState::MissingEnvironment(var.to_owned())
        };
    }
    let Ok(binding) = profile_secret_binding(profile) else {
        return AiSecretState::None;
    };
    let session = secrets.session_secret(&binding).ok().flatten().is_some();
    let keyring = if profile.remember_secret {
        secrets.keyring_secret(&binding).ok().flatten().is_some()
    } else {
        false
    };
    if session {
        if keyring {
            AiSecretState::Keyring
        } else {
            AiSecretState::Session
        }
    } else if keyring {
        AiSecretState::Keyring
    } else {
        AiSecretState::None
    }
}

fn profile_endpoint_view(
    profile: &AiProfile,
) -> (Option<crate::ai::types::AiEndpointClass>, String) {
    match normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode) {
        Ok((info, _)) => (Some(info.class), info.host),
        Err(_) => (None, String::new()),
    }
}

/// Builds a complete settings snapshot (runs on background workers only: reads keyring state).
pub(crate) fn build_snapshot(ctx: &AiBgContext, file: &AiSettingsFile) -> AiSettingsSnapshot {
    let model_lists = ctx
        .model_lists
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    let keyring_available = ctx.keyring_available.load(Ordering::SeqCst);
    let profiles = file
        .profiles
        .iter()
        .map(|profile| {
            let (endpoint_class, target_host) = profile_endpoint_view(profile);
            AiProfileView {
                id: profile.id.clone(),
                name: profile.name.clone(),
                protocol: profile.protocol,
                endpoint_mode: profile.endpoint_mode,
                base_url: profile.base_url.clone(),
                auth: profile.auth,
                custom_header_name: profile.custom_header_name.clone(),
                route: profile.route.clone(),
                models: profile.models.clone(),
                selected_model_id: profile.last_model_id.clone(),
                last_model_id: profile.last_model_id.clone(),
                streaming: profile.streaming,
                timeout_secs: profile.timeout_secs,
                models_list_url: profile.models_list_url.clone(),
                remember_secret: profile.remember_secret,
                env_var_name: profile.env_var_name.clone(),
                secret_state: secret_state_for(profile, &ctx.secrets),
                endpoint_class,
                target_host,
                available_models: model_lists.get(&profile.id).cloned().unwrap_or_default(),
                revision: profile.revision,
                is_active: file.active_profile_id.as_deref() == Some(profile.id.as_str()),
            }
        })
        .collect();
    AiSettingsSnapshot {
        profiles,
        active_profile_id: file.active_profile_id.clone(),
        global: file.global.clone(),
        config_path: ctx.store.path().to_string_lossy().into_owned(),
        keyring_available,
    }
}

/// Returns effective capabilities for a model, preferring fresh cache observations.
pub(crate) fn effective_capabilities(
    profile: &AiProfile,
    model_id: &str,
    cache: &CapabilityCache,
) -> AiModelCapabilities {
    let fallback = profile
        .model(model_id)
        .map(|m| m.capabilities.clone())
        .unwrap_or_default();
    let Ok((info, _)) =
        normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode)
    else {
        return fallback;
    };
    let key = CapabilityKey::new(profile, model_id, &info.normalized);
    cache.get(&key).cloned().unwrap_or(fallback)
}

/// Builds the capability cache key for a profile/model pair.
pub(crate) fn capability_key(profile: &AiProfile, model_id: &str) -> Option<CapabilityKey> {
    let (info, _) =
        normalized_profile_base(&profile.base_url, profile.protocol, profile.endpoint_mode).ok()?;
    Some(CapabilityKey::new(profile, model_id, &info.normalized))
}
