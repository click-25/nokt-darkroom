//! HTTP/1.1 request encoding and bounded streaming response decoding.

use url::Url;

use crate::error::AiError;

use super::{
    DEFAULT_USER_AGENT, Guard, HttpMethod, HttpRequest, HttpResponse, MAX_HEADER_BYTES,
    MAX_HEADERS, Wire,
};

pub(super) struct Reader {
    pub(super) wire: Wire,
    buf: Vec<u8>,
    guard: Guard,
}

impl Reader {
    pub(super) fn new(wire: Wire, guard: Guard) -> Self {
        Self {
            wire,
            buf: Vec::new(),
            guard,
        }
    }

    fn fill(&mut self) -> Result<bool, AiError> {
        self.guard.check()?;
        let mut tmp = [0_u8; 8192];
        let read = self.wire.read(&mut tmp, &self.guard)?;
        if read == 0 {
            return Ok(false);
        }
        self.buf.extend_from_slice(&tmp[..read]);
        Ok(true)
    }

    fn read_line(&mut self, max_len: usize) -> Result<Vec<u8>, AiError> {
        loop {
            if let Some(pos) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let line: Vec<u8> = self.buf.drain(..pos + 2).collect();
                return Ok(line[..line.len() - 2].to_vec());
            }
            if self.buf.len() > max_len {
                return Err(AiError::Protocol("response line exceeds limit".into()));
            }
            if !self.fill()? {
                return Err(AiError::Network(
                    "connection closed before the response completed".into(),
                ));
            }
        }
    }

    fn take_some(&mut self, want: Option<u64>) -> Result<Option<Vec<u8>>, AiError> {
        if self.buf.is_empty() && !self.fill()? {
            return Ok(None);
        }
        let take = match want {
            Some(n) => (self.buf.len() as u64).min(n) as usize,
            None => self.buf.len(),
        };
        Ok(Some(self.buf.drain(..take).collect()))
    }
}

fn parse_head(block: &[u8]) -> Result<(u16, Vec<(String, String)>), AiError> {
    let text = String::from_utf8_lossy(block);
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| AiError::Protocol("missing HTTP status line".into()))?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/") {
        return Err(AiError::Protocol("invalid HTTP response".into()));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| AiError::Protocol("invalid HTTP status code".into()))?;
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(AiError::Protocol("too many response headers".into()));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(AiError::Protocol("malformed response header".into()));
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    Ok((status, headers))
}

fn read_chunked_body(
    reader: &mut Reader,
    max_bytes: usize,
    emit: bool,
    on_chunk: &mut dyn FnMut(&[u8]),
) -> Result<Vec<u8>, AiError> {
    let mut body = Vec::new();
    let mut total = 0_usize;
    loop {
        let line = reader.read_line(1024)?;
        let line_text = String::from_utf8_lossy(&line);
        let size_text = line_text.split(';').next().unwrap_or_default().trim();
        let size = u64::from_str_radix(size_text, 16)
            .map_err(|_| AiError::Protocol("invalid chunk size".into()))?;
        if size == 0 {
            loop {
                let trailer = reader.read_line(MAX_HEADER_BYTES)?;
                if trailer.is_empty() {
                    break;
                }
            }
            break;
        }
        let mut remaining = size;
        while remaining > 0 {
            let Some(chunk) = reader.take_some(Some(remaining))? else {
                return Err(AiError::Network("connection closed inside a chunk".into()));
            };
            remaining -= chunk.len() as u64;
            total = total.saturating_add(chunk.len());
            if total > max_bytes {
                return Err(AiError::ResponseTooLarge);
            }
            body.extend_from_slice(&chunk);
            if emit {
                on_chunk(&chunk);
            }
        }
        let terminator = reader.read_line(16)?;
        if !terminator.is_empty() {
            return Err(AiError::Protocol("malformed chunk terminator".into()));
        }
    }
    Ok(body)
}

fn read_fixed_body(
    reader: &mut Reader,
    length: u64,
    max_bytes: usize,
    emit: bool,
    on_chunk: &mut dyn FnMut(&[u8]),
) -> Result<Vec<u8>, AiError> {
    if length > max_bytes as u64 {
        return Err(AiError::ResponseTooLarge);
    }
    let mut body = Vec::new();
    let mut remaining = length;
    while remaining > 0 {
        let Some(chunk) = reader.take_some(Some(remaining))? else {
            return Err(AiError::Network(
                "connection closed before the response body completed".into(),
            ));
        };
        remaining -= chunk.len() as u64;
        body.extend_from_slice(&chunk);
        if emit {
            on_chunk(&chunk);
        }
    }
    Ok(body)
}

fn read_eof_body(
    reader: &mut Reader,
    max_bytes: usize,
    emit: bool,
    on_chunk: &mut dyn FnMut(&[u8]),
) -> Result<Vec<u8>, AiError> {
    let mut body = Vec::new();
    let mut total = 0_usize;
    loop {
        match reader.take_some(None)? {
            Some(chunk) if !chunk.is_empty() => {
                total = total.saturating_add(chunk.len());
                if total > max_bytes {
                    return Err(AiError::ResponseTooLarge);
                }
                body.extend_from_slice(&chunk);
                if emit {
                    on_chunk(&chunk);
                }
            }
            _ => break,
        }
    }
    Ok(body)
}

pub(super) fn read_response(
    reader: &mut Reader,
    request: &HttpRequest,
    max_bytes: usize,
    on_chunk: &mut dyn FnMut(&[u8]),
) -> Result<HttpResponse, AiError> {
    let (status, headers) = loop {
        let head = loop {
            if let Some(pos) = reader.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head: Vec<u8> = reader.buf.drain(..pos + 4).collect();
                break head[..pos].to_vec();
            }
            if reader.buf.len() > MAX_HEADER_BYTES {
                return Err(AiError::Protocol("response headers exceed limit".into()));
            }
            if !reader.fill()? {
                return Err(AiError::Network(
                    "connection closed before response headers".into(),
                ));
            }
        };
        let (status, headers) = parse_head(&head)?;
        if (100..200).contains(&status) {
            if status == 101 {
                return Err(AiError::Protocol(
                    "protocol upgrades are not supported".into(),
                ));
            }
            continue;
        }
        break (status, headers);
    };

    let emit = (200..300).contains(&status);
    let body = if matches!(status, 204 | 304) {
        Vec::new()
    } else if headers.iter().any(|(name, value)| {
        name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
    }) {
        read_chunked_body(reader, max_bytes, emit, on_chunk)?
    } else if let Some(length_text) = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .map(|(_, value)| value.as_str())
    {
        let length: u64 = length_text
            .trim()
            .parse()
            .map_err(|_| AiError::Protocol("invalid Content-Length".into()))?;
        read_fixed_body(reader, length, max_bytes, emit, on_chunk)?
    } else {
        read_eof_body(reader, max_bytes, emit, on_chunk)?
    };
    let _ = request;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

pub(super) fn encode_request(request: &HttpRequest, url: &Url) -> Result<Vec<u8>, AiError> {
    let host = url
        .host_str()
        .ok_or_else(|| AiError::InvalidEndpoint("address has no host".into()))?;
    let mut target = url.path().to_owned();
    if target.is_empty() {
        target.push('/');
    }
    if let Some(query) = url.query() {
        target.push('?');
        target.push_str(query);
    }
    let method = match request.method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
    };
    let host_header = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let mut out = Vec::new();
    out.extend_from_slice(format!("{method} {target} HTTP/1.1\r\n").as_bytes());
    out.extend_from_slice(format!("Host: {host_header}\r\n").as_bytes());
    out.extend_from_slice(b"Connection: close\r\n");
    let has_user_agent = request
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("user-agent"));
    if !has_user_agent {
        out.extend_from_slice(format!("User-Agent: {DEFAULT_USER_AGENT}\r\n").as_bytes());
    }
    for (name, value) in &request.headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "connection" | "transfer-encoding"
        ) {
            continue;
        }
        if name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err(AiError::Config("invalid request header".into()));
        }
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    if let Some(body) = &request.body {
        out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    if let Some(body) = &request.body {
        out.extend_from_slice(body);
    }
    Ok(out)
}
