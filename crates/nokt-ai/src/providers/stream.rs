//! Generic SSE / NDJSON stream parsing and HTTP protocol execution driver.

use serde_json::Value;

use crate::endpoint::url_is_opencode;
use crate::error::AiError;
use crate::transport::{HttpMethod, HttpRequest, MAX_RESPONSE_BYTES};

use super::sse::{LineBuffer, SseBuilder, SseEvent};
use super::{ProviderCall, ProviderReply, ensure_success};

pub(super) trait StreamParser: Send {
    fn on_chunk(&mut self, chunk: &[u8]) -> Result<Vec<String>, AiError>;
    fn parse_full(&self, body: &[u8]) -> Result<ProviderReply, AiError>;
    fn finish(self: Box<Self>) -> Result<ProviderReply, AiError>;
}

pub(crate) struct SseStreamParser<State> {
    lines: LineBuffer,
    builder: SseBuilder,
    raw: Vec<u8>,
    events_seen: bool,
    state: State,
    step: fn(&mut State, &SseEvent) -> Result<Vec<String>, AiError>,
    finish_state: fn(State, &[u8]) -> Result<ProviderReply, AiError>,
    parse_full: fn(&[u8]) -> Result<ProviderReply, AiError>,
}

impl<State: Send> SseStreamParser<State> {
    pub(crate) fn new(
        state: State,
        step: fn(&mut State, &SseEvent) -> Result<Vec<String>, AiError>,
        finish_state: fn(State, &[u8]) -> Result<ProviderReply, AiError>,
        parse_full: fn(&[u8]) -> Result<ProviderReply, AiError>,
    ) -> Self {
        Self {
            lines: LineBuffer::new(),
            builder: SseBuilder::new(),
            raw: Vec::new(),
            events_seen: false,
            state,
            step,
            finish_state,
            parse_full,
        }
    }

    fn push_event(&mut self, event: SseEvent) -> Result<Vec<String>, AiError> {
        if event.data.trim().is_empty() && event.event.is_none() {
            return Ok(Vec::new());
        }
        self.events_seen = true;
        (self.step)(&mut self.state, &event)
    }

    fn process_line(&mut self, line: &str) -> Result<Vec<String>, AiError> {
        match self.builder.line(line) {
            Some(event) => self.push_event(event),
            None => Ok(Vec::new()),
        }
    }
}

impl<State: Send> StreamParser for SseStreamParser<State> {
    fn on_chunk(&mut self, chunk: &[u8]) -> Result<Vec<String>, AiError> {
        if self.raw.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(AiError::ResponseTooLarge);
        }
        self.raw.extend_from_slice(chunk);
        let lines = self.lines.feed(chunk)?;
        let mut deltas = Vec::new();
        for line in lines {
            deltas.extend(self.process_line(&line)?);
        }
        Ok(deltas)
    }

    fn parse_full(&self, body: &[u8]) -> Result<ProviderReply, AiError> {
        (self.parse_full)(body)
    }

    fn finish(mut self: Box<Self>) -> Result<ProviderReply, AiError> {
        let mut deltas = Vec::new();
        if let Some(line) = self.lines.finish()? {
            deltas.extend(self.process_line(&line)?);
        }
        if let Some(event) = self.builder.finish() {
            deltas.extend(self.push_event(event)?);
        }
        let _ = deltas;
        if self.events_seen {
            (self.finish_state)(self.state, &self.raw)
        } else {
            (self.parse_full)(&self.raw)
        }
    }
}

pub(crate) struct NdjsonStreamParser<State> {
    lines: LineBuffer,
    raw: Vec<u8>,
    lines_seen: bool,
    state: State,
    step: fn(&mut State, &str) -> Result<Vec<String>, AiError>,
    finish_state: fn(State, &[u8]) -> Result<ProviderReply, AiError>,
    parse_full: fn(&[u8]) -> Result<ProviderReply, AiError>,
}

impl<State: Send> NdjsonStreamParser<State> {
    pub(crate) fn new(
        state: State,
        step: fn(&mut State, &str) -> Result<Vec<String>, AiError>,
        finish_state: fn(State, &[u8]) -> Result<ProviderReply, AiError>,
        parse_full: fn(&[u8]) -> Result<ProviderReply, AiError>,
    ) -> Self {
        Self {
            lines: LineBuffer::new(),
            raw: Vec::new(),
            lines_seen: false,
            state,
            step,
            finish_state,
            parse_full,
        }
    }

    fn process_line(&mut self, line: &str) -> Result<Vec<String>, AiError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        self.lines_seen = true;
        (self.step)(&mut self.state, trimmed)
    }
}

impl<State: Send> StreamParser for NdjsonStreamParser<State> {
    fn on_chunk(&mut self, chunk: &[u8]) -> Result<Vec<String>, AiError> {
        if self.raw.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(AiError::ResponseTooLarge);
        }
        self.raw.extend_from_slice(chunk);
        let lines = self.lines.feed(chunk)?;
        let mut deltas = Vec::new();
        for line in lines {
            deltas.extend(self.process_line(&line)?);
        }
        Ok(deltas)
    }

    fn parse_full(&self, body: &[u8]) -> Result<ProviderReply, AiError> {
        (self.parse_full)(body)
    }

    fn finish(mut self: Box<Self>) -> Result<ProviderReply, AiError> {
        if let Some(line) = self.lines.finish()? {
            let _ = self.process_line(&line)?;
        }
        if self.lines_seen {
            (self.finish_state)(self.state, &self.raw)
        } else {
            (self.parse_full)(&self.raw)
        }
    }
}

pub(super) fn execute_protocol(
    call: &mut ProviderCall<'_>,
    url: String,
    mut headers: Vec<(String, String)>,
    body: Value,
    mut parser: Box<dyn StreamParser>,
) -> Result<ProviderReply, AiError> {
    let streaming = call.streaming;
    let body_bytes = serde_json::to_vec(&body)
        .map_err(|_| AiError::Config("could not encode request body".into()))?;
    headers.push(("content-type".into(), "application/json".into()));
    if streaming {
        headers.push((
            "accept".into(),
            "text/event-stream, application/x-ndjson, application/json".into(),
        ));
    } else {
        headers.push(("accept".into(), "application/json".into()));
    }
    if let Some((name, value)) = &call.auth {
        headers.push((name.clone(), value.clone()));
    }
    if url_is_opencode(&url)
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("x-opencode-session"))
    {
        let session = call
            .session_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or("ses_nokt_default");
        headers.push(("x-opencode-session".into(), session.to_owned()));
    }
    let request = HttpRequest {
        method: HttpMethod::Post,
        url,
        headers,
        body: Some(body_bytes),
        timeout: call.timeout,
        max_response_bytes: MAX_RESPONSE_BYTES,
    };
    if streaming {
        let delta_sink = &mut *call.on_text_delta;
        let mut parse_error: Option<AiError> = None;
        let response = call
            .transport
            .execute(&request, call.cancel, &mut |chunk| {
                if parse_error.is_some() {
                    return;
                }
                match parser.on_chunk(chunk) {
                    Ok(deltas) => {
                        for delta in deltas {
                            delta_sink(&delta);
                        }
                    }
                    Err(err) => parse_error = Some(err),
                }
            })?;
        if let Some(err) = parse_error {
            return Err(err);
        }
        ensure_success(response.status, &response.body)?;
        parser.finish()
    } else {
        let response = call.transport.execute(&request, call.cancel, &mut |_| {})?;
        ensure_success(response.status, &response.body)?;
        parser.parse_full(&response.body)
    }
}
