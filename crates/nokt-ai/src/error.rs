//! Typed, recoverable errors returned by the L2 AI domain crate.
//!
//! Messages are safe for UI presentation and logs: they never include credentials, raw URLs
//! with query strings, request headers, bodies, or raw model output.

use thiserror::Error;

/// Strongly typed AI domain error shared across config, transport, protocols, and patching.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiError {
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("invalid endpoint: {0}")]
    InvalidEndpoint(String),
    #[error("insecure endpoint: {0}")]
    InsecureEndpoint(String),
    #[error("missing credential for this connection")]
    MissingCredential,
    #[error("credential store error: {0}")]
    CredentialStore(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("request timed out")]
    Timeout,
    #[error("request cancelled")]
    Cancelled,
    #[error("authentication failed (HTTP {status})")]
    Auth { status: u16 },
    #[error("rate limited (HTTP {status})")]
    RateLimited { status: u16 },
    #[error("request rejected (HTTP {status}): {message}")]
    Http { status: u16, message: String },
    #[error("model refused the request: {0}")]
    Refused(String),
    #[error("response was truncated: {0}")]
    Truncated(String),
    #[error("capability unsupported: {0}")]
    Unsupported(String),
    #[error("structured output format rejected: {0}")]
    FormatRejected(String),
    #[error("response exceeded the size limit")]
    ResponseTooLarge,
    #[error("invalid JSON content: {0}")]
    InvalidJson(String),
    #[error("invalid grading patch: {0}")]
    InvalidPatch(String),
    #[error("local mask proposal unsupported: {0}")]
    LocalMaskUnsupported(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("request output was empty")]
    EmptyOutput,
}

impl AiError {
    /// Returns a short stable error category suitable for logs and diagnostics.
    #[must_use]
    pub const fn category(&self) -> &'static str {
        match self {
            Self::Config(_) => "config",
            Self::InvalidEndpoint(_) | Self::InsecureEndpoint(_) => "endpoint",
            Self::MissingCredential | Self::CredentialStore(_) | Self::Auth { .. } => "credential",
            Self::Network(_) | Self::Timeout | Self::Cancelled | Self::RateLimited { .. } => {
                "transport"
            }
            Self::Http { .. } => "http",
            Self::Refused(_) => "refusal",
            Self::Truncated(_) => "truncated",
            Self::Unsupported(_) => "capability",
            Self::FormatRejected(_) => "format",
            Self::ResponseTooLarge => "too_large",
            Self::InvalidJson(_) | Self::InvalidPatch(_) | Self::LocalMaskUnsupported(_) => "patch",
            Self::Protocol(_) | Self::EmptyOutput => "protocol",
            Self::Io(_) => "io",
        }
    }
}
