//! Streaming line/SSE/NDJSON primitives that handle UTF-8 split across network chunks.

use crate::error::AiError;

/// One parsed Server-Sent Event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Accumulates bytes and yields complete UTF-8 lines across arbitrary chunk boundaries.
#[derive(Debug, Default)]
pub struct LineBuffer {
    buffer: Vec<u8>,
}

impl LineBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk and returns every complete line (without trailing newline).
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<String>, AiError> {
        self.buffer.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buffer.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8(line)
                .map_err(|_| AiError::Protocol("stream contained invalid UTF-8".into()))?;
            lines.push(text);
        }
        // Guard against a single unbounded line without newlines.
        if self.buffer.len() > 256 * 1024 {
            return Err(AiError::ResponseTooLarge);
        }
        Ok(lines)
    }

    /// Flushes a trailing line that was not terminated by a newline.
    pub fn finish(&mut self) -> Result<Option<String>, AiError> {
        if self.buffer.is_empty() {
            return Ok(None);
        }
        let mut line = std::mem::take(&mut self.buffer);
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let text = String::from_utf8(line)
            .map_err(|_| AiError::Protocol("stream contained invalid UTF-8".into()))?;
        Ok(Some(text))
    }
}

/// Incremental SSE parser building complete events from lines.
#[derive(Debug, Default)]
pub struct SseBuilder {
    event: Option<String>,
    data_lines: Vec<String>,
}

impl SseBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Processes one SSE line; returns a completed event on a blank line.
    pub fn line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(':') {
            return None; // comment / keep-alive
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => self.data_lines.push(value.to_owned()),
            _ => {}
        }
        None
    }

    /// Flushes any pending event at end-of-stream.
    pub fn finish(&mut self) -> Option<SseEvent> {
        self.dispatch()
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        let event = self.event.take();
        let data = std::mem::take(&mut self.data_lines);
        if event.is_none() && data.is_empty() {
            return None;
        }
        Some(SseEvent {
            event,
            data: data.join("\n"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_buffer_handles_split_utf8_and_crlf() -> Result<(), AiError> {
        let text = "héllo\n世界\r\nlast";
        let bytes = text.as_bytes();
        let mut buffer = LineBuffer::new();
        let mut lines = Vec::new();
        for chunk in bytes.chunks(2) {
            lines.extend(buffer.feed(chunk)?);
        }
        lines.extend(buffer.finish()?);
        assert_eq!(lines, vec!["héllo", "世界", "last"]);
        Ok(())
    }

    #[test]
    fn sse_builder_joins_multiline_data_and_flushes_trailing() -> Result<(), AiError> {
        let mut builder = SseBuilder::new();
        assert!(builder.line("event: message").is_none());
        assert!(builder.line("data: {\"a\":1}").is_none());
        assert!(builder.line("data: line2").is_none());
        let event = builder
            .line("")
            .ok_or_else(|| AiError::Protocol("missing event".into()))?;
        assert_eq!(event.event.as_deref(), Some("message"));
        assert_eq!(event.data, "{\"a\":1}\nline2");
        assert!(builder.line(": keep-alive").is_none());
        assert!(builder.line("data: [DONE]").is_none());
        let last = builder
            .finish()
            .ok_or_else(|| AiError::Protocol("missing trailing event".into()))?;
        assert_eq!(last.data, "[DONE]");
        Ok(())
    }
}
