use super::*;
use crate::transport::{HttpRequest, HttpResponse};
use std::sync::Mutex;

pub(crate) struct ScriptedTransport {
    pub responses: Mutex<Vec<Result<HttpResponse, AiError>>>,
    pub requests: Mutex<Vec<HttpRequest>>,
}

impl ScriptedTransport {
    pub(crate) fn new(responses: Vec<Result<HttpResponse, AiError>>) -> Self {
        Self {
            responses: Mutex::new(responses),
            requests: Mutex::new(Vec::new()),
        }
    }
}

impl HttpTransport for ScriptedTransport {
    fn execute(
        &self,
        request: &HttpRequest,
        cancel: &CancelFn,
        on_chunk: &mut dyn FnMut(&[u8]),
    ) -> Result<HttpResponse, AiError> {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request.clone());
        }
        let mut responses = self
            .responses
            .lock()
            .map_err(|_| AiError::Io("script lock".into()))?;
        if responses.is_empty() {
            return Err(AiError::Io("script exhausted".into()));
        }
        let response = responses.remove(0)?;
        if (200..300).contains(&response.status) {
            for chunk in response.body.chunks(7) {
                on_chunk(chunk);
            }
        }
        Ok(response)
    }
}

pub(crate) fn test_call<'a>(
    profile: &'a AiProfile,
    transport: &'a dyn HttpTransport,
    cancel: &'a CancelFn,
    streaming: bool,
    delta: &'a mut dyn FnMut(&str),
    image: Option<&'a [u8]>,
) -> ProviderCall<'a> {
    ProviderCall {
        profile,
        model_id: "model-1",
        auth: Some(("Authorization".into(), "Bearer test".into())),
        session_id: None,
        system: "system",
        user: "user",
        history: &[],
        image_jpeg: image,
        output_mode: AiOutputMode::NativeStrictSchema,
        streaming,
        timeout: Duration::from_secs(5),
        transport,
        cancel,
        on_text_delta: delta,
    }
}

#[test]
fn error_status_mapping_and_format_rejection_detection() {
    assert!(matches!(ensure_success(200, b"{}"), Ok(())));
    assert_eq!(ensure_success(401, b""), Err(AiError::Auth { status: 401 }));
    assert_eq!(
        ensure_success(429, b""),
        Err(AiError::RateLimited { status: 429 })
    );
    assert!(matches!(
        ensure_success(
            400,
            b"{\"error\":{\"message\":\"response_format json_schema is not supported\"}}"
        ),
        Err(AiError::FormatRejected(_))
    ));
    let other = ensure_success(500, b"secret server stack trace").err();
    assert!(matches!(other, Some(AiError::Http { status: 500, .. })));
    if let Some(AiError::Http { message, .. }) = other {
        assert!(!message.contains("secret"));
    }
    let missing_session = ensure_success(
        400,
        b"{\"type\":\"error\",\"error\":{\"type\":\"MissingSessionID\",\"message\":\"secret raw text\"}}",
    )
    .err();
    assert!(matches!(
        missing_session,
        Some(AiError::Http { status: 400, ref message })
            if message.contains("x-opencode-session") && !message.contains("secret")
    ));
}

#[test]
fn opencode_requests_attach_session_header_only_for_opencode_hosts() -> Result<(), AiError> {
    let ok_body = r#"{"choices":[{"message":{"content":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"},"finish_reason":"stop"}]}"#;
    let transport = ScriptedTransport::new(vec![
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: ok_body.as_bytes().to_vec(),
        }),
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: ok_body.as_bytes().to_vec(),
        }),
    ]);
    let cancel: CancelFn = std::sync::Arc::new(|| false);
    let mut delta = |_text: &str| {};

    let opencode_profile = AiProfile {
        protocol: AiProtocol::OpenAiChat,
        base_url: "https://opencode.ai/inference/go".into(),
        ..AiProfile::default()
    };
    let mut opencode_call = test_call(
        &opencode_profile,
        &transport,
        &cancel,
        false,
        &mut delta,
        None,
    );
    opencode_call.session_id = Some("ses_nokt_conv_1");
    let _ = execute(&mut opencode_call)?;

    let other_profile = AiProfile {
        protocol: AiProtocol::OpenAiChat,
        base_url: "https://api.example.com/v1".into(),
        ..AiProfile::default()
    };
    let mut other_call = test_call(&other_profile, &transport, &cancel, false, &mut delta, None);
    other_call.session_id = Some("ses_nokt_conv_1");
    let _ = execute(&mut other_call)?;

    let requests = transport
        .requests
        .lock()
        .map_err(|_| AiError::Io("lock".into()))?;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].url,
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    );
    assert!(
        requests[0].headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("x-opencode-session") && v == "ses_nokt_conv_1"
        })
    );
    assert!(
        !requests[1]
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-opencode-session"))
    );
    Ok(())
}

#[test]
fn model_list_parser_handles_protocol_shapes() -> Result<(), AiError> {
    let openai = serde_json::json!({"data":[{"id":"a"},{"id":"b"},{"id":"a"}]});
    assert_eq!(
        discovery::parse_model_list(&openai, AiProtocol::OpenAiChat)?,
        vec!["a", "b"]
    );
    let gemini =
        serde_json::json!({"models":[{"name":"models/gemini-x"},{"name":"models/gemini-y"}]});
    assert_eq!(
        discovery::parse_model_list(&gemini, AiProtocol::GeminiDeveloper)?,
        vec!["gemini-x", "gemini-y"]
    );
    let ollama = serde_json::json!({"models":[{"name":"llava"},{"name":"qwen"}]});
    assert_eq!(
        discovery::parse_model_list(&ollama, AiProtocol::OllamaNative)?,
        vec!["llava", "qwen"]
    );
    Ok(())
}
