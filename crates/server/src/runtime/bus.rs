//! Per-conversation live event bus (SSE deltas + change invalidations) and active run state.
use std::{collections::HashMap, sync::RwLock};

use rushdino_agent::steering::SteeringInbox;
use rushdino_common::models::Message;
use serde::Serialize;
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

/// JSON payload emitted on SSE `event: delta`, matching Desktop's `LiveStreamDeltaEvent`.
#[derive(Debug, Clone, Serialize)]
pub struct LiveDelta {
    pub run_id: String,
    pub text_delta: String,
    pub thinking_delta: String,
    pub reset: bool,
}

/// Frame broadcast on `/api/conversations/:id/events`.
#[derive(Debug, Clone)]
pub enum ConversationEvent {
    Changed,
    Delta(LiveDelta),
}

/// Live status step shown beside Main bot in Desktop (`update_status`).
#[derive(Debug, Clone, Serialize)]
pub struct RunPlanStep {
    pub title: String,
    pub status: String,
}

/// Public snapshot of a run serialized to Desktop's `ConversationRun`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSnapshot {
    pub id: String,
    pub bot_id: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abort_requested: Option<bool>,
    pub plan: Vec<RunPlanStep>,
}

struct RunEntry {
    snapshot: RunSnapshot,
    cancel: CancellationToken,
    steering: SteeringInbox,
}

/// Active run metadata returned when a mid-run user message is admitted into its [`SteeringInbox`].
pub(crate) struct SteeredTarget {
    pub snapshot: RunSnapshot,
    pub seq: u64,
    pub steering: SteeringInbox,
    pub cancel: CancellationToken,
}

/// Tracks active runs and per-conversation SSE broadcast channels.
#[derive(Default)]
pub struct RunBus {
    channels: RwLock<HashMap<String, broadcast::Sender<ConversationEvent>>>,
    runs: RwLock<HashMap<String, RunEntry>>,
    active_by_conversation: RwLock<HashMap<String, String>>,
    slot_released: Notify,
}

impl RunBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self, conversation_id: &str) -> broadcast::Receiver<ConversationEvent> {
        let mut guard = self.channels.write().unwrap_or_else(|e| e.into_inner());
        guard
            .entry(conversation_id.to_owned())
            .or_insert_with(|| broadcast::channel(128).0)
            .subscribe()
    }

    pub fn emit_changed(&self, conversation_id: &str) {
        self.send(conversation_id, ConversationEvent::Changed);
    }

    pub fn emit_delta(&self, conversation_id: &str, delta: LiveDelta) {
        self.send(conversation_id, ConversationEvent::Delta(delta));
    }

    fn send(&self, conversation_id: &str, event: ConversationEvent) {
        let guard = self.channels.read().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.get(conversation_id) {
            let _ = tx.send(event);
        }
    }

    /// Registers a new running turn for `conversation_id`, failing if one is already active.
    pub fn begin_run(
        &self,
        run_id: String,
        bot_id: String,
        conversation_id: String,
        provider: Option<String>,
        model: Option<String>,
    ) -> Result<(RunSnapshot, CancellationToken), String> {
        let mut active = self
            .active_by_conversation
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing_id) = active.get(&conversation_id) {
            return Err(format!(
                "conversation '{conversation_id}' already has an active run '{existing_id}'"
            ));
        }

        let cancel = CancellationToken::new();
        let snapshot = RunSnapshot {
            id: run_id.clone(),
            bot_id,
            state: "running".to_owned(),
            error: None,
            title: None,
            active_tool: None,
            provider,
            model,
            conversation_id: Some(conversation_id.clone()),
            abort_requested: Some(false),
            plan: Vec::new(),
        };

        active.insert(conversation_id.clone(), run_id.clone());
        self.runs.write().unwrap_or_else(|e| e.into_inner()).insert(
            run_id,
            RunEntry {
                snapshot: snapshot.clone(),
                cancel: cancel.clone(),
                steering: SteeringInbox::new(),
            },
        );
        drop(active);
        self.emit_changed(&conversation_id);
        Ok((snapshot, cancel))
    }

    pub(crate) fn steering_for(&self, run_id: &str) -> Option<SteeringInbox> {
        self.runs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(run_id)
            .map(|e| e.steering.clone())
    }

    /// Attempts to steer `message` into the currently active run for `conversation_id`.
    /// Returns `None` if no active run exists or its closing barrier has already sealed.
    pub(crate) fn try_steer(
        &self,
        conversation_id: &str,
        message: Message,
    ) -> Option<SteeredTarget> {
        let run_id = {
            let active = self
                .active_by_conversation
                .read()
                .unwrap_or_else(|e| e.into_inner());
            active.get(conversation_id)?.clone()
        };
        self.try_steer_run(&run_id, message)
    }

    /// Attempts to steer `message` into a specific `run_id` while it is still open.
    pub(crate) fn try_steer_run(&self, run_id: &str, message: Message) -> Option<SteeredTarget> {
        let guard = self.runs.read().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(run_id)?;
        if entry.snapshot.state != "running" || entry.cancel.is_cancelled() {
            return None;
        }
        let seq = entry.steering.push(message)?;
        Some(SteeredTarget {
            snapshot: entry.snapshot.clone(),
            seq,
            steering: entry.steering.clone(),
            cancel: entry.cancel.clone(),
        })
    }

    /// Waits until `conversation_id` has no active run slot.
    pub(crate) async fn wait_idle(&self, conversation_id: &str) {
        loop {
            let notified = self.slot_released.notified();
            if self.active_run_for(conversation_id).is_none() {
                return;
            }
            notified.await;
        }
    }

    pub fn set_status(&self, run_id: &str, status: String) {
        let conv_id = {
            let mut guard = self.runs.write().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get_mut(run_id) else {
                return;
            };
            entry.snapshot.plan = vec![RunPlanStep {
                title: status,
                status: "in_progress".to_owned(),
            }];
            entry.snapshot.conversation_id.clone()
        };
        if let Some(id) = conv_id {
            self.emit_changed(&id);
        }
    }

    pub fn set_active_tool(&self, run_id: &str, tool_name: Option<String>) {
        let conv_id = {
            let mut guard = self.runs.write().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get_mut(run_id) else {
                return;
            };
            entry.snapshot.active_tool = tool_name;
            entry.snapshot.conversation_id.clone()
        };
        if let Some(id) = conv_id {
            self.emit_changed(&id);
        }
    }

    pub fn finish_run(&self, run_id: &str, final_state: &str, error: Option<String>) {
        let conv_id = {
            let mut guard = self.runs.write().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get_mut(run_id) else {
                return;
            };
            entry.snapshot.state = final_state.to_owned();
            entry.snapshot.error = error;
            entry.snapshot.active_tool = None;
            entry.snapshot.plan.clear();
            entry.steering.force_close();
            entry.snapshot.conversation_id.clone()
        };
        if let Some(id) = conv_id {
            let mut active = self
                .active_by_conversation
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if active.get(&id).is_some_and(|active_id| active_id == run_id) {
                active.remove(&id);
            }
            drop(active);
            self.slot_released.notify_waiters();
            self.emit_changed(&id);
        }
    }

    pub fn abort_run(&self, run_id: &str) -> Option<RunSnapshot> {
        let (snapshot, conv_id) = {
            let mut guard = self.runs.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard.get_mut(run_id)?;
            entry.snapshot.abort_requested = Some(true);
            entry.steering.force_close();
            entry.cancel.cancel();
            (
                entry.snapshot.clone(),
                entry.snapshot.conversation_id.clone(),
            )
        };
        if let Some(id) = conv_id {
            self.emit_changed(&id);
        }
        Some(snapshot)
    }

    pub fn get_run(&self, run_id: &str) -> Option<RunSnapshot> {
        self.runs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(run_id)
            .map(|e| e.snapshot.clone())
    }

    pub fn active_run_for(&self, conversation_id: &str) -> Option<RunSnapshot> {
        let run_id = self
            .active_by_conversation
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)?
            .clone();
        self.get_run(&run_id)
    }

    pub fn active_run_for_bot(&self, bot_id: &str) -> Option<RunSnapshot> {
        let active_ids: Vec<String> = self
            .active_by_conversation
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        let runs = self.runs.read().unwrap_or_else(|e| e.into_inner());
        active_ids.into_iter().find_map(|id| {
            runs.get(&id)
                .filter(|entry| entry.snapshot.bot_id == bot_id)
                .map(|entry| entry.snapshot.clone())
        })
    }

    pub fn any_active_run(&self) -> Option<RunSnapshot> {
        let run_id = self
            .active_by_conversation
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .next()?
            .clone();
        self.get_run(&run_id)
    }
}
