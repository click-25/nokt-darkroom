use super::*;
use crate::config::AiProfile;

fn profile(protocol: AiProtocol, base: &str) -> AiProfile {
    AiProfile {
        protocol,
        base_url: base.into(),
        ..AiProfile::default()
    }
}

#[test]
fn endpoint_validation_enforces_scheme_credentials_and_loopback() -> Result<(), AiError> {
    assert_eq!(
        validate_endpoint_url("http://127.0.0.1:11434/", AiEndpointMode::BaseUrl)?.class,
        AiEndpointClass::LocalEndpoint
    );
    assert_eq!(
        validate_endpoint_url("http://localhost:1234", AiEndpointMode::BaseUrl)?.class,
        AiEndpointClass::LocalEndpoint
    );
    assert!(matches!(
        validate_endpoint_url("http://api.example.com/v1", AiEndpointMode::BaseUrl),
        Err(AiError::InsecureEndpoint(_))
    ));
    let remote = validate_endpoint_url("https://API.Example.com/v1/", AiEndpointMode::BaseUrl)?;
    assert_eq!(remote.class, AiEndpointClass::RemoteEndpoint);
    assert_eq!(remote.normalized, "https://api.example.com/v1");
    assert!(
        validate_endpoint_url(
            "https://user:pass@api.example.com/v1",
            AiEndpointMode::BaseUrl
        )
        .is_err()
    );
    assert!(
        validate_endpoint_url(
            "https://api.example.com/v1?api_key=abc",
            AiEndpointMode::BaseUrl
        )
        .is_err()
    );
    assert!(
        validate_endpoint_url(
            "https://api.example.com/v1?api-version=2024-10-21",
            AiEndpointMode::BaseUrl
        )
        .is_err()
    );
    assert!(
        validate_endpoint_url(
            "https://api.example.com/v1?api-version=2024-10-21",
            AiEndpointMode::FullRequestUrl
        )
        .is_ok()
    );
    assert!(validate_endpoint_url("ftp://127.0.0.1/x", AiEndpointMode::BaseUrl).is_err());
    Ok(())
}

#[test]
fn protocol_urls_preserve_prefixes_and_avoid_duplicate_versions() -> Result<(), AiError> {
    let p = profile(
        AiProtocol::OpenAiChat,
        "https://gateway.example.com/proxy/v1",
    );
    assert_eq!(
        build_request_url(&p, "gpt-x", false)?,
        "https://gateway.example.com/proxy/v1/chat/completions"
    );
    let g = profile(
        AiProtocol::GeminiDeveloper,
        "https://generativelanguage.googleapis.com",
    );
    assert_eq!(
        build_request_url(&g, "gemini-2.5-flash", false)?,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
    );
    assert_eq!(
        build_request_url(&g, "gemini-2.5-flash", true)?,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
    );
    let g2 = profile(
        AiProtocol::GeminiDeveloper,
        "https://gw.example.com/prefix/v1beta",
    );
    assert!(
        build_request_url(&g2, "m", false)?.contains("/prefix/v1beta/models/m:generateContent")
    );
    let o = profile(AiProtocol::OllamaNative, "http://127.0.0.1:11434");
    assert_eq!(
        build_request_url(&o, "llava", false)?,
        "http://127.0.0.1:11434/api/chat"
    );
    let l = profile(AiProtocol::LmStudioNative, "http://localhost:1234");
    assert_eq!(
        build_request_url(&l, "qwen", false)?,
        "http://localhost:1234/api/v1/chat"
    );
    assert_eq!(
        models_list_url(&profile(
            AiProtocol::LmStudioNative,
            "http://localhost:1234"
        ))?,
        "http://localhost:1234/api/v1/models"
    );
    Ok(())
}

#[test]
fn azure_and_vertex_routes_build_without_duplicating_version_segments() -> Result<(), AiError> {
    let mut az = profile(
        AiProtocol::AzureOpenAi,
        "https://res.openai.azure.com/openai/v1",
    );
    az.route.azure_style = AzureStyle::V1Chat;
    assert_eq!(
        build_request_url(&az, "my-deployment", false)?,
        "https://res.openai.azure.com/openai/v1/chat/completions"
    );
    az.route.azure_style = AzureStyle::V1Responses;
    assert_eq!(
        build_request_url(&az, "my-deployment", false)?,
        "https://res.openai.azure.com/openai/v1/responses"
    );
    let mut legacy = profile(AiProtocol::AzureOpenAi, "https://res.openai.azure.com");
    legacy.route.azure_style = AzureStyle::LegacyChat;
    legacy.route.api_version = "2024-10-21".into();
    assert_eq!(
        build_request_url(&legacy, "dep/name", false)?,
        "https://res.openai.azure.com/openai/deployments/dep%2Fname/chat/completions?api-version=2024-10-21"
    );
    legacy.route.api_version.clear();
    assert!(build_request_url(&legacy, "dep", false).is_err());

    let mut vx = profile(
        AiProtocol::VertexAiGemini,
        "https://us-central1-aiplatform.googleapis.com",
    );
    vx.route.vertex_project = "proj".into();
    vx.route.vertex_region = "us-central1".into();
    vx.route.vertex_publisher = "google".into();
    assert_eq!(
        build_request_url(&vx, "gemini-2.5-pro", false)?,
        "https://us-central1-aiplatform.googleapis.com/v1/projects/proj/locations/us-central1/publishers/google/models/gemini-2.5-pro:generateContent"
    );
    Ok(())
}

#[test]
fn full_request_url_mode_requires_explicit_model_list_and_keeps_url_verbatim() -> Result<(), AiError>
{
    let mut p = profile(
        AiProtocol::OpenAiChat,
        "https://api.example.com/custom/invoke?api-version=1",
    );
    p.endpoint_mode = AiEndpointMode::FullRequestUrl;
    assert_eq!(
        build_request_url(&p, "ignored", false)?,
        "https://api.example.com/custom/invoke?api-version=1"
    );
    assert!(matches!(models_list_url(&p), Err(AiError::Unsupported(_))));
    p.auth = AiAuthKind::Bearer;
    p.models_list_url = Some("https://other.example.com/models".into());
    assert!(matches!(models_list_url(&p), Err(AiError::Config(_))));
    p.models_list_url = Some("https://api.example.com/custom/models".into());
    assert_eq!(
        models_list_url(&p)?,
        "https://api.example.com/custom/models"
    );
    Ok(())
}

#[test]
fn opencode_bare_gateway_base_resolves_protocol_path_without_duplicating_suffix()
-> Result<(), AiError> {
    let bare = profile(AiProtocol::OpenAiChat, "https://opencode.ai/inference/go");
    assert_eq!(
        build_request_url(&bare, "deepseek-v4.1-flash", false)?,
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    );
    assert_eq!(
        models_list_url(&bare)?,
        "https://opencode.ai/inference/go/openai/v1/models"
    );
    let explicit = profile(
        AiProtocol::OpenAiChat,
        "https://opencode.ai/inference/go/openai/v1",
    );
    assert_eq!(
        build_request_url(&explicit, "deepseek-v4.1-flash", false)?,
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    );
    let v1_short = profile(
        AiProtocol::OpenAiChat,
        "https://opencode.ai/inference/go/v1",
    );
    assert_eq!(
        build_request_url(&v1_short, "deepseek-v4.1-flash", false)?,
        "https://opencode.ai/inference/go/v1/chat/completions"
    );
    let anthropic = profile(
        AiProtocol::AnthropicMessages,
        "https://opencode.ai/inference/go",
    );
    assert_eq!(
        build_request_url(&anthropic, "claude-haiku-5.5", false)?,
        "https://opencode.ai/inference/go/anthropic/v1/messages"
    );
    assert!(url_is_opencode(
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    ));
    assert!(!url_is_opencode(
        "https://api.openai.com/v1/chat/completions"
    ));
    Ok(())
}
