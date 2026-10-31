//! The HTTP client the providers share, and the retry every request goes through.
use std::{sync::OnceLock, time::Duration};

use reqwest::{Client, RequestBuilder, Response, StatusCode};

/// How long a provider may go silent mid-response before the call fails.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Tries after the first for a rate limit, a transient server error or a failed connection.
const RETRIES: u32 = 2;
/// The longest Retry-After honoured; a longer wait fails the call instead.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(10);

/// One pooled client: connections are reused, and a long stream runs as long as bytes keep
/// arriving instead of being cut at a fixed total time.
pub(crate) fn client() -> Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(READ_TIMEOUT)
                .build()
                .unwrap_or_else(|_| Client::new())
        })
        .clone()
}

fn retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504 | 529)
}

fn retry_after(response: &Response) -> Option<Duration> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// Sends `request`, retrying a rate limit, a transient server error or a failed connection up to
/// twice with backoff (or the provider's Retry-After). The last response or error is returned.
pub(crate) async fn send(request: RequestBuilder) -> reqwest::Result<Response> {
    let mut next = request;
    let mut backoff = Duration::from_secs(1);
    for attempt in 0..=RETRIES {
        let retry = (attempt < RETRIES).then(|| next.try_clone()).flatten();
        let wait = match next.send().await {
            Ok(response) if retryable(response.status()) && retry.is_some() => {
                match retry_after(&response) {
                    Some(wait) if wait > MAX_RETRY_AFTER => return Ok(response),
                    Some(wait) => wait,
                    None => backoff,
                }
            }
            Err(error) if error.is_connect() && retry.is_some() => backoff,
            other => return other,
        };
        tracing::info!(
            attempt,
            wait_ms = wait.as_millis() as u64,
            "retrying provider request"
        );
        tokio::time::sleep(wait).await;
        backoff *= 2;
        next = retry.expect("a retry was cloned");
    }
    unreachable!("the last attempt returns")
}
