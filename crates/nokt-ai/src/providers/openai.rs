//! OpenAI Chat Completions and OpenAI Responses adapters (also reused by Azure routes).

mod responses;

pub(crate) use responses::execute_responses;

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::config::AiOutputMode;
use crate::error::AiError;
use crate::patch::schema::{openai_strict_schema, portable_patch_schema};
use crate::providers::sse::SseEvent;
use crate::providers::{
    ProviderCall, ProviderReply, SseStreamParser, UsageInfo, call_url, execute_protocol,
    jpeg_data_url, parse_json_bytes,
};

pub(super) fn usage_from(value: Option<&Value>) -> Option<UsageInfo> {
    let map = value?.as_object()?;
    let get = |keys: &[&str]| -> Option<u64> {
        keys.iter()
            .find_map(|key| map.get(*key).and_then(Value::as_u64))
    };
    let usage = UsageInfo {
        input_tokens: get(&["prompt_tokens", "input_tokens"]),
        output_tokens: get(&["completion_tokens", "output_tokens"]),
        total_tokens: get(&["total_tokens"]),
    };
    (!usage.is_empty()).then_some(usage)
}

fn extract_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(extract_text).collect(),
        Value::Object(map) => map
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

pub(super) fn has_error(value: &Value) -> bool {
    value.get("error").is_some_and(|err| !err.is_null())
}

fn check_finish_reason(reason: Option<&str>) -> Result<(), AiError> {
    match reason {
        Some("length") | Some("max_tokens") | Some("max_output_tokens") => Err(AiError::Truncated(
            "model stopped at the output token limit".into(),
        )),
        Some("content_filter") | Some("refusal") => Err(AiError::Refused(
            "blocked by the provider's safety policy".into(),
        )),
        _ => Ok(()),
    }
}

fn chat_system_text(call: &ProviderCall<'_>, mode: AiOutputMode) -> String {
    if mode == AiOutputMode::StructuredTool {
        format!(
            "{}\nUse the provided nokt_grade tool for the JSON contract.",
            call.system
        )
    } else {
        call.system.to_owned()
    }
}

fn build_chat_body(
    call: &ProviderCall<'_>,
    mode: AiOutputMode,
    streaming: bool,
) -> Result<Value, AiError> {
    let mut messages = vec![json!({"role": "system", "content": chat_system_text(call, mode)})];
    for turn in call.history {
        messages.push(json!({"role": "user", "content": turn.user}));
        messages.push(json!({"role": "assistant", "content": turn.assistant}));
    }
    let user_content = match call.image_jpeg {
        Some(jpeg) => json!([
            {"type": "text", "text": call.user},
            {"type": "image_url", "image_url": {"url": jpeg_data_url(jpeg)}}
        ]),
        None => json!(call.user),
    };
    messages.push(json!({"role": "user", "content": user_content}));
    let mut body = json!({
        "model": call.model_id,
        "messages": messages,
        "stream": streaming
    });
    match mode {
        AiOutputMode::NativeStrictSchema => {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {
                    "name": "nokt_grade",
                    "strict": true,
                    "schema": openai_strict_schema()
                }
            });
        }
        AiOutputMode::StructuredTool => {
            body["tools"] = json!([{
                "type": "function",
                "function": {
                    "name": "nokt_grade",
                    "description": "Return the Nokt grading contract object with version, explanation, and sparse patch.",
                    "parameters": portable_patch_schema()
                }
            }]);
            body["tool_choice"] = json!({
                "type": "function",
                "function": {"name": "nokt_grade"}
            });
        }
        AiOutputMode::JsonMode => {
            body["response_format"] = json!({"type": "json_object"});
        }
        AiOutputMode::Auto | AiOutputMode::PlainJsonText => {}
    }
    Ok(body)
}

fn parse_chat_reply(value: &Value) -> Result<ProviderReply, AiError> {
    if has_error(value) {
        return Err(AiError::Protocol("provider returned an error".into()));
    }
    let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return Err(AiError::EmptyOutput);
    };
    let finish_reason = choice.get("finish_reason").and_then(Value::as_str);
    check_finish_reason(finish_reason)?;
    let Some(message) = choice.get("message") else {
        return Err(AiError::EmptyOutput);
    };
    if message
        .get("refusal")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(AiError::Refused("model refused the request".into()));
    }
    let content = message.get("content").map(extract_text).unwrap_or_default();
    let mut tool_args = String::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        if calls.len() > 1 {
            return Err(AiError::Protocol(
                "multiple tool calls are not allowed".into(),
            ));
        }
        if let Some(call) = calls.first()
            && let Some(arguments) = call.get("function").and_then(|f| f.get("arguments"))
        {
            tool_args = match arguments {
                Value::String(text) => text.clone(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
        }
    }
    let usage = usage_from(value.get("usage"));
    if !tool_args.trim().is_empty() {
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

#[derive(Default)]
struct ChatState {
    content: String,
    tool_args: String,
    tool_indices: BTreeSet<u64>,
    finish_reason: Option<String>,
    usage: Option<UsageInfo>,
}

fn chat_step(state: &mut ChatState, event: &SseEvent) -> Result<Vec<String>, AiError> {
    let data = event.data.trim();
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data == "[DONE]" {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(data)
        .map_err(|_| AiError::InvalidJson("stream event was not valid JSON".into()))?;
    if has_error(&value) {
        return Err(AiError::Protocol("provider stream error".into()));
    }
    if let Some(usage) = usage_from(value.get("usage")) {
        state.usage = Some(usage);
    }
    let Some(choices) = value.get("choices").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut deltas = Vec::new();
    for choice in choices {
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            state.finish_reason = Some(reason.to_owned());
        }
        let Some(delta) = choice.get("delta") else {
            continue;
        };
        if let Some(content) = delta.get("content") {
            let text = extract_text(content);
            if !text.is_empty() {
                state.content.push_str(&text);
                deltas.push(text);
            }
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (pos, call) in calls.iter().enumerate() {
                let index = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(pos as u64);
                state.tool_indices.insert(index);
                if let Some(arguments) = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(Value::as_str)
                    && !arguments.is_empty()
                {
                    state.tool_args.push_str(arguments);
                }
            }
        }
    }
    Ok(deltas)
}

fn finish_chat(state: ChatState) -> Result<ProviderReply, AiError> {
    check_finish_reason(state.finish_reason.as_deref())?;
    if state.tool_indices.len() > 1 {
        return Err(AiError::Protocol(
            "multiple tool calls are not allowed".into(),
        ));
    }
    if !state.tool_args.trim().is_empty() {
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

fn parse_chat_full(body: &[u8]) -> Result<ProviderReply, AiError> {
    let value = parse_json_bytes(body)?;
    parse_chat_reply(&value)
}

/// Executes an OpenAI Chat Completions request (or Azure v1/legacy chat route).
pub(crate) fn execute_chat(call: &mut ProviderCall<'_>) -> Result<ProviderReply, AiError> {
    let url = call_url(call)?;
    let mode = call.output_mode;
    let body = build_chat_body(call, mode, call.streaming)?;
    let headers = Vec::new();
    let parser = Box::new(SseStreamParser::new(
        ChatState::default(),
        chat_step,
        |state, _raw| finish_chat(state),
        parse_chat_full,
    ));
    execute_protocol(call, url, headers, body, parser)
}

#[cfg(test)]
mod tests;
