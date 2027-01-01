//! Protocol families, authentication modes, endpoint routing options, and output modes.

use serde::{Deserialize, Serialize};

/// Request format family (7 formats + 2 cloud routes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProtocol {
    #[default]
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
    GeminiDeveloper,
    OllamaNative,
    LmStudioNative,
    BedrockConverse,
    AzureOpenAi,
    VertexAiGemini,
}

impl AiProtocol {
    /// All supported protocol families in stable display order.
    pub const ALL: [Self; 9] = [
        Self::OpenAiChat,
        Self::OpenAiResponses,
        Self::AnthropicMessages,
        Self::GeminiDeveloper,
        Self::OllamaNative,
        Self::LmStudioNative,
        Self::BedrockConverse,
        Self::AzureOpenAi,
        Self::VertexAiGemini,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::OpenAiChat => "openai_chat",
            Self::OpenAiResponses => "openai_responses",
            Self::AnthropicMessages => "anthropic_messages",
            Self::GeminiDeveloper => "gemini_developer",
            Self::OllamaNative => "ollama_native",
            Self::LmStudioNative => "lm_studio_native",
            Self::BedrockConverse => "bedrock_converse",
            Self::AzureOpenAi => "azure_openai",
            Self::VertexAiGemini => "vertex_ai_gemini",
        }
    }

    #[must_use]
    pub const fn is_cloud_route(self) -> bool {
        matches!(self, Self::AzureOpenAi | Self::VertexAiGemini)
    }
}

/// How a configured address is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiEndpointMode {
    /// Service base URL (may preserve reverse-proxy prefixes); adapter appends protocol paths.
    #[default]
    BaseUrl,
    /// Complete request URL used verbatim; model-list URLs are never guessed from it.
    FullRequestUrl,
}

/// Authentication mechanism used by a connection profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAuthKind {
    #[default]
    None,
    /// Bearer token intended for a local service (still sent as `Authorization: Bearer`).
    LocalToken,
    Bearer,
    XApiKey,
    ApiKey,
    XGoogApiKey,
    CustomHeader,
}

impl AiAuthKind {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::LocalToken,
        Self::Bearer,
        Self::XApiKey,
        Self::ApiKey,
        Self::XGoogApiKey,
        Self::CustomHeader,
    ];

    #[must_use]
    pub const fn binding_tag(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::LocalToken => "local_token",
            Self::Bearer => "bearer",
            Self::XApiKey => "x_api_key",
            Self::ApiKey => "api_key",
            Self::XGoogApiKey => "x_goog_api_key",
            Self::CustomHeader => "custom_header",
        }
    }

    #[must_use]
    pub const fn requires_secret(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Azure OpenAI routing style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AzureStyle {
    /// `/openai/v1/` base with Chat Completions semantics.
    #[default]
    V1Chat,
    /// `/openai/v1/` base with Responses semantics.
    V1Responses,
    /// Traditional `deployments/{deployment}/chat/completions?api-version=...`.
    LegacyChat,
}

/// Non-secret cloud-routing parameters shared by all profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiRouteOptions {
    pub azure_style: AzureStyle,
    pub api_version: String,
    pub vertex_project: String,
    pub vertex_region: String,
    pub vertex_publisher: String,
}

impl Default for AiRouteOptions {
    fn default() -> Self {
        Self {
            azure_style: AzureStyle::V1Chat,
            api_version: String::new(),
            vertex_project: String::new(),
            vertex_region: "us-central1".into(),
            vertex_publisher: "google".into(),
        }
    }
}

/// Preferred structured-output mechanism; `Auto` follows capability priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiOutputMode {
    #[default]
    Auto,
    NativeStrictSchema,
    StructuredTool,
    JsonMode,
    PlainJsonText,
}
