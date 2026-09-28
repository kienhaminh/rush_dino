use std::collections::VecDeque;

use super::{DictationEvent, MAX_TEXT_BYTES};
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout},
    sync::mpsc,
};

const MAX_LINE_BYTES: usize = 512 * 1024;
const MAX_QUEUED_BYTES: usize = 128 * 1024;
const MAX_QUEUED_MESSAGES: usize = 128;
const MAX_DONE_IDS: usize = 128;

pub(super) struct Client {
    stdin: ChildStdin,
    stdout: Lines,
    next_id: u64,
    queued: VecDeque<(Value, usize)>,
    queued_bytes: usize,
}

impl Client {
    pub(super) fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin,
            stdout: Lines::new(stdout),
            next_id: 1,
            queued: VecDeque::new(),
            queued_bytes: 0,
        }
    }

    pub(super) async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write(json!({"method": method, "params": params}))
            .await
    }

    pub(super) async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or_else(protocol_error)?;
        self.write(json!({"id": id, "method": method, "params": params}))
            .await?;
        loop {
            let message = self.stdout.next().await?;
            if let Some(incoming_method) = message
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                if message.get("id").is_some() {
                    return Err(self.reject_request(&message).await);
                }
                inspect_notification(&message)?;
                self.queue(message)?;
                if incoming_method == "error" {
                    return Err(reconnect_error());
                }
                continue;
            }
            if message.get("id") != Some(&json!(id)) {
                return Err(protocol_error());
            }
            if message.get("error").is_some() {
                let error = &message["error"];
                if error["code"] == 401 || error["status"] == 401 {
                    return Err(reconnect_error());
                }
                return Err(protocol_error());
            }
            return message.get("result").cloned().ok_or_else(protocol_error);
        }
    }

    pub(super) async fn next_notification(&mut self) -> Result<Value> {
        if let Some((message, size)) = self.queued.pop_front() {
            self.queued_bytes = self.queued_bytes.saturating_sub(size);
            return Ok(message);
        }
        let message = self.stdout.next().await?;
        if message.get("method").and_then(Value::as_str).is_some() {
            if message.get("id").is_some() {
                return Err(self.reject_request(&message).await);
            }
            inspect_notification(&message)?;
            return Ok(message);
        }
        Err(protocol_error())
    }

    pub(super) fn pop_queued(&mut self) -> Option<Value> {
        let (message, size) = self.queued.pop_front()?;
        self.queued_bytes = self.queued_bytes.saturating_sub(size);
        Some(message)
    }

    pub(super) async fn next_answer(&mut self, thread_id: &str) -> Result<String> {
        loop {
            if let Some(index) = self.queued.iter().position(|(message, _)| {
                message["method"] == "thread/realtime/sdp"
                    && message["params"]["threadId"].as_str() == Some(thread_id)
            }) {
                let (message, size) = self.queued.remove(index).ok_or_else(protocol_error)?;
                self.queued_bytes = self.queued_bytes.saturating_sub(size);
                return answer_from(&message, thread_id);
            }
            let message = self.stdout.next().await?;
            if message.get("method").and_then(Value::as_str).is_some() {
                if message.get("id").is_some() {
                    return Err(self.reject_request(&message).await);
                }
                inspect_notification(&message)?;
                if message["method"] == "thread/realtime/sdp"
                    && message["params"]["threadId"].as_str() == Some(thread_id)
                {
                    return answer_from(&message, thread_id);
                }
                self.queue(message)?;
                continue;
            }
            return Err(protocol_error());
        }
    }

    async fn reject_request(&mut self, message: &Value) -> AppError {
        if let Some(id) = message.get("id") {
            let _ = self
                .write(
                    json!({"id": id, "error": {"code": -32601, "message": "Unsupported request"}}),
                )
                .await;
        }
        protocol_error()
    }

    fn queue(&mut self, message: Value) -> Result<()> {
        let method = message["method"].as_str().ok_or_else(protocol_error)?;
        if !matches!(
            method,
            "thread/realtime/sdp"
                | "thread/realtime/transcript/delta"
                | "thread/realtime/transcript/done"
        ) {
            return Ok(());
        }
        let size = serde_json::to_vec(&message)
            .map_err(|_| protocol_error())?
            .len();
        if size > MAX_LINE_BYTES
            || self.queued.len() >= MAX_QUEUED_MESSAGES
            || self.queued_bytes.saturating_add(size) > MAX_QUEUED_BYTES
        {
            return Err(protocol_error());
        }
        self.queued_bytes += size;
        self.queued.push_back((message, size));
        Ok(())
    }

    async fn write(&mut self, value: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&value).map_err(|_| protocol_error())?;
        if line.len() > MAX_LINE_BYTES {
            return Err(protocol_error());
        }
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .await
            .map_err(|_| protocol_error())?;
        self.stdin.flush().await.map_err(|_| protocol_error())
    }
}

fn answer_from(message: &Value, thread_id: &str) -> Result<String> {
    let params = &message["params"];
    if params["threadId"].as_str() != Some(thread_id) {
        return Err(protocol_error());
    }
    params["sdp"]
        .as_str()
        .filter(|sdp| !sdp.trim().is_empty() && sdp.len() <= 64 * 1024)
        .map(str::to_owned)
        .ok_or_else(protocol_error)
}

fn inspect_notification(message: &Value) -> Result<()> {
    let method = message["method"].as_str().ok_or_else(protocol_error)?;
    if matches!(method, "error" | "thread/realtime/error" | "turn/started") {
        return Err(protocol_error());
    }
    let lower = method.to_ascii_lowercase();
    if lower.contains("tool")
        || lower.contains("handoff")
        || lower.contains("delegate")
        || lower.starts_with("commandexecution/")
        || lower.starts_with("collabagent/")
        || lower.starts_with("spawnagent/")
    {
        return Err(protocol_error());
    }
    if method == "item/started" && message["params"]["item"]["type"].as_str() != Some("userMessage")
    {
        return Err(protocol_error());
    }
    Ok(())
}

pub(super) struct TranscriptDraft {
    complete: Vec<String>,
    current: String,
    done_ids: VecDeque<String>,
    bytes: usize,
}

impl TranscriptDraft {
    pub(super) fn new() -> Self {
        Self {
            complete: Vec::new(),
            current: String::new(),
            done_ids: VecDeque::new(),
            bytes: 0,
        }
    }

    pub(super) async fn accept(
        &mut self,
        message: &Value,
        thread_id: &str,
        events: &mpsc::Sender<DictationEvent>,
    ) -> Result<()> {
        let method = message["method"].as_str().unwrap_or_default();
        let params = &message["params"];
        if params["threadId"].as_str() != Some(thread_id) || params["role"].as_str() != Some("user")
        {
            return Ok(());
        }
        match method {
            "thread/realtime/transcript/delta" => {
                let delta = params["delta"].as_str().ok_or_else(protocol_error)?;
                if delta.is_empty() {
                    return Ok(());
                }
                if self.bytes.saturating_add(delta.len()) > MAX_TEXT_BYTES {
                    return Err(protocol_error());
                }
                self.current.push_str(delta);
                self.bytes += delta.len();
                self.emit(events, false).await
            }
            "thread/realtime/transcript/done" => {
                let text = params["text"].as_str().ok_or_else(protocol_error)?;
                if text.is_empty() {
                    return Ok(());
                }
                if text.len() > MAX_TEXT_BYTES {
                    return Err(protocol_error());
                }
                let item_id = params["itemId"]
                    .as_str()
                    .filter(|id| id.len() <= 256)
                    .map(str::to_owned);
                if item_id
                    .as_ref()
                    .is_some_and(|id| self.done_ids.contains(id))
                {
                    return Ok(());
                }
                let complete_bytes = self.complete.iter().map(String::len).sum::<usize>();
                if complete_bytes
                    .saturating_add(self.complete.len())
                    .saturating_add(text.len())
                    > MAX_TEXT_BYTES
                {
                    return Err(protocol_error());
                }
                self.current.clear();
                self.current.push_str(text);
                self.complete.push(std::mem::take(&mut self.current));
                self.bytes = self.complete.iter().map(String::len).sum::<usize>()
                    + self.complete.len().saturating_sub(1);
                if let Some(id) = item_id {
                    self.done_ids.push_back(id);
                    while self.done_ids.len() > MAX_DONE_IDS {
                        self.done_ids.pop_front();
                    }
                }
                self.emit(events, true).await
            }
            _ => Ok(()),
        }
    }

    pub(super) fn has_pending_text(&self) -> bool {
        !self.current.is_empty()
    }

    async fn emit(&self, events: &mpsc::Sender<DictationEvent>, is_final: bool) -> Result<()> {
        let text = self
            .complete
            .iter()
            .map(String::as_str)
            .chain((!self.current.is_empty()).then_some(self.current.as_str()))
            .collect::<Vec<_>>()
            .join(" ");
        if text.len() > MAX_TEXT_BYTES {
            return Err(protocol_error());
        }
        events
            .send(DictationEvent::Transcript { text, is_final })
            .await
            .map_err(|_| protocol_error())
    }
}

struct Lines {
    stdout: ChildStdout,
    pending: Vec<u8>,
    scanned: usize,
}
impl Lines {
    fn new(stdout: ChildStdout) -> Self {
        Self {
            stdout,
            pending: Vec::new(),
            scanned: 0,
        }
    }
    async fn next(&mut self) -> Result<Value> {
        let mut chunk = [0; 16 * 1024];
        loop {
            if let Some(end) = self.pending[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|end| end + self.scanned)
            {
                if end > MAX_LINE_BYTES {
                    return Err(protocol_error());
                }
                let mut line: Vec<u8> = self.pending.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.is_empty() {
                    return Err(protocol_error());
                }
                return serde_json::from_slice(&line).map_err(|_| protocol_error());
            }
            if self.pending.len() > MAX_LINE_BYTES {
                return Err(protocol_error());
            }
            let read = self
                .stdout
                .read(&mut chunk)
                .await
                .map_err(|_| protocol_error())?;
            if read == 0 || self.pending.len().saturating_add(read) > MAX_LINE_BYTES + chunk.len() {
                return Err(protocol_error());
            }
            let previous = self.pending.len();
            self.pending.extend_from_slice(&chunk[..read]);
            self.scanned = previous;
        }
    }
}

fn protocol_error() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: "Codex dictation could not continue. Reconnect OpenAI in Settings and try again."
            .into(),
    })
}
fn reconnect_error() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message: "OpenAI OAuth needs to be reconnected in Settings before dictation can continue."
            .into(),
    })
}
