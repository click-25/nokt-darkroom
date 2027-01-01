//! Native local-service adapters: Ollama (`/api/chat`) and LM Studio (`/api/v1/chat`).

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::portable_patch_schema;
use crate::prompt::flatten_history_text;
use crate::providers::sse::SseEvent;
use crate::providers::{
    NdjsonStreamParser, ProviderCall, ProviderReply, SseStreamParser, UsageInfo, b64, call_url,
    execute_protocol, jpeg_data_url, parse_json_bytes,
};

// ---------------------------------------------------------------------------
// Ollama native
// ---------------------------------------------------------------------------

fn build_ollama_body(
    call: &ProviderCall<'_>,
    mode: AiOutputMode,
    streaming: bool,
) -> Result<Value, AiError> {
    let system = match mode {
        AiOutputMode::StructuredTool => {
            format!("{}\nReturn the JSON contract object directly.", call.system)
        }
        _ => call.system.to_owned(),
    };
    let mut messages = vec![json!({"role": "system", "content": system})];
    for turn in call.history {
        messages.push(json!({"role": "user", "content": turn.user}));
        messages.push(json!({"role": "assistant", "content": turn.assistant}));
    }
    let mut user = json!({"role": "user", "content": call.user});
    if let Some(jpeg) = call.image_jpeg {
        user["images"] = json!([b64(jpeg)]);
    }
    messages.push(user);
    let mut body = json!({
        "model": call.model_id,
        "messages": messages,
        "stream": streaming
    });
    match mode {
        AiOutputMode::NativeStrictSchema | AiOutputMode::StructuredTool => {
            body["format"] = portable_patch_schema();
        }
        AiOutputMode::JsonMode => {
            body["format"] = json!("json");
        }
        AiOutputMode::Auto | AiOutputMode::PlainJsonText => {}
    }
    Ok(body)
}

fn ollama_usage(input: Option<u64>, output: Option<u64>) -> Option<UsageInfo> {
    let total = match (input, output) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        _ => None,
    };
    let usage = UsageInfo {
        input_tokens: input,
        output_tokens: output,
        total_tokens: total,
    };
    (!usage.is_empty()).then_some(usage)
}

fn check_ollama_done(reason: Option<&str>) -> Result<(), AiError> {
    match reason {
        Some("length") => Err(AiError::Truncated(
            "model stopped at the output token limit".into(),
        )),
        Some("error") => Err(AiError::Protocol("provider reported an error".into())),
        _ => Ok(()),
    }
}

fn parse_ollama_value(value: &Value) -> Result<ProviderReply, AiError> {
    if value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let message = value.get("message");
    if message
        .and_then(|m| m.get("tool_calls"))
        .and_then(Value::as_array)
        .is_some_and(|calls| !calls.is_empty())
    {
        return Err(AiError::Protocol("unexpected tool call".into()));
    }
    let content = message
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let done = value.get("done").and_then(Value::as_bool).unwrap_or(false);
    let done_reason = value.get("done_reason").and_then(Value::as_str);
    if !done {
        return Err(AiError::Truncated(
            "provider response was incomplete".into(),
        ));
    }
    check_ollama_done(done_reason)?;
    let usage = ollama_usage(
        value.get("prompt_eval_count").and_then(Value::as_u64),
        value.get("eval_count").and_then(Value::as_u64),
    );
    if content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: content,
        from_tool: false,
        usage,
        finish_reason: done_reason.map(str::to_owned),
    })
}

fn parse_ollama_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    parse_ollama_value(&parse_json_bytes(body)?)
}

#[derive(Default)]
struct OllamaState {
    content: String,
    done: bool,
    done_reason: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

fn ollama_step(state: &mut OllamaState, line: &str) -> Result<Vec<String>, AiError> {
    let value: Value = serde_json::from_str(line)
        .map_err(|_| AiError::InvalidJson("stream line was not valid JSON".into()))?;
    if value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(AiError::Protocol("provider stream error".into()));
    }
    let mut deltas = Vec::new();
    if let Some(content) = value
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        && !content.is_empty()
    {
        state.content.push_str(content);
        deltas.push(content.to_owned());
    }
    if let Some(count) = value.get("prompt_eval_count").and_then(Value::as_u64) {
        state.input_tokens = Some(count);
    }
    if let Some(count) = value.get("eval_count").and_then(Value::as_u64) {
        state.output_tokens = Some(count);
    }
    if value.get("done").and_then(Value::as_bool) == Some(true) {
        state.done = true;
        state.done_reason = value
            .get("done_reason")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    Ok(deltas)
}

fn ollama_finish(state: OllamaState) -> Result<ProviderReply, AiError> {
    if !state.done {
        return Err(AiError::Truncated(
            "stream ended before the provider completed the response".into(),
        ));
    }
    check_ollama_done(state.done_reason.as_deref())?;
    if state.content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: state.content,
        from_tool: false,
        usage: ollama_usage(state.input_tokens, state.output_tokens),
        finish_reason: state.done_reason,
    })
}

/// Executes an Ollama native `/api/chat` request.
pub(crate) fn execute_ollama(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let mode = call.output_mode;
    let body = build_ollama_body(call, mode, call.streaming)?;
    let parser = Box::new(NdjsonStreamParser::new(
        OllamaState::default(),
        ollama_step,
        |state, _raw| ollama_finish(state),
        parse_ollama_full,
    ));
    execute_protocol(call, url, Vec::new(), body, parser)
}

// ---------------------------------------------------------------------------
// LM Studio native REST
// ---------------------------------------------------------------------------

fn build_lmstudio_body(call: &ProviderCall<'_>, streaming: bool) -> Result<Value, AiError> {
    let mut text = flatten_history_text(call.history);
    text.push_str(call.user);
    let mut input = vec![json!({"type": "text", "content": text})];
    if let Some(jpeg) = call.image_jpeg {
        input.push(json!({"type": "image", "data_url": jpeg_data_url(jpeg)}));
    }
    let system = format!(
        "{}\nReturn only the single JSON contract object (no markdown, no tools).",
        call.system
    );
    Ok(json!({
        "model": call.model_id,
        "input": input,
        "system_prompt": system,
        "stream": streaming,
        "store": false
    }))
}

fn extract_text_block(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(extract_text_block).collect(),
        Value::Object(map) => map
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| map.get("content").and_then(Value::as_str))
            .map(str::to_owned)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn lmstudio_usage(stats: Option<&Value>) -> Option<UsageInfo> {
    let map = stats?.as_object()?;
    let input = map.get("input_tokens").and_then(Value::as_u64);
    let output = map.get("total_output_tokens").and_then(Value::as_u64);
    let total = match (input, output) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        _ => map.get("total_tokens").and_then(Value::as_u64),
    };
    let usage = UsageInfo {
        input_tokens: input,
        output_tokens: output,
        total_tokens: total,
    };
    (!usage.is_empty()).then_some(usage)
}

fn parse_lmstudio_value(value: &Value) -> Result<ProviderReply, AiError> {
    if value.get("error").is_some_and(|e| !e.is_null())
        || value.get("type").and_then(Value::as_str) == Some("error")
    {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let mut content = String::new();
    if let Some(output) = value.get("output").and_then(Value::as_array) {
        for item in output {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(body) = item.get("content") {
                        content.push_str(&extract_text_block(body));
                    }
                }
                Some("reasoning") => {}
                Some("tool_call") | Some("invalid_tool_call") => {
                    return Err(AiError::Protocol("unexpected tool call".into()));
                }
                _ => {}
            }
        }
    }
    if content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: content,
        from_tool: false,
        usage: lmstudio_usage(value.get("stats")),
        finish_reason: None,
    })
}

fn parse_lmstudio_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    parse_lmstudio_value(&parse_json_bytes(body)?)
}

#[derive(Default)]
struct LmState {
    content: String,
    completed: Option<Result<ProviderReply, AiError>>,
}

fn lmstudio_step(state: &mut LmState, event: &SseEvent) -> Result<Vec<String>, AiError> {
    let data = event.data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(data)
        .map_err(|_| AiError::InvalidJson("stream event was not valid JSON".into()))?;
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .or(event.event.as_deref())
        .unwrap_or_default();
    match kind {
        "message.delta" => {
            let delta = value
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !delta.is_empty() {
                state.content.push_str(delta);
                return Ok(vec![delta.to_owned()]);
            }
        }
        "message.start" | "message.end" | "chat.start" => {}
        "reasoning.start" | "reasoning.delta" | "reasoning.end" => {}
        "model_load.start" | "model_load.progress" | "model_load.end" => {}
        "prompt_processing.start" | "prompt_processing.progress" | "prompt_processing.end" => {}
        "chat.end" => {
            if let Some(result) = value.get("result") {
                state.completed = Some(parse_lmstudio_value(result));
            } else {
                state.completed = Some(Err(AiError::Protocol(
                    "provider stream ended without a result".into(),
                )));
            }
        }
        "error" => {
            return Err(AiError::Protocol("provider stream error".into()));
        }
        "tool_call.start" | "tool_call.arguments" | "tool_call.success" | "tool_call.failure" => {
            return Err(AiError::Protocol("unexpected tool call".into()));
        }
        _ => {}
    }
    Ok(Vec::new())
}

fn lmstudio_finish(state: LmState) -> Result<ProviderReply, AiError> {
    if let Some(result) = state.completed {
        return result;
    }
    Err(AiError::Truncated(
        "stream ended before the provider completed the response".into(),
    ))
}

/// Executes an LM Studio native `/api/v1/chat` request with server-side storage disabled.
pub(crate) fn execute_lmstudio(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let body = build_lmstudio_body(call, call.streaming)?;
    let parser = Box::new(SseStreamParser::new(
        LmState::default(),
        lmstudio_step,
        |state, _raw| lmstudio_finish(state),
        parse_lmstudio_full,
    ));
    execute_protocol(call, url, Vec::new(), body, parser)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AiAuthKind, AiEndpointMode, AiProfile, AiProtocol};
    use crate::prompt::HistoryTurn;
    use crate::providers::tests::{ScriptedTransport, test_call};
    use crate::transport::HttpResponse;
    use std::sync::Arc;

    fn profile(protocol: AiProtocol) -> AiProfile {
        AiProfile {
            id: "p".into(),
            protocol,
            endpoint_mode: AiEndpointMode::BaseUrl,
            base_url: "http://127.0.0.1:11434".into(),
            auth: AiAuthKind::None,
            ..AiProfile::default()
        }
    }

    #[test]
    fn ollama_streams_ndjson_and_requires_done() -> Result<(), AiError> {
        let ndjson = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"{\\\"version\\\":1,\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":7,\"eval_count\":3}\n"
        );
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: ndjson.as_bytes().to_vec(),
        })]);
        let p = profile(AiProtocol::OllamaNative);
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut streamed = String::new();
        let mut delta = |t: &str| streamed.push_str(t);
        let mut call = test_call(&p, &transport, &cancel, true, &mut delta, Some(b"jpeg"));
        let reply = execute_ollama(&mut call)?;
        assert_eq!(
            reply.text,
            "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
        );
        assert_eq!(streamed, reply.text);
        assert_eq!(reply.usage.and_then(|u| u.input_tokens), Some(7));
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(requests[0].url, "http://127.0.0.1:11434/api/chat");
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("request".into()))?;
        assert_eq!(body["stream"], true);
        assert!(body["format"].is_object());
        assert_eq!(body["messages"][1]["images"][0], b64(b"jpeg"));
        Ok(())
    }

    #[test]
    fn ollama_non_stream_parse_and_truncation() -> Result<(), AiError> {
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: br#"{"message":{"role":"assistant","content":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"},"done":true,"done_reason":"stop"}"#.to_vec(),
        })]);
        let p = profile(AiProtocol::OllamaNative);
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, false, &mut delta, None);
        let reply = execute_ollama(&mut call)?;
        assert!(reply.text.contains("\"version\":1"));
        assert!(matches!(
            parse_ollama_full(br#"{"message":{"content":"x"},"done":true,"done_reason":"length"}"#),
            Err(AiError::Truncated(_))
        ));
        assert!(matches!(
            parse_ollama_full(br#"{"message":{"content":"x"},"done":false}"#),
            Err(AiError::Truncated(_))
        ));
        Ok(())
    }

    #[test]
    fn lmstudio_flattens_history_disables_store_and_parses_sse_events() -> Result<(), AiError> {
        let sse = concat!(
            "event: chat.start\ndata: {\"type\":\"chat.start\"}\n\n",
            "event: reasoning.delta\ndata: {\"type\":\"reasoning.delta\",\"content\":\"hidden\"}\n\n",
            "event: message.delta\ndata: {\"type\":\"message.delta\",\"content\":\"{\\\"version\\\":1,\"}\n\n",
            "event: message.delta\ndata: {\"type\":\"message.delta\",\"content\":\"\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"}\n\n",
            "event: chat.end\ndata: {\"type\":\"chat.end\",\"result\":{\"output\":[{\"type\":\"reasoning\",\"content\":\"ignored\"},{\"type\":\"message\",\"content\":\"{\\\"version\\\":1,\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"}],\"stats\":{\"input_tokens\":11,\"total_output_tokens\":6}}}\n\n"
        );
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: sse.as_bytes().to_vec(),
        })]);
        let mut p = profile(AiProtocol::LmStudioNative);
        p.base_url = "http://127.0.0.1:1234".into();
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let history = [HistoryTurn {
            user: "earlier question".into(),
            assistant: "earlier answer".into(),
        }];
        let mut streamed = String::new();
        let mut delta = |t: &str| streamed.push_str(t);
        let mut call = test_call(&p, &transport, &cancel, true, &mut delta, Some(b"jpeg"));
        call.history = &history;
        let reply = execute_lmstudio(&mut call)?;
        assert!(!reply.text.contains("hidden"));
        assert!(reply.text.contains("\"version\":1"));
        assert!(!streamed.contains("hidden"));
        assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(17));
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(requests[0].url, "http://127.0.0.1:1234/api/v1/chat");
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("request".into()))?;
        assert_eq!(body["store"], false);
        assert!(body["integrations"].is_null());
        let input = body["input"]
            .as_array()
            .ok_or(AiError::Config("input".into()))?;
        let text = input[0]["content"].as_str().unwrap_or_default();
        assert!(text.contains("earlier question"));
        assert!(text.contains("reference text only"));
        assert_eq!(input[1]["type"], "image");
        assert!(
            input[1]["data_url"]
                .as_str()
                .is_some_and(|u| u.starts_with("data:image/jpeg;base64,"))
        );
        Ok(())
    }

    #[test]
    fn lmstudio_stream_without_chat_end_is_truncated() {
        let mut state = LmState::default();
        let event = SseEvent {
            event: Some("message.delta".into()),
            data: "{\"type\":\"message.delta\",\"content\":\"partial\"}".into(),
        };
        let deltas = lmstudio_step(&mut state, &event);
        assert!(deltas.is_ok());
        assert!(matches!(lmstudio_finish(state), Err(AiError::Truncated(_))));
    }
}
