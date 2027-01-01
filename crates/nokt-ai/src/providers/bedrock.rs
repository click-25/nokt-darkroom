//! Amazon Bedrock Converse adapter (synchronous REST, Bedrock API Key Bearer auth).

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::portable_patch_schema;
use crate::providers::sse::SseEvent;
use crate::providers::{
    ProviderCall, ProviderReply, SseStreamParser, UsageInfo, b64, call_url, execute_protocol,
    parse_json_bytes,
};

fn build_body(call: &ProviderCall<'_>, mode: AiOutputMode) -> Result<Value, AiError> {
    let mut messages = Vec::new();
    for turn in call.history {
        messages.push(json!({"role": "user", "content": [{"text": turn.user}]}));
        messages.push(json!({"role": "assistant", "content": [{"text": turn.assistant}]}));
    }
    let mut content = Vec::new();
    if let Some(jpeg) = call.image_jpeg {
        content.push(json!({
            "image": {
                "format": "jpeg",
                "source": {"bytes": b64(jpeg)}
            }
        }));
    }
    content.push(json!({"text": call.user}));
    messages.push(json!({"role": "user", "content": content}));
    let system = if matches!(
        mode,
        AiOutputMode::NativeStrictSchema | AiOutputMode::StructuredTool
    ) {
        format!(
            "{}\nUse the provided nokt_grade tool for the JSON contract.",
            call.system
        )
    } else {
        call.system.to_owned()
    };
    let mut body = json!({
        "messages": messages,
        "system": [{"text": system}],
        "inferenceConfig": {"maxTokens": 4096}
    });
    if matches!(
        mode,
        AiOutputMode::NativeStrictSchema | AiOutputMode::StructuredTool
    ) {
        body["toolConfig"] = json!({
            "tools": [{
                "toolSpec": {
                    "name": "nokt_grade",
                    "description": "Return the Nokt grading contract object with version, explanation, and sparse patch.",
                    "inputSchema": {"json": portable_patch_schema()}
                }
            }],
            "toolChoice": {"tool": {"name": "nokt_grade"}}
        });
    }
    Ok(body)
}

fn usage_from(value: Option<&Value>) -> Option<UsageInfo> {
    let map = value?.as_object()?;
    let usage = UsageInfo {
        input_tokens: map.get("inputTokens").and_then(Value::as_u64),
        output_tokens: map.get("outputTokens").and_then(Value::as_u64),
        total_tokens: map.get("totalTokens").and_then(Value::as_u64),
    };
    (!usage.is_empty()).then_some(usage)
}

fn check_stop_reason(reason: Option<&str>) -> Result<(), AiError> {
    match reason {
        None | Some("end_turn") | Some("tool_use") | Some("stop_sequence") => Ok(()),
        Some("max_tokens") | Some("model_context_window_exceeded") => Err(AiError::Truncated(
            "model stopped at the output token limit".into(),
        )),
        Some("guardrail_intervened") | Some("content_filtered") => Err(AiError::Refused(
            "blocked by the provider's safety policy".into(),
        )),
        Some(_) => Err(AiError::Protocol(
            "provider ended generation with an error stop reason".into(),
        )),
    }
}

fn parse_value(value: &Value) -> Result<ProviderReply, AiError> {
    if value.get("error").is_some_and(|e| !e.is_null())
        || (value.get("message").is_some_and(|m| !m.is_null()) && value.get("output").is_none())
    {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let stop_reason = value.get("stopReason").and_then(Value::as_str);
    check_stop_reason(stop_reason)?;
    let mut content = String::new();
    let mut tool_calls = 0_usize;
    let mut tool_args = String::new();
    if let Some(blocks) = value
        .get("output")
        .and_then(|o| o.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    {
        for block in blocks {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                content.push_str(text);
            }
            if let Some(tool) = block.get("toolUse") {
                tool_calls += 1;
                let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
                if name != "nokt_grade" {
                    return Err(AiError::Protocol("unexpected tool call".into()));
                }
                if let Some(input) = tool.get("input") {
                    tool_args = match input {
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
    let usage = usage_from(value.get("usage"));
    if tool_calls == 1 && !tool_args.trim().is_empty() {
        return Ok(ProviderReply {
            text: tool_args,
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

fn unreachable_step(_state: &mut (), _event: &SseEvent) -> Result<Vec<String>, AiError> {
    Ok(Vec::new())
}

/// Executes a synchronous Bedrock Converse request.
pub(crate) fn execute(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let mode = if matches!(call.output_mode, AiOutputMode::NativeStrictSchema) {
        AiOutputMode::StructuredTool
    } else {
        call.output_mode
    };
    let body = build_body(call, mode)?;
    let parser = Box::new(SseStreamParser::new(
        (),
        unreachable_step,
        |(), raw| parse_full(raw),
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

    fn profile() -> AiProfile {
        AiProfile {
            id: "p".into(),
            protocol: AiProtocol::BedrockConverse,
            endpoint_mode: AiEndpointMode::BaseUrl,
            base_url: "https://bedrock-runtime.us-east-1.amazonaws.com".into(),
            auth: AiAuthKind::Bearer,
            ..AiProfile::default()
        }
    }

    #[test]
    fn bedrock_encodes_model_path_image_bytes_and_tool_schema() -> Result<(), AiError> {
        let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: br#"{"output":{"message":{"role":"assistant","content":[{"toolUse":{"name":"nokt_grade","input":{"version":1,"explanation":"ok","patch":null}}}]}},"stopReason":"tool_use","usage":{"inputTokens":5,"outputTokens":2,"totalTokens":7}}"#.to_vec(),
        })]);
        let p = profile();
        let cancel: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
        let mut delta = |_t: &str| {};
        let mut call = test_call(&p, &transport, &cancel, false, &mut delta, Some(b"jpeg"));
        call.model_id = "anthropic.claude:0";
        let reply = execute(&mut call)?;
        assert!(reply.from_tool);
        let parsed: Value =
            serde_json::from_str(&reply.text).map_err(|_| AiError::InvalidJson("reply".into()))?;
        assert_eq!(parsed["version"], 1);
        assert_eq!(parsed["explanation"], "ok");
        assert!(parsed["patch"].is_null());
        assert_eq!(reply.usage.and_then(|u| u.total_tokens), Some(7));
        let requests = transport
            .requests
            .lock()
            .map_err(|_| AiError::Io("lock".into()))?;
        assert_eq!(
            requests[0].url,
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/anthropic.claude%3A0/converse"
        );
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("request".into()))?;
        let content = body["messages"][0]["content"]
            .as_array()
            .ok_or(AiError::Config("content".into()))?;
        assert_eq!(content[0]["image"]["format"], "jpeg");
        assert_eq!(content[0]["image"]["source"]["bytes"], b64(b"jpeg"));
        assert_eq!(content[1]["text"], "user");
        assert_eq!(
            body["toolConfig"]["toolChoice"]["tool"]["name"],
            "nokt_grade"
        );
        assert!(body["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"].is_object());
        assert!(body["inferenceConfig"]["maxTokens"].is_number());
        Ok(())
    }

    #[test]
    fn bedrock_stop_reasons_and_text_output() -> Result<(), AiError> {
        let text = br#"{"output":{"message":{"content":[{"text":"{\"version\":1,\"explanation\":\"ok\",\"patch\":null}"}]}},"stopReason":"end_turn"}"#;
        let reply = parse_full(text)?;
        assert!(!reply.from_tool);
        assert!(reply.text.contains("\"version\":1"));
        assert!(matches!(
            parse_full(
                br#"{"output":{"message":{"content":[{"text":"x"}]}},"stopReason":"max_tokens"}"#
            ),
            Err(AiError::Truncated(_))
        ));
        assert!(matches!(
            parse_full(
                br#"{"output":{"message":{"content":[]}},"stopReason":"guardrail_intervened"}"#
            ),
            Err(AiError::Refused(_))
        ));
        Ok(())
    }
}
