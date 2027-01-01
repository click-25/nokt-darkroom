//! Anthropic Messages adapter (`POST /v1/messages`).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::{openai_strict_schema, portable_patch_schema};
use crate::providers::sse::SseEvent;
use crate::providers::{
    ProviderCall, ProviderReply, SseStreamParser, UsageInfo, b64, call_url, execute_protocol,
    parse_json_bytes,
};

const ANTHROPIC_VERSION: &str = "2023-06-01";

fn build_system(call: &ProviderCall<'_>, mode: AiOutputMode) -> String {
    if mode == AiOutputMode::StructuredTool {
        format!(
            "{}\nUse the provided nokt_grade tool for the JSON contract.",
            call.system
        )
    } else {
        call.system.to_owned()
    }
}

fn build_body(
    call: &ProviderCall<'_>,
    mode: AiOutputMode,
    streaming: bool,
) -> Result<Value, AiError> {
    let mut messages = Vec::new();
    for turn in call.history {
        messages.push(json!({"role": "user", "content": turn.user}));
        messages.push(json!({"role": "assistant", "content": turn.assistant}));
    }
    let mut current = Vec::new();
    if let Some(jpeg) = call.image_jpeg {
        current.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": "image/jpeg",
                "data": b64(jpeg)
            }
        }));
    }
    current.push(json!({"type": "text", "text": call.user}));
    messages.push(json!({"role": "user", "content": current}));
    let mut body = json!({
        "model": call.model_id,
        "max_tokens": 4096,
        "system": build_system(call, mode),
        "messages": messages,
        "stream": streaming
    });
    match mode {
        AiOutputMode::NativeStrictSchema => {
            body["output_config"] = json!({
                "format": {
                    "type": "json_schema",
                    "schema": openai_strict_schema()
                }
            });
        }
        AiOutputMode::StructuredTool => {
            body["tools"] = json!([{
                "name": "nokt_grade",
                "description": "Return the Nokt grading contract object with version, explanation, and sparse patch.",
                "input_schema": portable_patch_schema()
            }]);
            body["tool_choice"] = json!({"type": "tool", "name": "nokt_grade"});
        }
        _ => {}
    }
    Ok(body)
}

fn usage_from(value: &Value) -> Option<UsageInfo> {
    let map = value.as_object()?;
    let input = map.get("input_tokens").and_then(Value::as_u64);
    let output = map.get("output_tokens").and_then(Value::as_u64);
    let usage = UsageInfo {
        input_tokens: input,
        output_tokens: output,
        total_tokens: None,
    };
    (!usage.is_empty()).then_some(usage)
}

fn check_stop_reason(reason: Option<&str>) -> Result<(), AiError> {
    match reason {
        Some("max_tokens") | Some("model_context_window_exceeded") => Err(AiError::Truncated(
            "model stopped at the output token limit".into(),
        )),
        Some("refusal") => Err(AiError::Refused("model refused the request".into())),
        Some("error") | Some("pause_turn") => Err(AiError::Protocol(
            "provider did not complete the response".into(),
        )),
        _ => Ok(()),
    }
}

fn parse_value(value: &Value) -> Result<ProviderReply, AiError> {
    if value.get("error").is_some_and(|err| !err.is_null())
        || value.get("type") == Some(&json!("error"))
    {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let stop_reason = value.get("stop_reason").and_then(Value::as_str);
    check_stop_reason(stop_reason)?;
    let mut content = String::new();
    let mut tool_input: Option<String> = None;
    let mut tool_count = 0_usize;
    if let Some(blocks) = value.get("content").and_then(Value::as_array) {
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        content.push_str(text);
                    }
                }
                Some("tool_use") => {
                    tool_count += 1;
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if name != "nokt_grade" {
                        return Err(AiError::Protocol("unexpected tool call".into()));
                    }
                    if let Some(input) = block.get("input") {
                        tool_input = Some(match input {
                            Value::String(text) => text.clone(),
                            other => serde_json::to_string(other).unwrap_or_default(),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    if tool_count > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    let usage = usage_from(value.get("usage").unwrap_or(&Value::Null));
    if let Some(tool) = tool_input
        && !tool.trim().is_empty()
    {
        return Ok(ProviderReply {
            text: tool,
            from_tool: true,
            usage,
            finish_reason: stop_reason.map(str::to_owned),
        });
    }
    if content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: content,
        from_tool: false,
        usage,
        finish_reason: stop_reason.map(str::to_owned),
    })
}

fn parse_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    parse_value(&parse_json_bytes(body)?)
}

#[derive(Default)]
struct State {
    content: String,
    tool_names: BTreeMap<u64, String>,
    tool_json: BTreeMap<u64, String>,
    stop_reason: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

fn step(state: &mut State, event: &SseEvent) -> Result<Vec<String>, AiError> {
    let data = event.data.trim();
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(data)
        .map_err(|_| AiError::InvalidJson("stream event was not valid JSON".into()))?;
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .or(event.event.as_deref())
        .unwrap_or_default();
    let mut deltas = Vec::new();
    match kind {
        "message_start" => {
            if let Some(usage) = value.get("message").and_then(|m| m.get("usage")) {
                state.input_tokens = usage.get("input_tokens").and_then(Value::as_u64);
                state.output_tokens = usage.get("output_tokens").and_then(Value::as_u64);
            }
        }
        "content_block_start" => {
            if let Some(block) = value.get("content_block")
                && block.get("type").and_then(Value::as_str) == Some("tool_use")
            {
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if name != "nokt_grade" {
                    return Err(AiError::Protocol("unexpected tool call".into()));
                }
                state.tool_names.insert(index, name);
                state.tool_json.entry(index).or_default();
            }
        }
        "content_block_delta" => {
            let index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
            if let Some(delta) = value.get("delta") {
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            state.content.push_str(text);
                            deltas.push(text.to_owned());
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(part) = delta.get("partial_json").and_then(Value::as_str) {
                            state.tool_json.entry(index).or_default().push_str(part);
                        }
                    }
                    _ => {}
                }
            }
        }
        "message_delta" => {
            if let Some(reason) = value
                .get("delta")
                .and_then(|d| d.get("stop_reason"))
                .and_then(Value::as_str)
            {
                state.stop_reason = Some(reason.to_owned());
            }
            if let Some(usage) = value.get("usage") {
                if let Some(out) = usage.get("output_tokens").and_then(Value::as_u64) {
                    state.output_tokens = Some(out);
                }
                if let Some(input) = usage.get("input_tokens").and_then(Value::as_u64) {
                    state.input_tokens = Some(input);
                }
            }
        }
        "error" => {
            return Err(AiError::Protocol("provider stream error".into()));
        }
        "message_stop" | "ping" => {}
        _ => {}
    }
    Ok(deltas)
}

fn finish(state: State) -> Result<ProviderReply, AiError> {
    check_stop_reason(state.stop_reason.as_deref())?;
    if state.tool_names.len() > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    let usage = UsageInfo {
        input_tokens: state.input_tokens,
        output_tokens: state.output_tokens,
        total_tokens: None,
    };
    let usage = (!usage.is_empty()).then_some(usage);
    if let Some(tool) = state.tool_json.values().next()
        && !tool.trim().is_empty()
    {
        return Ok(ProviderReply {
            text: tool.clone(),
            from_tool: true,
            usage,
            finish_reason: state.stop_reason,
        });
    }
    if state.content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: state.content,
        from_tool: false,
        usage,
        finish_reason: state.stop_reason,
    })
}

/// Executes an Anthropic Messages request.
pub(crate) fn execute(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let mode = call.output_mode;
    let body = build_body(call, mode, call.streaming)?;
    let headers = vec![("anthropic-version".into(), ANTHROPIC_VERSION.to_owned())];
    let parser = Box::new(SseStreamParser::new(
        State::default(),
        step,
        |state, _raw| finish(state),
        parse_full,
    ));
    execute_protocol(call, url, headers, body, parser)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AiAuthKind, AiEndpointMode, AiProfile, AiProtocol};
    use crate::providers::tests::{ScriptedTransport, test_call};
    use crate::transport::HttpResponse;
    use std::sync::Arc;

    fn profile() -> AiProfile {
        AiProfile {
            id: "p".into(),
            protocol: AiProtocol::AnthropicMessages,
            endpoint_mode: AiEndpointMode::BaseUrl,
            base_url: "https://api.anthropic.com".into(),
            auth: AiAuthKind::XApiKey,
            ..AiProfile::default()
        }
    }

    #[test]
    fn anthropic_builds_required_headers_system_and_image_block() -> Result<(), AiError> {
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: br#"{"content":[{"type":"text","text":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"}],"stop_reason":"end_turn","usage":{"input_tokens":12,"output_tokens":8}}"#.to_vec(),
        })]);
        let p = profile();
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, false, &mut delta, Some(b"jpeg"));
        call.auth = Some(("x-api-key".into(), "secret".into()));
        let reply = execute(&mut call)?;
        assert!(reply.text.contains("\"version\":1"));
        assert_eq!(reply.usage.and_then(|u| u.input_tokens), Some(12));
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(requests[0].url, "https://api.anthropic.com/v1/messages");
        assert!(
            requests[0]
                .headers
                .iter()
                .any(|(k, v)| k == "anthropic-version" && v == ANTHROPIC_VERSION)
        );
        assert!(
            requests[0]
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("x-api-key"))
        );
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("request".into()))?;
        assert_eq!(body["max_tokens"], 4096);
        assert!(body["system"].as_str().is_some());
        let content = body["messages"][0]["content"]
            .as_array()
            .ok_or(AiError::Config("blocks".into()))?;
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["media_type"], "image/jpeg");
        assert_eq!(content[1]["type"], "text");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        Ok(())
    }

    #[test]
    fn anthropic_streams_text_and_tool_use_and_rejects_truncation() -> Result<(), AiError> {
        let sse = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"name\":\"nokt_grade\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"version\\\":1,\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"explanation\\\":\\\"ok\\\",\\\"patch\\\":null}\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":4}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        );
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: sse.as_bytes().to_vec(),
        })]);
        let p = profile();
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, true, &mut delta, None);
        let reply = execute(&mut call)?;
        assert!(reply.from_tool);
        assert_eq!(
            reply.text,
            "{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"
        );
        assert_eq!(reply.usage.and_then(|u| u.output_tokens), Some(4));

        let truncated =
            br#"{"content":[{"type":"text","text":"partial"}],"stop_reason":"max_tokens"}"#;
        assert!(matches!(parse_full(truncated), Err(AiError::Truncated(_))));
        Ok(())
    }
}
