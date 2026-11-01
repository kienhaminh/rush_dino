use std::{collections::VecDeque, marker::PhantomData};

use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout},
};

/// What one caller of the app server accepts: its limits, the notifications it keeps while
/// waiting for a response, and the errors it reports.
pub(crate) trait Dialect {
    const MAX_LINE_BYTES: usize;
    const MAX_QUEUED_MESSAGES: usize;
    const MAX_QUEUED_BYTES: usize;
    const QUEUED: &'static [&'static str];
    /// Whether a server request is answered as unsupported before failing.
    const ANSWERS_REQUESTS: bool;

    fn failed() -> AppError;
    fn request_error(request: &Value) -> AppError;
    fn response_error(error: &Value) -> AppError;
    fn inspect(_notification: &Value) -> Result<()> {
        Ok(())
    }
}

pub(crate) struct Client<D: Dialect> {
    stdin: ChildStdin,
    stdout: Lines,
    next_id: u64,
    queued: VecDeque<(Value, usize)>,
    queued_bytes: usize,
    dialect: PhantomData<D>,
}

impl<D: Dialect> Client<D> {
    pub(crate) fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin,
            stdout: Lines {
                stdout,
                pending: Vec::new(),
                scanned: 0,
            },
            next_id: 1,
            queued: VecDeque::new(),
            queued_bytes: 0,
            dialect: PhantomData,
        }
    }

    pub(crate) async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write(json!({"method": method, "params": params}))
            .await
    }

    pub(crate) async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or_else(D::failed)?;
        self.write(json!({"id": id, "method": method, "params": params}))
            .await?;
        loop {
            let message = self.read().await?;
            if message.get("method").and_then(Value::as_str).is_some() {
                let message = self.accept(message).await?;
                self.queue(message)?;
                continue;
            }
            if message.get("id") != Some(&json!(id)) {
                return Err(D::failed());
            }
            if let Some(error) = message.get("error") {
                return Err(D::response_error(error));
            }
            return message.get("result").cloned().ok_or_else(D::failed);
        }
    }

    pub(crate) async fn next_notification(&mut self) -> Result<Value> {
        if let Some(message) = self.pop_queued() {
            return Ok(message);
        }
        let message = self.read().await?;
        if message.get("method").and_then(Value::as_str).is_some() {
            return self.accept(message).await;
        }
        Err(D::failed())
    }

    /// The first notification matching `wanted`, queued or read; others read meanwhile are queued.
    pub(crate) async fn wait_for(&mut self, wanted: impl Fn(&Value) -> bool) -> Result<Value> {
        if let Some(index) = self.queued.iter().position(|(message, _)| wanted(message)) {
            let (message, size) = self.queued.remove(index).ok_or_else(D::failed)?;
            self.queued_bytes = self.queued_bytes.saturating_sub(size);
            return Ok(message);
        }
        loop {
            let message = self.read().await?;
            if message.get("method").and_then(Value::as_str).is_none() {
                return Err(D::failed());
            }
            let message = self.accept(message).await?;
            if wanted(&message) {
                return Ok(message);
            }
            self.queue(message)?;
        }
    }

    pub(crate) fn pop_queued(&mut self) -> Option<Value> {
        let (message, size) = self.queued.pop_front()?;
        self.queued_bytes = self.queued_bytes.saturating_sub(size);
        Some(message)
    }

    async fn accept(&mut self, message: Value) -> Result<Value> {
        if let Some(id) = message.get("id") {
            if D::ANSWERS_REQUESTS {
                let _ = self
                    .write(json!({"id": id, "error": {"code": -32601, "message": "Unsupported request"}}))
                    .await;
            }
            return Err(D::request_error(&message));
        }
        D::inspect(&message)?;
        Ok(message)
    }

    fn queue(&mut self, message: Value) -> Result<()> {
        let method = message["method"].as_str().ok_or_else(D::failed)?;
        if !D::QUEUED.contains(&method) {
            return Ok(());
        }
        let size = serde_json::to_vec(&message).map_err(|_| D::failed())?.len();
        if size > D::MAX_LINE_BYTES
            || self.queued.len() >= D::MAX_QUEUED_MESSAGES
            || self.queued_bytes.saturating_add(size) > D::MAX_QUEUED_BYTES
        {
            return Err(D::failed());
        }
        self.queued_bytes += size;
        self.queued.push_back((message, size));
        Ok(())
    }

    async fn write(&mut self, value: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&value).map_err(|_| D::failed())?;
        if line.len() > D::MAX_LINE_BYTES {
            return Err(D::failed());
        }
        line.push(b'\n');
        self.stdin.write_all(&line).await.map_err(|_| D::failed())?;
        self.stdin.flush().await.map_err(|_| D::failed())
    }

    async fn read(&mut self) -> Result<Value> {
        self.stdout
            .next(D::MAX_LINE_BYTES)
            .await
            .ok_or_else(D::failed)
    }
}

struct Lines {
    stdout: ChildStdout,
    pending: Vec<u8>,
    scanned: usize,
}

impl Lines {
    async fn next(&mut self, max_line_bytes: usize) -> Option<Value> {
        let mut chunk = [0; 16 * 1024];
        loop {
            if let Some(end) = self.pending[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|end| end + self.scanned)
            {
                if end > max_line_bytes {
                    return None;
                }
                let mut line: Vec<u8> = self.pending.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.is_empty() {
                    return None;
                }
                return serde_json::from_slice(&line).ok();
            }
            if self.pending.len() > max_line_bytes {
                return None;
            }
            let read = self.stdout.read(&mut chunk).await.ok()?;
            if read == 0 {
                return None;
            }
            let previous = self.pending.len();
            self.pending.extend_from_slice(&chunk[..read]);
            self.scanned = previous;
        }
    }
}
