//! Shared HTTP client, incremental Server-Sent Events (SSE) parser, and SSE stream driver used
//! by all provider transports.
use std::ops::ControlFlow;

use futures::StreamExt;
use reqwest::{Client, RequestBuilder};
use rushdino_common::ProviderFailure;
use tokio::{sync::mpsc, time::Instant};

use crate::{
    constants::{HTTP_CONNECT_TIMEOUT as CONNECT_TIMEOUT, HTTP_READ_TIMEOUT as READ_TIMEOUT},
    provider::types::ChatChunk,
};

/// Builds an HTTP client configured for streaming LLM requests.
pub fn http_client() -> Client {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// One complete SSE frame (`event:` optional, `data:` lines joined with `\n`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental UTF-8 SSE parser handling arbitrary chunk boundaries and `\r\n` or `\n` endings.
#[derive(Default)]
pub struct SseParser {
    line_buf: Vec<u8>,
    event: Option<String>,
    data_lines: Vec<String>,
    prev_cr: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes from an HTTP chunk and returns all complete SSE events parsed so far.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            if byte == b'\n' && self.prev_cr {
                self.prev_cr = false;
                continue;
            }
            self.prev_cr = byte == b'\r';
            if byte == b'\n' || byte == b'\r' {
                let line = String::from_utf8_lossy(&self.line_buf).into_owned();
                self.line_buf.clear();
                if let Some(ev) = self.process_line(&line) {
                    events.push(ev);
                }
            } else {
                self.line_buf.push(byte);
            }
        }
        events
    }

    /// Flushes any trailing buffered event at end-of-stream.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if !self.line_buf.is_empty() {
            let line = String::from_utf8_lossy(&self.line_buf).into_owned();
            self.line_buf.clear();
            let _ = self.process_line(&line);
        }
        self.flush_event()
    }

    fn process_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.flush_event();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            self.event = Some(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        } else if let Some(rest) = line.strip_prefix("data:") {
            self.data_lines
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        } else if line == "data" {
            self.data_lines.push(String::new());
        }
        None
    }

    fn flush_event(&mut self) -> Option<SseEvent> {
        if self.data_lines.is_empty() {
            self.event = None;
            return None;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        Some(SseEvent {
            event: self.event.take(),
            data,
        })
    }
}

/// Runs an async stream reader task until completion or until the caller drops the receiver.
pub(crate) fn spawn_stream<F>(caller: mpsc::Sender<ChatChunk>, reader: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        tokio::select! {
            () = caller.closed() => {}
            () = reader => {}
        }
    });
}

/// Sends one HTTP SSE request, feeds parsed frames to `on_event`, attaches TTFT / total_ms
/// timings, and emits structured [`ProviderFailure`] errors on transport/HTTP failures.
pub(crate) async fn drive_sse_stream<F, E>(
    tx: mpsc::Sender<ChatChunk>,
    request: RequestBuilder,
    mut on_event: F,
    on_eof: E,
) where
    F: FnMut(SseEvent) -> ControlFlow<ChatChunk, Vec<ChatChunk>>,
    E: FnOnce() -> ChatChunk,
{
    let started = Instant::now();
    let response = match request.send().await {
        Ok(res) => res,
        Err(err) => {
            let _ = tx
                .send(ChatChunk::failed(ProviderFailure::request(
                    &err,
                    READ_TIMEOUT,
                )))
                .await;
            return;
        }
    };

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let _ = tx
            .send(ChatChunk::failed(ProviderFailure::http(status, &body)))
            .await;
        return;
    }

    let mut parser = SseParser::new();
    let mut ttft_ms: Option<i64> = None;
    let mut bytes_stream = response.bytes_stream();

    while let Some(item) = bytes_stream.next().await {
        let bytes = match item {
            Ok(b) => b,
            Err(err) => {
                let _ = tx
                    .send(ChatChunk::failed(ProviderFailure::stream(err.to_string())))
                    .await;
                return;
            }
        };

        for event in parser.push(&bytes) {
            match on_event(event) {
                ControlFlow::Continue(chunks) => {
                    for chunk in chunks {
                        if ttft_ms.is_none()
                            && (!chunk.delta.is_empty()
                                || chunk.thinking_delta.is_some()
                                || !chunk.tool_calls.is_empty())
                        {
                            ttft_ms = Some(started.elapsed().as_millis() as i64);
                        }
                        if tx.send(chunk).await.is_err() {
                            return;
                        }
                    }
                }
                ControlFlow::Break(final_chunk) => {
                    send_final(&tx, final_chunk, ttft_ms, started).await;
                    return;
                }
            }
        }
    }

    if let Some(event) = parser.finish() {
        match on_event(event) {
            ControlFlow::Continue(chunks) => {
                for chunk in chunks {
                    if tx.send(chunk).await.is_err() {
                        return;
                    }
                }
            }
            ControlFlow::Break(final_chunk) => {
                send_final(&tx, final_chunk, ttft_ms, started).await;
                return;
            }
        }
    }

    send_final(&tx, on_eof(), ttft_ms, started).await;
}

async fn send_final(
    tx: &mpsc::Sender<ChatChunk>,
    mut chunk: ChatChunk,
    ttft_ms: Option<i64>,
    started: Instant,
) {
    chunk.done = true;
    chunk.ttft_ms = ttft_ms;
    chunk.total_ms = Some(started.elapsed().as_millis() as i64);
    let _ = tx.send(chunk).await;
}
