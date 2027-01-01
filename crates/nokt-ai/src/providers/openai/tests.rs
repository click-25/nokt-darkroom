use super::*;
use crate::config::{AiAuthKind, AiEndpointMode, AiProfile, AiProtocol};
use crate::providers::tests::{ScriptedTransport, test_call};
use crate::transport::HttpResponse;
use std::sync::Arc;

fn profile(protocol: AiProtocol) -> AiProfile {
    AiProfile {
        id: "p".into(),
        name: "OpenAI".into(),
        protocol,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.example.com/v1".into(),
        auth: AiAuthKind::Bearer,
        ..AiProfile::default()
    }
}

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
    }
}

fn no_cancel() -> Arc<dyn Fn() -> bool + Send + Sync> {
    Arc::new(|| false)
}

#[test]
fn chat_builds_multimodal_body_and_parses_tool_call() -> Result<(), AiError> {
    let transport = ScriptedTransport::new(vec![Ok(response(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"type":"function","function":{"name":"nokt_grade","arguments":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#,
    ))]);
    let profile = profile(AiProtocol::OpenAiChat);
    let cancel = no_cancel();
    let mut delta = |_t: &str| {};
    let mut call = test_call(
        &profile,
        &transport,
        &cancel,
        false,
        &mut delta,
        Some(b"jpegdata"),
    );
    call.history = &[];
    let reply = execute_chat(&mut call)?;
    assert!(reply.from_tool);
    assert!(reply.text.contains("\"version\":1"));
    assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(15));
    let requests = transport
        .requests
        .lock()
        .map_err(|_| AiError::Io("lock".into()))?;
    let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
        .map_err(|_| AiError::InvalidJson("request".into()))?;
    assert_eq!(body["stream"], false);
    assert_eq!(body["response_format"]["type"], "json_schema");
    let messages = body["messages"]
        .as_array()
        .ok_or(AiError::Config("messages".into()))?;
    let user = messages.last().ok_or(AiError::Config("user".into()))?;
    let parts = user["content"]
        .as_array()
        .ok_or(AiError::Config("parts".into()))?;
    assert!(parts.iter().any(|p| p["type"] == "image_url"));
    assert!(parts.iter().any(|p| p["type"] == "text"));
    assert_eq!(
        requests[0].url,
        "https://api.example.com/v1/chat/completions"
    );
    Ok(())
}

#[test]
fn chat_streams_sse_across_chunks_and_ignores_done() -> Result<(), AiError> {
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"version\\\":1\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\",\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: sse.as_bytes().to_vec(),
    })]);
    let profile = profile(AiProtocol::OpenAiChat);
    let cancel = no_cancel();
    let mut streamed = String::new();
    let mut on_delta = |text: &str| streamed.push_str(text);
    let mut call = test_call(&profile, &transport, &cancel, true, &mut on_delta, None);
    let reply = execute_chat(&mut call)?;
    assert_eq!(
        reply.text,
        "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
    );
    assert_eq!(streamed, reply.text);
    Ok(())
}

#[test]
fn chat_rejects_truncation_refusal_and_multiple_tool_calls() -> Result<(), AiError> {
    for body in [
        r#"{"choices":[{"message":{"content":"x"},"finish_reason":"length"}]}"#,
        r#"{"choices":[{"message":{"refusal":"no"},"finish_reason":"stop"}]}"#,
        r#"{"choices":[{"message":{"tool_calls":[{"function":{"arguments":"{}"}},{"function":{"arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
    ] {
        let result = parse_chat_reply(&parse_json_bytes(body.as_bytes())?);
        assert!(result.is_err(), "body should fail: {body}");
    }
    Ok(())
}

#[test]
fn responses_builds_store_false_and_parses_completed_sse() -> Result<(), AiError> {
    let completed = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"{\\\"version\\\":1,\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"{\\\"version\\\":1,\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"}]}],\"usage\":{\"input_tokens\":3,\"output_tokens\":4,\"total_tokens\":7}}}\n\n";
    let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: completed.as_bytes().to_vec(),
    })]);
    let profile = profile(AiProtocol::OpenAiResponses);
    let cancel = no_cancel();
    let mut streamed = String::new();
    let mut on_delta = |text: &str| streamed.push_str(text);
    let mut call = test_call(&profile, &transport, &cancel, true, &mut on_delta, None);
    let reply = execute_responses(&mut call)?;
    assert!(!reply.from_tool);
    assert_eq!(
        reply.text,
        "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
    );
    assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(7));
    assert_eq!(streamed, "{\"version\":1,");
    let requests = transport
        .requests
        .lock()
        .map_err(|_| AiError::Io("lock".into()))?;
    let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
        .map_err(|_| AiError::InvalidJson("request".into()))?;
    assert_eq!(body["store"], false);
    assert_eq!(body["text"]["format"]["type"], "json_schema");
    assert_eq!(requests[0].url, "https://api.example.com/v1/responses");
    Ok(())
}

#[test]
fn responses_incomplete_and_error_events_surface_typed_errors() -> Result<(), AiError> {
    let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: b"event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n".to_vec(),
    })]);
    let profile = profile(AiProtocol::OpenAiResponses);
    let cancel = no_cancel();
    let mut delta = |_t: &str| {};
    let mut call = test_call(&profile, &transport, &cancel, true, &mut delta, None);
    assert!(matches!(
        execute_responses(&mut call),
        Err(AiError::Truncated(_))
    ));

    let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: b"data: {\"type\":\"error\",\"error\":{\"message\":\"boom\"}}\n\n".to_vec(),
    })]);
    let cancel = no_cancel();
    let mut delta2 = |_t: &str| {};
    let mut call = test_call(&profile, &transport, &cancel, true, &mut delta2, None);
    assert!(execute_responses(&mut call).is_err());
    Ok(())
}
