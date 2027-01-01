//! OpenAI Responses API adapter (also reused by Azure v1 Responses routes).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::{openai_strict_schema, portable_patch_schema};
use crate::providers::sse::SseEvent;
use crate::providers::{
    ProviderCall, ProviderReply, SseStreamParser, call_url, execute_protocol, jpeg_data_url,
    parse_json_bytes,
};

use super::{has_error, usage_from};

fn build_responses_body(
    call: &ProviderCall<'_>,
    mode: AiOutputMode,
    streaming: bool,
) -> Result<Value, AiError> {
    let mut input = Vec::new();
    for turn in call.history {
        input.push(json!({"role": "user", "content": turn.user}));
        input.push(json!({"role": "assistant", "content": turn.assistant}));
    }
    let mut current = vec![json!({"type": "input_text", "text": call.user})];
    if let Some(jpeg) = call.image_jpeg {
        current.push(json!({"type": "input_image", "image_url": jpeg_data_url(jpeg)}));
    }
    input.push(json!({"role": "user", "content": current}));
    let instructions = if mode == AiOutputMode::StructuredTool {
        format!(
            "{}\nCall the provided nokt_grade tool with the JSON contract.",
            call.system
        )
    } else {
        call.system.to_owned()
    };
    let mut body = json!({
        "model": call.model_id,
        "instructions": instructions,
        "input": input,
        "store": false,
        "stream": streaming
    });
    match mode {
        AiOutputMode::NativeStrictSchema => {
            body["text"] = json!({
                "format": {
                    "type": "json_schema",
                    "name": "nokt_grade",
                    "strict": true,
                    "schema": openai_strict_schema()
                }
            });
        }
        AiOutputMode::StructuredTool => {
            body["tools"] = json!([{
                "type": "function",
                "name": "nokt_grade",
                "description": "Return the Nokt grading contract object with version, explanation, and sparse patch.",
                "parameters": portable_patch_schema()
            }]);
            body["tool_choice"] = json!({"type": "function", "name": "nokt_grade"});
        }
        _ => {}
    }
    Ok(body)
}

fn parse_responses_value(value: &Value) -> Result<ProviderReply, AiError> {
    if has_error(value) {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let status = value.get("status").and_then(Value::as_str);
    if let Some(details) = value.get("incomplete_details") {
        let reason = details.get("reason").and_then(Value::as_str);
        if status == Some("incomplete") {
            if reason == Some("content_filter") {
                return Err(AiError::Refused(
                    "blocked by the provider's safety policy".into(),
                ));
            }
            return Err(AiError::Truncated(
                "response was incomplete (output limit or interruption)".into(),
            ));
        }
    }
    if matches!(status, Some("failed") | Some("cancelled")) {
        return Err(AiError::Protocol(
            "provider did not complete the response".into(),
        ));
    }
    let mut content = String::new();
    let mut tool_args = String::new();
    let mut tool_calls = 0_usize;
    let mut refusal = false;
    if let Some(output) = value.get("output").and_then(Value::as_array) {
        for item in output {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(parts) = item.get("content").and_then(Value::as_array) {
                        for part in parts {
                            match part.get("type").and_then(Value::as_str) {
                                Some("refusal") => refusal = true,
                                Some("output_text") | Some("text") | None => {
                                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                                        content.push_str(text);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Some("function_call") => {
                    tool_calls += 1;
                    if let Some(arguments) = item.get("arguments") {
                        tool_args = match arguments {
                            Value::String(text) => text.clone(),
                            other => serde_json::to_string(other).unwrap_or_default(),
                        };
                    }
                }
                _ => {}
            }
        }
    }
    if tool_calls > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    if content.trim().is_empty()
        && let Some(text) = value.get("output_text").and_then(Value::as_str)
    {
        content.push_str(text);
    }
    if refusal && content.trim().is_empty() && tool_args.trim().is_empty() {
        return Err(AiError::Refused("model refused the request".into()));
    }
    let usage = usage_from(value.get("usage"));
    if tool_calls == 1 && !tool_args.trim().is_empty() {
        return Ok(ProviderReply {
            text: tool_args,
            from_tool: true,
            usage,
            finish_reason: status.map(str::to_owned),
        });
    }
    if content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: content,
        from_tool: false,
        usage,
        finish_reason: status.map(str::to_owned),
    })
}

#[derive(Default)]
struct ResponsesState {
    content: String,
    tool_args: String,
    tool_calls: BTreeSet<u64>,
    final_result: Option<Result<ProviderReply, AiError>>,
}

fn responses_step(state: &mut ResponsesState, event: &SseEvent) -> Result<Vec<String>, AiError> {
    let data = event.data.trim();
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data == "[DONE]" {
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
        "response.output_text.delta" => {
            let delta = value
                .get("delta")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !delta.is_empty() {
                state.content.push_str(delta);
                return Ok(vec![delta.to_owned()]);
            }
        }
        "response.function_call_arguments.delta" => {
            if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                state.tool_args.push_str(delta);
            }
        }
        "response.output_item.added" | "response.output_item.done" => {
            if let Some(item) = value.get("item")
                && item.get("type").and_then(Value::as_str) == Some("function_call")
            {
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                state.tool_calls.insert(index);
                if kind == "response.output_item.done"
                    && let Some(args) = item.get("arguments").and_then(Value::as_str)
                    && state.tool_args.len() <= args.len()
                {
                    state.tool_args = args.to_owned();
                }
            }
        }
        "response.completed" | "response.done" | "response.incomplete" | "response.failed" => {
            if let Some(response) = value.get("response") {
                state.final_result = Some(parse_responses_value(response));
            } else if kind == "response.failed" {
                state.final_result = Some(Err(AiError::Protocol(
                    "provider reported that the response failed".into(),
                )));
            }
        }
        "error" => {
            return Err(AiError::Protocol("provider stream error".into()));
        }
        _ => {}
    }
    Ok(Vec::new())
}

fn finish_responses(state: ResponsesState) -> Result<ProviderReply, AiError> {
    if let Some(result) = state.final_result {
        return result;
    }
    if state.tool_calls.len() > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    if !state.tool_args.trim().is_empty() {
        return Ok(ProviderReply {
            text: state.tool_args,
            from_tool: true,
            usage: None,
            finish_reason: None,
        });
    }
    if state.content.trim().is_empty() {
        return Err(AiError::EmptyOutput);
    }
    Ok(ProviderReply {
        text: state.content,
        from_tool: false,
        usage: None,
        finish_reason: None,
    })
}

fn parse_responses_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    let value = parse_json_bytes(body)?;
    parse_responses_value(&value)
}

/// Executes an OpenAI Responses request (or Azure v1 Responses route).
pub(crate) fn execute_responses(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let mode = call.output_mode;
    let body = build_responses_body(call, mode, call.streaming)?;
    let headers = Vec::new();
    let parser = Box::new(SseStreamParser::new(
        ResponsesState::default(),
        responses_step,
        |state, _raw| finish_responses(state),
        parse_responses_full,
    ));
    execute_protocol(call, url, headers, body, parser)
}
