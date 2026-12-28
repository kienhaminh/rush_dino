//! Persistent store for inter-agent messages backed by SQLite.

mod queries;
mod send;
pub(crate) use send::insert_structured;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::{chat_prompt, Result};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentMessageState {
    #[default]
    Pending,
    Processing,
    Processed,
    Failed,
}

impl AgentMessageState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Processed => "processed",
            Self::Failed => "failed",
        }
    }

    fn from_db(value: &str) -> Self {
        match value {
            "pending" => Self::Pending,
            "processing" => Self::Processing,
            "failed" => Self::Failed,
            _ => Self::Processed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMessage {
    #[serde(skip)]
    pub(crate) group_attempt: Option<String>,
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    pub read: bool,
    pub created_at: String,
    pub state: AgentMessageState,
    pub reply_to_message_id: Option<String>,
    pub failure_reason: Option<String>,
    pub assignment_tier: Option<String>,
    pub assignment_profile_id: Option<String>,
    pub assignment_model: Option<String>,
    pub mission_id: Option<String>,
    pub root_chat_conversation_id: Option<String>,
    pub root_run_id: Option<String>,
    pub loop_id: Option<String>,
    pub kind: String,
    pub expected_proof: Option<String>,
    pub boundaries: Option<String>,
    pub artifact_refs: Vec<String>,
    pub hop_count: u8,
    /// The server-built channel card of a channel turn (docs/features/channels.md).
    pub channel_card: Option<String>,
    /// Where content written outside the workspace had reached the sender's run before it sent
    /// this message (tool names); empty when it had not.
    pub outside_sources: Vec<String>,
    /// Optional structured rich content blocks (e.g. interactive UI widgets) rendered in Desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<rushdino_common::RichContent>,
}

#[derive(Debug, Clone, Default)]
pub struct SendMessageOptions {
    /// The id to store the message under; a new one when unset. A sender that records the id
    /// elsewhere before the message can be claimed picks it first.
    pub id: Option<String>,
    pub from: String,
    pub to: String,
    pub content: String,
    pub state: AgentMessageState,
    pub reply_to_message_id: Option<String>,
    pub assignment_tier: Option<String>,
    pub assignment_profile_id: Option<String>,
    pub assignment_model: Option<String>,
    pub mission_id: Option<String>,
    pub root_chat_conversation_id: Option<String>,
    pub root_run_id: Option<String>,
    pub loop_id: Option<String>,
    pub kind: Option<String>,
    pub expected_proof: Option<String>,
    pub boundaries: Option<String>,
    pub artifact_refs: Vec<String>,
    pub hop_count: Option<u8>,
    pub source_conversation_id: Option<String>,
    pub channel_card: Option<String>,
    /// See [`AgentMessage::outside_sources`]; filled from the sender's run by
    /// [`Self::with_execution_context`].
    pub outside_sources: Vec<String>,
    pub rich_content: Option<rushdino_common::RichContent>,
}

impl SendMessageOptions {
    /// Populates unset provenance and source conversation fields from an explicit execution context.
    pub fn with_execution_context(
        mut self,
        ctx: &crate::runtime_context::ToolExecutionContext,
    ) -> Self {
        if self.root_chat_conversation_id.is_none() {
            self.root_chat_conversation_id = ctx
                .root_chat
                .as_ref()
                .map(|root| root.conversation_id.clone())
                .or_else(|| {
                    ctx.conversation_id
                        .as_deref()
                        .filter(|conv| !is_inbox_conversation(conv))
                        .map(str::to_owned)
                })
                .or_else(|| {
                    origin_of_conversation(ctx.conversation_id.as_deref()).map(str::to_owned)
                });
        }
        if self.root_run_id.is_none() {
            self.root_run_id = ctx.root_run_id.clone().or_else(|| ctx.run_id.clone());
        }
        if self.mission_id.is_none() {
            self.mission_id = ctx.mission_id.clone().or_else(|| ctx.run_id.clone());
        }
        if self.hop_count.is_none() {
            self.hop_count = Some(
                if ctx
                    .conversation_id
                    .as_deref()
                    .is_some_and(is_inbox_conversation)
                {
                    ctx.hop_count.saturating_add(1)
                } else {
                    ctx.hop_count
                },
            );
        }
        if self.source_conversation_id.is_none() {
            self.source_conversation_id = ctx.conversation_id.clone();
        }
        if self.outside_sources.is_empty() {
            self.outside_sources = ctx.source_reads.outside();
        }
        self
    }
}

/// A server-created receipt, distinct from every valid agent or operator identity.
pub const TELEGRAM_CARD_SENDER: &str = ".telegram-card";

pub(crate) fn telegram_card_input(text: &str) -> String {
    format!(chat_prompt!(telegram.card), text = text)
}

pub(crate) const INBOX_PREFIX: &str = "inbox-";

pub(crate) fn is_inbox_conversation(id: &str) -> bool {
    id.starts_with(INBOX_PREFIX)
}

/// A teammate's queue for messages from one conversation, so work for the same teammate from
/// different conversations runs side by side. Without an origin the teammate keeps one queue.
pub fn inbox_queue_key(to: &str, origin: Option<&str>) -> String {
    match origin {
        Some(origin) => format!("{to}@{origin}"),
        None => to.to_owned(),
    }
}

/// The conversation work came from: the sender's own, or for a sender answering in an inbox turn,
/// the conversation that inbox turn serves.
pub(crate) fn origin_of_conversation(conversation: Option<&str>) -> Option<&str> {
    let conversation = conversation?;
    match conversation.strip_prefix(INBOX_PREFIX) {
        Some(inbox) => inbox.split_once('@').map(|(_, origin)| origin),
        None => Some(conversation),
    }
}

/// The transcript a queue's inbox turns share; one per queue, so parallel queues never interleave.
pub fn inbox_conversation_id(agent_name: &str, queue_key: &str) -> String {
    let agent = agent_name.to_lowercase().replace(' ', "-");
    match queue_key
        .strip_prefix(agent_name)
        .and_then(|rest| rest.strip_prefix('@'))
    {
        Some(origin) => format!("{INBOX_PREFIX}{agent}@{origin}"),
        None => format!("{INBOX_PREFIX}{agent}"),
    }
}

pub(super) const SELECT_COLUMNS: &str =
    "id, group_attempt, from_agent, to_agent, content, read, created_at, state, \
    reply_to_message_id, failure_reason, \
    assignment_tier, assignment_profile_id, assignment_model, \
    mission_id, root_chat_conversation_id, root_run_id, loop_id, kind, \
    expected_proof, boundaries, artifact_refs_json, \
    hop_count, channel_card, outside_sources_json, rich_content";

pub struct AgentMessageStore {
    pub(super) pool: Arc<SqlitePool>,
    pub(super) message_notify: Arc<tokio::sync::Notify>,
    pub(super) telegram_card_notify: Arc<tokio::sync::Notify>,
}

impl AgentMessageStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            message_notify: Arc::new(tokio::sync::Notify::new()),
            telegram_card_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub fn with_notify(pool: Arc<SqlitePool>, notify: Arc<tokio::sync::Notify>) -> Self {
        Self {
            pool,
            message_notify: notify,
            telegram_card_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub(crate) fn notify_pending(&self) {
        self.message_notify.notify_one();
    }

    pub(crate) fn telegram_card_reply_notify(&self) -> Arc<tokio::sync::Notify> {
        self.telegram_card_notify.clone()
    }

    pub fn pool(&self) -> &Arc<SqlitePool> {
        &self.pool
    }

    pub(super) fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentMessage> {
        let state: String = row.try_get("state")?;
        let artifact_refs_json: Option<String> = row.try_get("artifact_refs_json")?;
        let artifact_refs = artifact_refs_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .unwrap_or_default();
        let hop_count =
            u8::try_from(row.try_get::<i64, _>("hop_count").unwrap_or(0).max(0)).unwrap_or(u8::MAX);
        Ok(AgentMessage {
            group_attempt: row.try_get("group_attempt")?,
            id: row.try_get("id")?,
            from_agent: row.try_get("from_agent")?,
            to_agent: row.try_get("to_agent")?,
            content: row.try_get("content")?,
            read: row.try_get::<i32, _>("read")? != 0,
            created_at: row.try_get("created_at")?,
            state: AgentMessageState::from_db(&state),
            reply_to_message_id: row.try_get("reply_to_message_id")?,
            failure_reason: row.try_get("failure_reason")?,
            assignment_tier: row.try_get("assignment_tier")?,
            assignment_profile_id: row.try_get("assignment_profile_id")?,
            assignment_model: row.try_get("assignment_model")?,
            mission_id: row.try_get("mission_id")?,
            root_chat_conversation_id: row.try_get("root_chat_conversation_id")?,
            root_run_id: row.try_get("root_run_id")?,
            loop_id: row.try_get("loop_id")?,
            kind: row.try_get("kind")?,
            expected_proof: row.try_get("expected_proof")?,
            boundaries: row.try_get("boundaries")?,
            artifact_refs,
            hop_count,
            channel_card: row.try_get("channel_card")?,
            outside_sources: row
                .try_get::<Option<String>, _>("outside_sources_json")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
            rich_content: row
                .try_get::<Option<String>, _>("rich_content")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str(&raw).ok()),
        })
    }
}

#[cfg(test)]
#[path = "agent_message_store_tests.rs"]
mod tests;
