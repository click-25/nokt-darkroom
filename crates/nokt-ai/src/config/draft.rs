//! Editable AI profile drafts and redacted credential mutation payloads.

use std::fmt;

use super::{
    AiAuthKind, AiEndpointMode, AiModelConfig, AiProfile, AiProtocol, AiRouteOptions,
    MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
};

/// Editable profile draft submitted by the settings UI (never contains secret values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProfileDraft {
    pub id: Option<String>,
    pub name: String,
    pub protocol: AiProtocol,
    pub endpoint_mode: AiEndpointMode,
    pub base_url: String,
    pub auth: AiAuthKind,
    pub custom_header_name: String,
    pub route: AiRouteOptions,
    pub models: Vec<AiModelConfig>,
    pub streaming: bool,
    pub timeout_secs: u32,
    pub models_list_url: Option<String>,
    pub remember_secret: bool,
    pub env_var_name: Option<String>,
    /// Model selected for this profile (persisted as `last_model_id` on save).
    pub selected_model_id: Option<String>,
}

impl AiProfileDraft {
    #[must_use]
    pub fn empty() -> Self {
        let profile = AiProfile::default();
        profile.to_draft()
    }

    /// Builds a persisted profile from this draft, preserving the previous revision source.
    #[must_use]
    pub fn to_profile(&self, id: String, previous_revision: u64) -> AiProfile {
        AiProfile {
            id,
            name: self.name.trim().to_owned(),
            protocol: self.protocol,
            endpoint_mode: self.endpoint_mode,
            base_url: self.base_url.trim().to_owned(),
            auth: self.auth,
            custom_header_name: self.custom_header_name.trim().to_owned(),
            route: AiRouteOptions {
                azure_style: self.route.azure_style,
                api_version: self.route.api_version.trim().to_owned(),
                vertex_project: self.route.vertex_project.trim().to_owned(),
                vertex_region: self.route.vertex_region.trim().to_owned(),
                vertex_publisher: self.route.vertex_publisher.trim().to_owned(),
            },
            models: self.models.clone(),
            last_model_id: self
                .selected_model_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            streaming: self.streaming,
            timeout_secs: self.timeout_secs.clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS),
            models_list_url: self
                .models_list_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            remember_secret: self.remember_secret,
            env_var_name: self
                .env_var_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            revision: previous_revision.saturating_add(1).max(1),
        }
    }
}

/// Credential mutation requested while saving a profile. `Debug` redacts the secret.
#[derive(Clone, PartialEq, Eq)]
pub enum SecretInputChange {
    KeepExisting,
    Set(String),
    Clear,
    Unremember,
}

impl fmt::Debug for SecretInputChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeepExisting => f.write_str("KeepExisting"),
            Self::Set(_) => f.write_str("Set(***)"),
            Self::Clear => f.write_str("Clear"),
            Self::Unremember => f.write_str("Unremember"),
        }
    }
}
