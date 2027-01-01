//! Mid-run user steering inbox with an atomic closing barrier and fast stop/steer triage.
use std::sync::{Arc, Mutex};

use crate::provider::types::{ChatRequest, ChatResponse, ThinkingLevel};
use rushdino_common::models::{Message, Role};
use tokio::sync::Notify;

use crate::{
    constants::{TRIAGE_MAX_TOKENS, TRIAGE_TEMPERATURE},
    react_loop::ModelClient,
};

/// Prompt compiled from `crates/agent/src/prompts/triage.md`.
pub const TRIAGE_PROMPT: &str = include_str!("prompts/triage.md");

/// Classification returned by [`triage_message`] when a user messages a busy bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriageDecision {
    Stop,
    Steer,
}

#[derive(Debug, Default)]
struct InboxState {
    pending: Vec<Message>,
    closed: bool,
    pushed_seq: u64,
    drained_seq: u64,
}

#[derive(Debug, Default)]
struct InboxInner {
    state: Mutex<InboxState>,
    pushed: Notify,
    drained: Notify,
}

/// Thread-safe in-memory inbox for user messages arriving during an active bot run.
#[derive(Debug, Clone, Default)]
pub struct SteeringInbox {
    inner: Arc<InboxInner>,
}

impl SteeringInbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues `message` if the run is still open, returning its monotonic sequence number,
    /// or `None` once [`Self::try_close`] has sealed the inbox.
    pub fn push(&self, message: Message) -> Option<u64> {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed {
            return None;
        }
        guard.pushed_seq += 1;
        let seq = guard.pushed_seq;
        guard.pending.push(message);
        drop(guard);
        self.inner.pushed.notify_waiters();
        Some(seq)
    }

    /// Returns `true` when at least one unread user message is waiting.
    pub fn has_pending(&self) -> bool {
        let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        !guard.pending.is_empty()
    }

    /// Returns `true` once `seq` has been drained by the active loop (or the inbox closed).
    pub fn is_drained(&self, seq: u64) -> bool {
        let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.drained_seq >= seq || guard.closed
    }

    /// Waits until `seq` has been drained by the active loop or the inbox is closed.
    pub async fn wait_drained(&self, seq: u64) {
        loop {
            let notified = self.inner.drained.notified();
            if self.is_drained(seq) {
                return;
            }
            notified.await;
        }
    }

    /// Drains all queued steering messages in FIFO order.
    pub fn drain(&self) -> Vec<Message> {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.pending.is_empty() {
            return Vec::new();
        }
        let msgs = std::mem::take(&mut guard.pending);
        guard.drained_seq = guard.pushed_seq;
        drop(guard);
        self.inner.drained.notify_waiters();
        msgs
    }

    /// Atomic closing barrier: seals the inbox when empty (`Ok(())`), or drains and returns any
    /// messages that arrived right before completion (`Err(messages)`) without closing.
    pub fn try_close(&self) -> Result<(), Vec<Message>> {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.pending.is_empty() {
            let msgs = std::mem::take(&mut guard.pending);
            guard.drained_seq = guard.pushed_seq;
            drop(guard);
            self.inner.drained.notify_waiters();
            return Err(msgs);
        }
        guard.closed = true;
        guard.drained_seq = guard.pushed_seq;
        drop(guard);
        self.inner.drained.notify_waiters();
        Ok(())
    }

    /// Marks the inbox closed unconditionally (used on hard abort or fatal error).
    pub fn force_close(&self) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        drop(guard);
        self.inner.drained.notify_waiters();
    }
}

/// Lightweight classifier deciding whether an unread mid-run user message is an explicit stop
/// request (`Stop`) or a normal steering/side message (`Steer`). Defaults to `Steer` on any error.
pub async fn triage_message(
    model: &dyn ModelClient,
    message: &str,
    active_tool: Option<&str>,
) -> TriageDecision {
    let context = match active_tool {
        Some(tool) => format!("Bot is currently running tool `{tool}`.\nUser message: {message}"),
        None => format!("Bot is currently thinking/responding.\nUser message: {message}"),
    };
    let request = ChatRequest {
        messages: vec![
            Message::new("triage-sys", Role::System, TRIAGE_PROMPT.trim()),
            Message::new("triage-usr", Role::User, context),
        ],
        tools: None,
        temperature: Some(TRIAGE_TEMPERATURE),
        max_tokens: Some(TRIAGE_MAX_TOKENS),
        model: None,
        thinking_level: Some(ThinkingLevel::Off),
        ..Default::default()
    };

    let Ok(stream) = model.stream(request).await else {
        return TriageDecision::Steer;
    };
    let Ok(response) = ChatResponse::collect(stream).await else {
        return TriageDecision::Steer;
    };
    if response.content.trim().eq_ignore_ascii_case("stop") {
        TriageDecision::Stop
    } else {
        TriageDecision::Steer
    }
}
