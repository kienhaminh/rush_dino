//! Persistent store for inter-agent messages backed by SQLite.

use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentMessageState {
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
    #[serde(skip)]
    pub(crate) permission_policy: crate::caller::PermissionPolicy,
    #[serde(skip)]
    pub(crate) permission_task: Option<String>,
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

pub struct AgentMessageStore {
    pool: Arc<SqlitePool>,
    message_notify: Arc<tokio::sync::Notify>,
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

    fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentMessage> {
        let state: String = row.try_get("state")?;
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
            permission_policy: policy_from_db(&row.try_get::<String, _>("permission_policy")?)?,
            // Queued task text has no durable provenance and cannot authorize auto-review.
            permission_task: None,
        })
    }

    pub async fn send(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        reply_to_message_id: Option<&str>,
    ) -> Result<AgentMessage> {
        self.send_inner(from, to, content, state, reply_to_message_id, None)
            .await
    }

    pub(crate) async fn send_assignment(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        assignment: (&str, &str, &str),
    ) -> Result<AgentMessage> {
        self.send_inner(from, to, content, state, None, Some(assignment))
            .await
    }

    async fn send_inner(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        reply_to_message_id: Option<&str>,
        assignment: Option<(&str, &str, &str)>,
    ) -> Result<AgentMessage> {
        if state == AgentMessageState::Pending
            && matches!(
                crate::project_scope::current(),
                Some(crate::project_scope::ProjectScope::Project(_))
            )
        {
            return Err(rushdino_common::AppError::Validation(
                "Project agents must delegate with a Project-scoped session".into(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let context = crate::tools::bash::current_tool_execution_context();
        let permission_policy = context
            .as_ref()
            .map(|ctx| ctx.permission_policy)
            .unwrap_or_default();
        let permission_task = context.as_ref().and_then(|ctx| ctx.permission_task.clone());
        let queue_key = inbox_queue_key(
            to,
            origin_of_conversation(
                context
                    .as_ref()
                    .and_then(|ctx| ctx.conversation_id.as_deref()),
            ),
        );

        sqlx::query(
            "INSERT INTO agent_messages \
             (id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, queue_key, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, ?13)",
        )
        .bind(&id)
        .bind(from)
        .bind(to)
        .bind(content)
        .bind(&now)
        .bind(state.as_str())
        .bind(reply_to_message_id)
        .bind(&queue_key)
        .bind(policy_key(permission_policy))
        .bind(&permission_task)
        .bind(assignment.map(|(tier, _, _)| tier))
        .bind(assignment.map(|(_, profile, _)| profile))
        .bind(assignment.map(|(_, _, model)| model))
        .execute(self.pool.as_ref())
        .await?;

        if state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }

        Ok(AgentMessage {
            id,
            from_agent: from.to_owned(),
            to_agent: to.to_owned(),
            content: content.to_owned(),
            read: false,
            created_at: now,
            state,
            reply_to_message_id: reply_to_message_id.map(str::to_owned),
            failure_reason: None,
            assignment_tier: assignment.map(|(tier, _, _)| tier.to_owned()),
            assignment_profile_id: assignment.map(|(_, profile, _)| profile.to_owned()),
            assignment_model: assignment.map(|(_, _, model)| model.to_owned()),
            permission_policy,
            permission_task: None,
        })
    }

    pub async fn get(&self, message_id: &str) -> Result<Option<AgentMessage>> {
        let row = sqlx::query(
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages WHERE id = ?1",
        )
        .bind(message_id)
        .fetch_optional(self.pool.as_ref())
        .await?;

        row.map(Self::map_row).transpose()
    }

    /// Project coordinator jobs use the inbox as transport, not as a team exchange.
    pub(crate) async fn get_exchange(&self, message_id: &str) -> Result<Option<AgentMessage>> {
        let row = sqlx::query(
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages \
             WHERE id = ?1 AND NOT EXISTS (\
                 SELECT 1 FROM project_requests q JOIN runtime_runs r ON r.id = q.run_id \
                 WHERE q.message_id = agent_messages.id AND r.source = 'project_main')",
        )
        .bind(message_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(Self::map_row).transpose()
    }

    pub async fn inbox(&self, agent_name: &str, unread_only: bool) -> Result<Vec<AgentMessage>> {
        let query = if unread_only {
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages WHERE to_agent = ?1 AND read = 0 \
             ORDER BY created_at DESC LIMIT 20"
        } else {
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages WHERE to_agent = ?1 \
             ORDER BY created_at DESC LIMIT 20"
        };

        let rows = sqlx::query(query)
            .bind(agent_name)
            .fetch_all(self.pool.as_ref())
            .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn list_all(&self, limit: i64) -> Result<Vec<AgentMessage>> {
        let rows = sqlx::query(
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages ORDER BY created_at DESC LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub(crate) async fn list_page(
        &self,
        limit: i64,
        before: Option<(&str, &str)>,
        agent: Option<&str>,
        state: Option<AgentMessageState>,
        since: Option<&str>,
    ) -> Result<Vec<AgentMessage>> {
        let rows = sqlx::query(
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages \
             WHERE (?1 IS NULL OR created_at < ?1 OR (created_at = ?1 AND id < ?2)) \
               AND (?3 IS NULL OR from_agent = ?3 OR to_agent = ?3) \
               AND (?4 IS NULL OR state = ?4) \
               AND (?6 IS NULL OR created_at >= ?6) \
               AND NOT EXISTS (SELECT 1 FROM project_requests q JOIN runtime_runs r ON r.id = q.run_id \
                   WHERE q.message_id = agent_messages.id AND r.source = 'project_main') \
             ORDER BY created_at DESC, id DESC LIMIT ?5",
        )
        .bind(before.map(|(created_at, _)| created_at))
        .bind(before.map(|(_, id)| id))
        .bind(agent)
        .bind(state.map(AgentMessageState::as_str))
        .bind(limit)
        .bind(since)
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub(crate) async fn replies(&self, message_id: &str) -> Result<(Vec<AgentMessage>, bool)> {
        const REPLY_LIMIT: i64 = 100;
        let rows = sqlx::query(
            "SELECT id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, failure_reason, permission_policy, permission_task, assignment_tier, assignment_profile_id, assignment_model \
             FROM agent_messages WHERE reply_to_message_id = ?1 \
               AND NOT EXISTS (SELECT 1 FROM project_requests q JOIN runtime_runs r ON r.id = q.run_id \
                   WHERE q.message_id = agent_messages.id AND r.source = 'project_main') \
             ORDER BY created_at ASC, id ASC LIMIT ?2",
        )
        .bind(message_id)
        .bind(REPLY_LIMIT + 1)
        .fetch_all(self.pool.as_ref())
        .await?;

        let truncated = rows.len() > REPLY_LIMIT as usize;
        let replies = rows
            .into_iter()
            .take(REPLY_LIMIT as usize)
            .map(Self::map_row)
            .collect::<Result<Vec<_>>>()?;
        Ok((replies, truncated))
    }

    pub async fn claim_next_pending(&self, agent_name: &str) -> Result<Option<AgentMessage>> {
        let row = sqlx::query(
            "SELECT id FROM agent_messages \
             WHERE queue_key = ?1 AND state = 'pending' \
             ORDER BY created_at ASC LIMIT 1",
        )
        .bind(agent_name)
        .fetch_optional(self.pool.as_ref())
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };
        let id: String = row.try_get("id")?;

        let updated = sqlx::query(
            "UPDATE agent_messages SET state = 'processing' \
             WHERE id = ?1 AND state = 'pending'",
        )
        .bind(&id)
        .execute(self.pool.as_ref())
        .await?;

        if updated.rows_affected() == 0 {
            return Ok(None);
        }

        self.get(&id).await
    }

    pub async fn mark_processed(&self, message_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE agent_messages SET state = 'processed', failure_reason = NULL WHERE id = ?1",
        )
        .bind(message_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn requeue(&self, message_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE agent_messages SET state = 'pending' WHERE id = ? AND state = 'processing'",
        )
        .bind(message_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// New messages (not dispatcher replies) between `a` and `b`, in either
    /// direction, since `since` and since anyone else last wrote to or heard
    /// from either of them.
    pub async fn pair_streak(&self, a: &str, b: &str, since: &str) -> Result<i64> {
        let count = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages \
             WHERE reply_to_message_id IS NULL \
               AND ((from_agent = ?1 AND to_agent = ?2) OR (from_agent = ?2 AND to_agent = ?1)) \
               AND created_at > ?3 \
               AND created_at > COALESCE((SELECT MAX(created_at) FROM agent_messages \
                   WHERE (from_agent IN (?1, ?2)) <> (to_agent IN (?1, ?2))), '')",
        )
        .bind(a)
        .bind(b)
        .bind(since)
        .fetch_one(self.pool.as_ref())
        .await?;
        Ok(count)
    }

    pub async fn mark_failed(&self, message_id: &str, reason: &str) -> Result<()> {
        sqlx::query(
            "UPDATE agent_messages SET state = 'failed', failure_reason = ?2 WHERE id = ?1",
        )
        .bind(message_id)
        .bind(reason)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn mark_read(&self, message_id: &str) -> Result<()> {
        sqlx::query("UPDATE agent_messages SET read = 1 WHERE id = ?1")
            .bind(message_id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "agent_message_store_tests.rs"]
mod tests;
