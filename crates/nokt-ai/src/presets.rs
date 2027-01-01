//! Read-only provider preset catalog.
//!
//! Presets only describe protocols, endpoint modes, base addresses, authentication kinds, and
//! regional notes. They intentionally do not ship a fake list of "tested" model IDs.

use crate::config::{AiAuthKind, AiEndpointMode, AiProtocol};

/// Preset family used to group entries in the AI settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiPresetCategory {
    NativeProtocol,
    CloudRoute,
    CompatibleGateway,
    SelfHosted,
}

/// Static connection template shown in the AI settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub category: AiPresetCategory,
    pub protocol: AiProtocol,
    pub endpoint_mode: AiEndpointMode,
    pub base_url: &'static str,
    pub auth: AiAuthKind,
    /// Optional explicit model-list URL template, when standard path derivation is not used.
    pub models_list_url: Option<&'static str>,
    pub region_note_zh: &'static str,
    pub region_note_en: &'static str,
}

static PRESETS: [AiProviderPreset; 27] = [
    AiProviderPreset {
        id: "openai-chat",
        name: "OpenAI Chat Completions",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.openai.com/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全球服务，按 OpenAI 官方地区政策提供。",
        region_note_en: "Global service subject to OpenAI's regional availability policy.",
    },
    AiProviderPreset {
        id: "openai-responses",
        name: "OpenAI Responses",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::OpenAiResponses,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.openai.com/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全球服务，显式关闭服务端存储。",
        region_note_en: "Global service; server-side storage is explicitly disabled.",
    },
    AiProviderPreset {
        id: "anthropic-messages",
        name: "Anthropic Messages",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::AnthropicMessages,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.anthropic.com",
        auth: AiAuthKind::XApiKey,
        models_list_url: None,
        region_note_zh: "全球服务，按 Anthropic 官方地区政策提供。",
        region_note_en: "Global service subject to Anthropic's regional availability policy.",
    },
    AiProviderPreset {
        id: "gemini-developer",
        name: "Google Gemini Developer API",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::GeminiDeveloper,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://generativelanguage.googleapis.com",
        auth: AiAuthKind::XGoogApiKey,
        models_list_url: None,
        region_note_zh: "全球服务，按 Google AI 官方地区政策提供。",
        region_note_en: "Global service subject to Google AI regional availability.",
    },
    AiProviderPreset {
        id: "ollama-native",
        name: "Ollama (native)",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::OllamaNative,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:11434",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "本机服务也可能转发到云端（如 Ollama Cloud），请以本机端点 / 远程端点标识为准。",
        region_note_en: "A local service may forward requests to the cloud (e.g. Ollama Cloud); check the Local/Remote endpoint label.",
    },
    AiProviderPreset {
        id: "lmstudio-native",
        name: "LM Studio (native REST)",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::LmStudioNative,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:1234",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "本机服务；如启用了本地 API 令牌请选择“本地令牌”。",
        region_note_en: "Local service; choose Local Token when an API token is enabled.",
    },
    AiProviderPreset {
        id: "bedrock-converse",
        name: "Amazon Bedrock Converse",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::BedrockConverse,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://bedrock-runtime.us-east-1.amazonaws.com",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "请替换为所选区域的 runtime 端点；模型或推理配置 ID 需手填。",
        region_note_en: "Replace with your regional runtime endpoint; enter the model or inference-profile ID manually.",
    },
    AiProviderPreset {
        id: "azure-openai",
        name: "Azure OpenAI",
        category: AiPresetCategory::CloudRoute,
        protocol: AiProtocol::AzureOpenAi,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        auth: AiAuthKind::ApiKey,
        models_list_url: None,
        region_note_zh: "v1 基址复用 Chat / Responses；传统部署路由请改回资源根地址并填写 api-version。",
        region_note_en: "The v1 base reuses Chat/Responses; for legacy deployment routes use the resource root and set api-version.",
    },
    AiProviderPreset {
        id: "vertex-gemini",
        name: "Vertex AI Gemini",
        category: AiPresetCategory::CloudRoute,
        protocol: AiProtocol::VertexAiGemini,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://us-central1-aiplatform.googleapis.com",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "需填写项目、区域与发布方；使用用户提供的短期 OAuth Bearer，不收集服务账号私钥，不自动续期。",
        region_note_en: "Set project, region and publisher; supply a short-lived OAuth Bearer. Service-account keys are not collected and tokens are not refreshed automatically.",
    },
    AiProviderPreset {
        id: "ollama-openai-compat",
        name: "Ollama (OpenAI-compatible)",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:11434/v1",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "本机服务的 OpenAI 兼容入口，同样可能被转发到云端。",
        region_note_en: "OpenAI-compatible entry of the local service, which may still forward to the cloud.",
    },
    AiProviderPreset {
        id: "lmstudio-openai-compat",
        name: "LM Studio (OpenAI-compatible)",
        category: AiPresetCategory::NativeProtocol,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:1234/v1",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "本机服务的 OpenAI 兼容入口。",
        region_note_en: "OpenAI-compatible entry of the local service.",
    },
    AiProviderPreset {
        id: "openrouter",
        name: "OpenRouter",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://openrouter.ai/api/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全局路由网关；请求会被转发到第三方模型提供方。",
        region_note_en: "Global routing gateway; requests are forwarded to third-party model providers.",
    },
    AiProviderPreset {
        id: "opencode-go",
        name: "OpenCode Go",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://opencode.ai/inference/go/openai/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "OpenCode Go 订阅网关（自动附带会话头 x-opencode-session）；使用 Bearer 鉴权，模型 ID 可刷新列表或手填（如 deepseek-v4.1-flash）。",
        region_note_en: "OpenCode Go subscription gateway (automatically sends x-opencode-session); use Bearer auth and refresh models or enter an ID such as deepseek-v4.1-flash.",
    },
    AiProviderPreset {
        id: "deepseek",
        name: "DeepSeek",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.deepseek.com/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆服务，请确认所在地区可用性。",
        region_note_en: "Mainland China service; check regional availability.",
    },
    AiProviderPreset {
        id: "dashscope",
        name: "通义千问 DashScope",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆（北京）；国际站请改用 dashscope-intl.aliyuncs.com 兼容入口。",
        region_note_en: "Mainland China (Beijing); use dashscope-intl.aliyuncs.com for the international endpoint.",
    },
    AiProviderPreset {
        id: "volcengine-ark",
        name: "火山方舟 Ark",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆（北京）区域。",
        region_note_en: "Mainland China (Beijing) region.",
    },
    AiProviderPreset {
        id: "zhipu",
        name: "智谱 GLM",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆服务。",
        region_note_en: "Mainland China service.",
    },
    AiProviderPreset {
        id: "moonshot",
        name: "Moonshot / Kimi",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.moonshot.cn/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆服务。",
        region_note_en: "Mainland China service.",
    },
    AiProviderPreset {
        id: "siliconflow",
        name: "硅基流动 SiliconFlow",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.siliconflow.cn/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "中国大陆服务。",
        region_note_en: "Mainland China service.",
    },
    AiProviderPreset {
        id: "xai",
        name: "xAI",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.x.ai/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全球服务，按 xAI 地区政策提供。",
        region_note_en: "Global service subject to xAI regional policy.",
    },
    AiProviderPreset {
        id: "mistral",
        name: "Mistral AI",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.mistral.ai/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全球服务，按 Mistral 地区政策提供。",
        region_note_en: "Global service subject to Mistral regional policy.",
    },
    AiProviderPreset {
        id: "groq",
        name: "Groq",
        category: AiPresetCategory::CompatibleGateway,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.groq.com/openai/v1",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "全球服务，按 Groq 地区政策提供。",
        region_note_en: "Global service subject to Groq regional policy.",
    },
    AiProviderPreset {
        id: "vllm",
        name: "vLLM",
        category: AiPresetCategory::SelfHosted,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:8000/v1",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "自建服务默认 8000 端口；如启用 API Key 请选择“本地令牌”。",
        region_note_en: "Self-hosted service on port 8000; choose Local Token if an API key is enabled.",
    },
    AiProviderPreset {
        id: "llama-cpp",
        name: "llama.cpp server",
        category: AiPresetCategory::SelfHosted,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:8080/v1",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "自建服务，端口取决于启动参数（默认 8080）。",
        region_note_en: "Self-hosted service; the port depends on launch flags (default 8080).",
    },
    AiProviderPreset {
        id: "localai",
        name: "LocalAI",
        category: AiPresetCategory::SelfHosted,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:8080/v1",
        auth: AiAuthKind::None,
        models_list_url: None,
        region_note_zh: "自建服务，默认本机 8080 端口。",
        region_note_en: "Self-hosted service on local port 8080 by default.",
    },
    AiProviderPreset {
        id: "litellm",
        name: "LiteLLM Proxy",
        category: AiPresetCategory::SelfHosted,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "http://127.0.0.1:4000/v1",
        auth: AiAuthKind::LocalToken,
        models_list_url: None,
        region_note_zh: "LiteLLM 代理默认端口 4000，通常需要主密钥；代理可能转发到云端。",
        region_note_en: "LiteLLM proxy defaults to port 4000 and usually needs a master key; it may forward to cloud providers.",
    },
    AiProviderPreset {
        id: "custom-openai",
        name: "Custom OpenAI-compatible",
        category: AiPresetCategory::SelfHosted,
        protocol: AiProtocol::OpenAiChat,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://",
        auth: AiAuthKind::Bearer,
        models_list_url: None,
        region_note_zh: "自定义兼容网关；自动推导模型列表地址，或显式填写列表路径。",
        region_note_en: "Custom compatible gateway; model-list URL is derived or can be set explicitly.",
    },
];

/// Returns the read-only preset catalog.
#[must_use]
pub fn ai_provider_presets() -> &'static [AiProviderPreset] {
    &PRESETS
}

/// Finds a preset by stable ID.
#[must_use]
pub fn preset_by_id(id: &str) -> Option<&'static AiProviderPreset> {
    PRESETS.iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn presets_have_unique_ids_and_cover_required_protocols() {
        let ids: HashSet<_> = ai_provider_presets().iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), ai_provider_presets().len());
        for protocol in AiProtocol::ALL {
            assert!(
                ai_provider_presets()
                    .iter()
                    .any(|preset| preset.protocol == protocol),
                "missing preset for {protocol:?}"
            );
        }
        for required in [
            "openrouter",
            "opencode-go",
            "deepseek",
            "dashscope",
            "volcengine-ark",
            "zhipu",
            "moonshot",
            "siliconflow",
            "xai",
            "mistral",
            "groq",
            "vllm",
            "llama-cpp",
            "localai",
            "litellm",
        ] {
            assert!(preset_by_id(required).is_some(), "missing {required}");
        }
        for preset in ai_provider_presets() {
            assert!(preset.base_url.starts_with("http"));
            assert!(!preset.region_note_en.is_empty());
            assert!(!preset.region_note_zh.is_empty());
        }
    }
}
