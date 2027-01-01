//! Strict JSON parsing for untrusted model output.
//!
//! Rejects duplicate object keys, trailing content, non-finite values, and excessive depth or
//! array length. A single complete Markdown JSON fence is accepted; arbitrary prose around a
//! JSON object is rejected rather than guessed from.

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::error::AiError;
use crate::patch::types::MAX_JSON_DEPTH;

const MAX_JSON_BYTES: usize = 1024 * 1024;
const MAX_ARRAY_ITEMS: usize = 128;

struct StrictValue(Value);

impl<'de> serde::Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictVisitor;

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = StrictValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a strict JSON value without duplicate keys")
            }

            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Bool(v)))
            }

            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(v.into())))
            }

            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(v.into())))
            }

            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                serde_json::Number::from_f64(v)
                    .map(|n| StrictValue(Value::Number(n)))
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(v.to_owned())))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(v)))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<StrictValue>()? {
                    if items.len() >= MAX_ARRAY_ITEMS {
                        return Err(de::Error::custom("array exceeds maximum length"));
                    }
                    items.push(item.0);
                }
                Ok(StrictValue(Value::Array(items)))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut out = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(de::Error::custom(format!("duplicate key: {key}")));
                    }
                    let value = map.next_value::<StrictValue>()?;
                    out.insert(key, value.0);
                }
                Ok(StrictValue(Value::Object(out)))
            }
        }

        deserializer.deserialize_any(StrictVisitor)
    }
}

fn strip_single_fence(text: &str) -> Result<&str, AiError> {
    let trimmed = text.trim();
    if !trimmed.starts_with("```") {
        return Ok(trimmed);
    }
    let Some(first_newline) = trimmed.find('\n') else {
        return Err(AiError::InvalidJson(
            "markdown fence is not complete".into(),
        ));
    };
    let header = trimmed[..first_newline].trim();
    let lang = header.trim_start_matches("```").trim().to_ascii_lowercase();
    if !(lang.is_empty() || lang == "json") {
        return Err(AiError::InvalidJson(
            "only a ```json fence is accepted".into(),
        ));
    }
    let rest = &trimmed[first_newline + 1..];
    let Some(stripped) = rest.trim_end().strip_suffix("```") else {
        return Err(AiError::InvalidJson("markdown fence is not closed".into()));
    };
    if stripped.contains("```") {
        return Err(AiError::InvalidJson(
            "only a single JSON fence is accepted".into(),
        ));
    }
    Ok(stripped.trim())
}

fn check_depth(value: &Value, depth: usize) -> Result<(), AiError> {
    if depth > MAX_JSON_DEPTH {
        return Err(AiError::InvalidJson(
            "JSON nesting exceeds maximum depth".into(),
        ));
    }
    match value {
        Value::Array(items) => {
            if items.len() > MAX_ARRAY_ITEMS {
                return Err(AiError::InvalidJson(
                    "JSON array exceeds maximum length".into(),
                ));
            }
            for item in items {
                check_depth(item, depth + 1)?;
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                check_depth(item, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Parses a model reply as strict JSON (optionally wrapped in one complete Markdown fence).
pub fn parse_strict_json(text: &str) -> Result<Value, AiError> {
    if text.len() > MAX_JSON_BYTES {
        return Err(AiError::ResponseTooLarge);
    }
    let body = strip_single_fence(text)?;
    if body.is_empty() {
        return Err(AiError::InvalidJson("empty JSON content".into()));
    }
    let parsed: StrictValue = serde_json::from_str(body)
        .map_err(|err| AiError::InvalidJson(sanitize_json_error(&err.to_string())))?;
    check_depth(&parsed.0, 0)?;
    Ok(parsed.0)
}

fn sanitize_json_error(message: &str) -> String {
    // Never echo model content; serde_json messages are positional and short.
    message.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_keys_unknown_nesting_and_trailing_text() {
        assert!(matches!(
            parse_strict_json(r#"{"a":1,"a":2}"#),
            Err(AiError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_strict_json(r#"{"a":1} trailing"#),
            Err(AiError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_strict_json("{\"a\": [1]}"),
            Ok(Value::Object(_))
        ));
        let deep = format!(
            "{}1{}",
            "[".repeat(MAX_JSON_DEPTH + 2),
            "]".repeat(MAX_JSON_DEPTH + 2)
        );
        assert!(matches!(
            parse_strict_json(&deep),
            Err(AiError::InvalidJson(_))
        ));
    }

    #[test]
    fn accepts_single_complete_fence_and_rejects_multiple_objects() -> Result<(), AiError> {
        let value = parse_strict_json("```json\n{\"version\":1,\"explanation\":\"ok\"}\n```")?;
        assert_eq!(value["version"], 1);
        assert!(parse_strict_json("here is json: {\"a\":1}").is_err());
        assert!(parse_strict_json("```json\n{\"a\":1}\n```\n```json\n{\"b\":2}\n```").is_err());
        assert!(parse_strict_json("```json\n{\"a\":1}\n").is_err());
        Ok(())
    }
}
