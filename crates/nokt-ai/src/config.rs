//! Non-secret AI connection configuration, model capabilities, and atomic settings storage.
//!
//! Platform path convention (ADR 0018):
//! - Windows: `%APPDATA%/Nokt/ai.json`
//! - macOS: `~/Library/Application Support/Nokt/ai.json`
//! - Other: `$XDG_CONFIG_HOME/Nokt/ai.json` or `~/.config/Nokt/ai.json`
//!
//! Atomic writes strictly follow temp file in the same directory -> `sync_all()` -> rename.

mod draft;
mod protocol;
mod store;

pub use draft::{AiProfileDraft, SecretInputChange};
pub use protocol::{
    AiAuthKind, AiEndpointMode, AiOutputMode, AiProtocol, AiRouteOptions, AzureStyle,
};
pub use store::{
    AiSettingsStore, SettingsError, default_config_dir, default_settings_path, generate_profile_id,
    is_safe_custom_header_name,
};

use serde::{Deserialize, Serialize};

/// Version of the non-secret `ai.json` settings schema.
pub const AI_SETTINGS_SCHEMA_VERSION: u32 = 1;
/// Maximum accepted size of `ai.json` to prevent loading unbounded files.
pub const MAX_SETTINGS_BYTES: u64 = 4 * 1024 * 1024;
/// Default request budget in seconds.
pub const DEFAULT_TIMEOUT_SECS: u32 = 60;
/// Minimum request budget in seconds.
pub const MIN_TIMEOUT_SECS: u32 = 10;
/// Maximum request budget in seconds.
pub const MAX_TIMEOUT_SECS: u32 = 180;
/// Default vision snapshot long edge.
pub const DEFAULT_SNAPSHOT_LONG_EDGE: u32 = 768;
/// Allowed vision snapshot long-edge sizes.
pub const SNAPSHOT_LONG_EDGES: [u32; 3] = [512, 768, 1024];
/// Default number of prior completed turns included in a vision conversation.
pub const DEFAULT_HISTORY_TURNS: u8 = 6;
/// Maximum number of prior completed turns sent to a model.
pub const MAX_HISTORY_TURNS: u8 = 6;

/// Observed/configured capability state for one feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiCapability {
    #[default]
    Unknown,
    Verified,
    Unsupported,
    UserSpecified,
}

impl AiCapability {
    #[must_use]
    pub const fn is_usable(self) -> bool {
        !matches!(self, Self::Unsupported)
    }
}

/// Per-model capability and limit record.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiModelCapabilities {
    pub text: AiCapability,
    pub vision: AiCapability,
    pub strict_schema: AiCapability,
    pub structured_tool: AiCapability,
    pub json_mode: AiCapability,
    pub streaming: AiCapability,
    pub role_limits: AiCapability,
    pub token_fields: AiCapability,
    pub image_limit: Option<u32>,
    pub image_max_edge: Option<u32>,
    pub context_budget: Option<u32>,
}

impl AiModelCapabilities {
    /// Returns a copy with all feature states unknown, for freshly configured models.
    #[must_use]
    pub fn unknown() -> Self {
        Self::default()
    }

    /// Returns a conservative capability profile for native local services.
    #[must_use]
    pub fn local_native() -> Self {
        Self {
            text: AiCapability::Unknown,
            vision: AiCapability::Unknown,
            strict_schema: AiCapability::Unknown,
            structured_tool: AiCapability::Unknown,
            json_mode: AiCapability::UserSpecified,
            streaming: AiCapability::UserSpecified,
            role_limits: AiCapability::Unknown,
            token_fields: AiCapability::Unknown,
            image_limit: None,
            image_max_edge: None,
            context_budget: None,
        }
    }
}

/// One configured model/deployment under a connection profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiModelConfig {
    pub id: String,
    pub display_name: Option<String>,
    pub capabilities: AiModelCapabilities,
    pub output_mode: AiOutputMode,
    pub timeout_secs: Option<u32>,
    pub max_image_long_edge: Option<u32>,
}

impl Default for AiModelConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            display_name: None,
            capabilities: AiModelCapabilities::unknown(),
            output_mode: AiOutputMode::Auto,
            timeout_secs: None,
            max_image_long_edge: None,
        }
    }
}

impl AiModelConfig {
    #[must_use]
    pub fn new(id: impl Into<String>, capabilities: AiModelCapabilities) -> Self {
        Self {
            id: id.into(),
            capabilities,
            ..Self::default()
        }
    }
}

/// Persisted non-secret profile (credential lives only in the secret store).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProfile {
    pub id: String,
    pub name: String,
    pub protocol: AiProtocol,
    pub endpoint_mode: AiEndpointMode,
    pub base_url: String,
    pub auth: AiAuthKind,
    pub custom_header_name: String,
    pub route: AiRouteOptions,
    pub models: Vec<AiModelConfig>,
    pub last_model_id: Option<String>,
    pub streaming: bool,
    pub timeout_secs: u32,
    pub models_list_url: Option<String>,
    /// Remember the secret in the OS credential store (default is session-only).
    pub remember_secret: bool,
    /// Optional explicit environment variable name bound to this profile.
    pub env_var_name: Option<String>,
    /// Monotonic profile revision used to isolate capability caches.
    pub revision: u64,
}

impl Default for AiProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            protocol: AiProtocol::default(),
            endpoint_mode: AiEndpointMode::default(),
            base_url: String::new(),
            auth: AiAuthKind::default(),
            custom_header_name: String::new(),
            route: AiRouteOptions::default(),
            models: Vec::new(),
            last_model_id: None,
            streaming: true,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            models_list_url: None,
            remember_secret: false,
            env_var_name: None,
            revision: 0,
        }
    }
}

impl AiProfile {
    /// Produces an editable draft that intentionally has no secret material.
    #[must_use]
    pub fn to_draft(&self) -> AiProfileDraft {
        AiProfileDraft {
            id: if self.id.is_empty() {
                None
            } else {
                Some(self.id.clone())
            },
            name: self.name.clone(),
            protocol: self.protocol,
            endpoint_mode: self.endpoint_mode,
            base_url: self.base_url.clone(),
            auth: self.auth,
            custom_header_name: self.custom_header_name.clone(),
            route: self.route.clone(),
            models: self.models.clone(),
            streaming: self.streaming,
            timeout_secs: self.timeout_secs,
            models_list_url: self.models_list_url.clone(),
            remember_secret: self.remember_secret,
            env_var_name: self.env_var_name.clone(),
            selected_model_id: self.last_model_id.clone(),
        }
    }

    /// Finds a configured model by ID.
    #[must_use]
    pub fn model(&self, model_id: &str) -> Option<&AiModelConfig> {
        self.models.iter().find(|m| m.id == model_id)
    }

    /// Effective timeout for a model (`model.timeout_secs` overrides profile timeout).
    #[must_use]
    pub fn timeout_for(&self, model_id: &str) -> u32 {
        self.model(model_id)
            .and_then(|m| m.timeout_secs)
            .unwrap_or(self.timeout_secs)
            .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS)
    }

    /// Effective snapshot long edge for a model before global fallback.
    #[must_use]
    pub fn max_image_edge_for(&self, model_id: &str) -> Option<u32> {
        self.model(model_id)
            .and_then(|m| m.max_image_long_edge)
            .or_else(|| self.model(model_id)?.capabilities.image_max_edge)
    }
}

/// Global AI settings with privacy-preserving defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiGlobalSettings {
    pub exif_enabled: bool,
    pub snapshot_long_edge: u32,
    pub enable_refine_review: bool,
    pub history_turns: u8,
    pub request_timeout_secs: u32,
}

impl Default for AiGlobalSettings {
    fn default() -> Self {
        Self {
            exif_enabled: false,
            snapshot_long_edge: DEFAULT_SNAPSHOT_LONG_EDGE,
            enable_refine_review: false,
            history_turns: DEFAULT_HISTORY_TURNS,
            request_timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

impl AiGlobalSettings {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        if !SNAPSHOT_LONG_EDGES.contains(&self.snapshot_long_edge) {
            self.snapshot_long_edge = DEFAULT_SNAPSHOT_LONG_EDGE;
        }
        self.history_turns = self.history_turns.min(MAX_HISTORY_TURNS);
        self.request_timeout_secs =
            if (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&self.request_timeout_secs) {
                self.request_timeout_secs
            } else {
                DEFAULT_TIMEOUT_SECS
            };
        self
    }
}

/// Complete persisted `ai.json` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettingsFile {
    pub schema_version: u32,
    pub profiles: Vec<AiProfile>,
    pub active_profile_id: Option<String>,
    pub global: AiGlobalSettings,
}

impl Default for AiSettingsFile {
    fn default() -> Self {
        Self {
            schema_version: AI_SETTINGS_SCHEMA_VERSION,
            profiles: Vec::new(),
            active_profile_id: None,
            global: AiGlobalSettings::default(),
        }
    }
}

impl AiSettingsFile {
    #[must_use]
    pub fn profile(&self, id: &str) -> Option<&AiProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn profile_mut(&mut self, id: &str) -> Option<&mut AiProfile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// Sanitizes loaded settings without discarding recoverable user data.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.global = self.global.sanitized();
        self.profiles.retain(|p| !p.id.trim().is_empty());
        let mut seen = std::collections::HashSet::new();
        for profile in &mut self.profiles {
            profile.revision = profile.revision.max(1);
            profile.timeout_secs =
                if (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&profile.timeout_secs) {
                    profile.timeout_secs
                } else {
                    DEFAULT_TIMEOUT_SECS
                };
            profile.name = if profile.name.trim().is_empty() {
                profile.id.clone()
            } else {
                profile.name.trim().to_owned()
            };
            if let Some(model) = profile.last_model_id.as_deref()
                && !profile.models.iter().any(|m| m.id == model)
                && !model.trim().is_empty()
            {
                profile
                    .models
                    .push(AiModelConfig::new(model, AiModelCapabilities::unknown()));
            }
            profile.models.retain(|m| !m.id.trim().is_empty());
            let mut model_seen = std::collections::HashSet::new();
            profile.models.retain(|m| model_seen.insert(m.id.clone()));
            seen.insert(profile.id.clone());
        }
        if self
            .active_profile_id
            .as_deref()
            .is_some_and(|id| !self.profiles.iter().any(|p| p.id == id))
        {
            self.active_profile_id = None;
        }
        self
    }
}
