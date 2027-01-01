//! Gemini Developer API and Vertex AI Gemini adapters (shared content protocol).

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::{gemini_schema, portable_patch_schema};
use crate::providers::sse::SseEvent;
use crate::providers::{
    ProviderCall, ProviderReply, SseStreamParser, UsageInfo, b64, call_url, execute_protocol,
    parse_json_bytes,
};

fn build_body(
    call: &ProviderCall<'_>,
    mode: AiOutputMode,
    streaming: bool,
) -> Result<Value, AiError> {
    let mut contents = Vec::new();
    for turn in call.history {
        contents.push(json!({"role": "user", "parts": [{"text": turn.user}]}));
        contents.push(json!({"role": "model", "parts": [{"text": turn.assistant}]}));
    }
    let mut parts = Vec::new();
    if let Some(jpeg) = call.image_jpeg {
        parts.push(json!({
            "inlineData": {
                "mimeType": "image/jpeg",
                "data": b64(jpeg)
            }
        }));
    }
    parts.push(json!({"text": call.user}));
    contents.push(json!({"role": "user", "parts": parts}));
    let system = if mode == AiOutputMode::StructuredTool {
        format!(
            "{}\nCall the provided nokt_grade tool for the JSON contract.",
            call.system
        )
    } else {
        call.system.to_owned()
    };
    let mut body = json!({
        "systemInstruction": {"parts": [{"text": system}]},
        "contents": contents
    });
    match mode {
        AiOutputMode::NativeStrictSchema => {
            body["generationConfig"] = json!({
                "responseMimeType": "application/json",
                "responseSchema": gemini_schema()
            });
        }
        AiOutputMode::StructuredTool => {
            body["tools"] = json!([{
                "functionDeclarations": [{
                    "name": "nokt_grade",
                    "description": "Return the Nokt grading contract object with version, explanation, and sparse patch.",
                    "parameters": portable_patch_schema()
                }]
            }]);
            body["toolConfig"] = json!({
                "functionCallingConfig": {
                    "mode": "ANY",
                    "allowedFunctionNames": ["nokt_grade"]
                }
            });
        }
        AiOutputMode::JsonMode => {
            body["generationConfig"] = json!({"responseMimeType": "application/json"});
        }
        AiOutputMode::Auto | AiOutputMode::PlainJsonText => {}
    }
    let _ = streaming;
    Ok(body)
}

fn usage_from(value: Option<&Value>) -> Option<UsageInfo> {
    let map = value?.as_object()?;
    let usage = UsageInfo {
        input_tokens: map.get("promptTokenCount").and_then(Value::as_u64),
        output_tokens: map.get("candidatesTokenCount").and_then(Value::as_u64),
        total_tokens: map.get("totalTokenCount").and_then(Value::as_u64),
    };
    (!usage.is_empty()).then_some(usage)
}

fn check_finish_reason(reason: Option<&str>) -> Result<(), AiError> {
    match reason {
        None | Some("STOP") | Some("FINISH_REASON_UNSPECIFIED") => Ok(()),
        Some("MAX_TOKENS") => Err(AiError::Truncated(
            "model stopped at the output token limit".into(),
        )),
        Some("SAFETY")
        | Some("RECITATION")
        | Some("BLOCKLIST")
        | Some("PROHIBITED_CONTENT")
        | Some("SPII")
        | Some("IMAGE_SAFETY") => Err(AiError::Refused(
            "blocked by the provider's safety policy".into(),
        )),
        Some("MALFORMED_FUNCTION_CALL") => Err(AiError::Protocol(
            "provider could not produce a valid function call".into(),
        )),
        Some(_) => Err(AiError::Protocol(
            "provider ended generation with an error finish reason".into(),
        )),
    }
}

fn parse_value(value: &Value) -> Result<ProviderReply, AiError> {
    if value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    if let Some(block) = value
        .get("promptFeedback")
        .and_then(|f| f.get("blockReason"))
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty() && *reason != "BLOCKED_REASON_UNSPECIFIED")
    {
        let _ = block;
        return Err(AiError::Refused(
            "request was blocked by the provider's safety policy".into(),
        ));
    }
    let Some(candidate) = value
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return Err(AiError::Refused(
            "provider returned no candidate content".into(),
        ));
    };
    let finish_reason = candidate.get("finishReason").and_then(Value::as_str);
    check_finish_reason(finish_reason)?;
    let mut content = String::new();
    let mut tool_calls = 0_usize;
    let mut tool_args = String::new();
    if let Some(parts) = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
    {
        for part in parts {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                content.push_str(text);
            }
            if let Some(call) = part.get("functionCall") {
                tool_calls += 1;
                let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
                if name != "nokt_grade" {
                    return Err(AiError::Protocol("unexpected tool call".into()));
                }
                if let Some(args) = call.get("args") {
                    tool_args = match args {
                        Value::String(text) => text.clone(),
                        other => serde_json::to_string(other).unwrap_or_default(),
                    };
                }
            }
        }
    }
    if tool_calls > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    let usage = usage_from(value.get("usageMetadata"));
    if tool_calls == 1 && !tool_args.trim().is_empty() {
        return Ok(ProviderReply {
            text: tool_args,
            from_tool: true,
            usage,
            finish_reason: finish_reason.map(str::to_owned),
        });
    }
    if content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: content,
        from_tool: false,
        usage,
        finish_reason: finish_reason.map(str::to_owned),
    })
}

fn parse_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    let value = parse_json_bytes(body)?;
    parse_value(&value)
}

#[derive(Default)]
struct State {
    content: String,
    finish_reason: Option<String>,
    usage: Option<UsageInfo>,
    tool_calls: usize,
    tool_args: String,
    blocked: bool,
}

fn step(state: &mut State, event: &SseEvent) -> Result<Vec<String>, AiError> {
    let data = event.data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(data)
        .map_err(|_| AiError::InvalidJson("stream event was not valid JSON".into()))?;
    if value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(AiError::Protocol("provider stream error".into()));
    }
    if value
        .get("promptFeedback")
        .and_then(|f| f.get("blockReason"))
        .and_then(Value::as_str)
        .is_some_and(|r| !r.is_empty() && r != "BLOCKED_REASON_UNSPECIFIED")
    {
        state.blocked = true;
    }
    if let Some(usage) = usage_from(value.get("usageMetadata")) {
        state.usage = Some(usage);
    }
    let mut deltas = Vec::new();
    if let Some(candidate) = value
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str) {
            state.finish_reason = Some(reason.to_owned());
        }
        if let Some(parts) = candidate
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(text) = part.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    state.content.push_str(text);
                    deltas.push(text.to_owned());
                }
                if let Some(call) = part.get("functionCall") {
                    state.tool_calls += 1;
                    let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
                    if name != "nokt_grade" {
                        return Err(AiError::Protocol("unexpected tool call".into()));
                    }
                    if let Some(args) = call.get("args") {
                        state.tool_args = match args {
                            Value::String(text) => text.clone(),
                            other => serde_json::to_string(other).unwrap_or_default(),
                        };
                    }
                }
            }
        }
    }
    Ok(deltas)
}

fn finish(state: State) -> Result<ProviderReply, AiError> {
    if state.blocked {
        return Err(AiError::Refused(
            "request was blocked by the provider's safety policy".into(),
        ));
    }
    check_finish_reason(state.finish_reason.as_deref())?;
    if state.tool_calls > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    if state.tool_calls == 1 && !state.tool_args.trim().is_empty() {
        return Ok(ProviderReply {
            text: state.tool_args,
            from_tool: true,
            usage: state.usage,
            finish_reason: state.finish_reason,
        });
    }
    if state.content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: state.content,
        from_tool: false,
        usage: state.usage,
        finish_reason: state.finish_reason,
    })
}

/// Executes a Gemini Developer or Vertex AI Gemini request.
pub(crate) fn execute(call: &mut ProviderCall<'_>, vertex: bool) -> Result<ProviderReply, AiError> {
    if vertex && call.image_jpeg.is_some() {
        // Vertex image bytes use the same inlineData encoding; route/auth handled by URL + header.
    }
    let url = call_url(call)?;
    let mode = call.output_mode;
    let body = build_body(call, mode, call.streaming)?;
    let parser = Box::new(SseStreamParser::new(
        State::default(),
        step,
        |state, _raw| finish(state),
        parse_full,
    ));
    execute_protocol(call, url, Vec::new(), body, parser)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AiAuthKind, AiEndpointMode, AiProfile, AiProtocol};
    use crate::providers::tests::{ScriptedTransport, test_call};
    use crate::transport::HttpResponse;
    use std::sync::Arc;

    fn profile(protocol: AiProtocol) -> AiProfile {
        AiProfile {
            id: "p".into(),
            protocol,
            endpoint_mode: AiEndpointMode::BaseUrl,
            base_url: "https://generativelanguage.googleapis.com".into(),
            auth: AiAuthKind::XGoogApiKey,
            ..AiProfile::default()
        }
    }

    #[test]
    fn gemini_builds_body_and_ignores_thought_parts() -> Result<(), AiError> {
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: br#"{"candidates":[{"content":{"parts":[{"text":"thinking...","thought":true},{"text":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":9,"candidatesTokenCount":4,"totalTokenCount":13}}"#.to_vec(),
        })]);
        let p = profile(AiProtocol::GeminiDeveloper);
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, false, &mut delta, Some(b"jpeg"));
        call.auth = Some(("x-goog-api-key".into(), "secret".into()));
        let reply = execute(&mut call, false)?;
        assert_eq!(
            reply.text,
            "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
        );
        assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(13));
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(
            requests[0].url,
            "https://generativelanguage.googleapis.com/v1beta/models/model-1:generateContent"
        );
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("request".into()))?;
        assert!(body["systemInstruction"]["parts"][0]["text"].is_string());
        let parts = body["contents"][0]["parts"]
            .as_array()
            .ok_or(AiError::Config("parts".into()))?;
        assert_eq!(parts[0]["inlineData"]["mimeType"], "image/jpeg");
        assert_eq!(parts[1]["text"], "user");
        assert_eq!(
            body["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert!(body["generationConfig"]["responseSchema"].is_object());
        Ok(())
    }

    #[test]
    fn gemini_streams_sse_and_handles_safety_block() -> Result<(), AiError> {
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"version\\\":1,\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"totalTokenCount\":6}}\n\n"
        );
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: sse.as_bytes().to_vec(),
        })]);
        let p = profile(AiProtocol::GeminiDeveloper);
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut streamed = String::new();
        let mut delta = |t: &str| streamed.push_str(t);
        let mut call = test_call(&p, &transport, &cancel, true, &mut delta, None);
        let reply = execute(&mut call, false)?;
        assert_eq!(
            reply.text,
            "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
        );
        assert_eq!(streamed, reply.text);
        assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(6));

        let blocked = br#"{"promptFeedback":{"blockReason":"SAFETY"}}"#;
        assert!(matches!(parse_full(blocked), Err(AiError::Refused(_))));
        let maxed =
            br#"{"candidates":[{"content":{"parts":[{"text":"x"}]},"finishReason":"MAX_TOKENS"}]}"#;
        assert!(matches!(parse_full(maxed), Err(AiError::Truncated(_))));
        Ok(())
    }

    #[test]
    fn vertex_uses_project_region_path_and_streaming_query() -> Result<(), AiError> {
        let mut p = profile(AiProtocol::VertexAiGemini);
        p.base_url = "https://us-central1-aiplatform.googleapis.com".into();
        p.auth = AiAuthKind::Bearer;
        p.route.vertex_project = "proj".into();
        p.route.vertex_region = "us-central1".into();
        p.route.vertex_publisher = "google".into();
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{}\"}]},\"finishReason\":\"STOP\"}]}\n\n".to_vec(),
        })]);
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, true, &mut delta, None);
        let reply = execute(&mut call, true)?;
        assert_eq!(reply.text, "{}");
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(
            requests[0].url,
            "https://us-central1-aiplatform.googleapis.com/v1/projects/proj/locations/us-central1/publishers/google/models/model-1:streamGenerateContent?alt=sse"
        );
        Ok(())
    }
}
