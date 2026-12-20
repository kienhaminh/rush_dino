use std::collections::VecDeque;

use super::{DictationEvent, MAX_TEXT_BYTES};
use crate::codex_app_server::Dialect;
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};
use serde_json::Value;
use tokio::sync::mpsc;

const MAX_DONE_IDS: usize = 128;

pub(super) struct Dictation;

impl Dialect for Dictation {
    const MAX_LINE_BYTES: usize = 512 * 1024;
    const MAX_QUEUED_MESSAGES: usize = 128;
    const MAX_QUEUED_BYTES: usize = 128 * 1024;
    const QUEUED: &'static [&'static str] = &[
        "thread/realtime/started",
        "thread/realtime/sdp",
        "thread/realtime/transcript/delta",
        "thread/realtime/transcript/done",
        "thread/realtime/closed",
    ];
    const ANSWERS_REQUESTS: bool = true;

    fn failed() -> AppError {
        protocol_error()
    }
    fn request_error(_: &Value) -> AppError {
        protocol_error()
    }
    fn response_error(error: &Value) -> AppError {
        if error["code"] == 401 || error["status"] == 401 {
            reconnect_error()
        } else {
            protocol_error()
        }
    }
    fn inspect(notification: &Value) -> Result<()> {
        inspect_notification(notification)
    }
}

pub(super) type Client = crate::codex_app_server::Client<Dictation>;

pub(super) async fn next_answer(client: &mut Client, thread_id: &str) -> Result<String> {
    let message = client
        .wait_for(|message| {
            message["method"] == "thread/realtime/sdp"
                && message["params"]["threadId"].as_str() == Some(thread_id)
        })
        .await?;
    answer_from(&message, thread_id)
}

pub(super) async fn wait_started(client: &mut Client, thread_id: &str) -> Result<()> {
    let _ = client
        .wait_for(|message| {
            message["method"] == "thread/realtime/started"
                && message["params"]["threadId"].as_str() == Some(thread_id)
        })
        .await?;
    Ok(())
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
        if let Some(is_final) = self.apply(message, thread_id)? {
            self.emit(events, is_final).await?;
        }
        Ok(())
    }

    pub(super) fn accept_silent(&mut self, message: &Value, thread_id: &str) -> Result<bool> {
        Ok(self.apply(message, thread_id)?.is_some())
    }

    fn apply(&mut self, message: &Value, thread_id: &str) -> Result<Option<bool>> {
        let method = message["method"].as_str().unwrap_or_default();
        let params = &message["params"];
        if params["threadId"].as_str() != Some(thread_id) || params["role"].as_str() != Some("user")
        {
            return Ok(None);
        }
        match method {
            "thread/realtime/transcript/delta" => {
                let delta = params["delta"].as_str().ok_or_else(protocol_error)?;
                if delta.is_empty() {
                    return Ok(None);
                }
                if self.bytes.saturating_add(delta.len()) > MAX_TEXT_BYTES {
                    return Err(protocol_error());
                }
                self.current.push_str(delta);
                self.bytes += delta.len();
                Ok(Some(false))
            }
            "thread/realtime/transcript/done" => {
                let text = params["text"].as_str().ok_or_else(protocol_error)?;
                if text.is_empty() {
                    return Ok(None);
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
                    return Ok(None);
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
                Ok(Some(true))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn has_pending_text(&self) -> bool {
        !self.current.is_empty()
    }

    pub(super) fn has_any_text(&self) -> bool {
        !self.complete.is_empty() || !self.current.is_empty()
    }

    pub(super) fn final_text(&self) -> String {
        self.complete
            .iter()
            .map(String::as_str)
            .chain((!self.current.is_empty()).then_some(self.current.as_str()))
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_owned()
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
