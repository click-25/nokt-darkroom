//! Public L4 AI DTOs, enums, commands, and events re-exported to L5 (`nokt-state::ai`).
//!
//! L5 must never depend on `nokt-ai`; everything the UI renders or submits comes from here.

use nokt_types::{ImageDimensions, PhotoId};
use thiserror::Error;

pub use nokt_ai::config::{
    AiAuthKind, AiCapability, AiEndpointMode, AiGlobalSettings, AiModelCapabilities, AiModelConfig,
    AiOutputMode, AiProfileDraft, AiProtocol, AiRouteOptions, AzureStyle, SecretInputChange,
};
pub use nokt_ai::endpoint::AiEndpointClass;
pub use nokt_ai::grade::{GradeBundleStatus, GradeLightMode, GradeSlot};
pub use nokt_ai::onnx::models::{
    LocalModelPack, LocalModelsSnapshot, ModelFileAudit, ModelIntegrityState, ModelPackAudit,
    OrtRuntimeAudit,
};
pub use nokt_ai::presets::{AiPresetCategory, AiProviderPreset, ai_provider_presets};
pub use nokt_ai::prompt::{QuickAction as AiQuickAction, TurnMode as AiTurnMode};
pub use nokt_ai::semantic::SemanticTarget;

/// Credential status exposed to the settings UI. The actual secret is never returned.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AiSecretState {
    #[default]
    None,
    Session,
    Keyring,
    Environment(String),
    MissingEnvironment(String),
}

/// Read-only profile view for the settings page (never contains secret values).
#[derive(Debug, Clone, PartialEq)]
pub struct AiProfileView {
    pub id: String,
    pub name: String,
    pub protocol: AiProtocol,
    pub endpoint_mode: AiEndpointMode,
    pub base_url: String,
    pub auth: AiAuthKind,
    pub custom_header_name: String,
    pub route: AiRouteOptions,
    pub models: Vec<AiModelConfig>,
    pub selected_model_id: Option<String>,
    pub last_model_id: Option<String>,
    pub streaming: bool,
    pub timeout_secs: u32,
    pub models_list_url: Option<String>,
    pub remember_secret: bool,
    pub env_var_name: Option<String>,
    pub secret_state: AiSecretState,
    pub endpoint_class: Option<AiEndpointClass>,
    pub target_host: String,
    /// Last refreshed model list for this profile (ephemeral, never persisted).
    pub available_models: Vec<String>,
    pub revision: u64,
    pub is_active: bool,
}

/// Settings snapshot returned by [`crate::AppState::ai_settings_snapshot`] and events.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSettingsSnapshot {
    pub profiles: Vec<AiProfileView>,
    pub active_profile_id: Option<String>,
    pub global: AiGlobalSettings,
    pub config_path: String,
    pub keyring_available: bool,
}

impl AiSettingsSnapshot {
    #[must_use]
    pub fn active_profile(&self) -> Option<&AiProfileView> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn profile(&self, id: &str) -> Option<&AiProfileView> {
        self.profiles.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn active_model_id(&self) -> Option<&str> {
        self.active_profile()
            .and_then(|p| p.selected_model_id.as_deref())
    }
}

/// Independent connection capability tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiTestKind {
    EndpointAndAuth,
    StructuredPatch,
    VisionColorPatch,
}

impl AiTestKind {
    pub const ALL: [Self; 3] = [
        Self::EndpointAndAuth,
        Self::StructuredPatch,
        Self::VisionColorPatch,
    ];
}

/// Result of one user-triggered capability test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiTestResult {
    pub ok: bool,
    pub summary: String,
    pub detail: String,
    pub latency_ms: u64,
    pub output_mode: Option<AiOutputMode>,
}

/// Follow-up base selection when a preview is closed or original comparison is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiFollowUpBaseChoice {
    ContinueCurrentProposal,
    RestartFromCommitted,
}

/// Snapshot of the context presented to the user before a delayed send.
#[derive(Clone, Debug, PartialEq)]
pub struct AiSendConfirmation {
    pub(crate) key: super::session::SessionKey,
    pub(crate) host: String,
    pub(crate) endpoint: String,
    pub(crate) workspace: u64,
    pub(crate) source: u64,
    pub(crate) edit: u64,
    pub(crate) proposal: u64,
    pub(crate) settings: AiGlobalSettings,
    pub(crate) edge: u32,
    pub(crate) remote: bool,
    pub(crate) reference_revision: u64,
}

/// Request submitted by the AI panel's send action.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSendRequest {
    pub instruction: String,
    pub quick_action: Option<AiQuickAction>,
    pub mode: AiTurnMode,
    pub start_from_neutral: bool,
    pub enable_refine_review: bool,
    pub followup_base: Option<AiFollowUpBaseChoice>,
    pub confirmation: Option<AiSendConfirmation>,
}

impl Default for AiSendRequest {
    fn default() -> Self {
        Self {
            instruction: String::new(),
            quick_action: None,
            mode: AiTurnMode::GradeTelemetryOnly,
            start_from_neutral: false,
            enable_refine_review: false,
            followup_base: None,
            confirmation: None,
        }
    }
}

/// Preview of exactly what a send would transmit (never contains secrets).
#[derive(Debug, Clone, PartialEq)]
pub struct AiOutboundPreview {
    pub endpoint_class: Option<AiEndpointClass>,
    pub target_host: String,
    pub profile_id: Option<String>,
    pub profile_name: String,
    pub model_id: Option<String>,
    pub mode: AiTurnMode,
    pub includes_image: bool,
    /// Local display name only, never transmitted.
    pub reference_name: Option<String>,
    pub image_dimensions: Option<ImageDimensions>,
    pub snapshot_long_edge: u32,
    pub includes_exif: bool,
    pub includes_refine_review: bool,
    pub start_from_neutral: bool,
    pub needs_remote_vision_confirmation: bool,
    pub blocker: Option<AiSendBlocker>,
}

/// Why sending is currently disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiSendBlocker {
    NoPhoto,
    NotConfigured,
    NoProfile,
    NoModel,
    MissingSecret,
    InvalidEndpoint(String),
    InteractiveGestureActive,
}

/// Session request phase shown by the AI panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AiRequestPhase {
    #[default]
    Idle,
    WaitingForLinearRaw,
    Preparing,
    Connecting,
    Generating,
    Refining,
    Stopped,
    Failed {
        message: String,
    },
}

impl AiRequestPhase {
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::WaitingForLinearRaw
                | Self::Preparing
                | Self::Connecting
                | Self::Generating
                | Self::Refining
        )
    }
}

/// Chat message role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiMessageRole {
    User,
    Assistant,
}

/// One read-only message in the AI panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiMessageView {
    pub role: AiMessageRole,
    pub text: String,
    pub is_error: bool,
}

/// Proposal variant produced by the optional refinement review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiProposalVariant {
    Initial,
    Second,
    Third,
    Refined,
}

/// Localized parameter difference item (computed in L4 from base vs effective).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiParamDiffItem {
    /// Localized human-readable field name.
    pub field: String,
    /// Stable canonical diff key (for boundary-clamp matching and tests).
    pub key: String,
    pub base_text: String,
    pub effective_text: String,
    pub is_curve_replacement: bool,
    pub is_boundary_clamped: bool,
}

/// Quality hint severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiQualityHintSeverity {
    Info,
    Warning,
}

/// Localized local quality hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiQualityHint {
    pub severity: AiQualityHintSeverity,
    pub text: String,
}

/// Read-only view of the active proposal card.
#[derive(Debug, Clone, PartialEq)]
pub struct AiProposalView {
    pub id: u64,
    pub strength: f32,
    pub preview_enabled: bool,
    pub is_stale: bool,
    pub can_apply: bool,
    pub can_save_snapshot: bool,
    pub has_effective_diff: bool,
    pub monochrome_switches_at_half: bool,
    pub active_variant: AiProposalVariant,
    pub has_refined_variant: bool,
    pub has_alternatives: bool,
    pub refine_status_note: Option<String>,
    pub primary_diffs: Vec<AiParamDiffItem>,
    pub all_diffs: Vec<AiParamDiffItem>,
    pub quality_hints: Vec<AiQualityHint>,
    pub usage_summary: Option<String>,
    pub explanation: String,
}

/// Complete read-only view of the current photo's AI session.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSessionView {
    pub photo_id: Option<PhotoId>,
    pub profile_id: Option<String>,
    pub profile_name: String,
    pub model_id: Option<String>,
    pub endpoint_class: Option<AiEndpointClass>,
    pub target_host: String,
    pub phase: AiRequestPhase,
    pub streaming_text: String,
    pub messages: Vec<AiMessageView>,
    pub proposal: Option<AiProposalView>,
    pub can_restore_previous: bool,
    pub needs_followup_choice: bool,
    pub needs_remote_vision_confirmation: bool,
    pub send_blocker: Option<AiSendBlocker>,
    pub quick_actions_visible: bool,
    pub is_busy: bool,
    pub has_session: bool,
    pub configured: bool,
    pub vision_usable: bool,
    pub text_usable: bool,
}

impl Default for AiSessionView {
    fn default() -> Self {
        Self {
            photo_id: None,
            profile_id: None,
            profile_name: String::new(),
            model_id: None,
            endpoint_class: None,
            target_host: String::new(),
            phase: AiRequestPhase::Idle,
            streaming_text: String::new(),
            messages: Vec::new(),
            proposal: None,
            can_restore_previous: false,
            needs_followup_choice: false,
            needs_remote_vision_confirmation: false,
            send_blocker: Some(AiSendBlocker::NoPhoto),
            quick_actions_visible: false,
            is_busy: false,
            has_session: false,
            configured: false,
            vision_usable: false,
            text_usable: false,
        }
    }
}

/// Events emitted by background AI tasks and consumed in the UI event loop.
#[derive(Debug, Clone, PartialEq)]
pub enum AiUiEvent {
    SemanticSelectionFinished {
        applied: bool,
    },
    LocalModelsUpdated {
        snapshot: Box<LocalModelsSnapshot>,
        status: String,
        is_error: bool,
    },
    SettingsLoaded(Result<AiSettingsSnapshot, String>),
    SettingsSaved(Result<AiSettingsSnapshot, String>),
    ModelsRefreshed {
        task_id: u64,
        profile_id: String,
        result: Result<Vec<String>, String>,
    },
    ConnectionTested {
        task_id: u64,
        profile_id: String,
        kind: AiTestKind,
        result: AiTestResult,
    },
    SessionUpdated {
        photo_id: Option<PhotoId>,
        phase_changed: bool,
        preview_changed: bool,
    },
    Notice {
        message: String,
        is_error: bool,
    },
}

/// Active sub-mode inside the right-hand AI panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiPanelMode {
    /// Cloud / local-HTTP LLM natural-language grading assistant.
    #[default]
    Assistant,
    /// Built-in offline `Nokt Grade v0.8 MAX` ONNX neural darkroom grader.
    LocalGrade,
}

/// Request to run offline `Nokt Grade v0.8 MAX` on the active photo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalGradeRequest {
    pub slot: GradeSlot,
    pub use_reference: bool,
    pub light_mode: GradeLightMode,
    pub light_strength: f32,
}

impl Default for LocalGradeRequest {
    fn default() -> Self {
        Self {
            slot: GradeSlot::AutoSmart,
            use_reference: false,
            light_mode: GradeLightMode::AutoSmart,
            light_strength: 1.0,
        }
    }
}

/// Telemetry from the most recent offline `Nokt Grade v0.8 MAX` run on a photo.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalGradeMetaView {
    pub route_tag: String,
    pub discretion: f32,
    pub effective_light_strength: f32,
    pub active_masks: usize,
    pub backend: String,
    pub elapsed_ms: u64,
    pub cache_hit: bool,
}

/// Read-only view of the offline `Nokt Grade v0.8 MAX` controls and bundle state.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalGradeView {
    pub bundle_ready: bool,
    pub bundle_dir: String,
    pub missing_files: Vec<String>,
    pub selected_slot: GradeSlot,
    pub light_mode: GradeLightMode,
    pub light_strength: f32,
    pub can_run: bool,
    pub has_reference: bool,
    pub reference_name: String,
    pub last_meta: Option<LocalGradeMetaView>,
}

/// Errors returned by synchronous AI commands (send/apply/save snapshot).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiActionError {
    #[error("no active photo")]
    NoActivePhoto,
    #[error("AI settings are not configured")]
    NotConfigured,
    #[error("no active AI profile")]
    NoProfile,
    #[error("no model is selected")]
    NoModel,
    #[error("missing credential for the selected connection")]
    MissingSecret,
    #[error("endpoint error: {0}")]
    Endpoint(String),
    #[error("finish the current interactive gesture first")]
    InteractiveGestureActive,
    #[error("instruction is empty")]
    EmptyInstruction,
    #[error("instruction is too long")]
    InstructionTooLong,
    #[error("choose to continue the current proposal or restart from committed")]
    FollowUpChoiceRequired,
    #[error("confirm sending the image to this remote endpoint first")]
    RemoteVisionConfirmationRequired,
    #[error("the selected model does not support vision; use telemetry-only mode")]
    VisionUnsupported,
    #[error("the selected model does not support text chat")]
    TextUnsupported,
    #[error("no active AI proposal")]
    NoActiveProposal,
    #[error("the AI proposal is stale")]
    ProposalStale,
    #[error("enable the AI preview before applying")]
    PreviewDisabled,
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("source image is not ready")]
    SourceNotReady,
}
