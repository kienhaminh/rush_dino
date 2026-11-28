//! Persistent store for inter-agent messages backed by SQLite.

use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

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

const SELECT_COLUMNS: &str = "id, from_agent, to_agent, content, read, created_at, state, \
    reply_to_message_id, failure_reason, permission_policy, permission_task, \
    assignment_tier, assignment_profile_id, assignment_model, \
    mission_id, root_chat_conversation_id, root_run_id, loop_id, kind, \
    expected_proof, boundaries, oversight_override, artifact_refs_json, \
    hop_count, permission_verified";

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

    pub fn pool(&self) -> &Arc<SqlitePool> {
        &self.pool
    }

    fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentMessage> {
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

    pub async fn send(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        reply_to_message_id: Option<&str>,
    ) -> Result<AgentMessage> {
        self.send_structured(SendMessageOptions {
            from: from.to_owned(),
            to: to.to_owned(),
            content: content.to_owned(),
            state,
            reply_to_message_id: reply_to_message_id.map(str::to_owned),
            ..Default::default()
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn send_assignment(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        assignment: (&str, &str, &str),
    ) -> Result<AgentMessage> {
        self.send_structured(SendMessageOptions {
            from: from.to_owned(),
            to: to.to_owned(),
            content: content.to_owned(),
            state,
            assignment_tier: Some(assignment.0.to_owned()),
            assignment_profile_id: Some(assignment.1.to_owned()),
            assignment_model: Some(assignment.2.to_owned()),
            ..Default::default()
        })
        .await
    }

    pub async fn send_structured(&self, opts: SendMessageOptions) -> Result<AgentMessage> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let context = crate::runtime_context::current_tool_execution_context();

        let permission_policy = opts.permission_policy.unwrap_or_else(|| {
            context
                .as_ref()
                .map(|ctx| ctx.permission_policy)
                .unwrap_or_default()
        });
        let permission_verified = opts
            .permission_verified
            .unwrap_or_else(|| context.as_ref().is_some_and(|ctx| ctx.permission_verified));
        let permission_task = opts
            .permission_task
            .or_else(|| context.as_ref().and_then(|ctx| ctx.permission_task.clone()));

        let root_chat_conversation_id = opts.root_chat_conversation_id.or_else(|| {
            context.as_ref().and_then(|ctx| {
                ctx.root_chat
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
                    })
            })
        });
        let root_run_id = opts.root_run_id.or_else(|| {
            context
                .as_ref()
                .and_then(|ctx| ctx.root_run_id.clone().or_else(|| ctx.run_id.clone()))
        });
        let mission_id = opts.mission_id.or_else(|| {
            context
                .as_ref()
                .and_then(|ctx| ctx.mission_id.clone().or_else(|| ctx.run_id.clone()))
        });
        let hop_count = opts.hop_count.unwrap_or_else(|| {
            context
                .as_ref()
                .map(|ctx| {
                    if ctx
                        .conversation_id
                        .as_deref()
                        .is_some_and(is_inbox_conversation)
                    {
                        ctx.hop_count.saturating_add(1)
                    } else {
                        ctx.hop_count
                    }
                })
                .unwrap_or(0)
        });

        let queue_key = if opts.to == "main" {
            "main".to_owned()
        } else {
            inbox_queue_key(
                &opts.to,
                root_chat_conversation_id.as_deref().or_else(|| {
                    origin_of_conversation(
                        context
                            .as_ref()
                            .and_then(|ctx| ctx.conversation_id.as_deref()),
                    )
                }),
            )
        };

        let kind = opts
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("request")
            .to_owned();
        let artifact_refs_json = if opts.artifact_refs.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&opts.artifact_refs).map_err(|e| {
                rushdino_common::AppError::Agent(format!("invalid artifact_refs: {e}"))
            })?)
        };

        let assignment_tier = opts.assignment_tier;
        let assignment_profile_id = opts.assignment_profile_id;
        let assignment_model = opts.assignment_model;
        let loop_id = opts.loop_id;

        sqlx::query(
            "INSERT INTO agent_messages \
             (id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, \
              failure_reason, queue_key, permission_policy, permission_task, assignment_tier, \
              assignment_profile_id, assignment_model, mission_id, root_chat_conversation_id, \
              root_run_id, loop_id, kind, expected_proof, boundaries, oversight_override, artifact_refs_json, \
              hop_count, permission_verified) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
        )
        .bind(&id)
        .bind(&opts.from)
        .bind(&opts.to)
        .bind(&opts.content)
        .bind(&now)
        .bind(opts.state.as_str())
        .bind(&opts.reply_to_message_id)
        .bind(&queue_key)
        .bind(policy_key(permission_policy))
        .bind(&permission_task)
        .bind(&assignment_tier)
        .bind(&assignment_profile_id)
        .bind(&assignment_model)
        .bind(&mission_id)
        .bind(&root_chat_conversation_id)
        .bind(&root_run_id)
        .bind(&loop_id)
        .bind(&kind)
        .bind(&opts.expected_proof)
        .bind(&opts.boundaries)
        .bind(&opts.oversight_override)
        .bind(&artifact_refs_json)
        .bind(i64::from(hop_count))
        .bind(i64::from(permission_verified))
        .execute(self.pool.as_ref())
        .await?;

        if opts.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }

        Ok(AgentMessage {
            id,
            from_agent: opts.from,
            to_agent: opts.to,
            content: opts.content,
            read: false,
            created_at: now,
            state: opts.state,
            reply_to_message_id: opts.reply_to_message_id,
            failure_reason: None,
            assignment_tier,
            assignment_profile_id,
            assignment_model,
            mission_id,
            root_chat_conversation_id,
            root_run_id,
            loop_id,
            kind,
            expected_proof: opts.expected_proof,
            boundaries: opts.boundaries,
            oversight_override: opts.oversight_override,
            artifact_refs: opts.artifact_refs,
            hop_count,
            permission_policy,
            permission_task: if permission_verified {
                permission_task
            } else {
                None
            },
            permission_verified,
        })
    }

    pub async fn get(&self, message_id: &str) -> Result<Option<AgentMessage>> {
        let sql = format!("SELECT {SELECT_COLUMNS} FROM agent_messages WHERE id = ?1");
        let row = sqlx::query(&sql)
            .bind(message_id)
            .fetch_optional(self.pool.as_ref())
            .await?;

        row.map(Self::map_row).transpose()
    }

    pub async fn inbox(&self, agent_name: &str, unread_only: bool) -> Result<Vec<AgentMessage>> {
        let query = if unread_only {
            format!(
                "SELECT {SELECT_COLUMNS} FROM agent_messages WHERE to_agent = ?1 AND read = 0 \
                 ORDER BY created_at DESC LIMIT 20"
            )
        } else {
            format!(
                "SELECT {SELECT_COLUMNS} FROM agent_messages WHERE to_agent = ?1 \
                 ORDER BY created_at DESC LIMIT 20"
            )
        };

        let rows = sqlx::query(&query)
            .bind(agent_name)
            .fetch_all(self.pool.as_ref())
            .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn list_all(&self, limit: i64) -> Result<Vec<AgentMessage>> {
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM agent_messages ORDER BY created_at DESC LIMIT ?1"
        );
        let rows = sqlx::query(&sql)
            .bind(limit)
            .fetch_all(self.pool.as_ref())
            .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn list_page(
        &self,
        limit: i64,
        before: Option<(&str, &str)>,
        agent: Option<&str>,
        state: Option<AgentMessageState>,
        since: Option<&str>,
    ) -> Result<Vec<AgentMessage>> {
        self.list_page_filtered(limit, before, agent, state, since, None, None, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_page_filtered(
        &self,
        limit: i64,
        before: Option<(&str, &str)>,
        agent: Option<&str>,
        state: Option<AgentMessageState>,
        since: Option<&str>,
        until: Option<&str>,
        kind: Option<&str>,
        mission_id: Option<&str>,
    ) -> Result<Vec<AgentMessage>> {
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM agent_messages \
             WHERE (?1 IS NULL OR created_at < ?1 OR (created_at = ?1 AND id < ?2)) \
               AND (?3 IS NULL OR from_agent = ?3 OR to_agent = ?3) \
               AND (?4 IS NULL OR state = ?4) \
               AND (?6 IS NULL OR created_at >= ?6) \
               AND (?7 IS NULL OR created_at < ?7) \
               AND (?8 IS NULL OR kind = ?8) \
               AND (?9 IS NULL OR mission_id = ?9) \
             ORDER BY created_at DESC, id DESC LIMIT ?5"
        );
        let rows = sqlx::query(&sql)
            .bind(before.map(|(created_at, _)| created_at))
            .bind(before.map(|(_, id)| id))
            .bind(agent)
            .bind(state.map(AgentMessageState::as_str))
            .bind(limit)
            .bind(since)
            .bind(until)
            .bind(kind)
            .bind(mission_id)
            .fetch_all(self.pool.as_ref())
            .await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn list_for_chat_or_mission(
        &self,
        conversation_id: &str,
        mission_id: &str,
        limit: i64,
    ) -> Result<Vec<AgentMessage>> {
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM agent_messages \
             WHERE mission_id = ?1 OR root_chat_conversation_id = ?2 \
             ORDER BY created_at ASC, id ASC LIMIT ?3"
        );
        let rows = sqlx::query(&sql)
            .bind(mission_id)
            .bind(conversation_id)
            .bind(limit)
            .fetch_all(self.pool.as_ref())
            .await?;
        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn replies(&self, message_id: &str) -> Result<(Vec<AgentMessage>, bool)> {
        const REPLY_LIMIT: i64 = 100;
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM agent_messages WHERE reply_to_message_id = ?1 \
             ORDER BY created_at ASC, id ASC LIMIT ?2"
        );
        let rows = sqlx::query(&sql)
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

    pub async fn mission_hop_count(&self, mission_id: &str) -> Result<i64> {
        let count = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE mission_id = ?1")
            .bind(mission_id)
            .fetch_one(self.pool.as_ref())
            .await?;
        Ok(count)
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
