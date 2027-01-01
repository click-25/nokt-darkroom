//! Cancellable, bounded HTTP/1.1 transport for the AI assistant.
//!
//! `ureq`'s synchronous blocking reads could not be interrupted by `Agent::shutdown()` on
//! Windows (a stalled server held the worker until its own timeout). This module keeps a
//! synchronous request-level interruptible transport instead: sockets use short I/O poll
//! slices, and every read/write checks the cancellation predicate and total deadline. Remote
//! endpoints require HTTPS with rustls + the platform certificate verifier; loops back plain
//! HTTP only for validated loopback targets. Environment proxies are never consulted and
//! redirects are never followed.

mod connector;
mod http1;

use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use url::Url;

use crate::config::AiEndpointMode;
use crate::endpoint::validate_endpoint_url;
use crate::error::AiError;

/// Maximum accepted response payload (2 MiB).
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;
const IO_POLL_SLICE: Duration = Duration::from_millis(80);

const DEFAULT_USER_AGENT: &str = concat!("Nokt/", env!("CARGO_PKG_VERSION"));

/// HTTP method subset used by AI adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

/// One prepared outbound HTTP request (headers may contain credentials; never log this).
#[derive(Clone)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_response_bytes: usize,
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url_host", &host_only(&self.url))
            .field("header_count", &self.headers.len())
            .field("body_len", &self.body.as_ref().map_or(0, Vec::len))
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// One received HTTP response with a bounded raw body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    #[must_use]
    pub fn body_text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Cancellation predicate supplied by L4 (wraps its `CancellationToken`).
pub type CancelFn = Arc<dyn Fn() -> bool + Send + Sync>;

/// Pluggable HTTP transport so protocol adapters can be tested without sockets.
pub trait HttpTransport: Send + Sync {
    /// Executes a request, invoking `on_chunk` for each received body chunk (2xx only).
    fn execute(
        &self,
        request: &HttpRequest,
        cancel: &CancelFn,
        on_chunk: &mut dyn FnMut(&[u8]),
    ) -> Result<HttpResponse, AiError>;
}

fn host_only(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "<invalid>".into())
}

#[derive(Clone)]
pub(super) struct Guard {
    cancel: CancelFn,
    deadline: Instant,
}

impl Guard {
    fn new(cancel: &CancelFn, timeout: Duration) -> Self {
        Self {
            cancel: Arc::clone(cancel),
            deadline: Instant::now() + timeout,
        }
    }

    pub(super) fn check(&self) -> Result<(), AiError> {
        if (self.cancel)() {
            Err(AiError::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(AiError::Timeout)
        } else {
            Ok(())
        }
    }

    pub(super) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub(super) fn map_io(&self, err: &io::Error) -> AiError {
        if (self.cancel)() {
            AiError::Cancelled
        } else if Instant::now() >= self.deadline || err.kind() == io::ErrorKind::TimedOut {
            AiError::Timeout
        } else {
            AiError::Network(format!("socket error: {}", err.kind()))
        }
    }
}

fn interrupt_to_io(err: &AiError) -> io::Error {
    match err {
        AiError::Cancelled => io::Error::new(io::ErrorKind::ConnectionAborted, "cancelled"),
        AiError::Timeout => io::Error::new(io::ErrorKind::TimedOut, "timed out"),
        other => io::Error::other(other.to_string()),
    }
}

struct IoStream {
    stream: TcpStream,
    guard: Guard,
}

impl IoStream {
    fn new(stream: TcpStream, guard: Guard) -> Result<Self, AiError> {
        let _ = stream.set_nodelay(true);
        stream
            .set_read_timeout(Some(IO_POLL_SLICE))
            .map_err(|e| guard.map_io(&e))?;
        stream
            .set_write_timeout(Some(IO_POLL_SLICE))
            .map_err(|e| guard.map_io(&e))?;
        Ok(Self { stream, guard })
    }
}

impl Read for IoStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Err(err) = self.guard.check() {
                return Err(interrupt_to_io(&err));
            }
            match self.stream.read(buf) {
                Ok(n) => return Ok(n),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

impl Write for IoStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            if let Err(err) = self.guard.check() {
                return Err(interrupt_to_io(&err));
            }
            match self.stream.write(buf) {
                Ok(n) => return Ok(n),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        loop {
            if let Err(err) = self.guard.check() {
                return Err(interrupt_to_io(&err));
            }
            match self.stream.flush() {
                Ok(()) => return Ok(()),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

enum Wire {
    Plain(IoStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, IoStream>>),
}

impl Wire {
    fn write_all(&mut self, data: &[u8], guard: &Guard) -> Result<(), AiError> {
        let result = match self {
            Self::Plain(stream) => stream.write_all(data),
            Self::Tls(stream) => stream.write_all(data),
        };
        result.map_err(|err| guard.map_io(&err))
    }

    fn read(&mut self, buf: &mut [u8], guard: &Guard) -> Result<usize, AiError> {
        let result = match self {
            Self::Plain(stream) => stream.read(buf),
            Self::Tls(stream) => stream.read(buf),
        };
        result.map_err(|err| guard.map_io(&err))
    }
}

#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>, AiError> {
    use rustls_platform_verifier::BuilderVerifierExt;
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(Arc::clone(config));
    }
    let provider = Arc::new(ring_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .map_err(|_| AiError::Network("failed to initialize TLS versions".into()))?
        .with_platform_verifier()
        .map_err(|_| AiError::Network("system certificate verifier unavailable".into()))?
        .with_no_client_auth();
    let config = Arc::new(config);
    let _ = CONFIG.set(Arc::clone(&config));
    Ok(CONFIG.get().cloned().unwrap_or(config))
}

fn server_name(host: &str) -> Result<rustls::pki_types::ServerName<'static>, AiError> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(rustls::pki_types::ServerName::IpAddress(ip.into()));
    }
    rustls::pki_types::ServerName::try_from(bare.to_owned())
        .map_err(|_| AiError::InvalidEndpoint("invalid TLS server name".into()))
}

fn connect(url: &Url, guard: &Guard) -> Result<Wire, AiError> {
    let scheme = url.scheme();
    let host = url
        .host_str()
        .ok_or_else(|| AiError::InvalidEndpoint("address has no host".into()))?
        .to_owned();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| AiError::InvalidEndpoint("address has no port".into()))?;
    let stream = connector::open(host.clone(), port, scheme == "http", guard)?;
    guard.check()?;
    let io = IoStream::new(stream, guard.clone())?;
    if scheme == "https" {
        let config = tls_config()?;
        let name = server_name(&host)?;
        let connection = rustls::ClientConnection::new(config, name)
            .map_err(|_| AiError::Network("TLS setup failed".into()))?;
        Ok(Wire::Tls(Box::new(rustls::StreamOwned::new(
            connection, io,
        ))))
    } else {
        Ok(Wire::Plain(io))
    }
}

/// Real network transport backed by std TCP + rustls with request-level interruption.
#[derive(Debug, Default, Clone, Copy)]
pub struct UreqTransport;

impl UreqTransport {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl HttpTransport for UreqTransport {
    fn execute(
        &self,
        request: &HttpRequest,
        cancel: &CancelFn,
        on_chunk: &mut dyn FnMut(&[u8]),
    ) -> Result<HttpResponse, AiError> {
        if (cancel)() {
            return Err(AiError::Cancelled);
        }
        let info = validate_endpoint_url(&request.url, AiEndpointMode::FullRequestUrl)?;
        if info.scheme == "http" && !crate::endpoint::host_is_loopback(&info.host) {
            return Err(AiError::InsecureEndpoint(
                "plain HTTP is only allowed for loopback endpoints".into(),
            ));
        }
        let url = Url::parse(&request.url)
            .map_err(|_| AiError::InvalidEndpoint("request URL is invalid".into()))?;
        if request.timeout.is_zero() {
            return Err(AiError::Timeout);
        }
        let max_bytes = request.max_response_bytes.min(MAX_RESPONSE_BYTES);
        let guard = Guard::new(cancel, request.timeout);
        let wire = connect(&url, &guard)?;
        let encoded = http1::encode_request(request, &url)?;
        let mut reader = http1::Reader::new(wire, guard.clone());
        reader.wire.write_all(&encoded, &guard)?;
        http1::read_response(&mut reader, request, max_bytes, on_chunk)
    }
}

#[cfg(test)]
mod tests;
