use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderErrorKind {
    /// HTTP 4xx other than 429 before the stream started.
    Rejected,
    RateLimited,
    /// HTTP 5xx before the stream started.
    Unavailable,
    /// The request never reached the provider (DNS, refused, TLS).
    ConnectFailed,
    /// An error event or dropped connection after the request was sent.
    StreamError,
    Timeout,
}

impl ProviderErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
            Self::ConnectFailed => "connect_failed",
            Self::StreamError => "stream_error",
            Self::Timeout => "timeout",
        }
    }

    /// No output was produced, so the call definitely failed.
    pub fn is_definite(self) -> bool {
        matches!(
            self,
            Self::Rejected | Self::RateLimited | Self::Unavailable | Self::ConnectFailed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderFailure {
    pub kind: ProviderErrorKind,
    pub http_status: Option<u16>,
    pub message: String,
}

impl ProviderFailure {
    pub fn http(status: reqwest::StatusCode, body: &str) -> Self {
        let kind = match status.as_u16() {
            429 => ProviderErrorKind::RateLimited,
            500..=599 => ProviderErrorKind::Unavailable,
            _ => ProviderErrorKind::Rejected,
        };
        Self {
            kind,
            http_status: Some(status.as_u16()),
            message: format!("HTTP {status}: {body}"),
        }
    }

    pub fn request(error: &reqwest::Error) -> Self {
        let kind = if error.is_timeout() {
            ProviderErrorKind::Timeout
        } else if error.is_connect() {
            ProviderErrorKind::ConnectFailed
        } else {
            ProviderErrorKind::StreamError
        };
        Self {
            kind,
            http_status: None,
            message: format!("request failed: {error}"),
        }
    }

    pub fn stream(message: impl Into<String>) -> Self {
        Self {
            kind: ProviderErrorKind::StreamError,
            http_status: None,
            message: message.into(),
        }
    }
}
