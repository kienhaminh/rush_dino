//! Persistent store for inter-agent messages backed by SQLite.

mod queries;
mod send;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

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
    pub oversight_override: Option<String>,
    pub artifact_refs: Vec<String>,
    pub hop_count: u8,
    /// The server-built channel card of a channel turn (docs/features/channels.md).
    pub channel_card: Option<String>,
    #[serde(skip)]
    pub(crate) permission_policy: crate::caller::PermissionPolicy,
    #[serde(skip)]
    pub(crate) permission_task: Option<String>,
    #[serde(skip)]
    pub(crate) permission_verified: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SendMessageOptions {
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
    pub oversight_override: Option<String>,
    pub artifact_refs: Vec<String>,
    pub hop_count: Option<u8>,
    pub channel_card: Option<String>,
    pub permission_policy: Option<crate::caller::PermissionPolicy>,
    pub permission_task: Option<String>,
    pub permission_verified: Option<bool>,
}

pub(crate) fn policy_key(policy: crate::caller::PermissionPolicy) -> &'static str {
    match policy {
        crate::caller::PermissionPolicy::Standard => "standard",
        crate::caller::PermissionPolicy::AutoReview => "auto_review",
        crate::caller::PermissionPolicy::FullAccess => "full_access",
    }
}

pub(crate) fn policy_from_db(value: &str) -> Result<crate::caller::PermissionPolicy> {
    match value {
        "standard" => Ok(crate::caller::PermissionPolicy::Standard),
        "auto_review" => Ok(crate::caller::PermissionPolicy::AutoReview),
        "full_access" => Ok(crate::caller::PermissionPolicy::FullAccess),
        _ => Err(rushdino_common::AppError::Validation(
            "invalid persisted permission policy".into(),
        )),
    }
}

const INBOX_PREFIX: &str = "inbox-";

pub(crate) fn is_inbox_conversation(id: &str) -> bool {
    id.starts_with(INBOX_PREFIX)
}

/// A teammate's queue for messages from one conversation, so work for the same teammate from
/// different conversations runs side by side. Without an origin the teammate keeps one queue.
pub(crate) fn inbox_queue_key(to: &str, origin: Option<&str>) -> String {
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
pub(crate) fn inbox_conversation_id(agent_name: &str, queue_key: &str) -> String {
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
    "id, from_agent, to_agent, content, read, created_at, state, \
    reply_to_message_id, failure_reason, permission_policy, permission_task, \
    assignment_tier, assignment_profile_id, assignment_model, \
    mission_id, root_chat_conversation_id, root_run_id, loop_id, kind, \
    expected_proof, boundaries, oversight_override, artifact_refs_json, \
    hop_count, permission_verified, channel_card";

pub struct AgentMessageStore {
    pub(super) pool: Arc<SqlitePool>,
    pub(super) message_notify: Arc<tokio::sync::Notify>,
}

impl AgentMessageStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            message_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub fn with_notify(pool: Arc<SqlitePool>, notify: Arc<tokio::sync::Notify>) -> Self {
        Self {
            pool,
            message_notify: notify,
        }
    }

    pub fn pool(&self) -> &Arc<SqlitePool> {
        &self.pool
    }

    pub(super) fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentMessage> {
        let state: String = row.try_get("state")?;
        let permission_verified = row.try_get::<i64, _>("permission_verified").unwrap_or(0) != 0;
        let stored_task: Option<String> = row.try_get("permission_task")?;
        let artifact_refs_json: Option<String> = row.try_get("artifact_refs_json")?;
        let artifact_refs = artifact_refs_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .unwrap_or_default();
        let hop_count =
            u8::try_from(row.try_get::<i64, _>("hop_count").unwrap_or(0).max(0)).unwrap_or(u8::MAX);
        Ok(AgentMessage {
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
            oversight_override: row.try_get("oversight_override")?,
            artifact_refs,
            hop_count,
            channel_card: row.try_get("channel_card")?,
            permission_policy: policy_from_db(&row.try_get::<String, _>("permission_policy")?)?,
            // Unverified legacy/forged rows cannot supply operator authorization for Auto Review.
            permission_task: if permission_verified {
                stored_task
            } else {
                None
            },
            permission_verified,
        })
    }
}

#[cfg(test)]
#[path = "agent_message_store_tests.rs"]
mod tests;
