//! Epochs: prompt snapshots a conversation or Plan run keeps until a boundary.
mod store;

use chrono::{DateTime, Local, NaiveTime, Utc};
use rushdino_common::models::{Message, Role};
use rushdino_providers::types::ToolDefinition;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::system_prompt::PromptLayers;

pub use store::EpochStore;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochAgent {
    pub name: String,
    pub system_prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochSnapshot {
    pub layers: PromptLayers,
    /// Sorted by name.
    pub agents: Vec<EpochAgent>,
    pub tool_digest: String,
}

impl EpochSnapshot {
    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(&(&self.layers, &self.agents, &self.tool_digest))
            .expect("epoch snapshot serializes");
        format!("{:x}", Sha256::digest(bytes))
    }
}

#[derive(Debug, Clone)]
pub struct Epoch {
    pub id: String,
    pub digest: String,
    pub snapshot: EpochSnapshot,
}

impl Epoch {
    pub fn system_message(&self) -> Message {
        let layers = &self.snapshot.layers;
        let mut msg = Message::new(
            uuid::Uuid::new_v4().to_string(),
            Role::System,
            layers.full_prompt(),
        );
        msg.system_layers = Some(layers.as_vec());
        msg
    }

    pub fn agent_prompt(&self, name: &str) -> Option<&str> {
        self.snapshot
            .agents
            .iter()
            .find(|agent| agent.name == name)
            .map(|agent| agent.system_prompt.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochStatus {
    pub epoch_id: Option<String>,
    pub pending_changes: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochRefresh {
    pub epoch_id: String,
    pub previous_epoch_id: Option<String>,
    pub pending_changes: bool,
}

pub fn tool_digest(defs: &[ToolDefinition]) -> String {
    let mut sorted: Vec<_> = defs
        .iter()
        .map(|d| (&d.name, &d.description, &d.parameters))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let bytes = serde_json::to_vec(&sorted).expect("tool definitions serialize");
    format!("{:x}", Sha256::digest(bytes))
}

pub fn parse_window(window: &str) -> Option<NaiveTime> {
    let parsed = NaiveTime::parse_from_str(window.trim(), "%H:%M").ok();
    if parsed.is_none() {
        tracing::warn!(
            window,
            "invalid [prompt] epoch_window; scheduled epoch boundaries are off"
        );
    }
    parsed
}

/// The most recent scheduled window start at or before `now`, in UTC.
pub fn last_window_start(now: DateTime<Local>, time: NaiveTime) -> Option<DateTime<Utc>> {
    let today = now.date_naive().and_time(time);
    let start = today.and_local_timezone(Local).earliest()?;
    let start = if start > now {
        (today - chrono::Duration::days(1))
            .and_local_timezone(Local)
            .earliest()?
    } else {
        start
    };
    Some(start.with_timezone(&Utc))
}

/// Ids of persisted history in a prepared request: everything but the system
/// prompt and ephemeral context.
pub fn history_ids(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role != Role::System && m.is_ephemeral != Some(true))
        .map(|m| m.id.clone())
        .collect()
}

/// Compaction replaced part of the history the request started with.
pub fn history_compacted(history_ids: &[String], after: &[Message]) -> bool {
    history_ids
        .iter()
        .any(|id| !after.iter().any(|m| &m.id == id))
}
