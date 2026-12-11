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
    FirstSignalTimeout,
    StreamStalled,
    /// Vercel AI Gateway refuses accounts without a credit card on file.
    AccountVerificationRequired,
    /// OpenCode free models refuse requests from outside OpenCode.
    FreeTierRestricted,
}

impl ProviderErrorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
            Self::ConnectFailed => "connect_failed",
            Self::StreamError => "stream_error",
            Self::Timeout => "timeout",
            Self::FirstSignalTimeout => "first_signal_timeout",
            Self::StreamStalled => "stream_stalled",
            Self::AccountVerificationRequired => "account_verification_required",
            Self::FreeTierRestricted => "free_tier_restricted",
        }
    }

    /// True when retrying the same provider call later can succeed.
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::Unavailable
                | Self::ConnectFailed
                | Self::StreamError
                | Self::Timeout
                | Self::FirstSignalTimeout
                | Self::StreamStalled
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
        let kind = match (status.as_u16(), refusal_type(body).as_deref()) {
            (400..=499, Some("customer_verification_required")) => {
                ProviderErrorKind::AccountVerificationRequired
            }
            (400..=499, Some("FreeTierError")) => ProviderErrorKind::FreeTierRestricted,
            (429, _) => ProviderErrorKind::RateLimited,
            (500..=599, _) => ProviderErrorKind::Unavailable,
            _ => ProviderErrorKind::Rejected,
        };
        Self {
            kind,
            http_status: Some(status.as_u16()),
            message: format!("HTTP {status}: {body}"),
        }
    }

    /// Names what failed, where, and the underlying cause.
    pub fn request(error: &reqwest::Error, timeout: std::time::Duration) -> Self {
        let url = error.url().map(|url| url.as_str().to_owned());
        let host = error
            .url()
            .and_then(|url| {
                url.host_str()
                    .map(|host| match url.port_or_known_default() {
                        Some(port) => format!("{host}:{port}"),
                        None => host.to_owned(),
                    })
            })
            .unwrap_or_else(|| "the provider".to_owned());
        let url = url.unwrap_or_else(|| "the provider".to_owned());
        let cause = causes(error);
        let (kind, message) = if error.is_connect() {
            (
                ProviderErrorKind::ConnectFailed,
                format!("could not connect to {host}: {cause}"),
            )
        } else if error.is_timeout() {
            (
                ProviderErrorKind::Timeout,
                format!(
                    "no response from {url} within {}s: {cause}",
                    timeout.as_secs()
                ),
            )
        } else {
            (
                ProviderErrorKind::StreamError,
                format!("request to {url} failed: {cause}"),
            )
        };
        Self {
            kind,
            http_status: None,
            message,
        }
    }

    pub fn stream(message: impl Into<String>) -> Self {
        Self {
            kind: ProviderErrorKind::StreamError,
            http_status: None,
            message: message.into(),
        }
    }

    pub fn stalled(started: bool, timeout: std::time::Duration) -> Self {
        let (kind, reason) = if started {
            (
                ProviderErrorKind::StreamStalled,
                "stopped producing content",
            )
        } else {
            (
                ProviderErrorKind::FirstSignalTimeout,
                "did not produce its first content",
            )
        };
        Self {
            kind,
            http_status: None,
            message: format!(
                "The provider {reason} within {}s. Send a new message to try again; previous work was not replayed.",
                timeout.as_secs()
            ),
        }
    }
}

fn refusal_type(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .pointer("/error/type")
        .or_else(|| value.pointer("/error/code"))
        .or_else(|| value.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Every distinct `source()` below the error, or its own text when it has none.
fn causes(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current = error.source();
    while let Some(cause) = current {
        let text = cause.to_string();
        if !text.is_empty() && !parts.iter().any(|part| part.contains(&text)) {
            parts.push(text);
        }
        current = cause.source();
    }
    if parts.is_empty() {
        error.to_string()
    } else {
        parts.join(": ")
    }
}
