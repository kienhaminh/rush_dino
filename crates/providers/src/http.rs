//! The HTTP client the providers share, and the retry every request goes through.
use std::{sync::OnceLock, time::Duration};

use futures::{Stream, StreamExt};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use rushdino_common::ProviderFailure;
use tokio::time::{timeout_at, Instant};

/// The transport limit also bounds non-streaming requests.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(120);
const FIRST_SIGNAL_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Only decoded content or tool progress advances this deadline, never SSE heartbeats.
pub(crate) struct StreamWatchdog {
    deadline: Instant,
    started: bool,
}

impl StreamWatchdog {
    pub(crate) fn new(start: Instant) -> Self {
        Self {
            deadline: start + FIRST_SIGNAL_TIMEOUT,
            started: false,
        }
    }

    pub(crate) fn progress(&mut self) {
        self.started = true;
        self.deadline = Instant::now() + STREAM_IDLE_TIMEOUT;
    }

    pub(crate) async fn wait<T>(
        &self,
        next: impl std::future::Future<Output = T>,
    ) -> Result<T, ProviderFailure> {
        match timeout_at(self.deadline, next).await {
            Ok(item) if Instant::now() < self.deadline => Ok(item),
            _ => Err(self.failure()),
        }
    }

    fn failure(&self) -> ProviderFailure {
        ProviderFailure::stalled(
            self.started,
            if self.started {
                STREAM_IDLE_TIMEOUT
            } else {
                FIRST_SIGNAL_TIMEOUT
            },
        )
    }

    pub(crate) async fn next<S, T>(
        &self,
        stream: &mut S,
    ) -> Option<std::result::Result<T, ProviderFailure>>
    where
        S: Stream<Item = reqwest::Result<T>> + Unpin,
    {
        match self.wait(stream.next()).await {
            Ok(Some(Ok(chunk))) => Some(Ok(chunk)),
            Ok(Some(Err(error))) if !error.is_timeout() => Some(Err(ProviderFailure::stream(
                format!("stream dropped: {error}"),
            ))),
            Ok(None) => None,
            _ => Some(Err(self.failure())),
        }
    }
}

/// The first-content deadline includes headers, retries and the successful response body.
pub(crate) async fn send_stream(
    request: RequestBuilder,
    start: Instant,
) -> std::result::Result<Response, ProviderFailure> {
    let watchdog = StreamWatchdog::new(start);
    let response = timeout_at(watchdog.deadline, send(request))
        .await
        .map_err(|_| watchdog.failure())?
        .map_err(|error| {
            if error.is_timeout() && !error.is_connect() {
                watchdog.failure()
            } else {
                ProviderFailure::request(&error, READ_TIMEOUT)
            }
        })?;
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let body = timeout_at(watchdog.deadline, response.text())
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .unwrap_or_else(|| "provider error body unavailable".into());
    Err(ProviderFailure::http(status, &body))
}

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
                .tcp_nodelay(true)
                .tcp_keepalive(Some(Duration::from_secs(30)))
                .http2_keep_alive_interval(Some(Duration::from_secs(30)))
                .http2_adaptive_window(true)
                .pool_idle_timeout(Some(Duration::from_secs(90)))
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

/// Incremental byte buffer for SSE streams that slices complete `\n`-terminated lines
/// without shifting unread bytes on every line and without splitting multi-byte UTF-8 across chunks.
#[derive(Default)]
pub(crate) struct SseLineBuffer {
    bytes: Vec<u8>,
    read_pos: usize,
}

impl SseLineBuffer {
    pub(crate) fn push_chunk(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
    }

    /// Returns the next `\n`-terminated line slice (excluding `\n` and trailing `\r`), if any.
    pub(crate) fn next_line(&mut self) -> Option<&[u8]> {
        let rel_idx = self.bytes[self.read_pos..]
            .iter()
            .position(|&b| b == b'\n')?;
        let line_end = self.read_pos + rel_idx;
        let line = &self.bytes[self.read_pos..line_end];
        self.read_pos = line_end + 1;
        Some(line.strip_suffix(b"\r").unwrap_or(line))
    }

    /// Compacts already-consumed bytes once per network chunk.
    pub(crate) fn compact(&mut self) {
        if self.read_pos == self.bytes.len() {
            self.bytes.clear();
            self.read_pos = 0;
        } else if self.read_pos > 0 {
            self.bytes.drain(..self.read_pos);
            self.read_pos = 0;
        }
    }
}
