use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::agent_message_store::{insert_structured, AgentMessageStore, SendMessageOptions};

use super::{MAX_RECONCILE_INTERVAL_SECS, MIN_RECONCILE_INTERVAL_SECS};

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct TaskFollowUp {
    pub id: String,
    pub request_key: String,
    pub chat_id: String,
    pub task_id: String,
    pub request: String,
    pub mode: String,
    pub condition: String,
    pub wake_at: String,
    pub status: String,
    pub blocker: Option<String>,
    pub generation: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct HeartbeatSettings {
    pub enabled: bool,
    pub self_heal_enabled: bool,
    pub reconcile_interval_secs: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub(crate) struct CheckReceipt {
    pub goal_id: String,
    pub due_at: String,
    pub queued_at: String,
    pub observed_at: Option<String>,
    pub state: String,
    pub attempt: i64,
    pub queued_delay_ms: i64,
    pub completion_delay_ms: Option<i64>,
    pub error: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CreateGoal {
    pub request_key: String,
    pub chat_id: String,
    pub task_id: String,
    pub request: String,
    pub mode: String,
    pub condition: String,
    pub wake_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct HeartbeatStore {
    pool: SqlitePool,
}
const FIELDS: &str =
    "id,request_key,chat_id,task_id,request,mode,condition,wake_at,status,blocker,generation";

// Keep admission, enqueuing and completion on the same destination policy.
const ELIGIBLE_CHAT: &str = "
    c.owner_id='local' AND c.kind='user' AND c.parent_id IS NULL AND c.archived_at IS NULL
    AND (c.source IN ('desktop','session') OR (c.source='desktop_peer' AND EXISTS (
        SELECT 1 FROM bots b WHERE c.id='desktop-peer:' || b.id AND b.is_main=0 AND b.inbox_enabled=1)))";

const PEER_REQUEST: &str = "
    SELECT content FROM bot_messages
    WHERE id=? AND from_agent='operator' AND to_agent=? AND kind='request'
      AND reply_to_message_id IS NULL AND root_chat_conversation_id IS NULL
      AND root_run_id IS NULL AND loop_id IS NULL AND hop_count=0
      AND COALESCE(outside_sources_json,'[]')='[]'";

async fn valid_chat(conn: &mut SqliteConnection, chat: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM conversations c WHERE c.id=? AND {ELIGIBLE_CHAT})"
    ))
    .bind(chat)
    .fetch_one(conn)
    .await?)
}

/// Recheck the exact generation under the same write lock used to consume its result.
async fn block_lost_access(conn: &mut SqliteConnection, message: &str) -> Result<()> {
    sqlx::query(&format!(
        "UPDATE task_follow_ups AS g
         SET status='waiting_input', blocker=CASE WHEN NOT EXISTS (
                 SELECT 1 FROM conversations c WHERE c.id=g.chat_id AND {ELIGIBLE_CHAT}) THEN 'chat_unavailable'
                 ELSE 'board_task_unavailable' END, updated_at=?
         WHERE g.status='active' AND EXISTS (
             SELECT 1 FROM task_follow_up_checks h WHERE h.goal_id=g.id AND h.generation=g.generation
               AND h.message_id=? AND h.state='queued')
           AND (NOT EXISTS (SELECT 1 FROM bot_tasks t WHERE t.id=g.task_id)
             OR NOT EXISTS (SELECT 1 FROM conversations c WHERE c.id=g.chat_id AND {ELIGIBLE_CHAT}))",
    ))
    .bind(Utc::now().to_rfc3339())
    .bind(message)
    .execute(conn)
    .await?;
    Ok(())
}

impl HeartbeatStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
    pub async fn enabled(&self) -> Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id=1")
                .fetch_one(&self.pool)
                .await?,
        )
    }
    pub async fn settings(&self) -> Result<HeartbeatSettings> {
        Ok(sqlx::query_as(
            "SELECT enabled, self_heal_enabled, reconcile_interval_secs FROM heartbeat_settings WHERE id=1",
        )
        .fetch_one(&self.pool)
        .await?)
    }
    pub async fn update_settings(
        &self,
        enabled: Option<bool>,
        self_heal_enabled: Option<bool>,
        reconcile_interval_secs: Option<i64>,
    ) -> Result<HeartbeatSettings> {
        if let Some(interval) = reconcile_interval_secs {
            if !(MIN_RECONCILE_INTERVAL_SECS..=MAX_RECONCILE_INTERVAL_SECS).contains(&interval) {
                return Err(AppError::Validation(format!(
                    "reconcileIntervalSecs must be between {MIN_RECONCILE_INTERVAL_SECS} and {MAX_RECONCILE_INTERVAL_SECS}"
                )));
            }
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current: HeartbeatSettings = sqlx::query_as(
            "SELECT enabled, self_heal_enabled, reconcile_interval_secs FROM heartbeat_settings WHERE id=1",
        )
        .fetch_one(&mut *tx)
        .await?;
        let next_enabled = enabled.unwrap_or(current.enabled);
        let next_self_heal = self_heal_enabled.unwrap_or(current.self_heal_enabled);
        let next_interval = reconcile_interval_secs.unwrap_or(current.reconcile_interval_secs);
        if current.enabled && !next_enabled {
            sqlx::query("UPDATE task_follow_ups SET generation=generation+1,updated_at=? WHERE status='active'")
                .bind(Utc::now().to_rfc3339())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "UPDATE heartbeat_settings SET enabled=?, self_heal_enabled=?, reconcile_interval_secs=? WHERE id=1",
        )
        .bind(next_enabled)
        .bind(next_self_heal)
        .bind(next_interval)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(HeartbeatSettings {
            enabled: next_enabled,
            self_heal_enabled: next_self_heal,
            reconcile_interval_secs: next_interval,
        })
    }
    pub(crate) async fn set_enabled(&self, chat: &str, enabled: bool) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !valid_chat(&mut tx, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        let previous: bool =
            sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id=1")
                .fetch_one(&mut *tx)
                .await?;
        if previous && !enabled {
            sqlx::query("UPDATE task_follow_ups SET generation=generation+1,updated_at=? WHERE status='active'")
                .bind(Utc::now().to_rfc3339())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE heartbeat_settings SET enabled=? WHERE id=1")
            .bind(enabled)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn create(&self, input: CreateGoal) -> Result<TaskFollowUp> {
        if input.request_key.trim().is_empty()
            || input.request.trim().is_empty()
            || !["once", "until_assigned"].contains(&input.mode.as_str())
            || !["assigned", "unassigned"].contains(&input.condition.as_str())
        {
            return Err(AppError::Validation("invalid heartbeat goal".into()));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !valid_chat(&mut tx, &input.chat_id).await? {
            return Err(AppError::Validation(
                "heartbeat requires an active private operator chat".into(),
            ));
        }
        let existing: Option<TaskFollowUp> = sqlx::query_as(&format!(
            "SELECT {FIELDS} FROM task_follow_ups WHERE chat_id=? AND request_key=?"
        ))
        .bind(&input.chat_id)
        .bind(&input.request_key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(g) = existing {
            let initial: String =
                sqlx::query_scalar("SELECT initial_wake_at FROM task_follow_ups WHERE id=?")
                    .bind(&g.id)
                    .fetch_one(&mut *tx)
                    .await?;
            if g.task_id != input.task_id
                || g.request != input.request
                || g.mode != input.mode
                || g.condition != input.condition
                || DateTime::parse_from_rfc3339(&initial)
                    .ok()
                    .map(|x| x.with_timezone(&Utc))
                    != Some(input.wake_at)
            {
                return Err(AppError::Conflict(
                    "heartbeat request key already used for different goal".into(),
                ));
            }
            return Ok(g);
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bot_tasks WHERE id=?)")
            .bind(&input.task_id)
            .fetch_one(&mut *tx)
            .await?;
        if !exists {
            return Err(AppError::NotFound("Board task not found".into()));
        }
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        sqlx::query(r#"
            INSERT INTO task_follow_ups(id,request_key,chat_id,task_id,request,mode,condition,wake_at,initial_wake_at,status,created_at,updated_at)
            VALUES(?,?,?,?,?,?,?,?,?,'active',?,?)
            "#)
            .bind(&id)
            .bind(&input.request_key)
            .bind(&input.chat_id)
            .bind(&input.task_id)
            .bind(&input.request)
            .bind(&input.mode)
            .bind(&input.condition)
            .bind(input.wake_at.to_rfc3339())
            .bind(input.wake_at.to_rfc3339())
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx).await?;
        let goal = sqlx::query_as(&format!("SELECT {FIELDS} FROM task_follow_ups WHERE id=?"))
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(goal)
    }
    pub(crate) async fn require_chat(&self, chat: &str) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        if !valid_chat(&mut conn, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        Ok(())
    }

    pub(crate) async fn require_peer_source(
        &self,
        peer: &str,
        operator: &crate::runtime_context::OperatorMessage,
    ) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        let chat = crate::operator_chat::home_id(peer);
        let is_peer: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT 1 FROM conversations c WHERE c.id=? AND c.source='desktop_peer' AND {ELIGIBLE_CHAT})"
        ))
        .bind(&chat)
        .fetch_one(&mut *conn)
        .await?;
        if operator.conversation_id != chat || !is_peer {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        let source: Option<String> = sqlx::query_scalar(PEER_REQUEST)
            .bind(&operator.id)
            .bind(peer)
            .fetch_optional(&mut *conn)
            .await?;
        if source.as_ref() != Some(&operator.text) {
            return Err(AppError::Validation("operator request unavailable".into()));
        }
        Ok(())
    }

    pub(crate) async fn recent_checks(&self, chat: &str) -> Result<Vec<CheckReceipt>> {
        let mut conn = self.pool.acquire().await?;
        if !valid_chat(&mut conn, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        Ok(sqlx::query_as(
            "SELECT h.goal_id, h.due_at, h.queued_at, h.observed_at, h.state, \
             h.attempt, h.error, h.updated_at, \
             CAST(MAX(0, ROUND((julianday(h.queued_at)-julianday(h.due_at))*86400000)) AS INTEGER) AS queued_delay_ms, \
             CASE WHEN h.state='completed' THEN CAST(MAX(0, ROUND((julianday(h.updated_at)-julianday(h.queued_at))*86400000)) AS INTEGER) END AS completion_delay_ms \
             FROM task_follow_up_checks h \
             JOIN task_follow_ups g ON g.id=h.goal_id WHERE g.chat_id=? \
             ORDER BY julianday(h.queued_at) DESC, h.rowid DESC LIMIT 20",
        )
        .bind(chat)
        .fetch_all(&mut *conn)
        .await?)
    }

    pub(crate) async fn list(&self, chat: &str) -> Result<Vec<TaskFollowUp>> {
        let mut conn = self.pool.acquire().await?;
        if !valid_chat(&mut conn, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        Ok(sqlx::query_as(&format!(
            "SELECT {FIELDS} FROM task_follow_ups WHERE chat_id=? ORDER BY created_at,id"
        ))
        .bind(chat)
        .fetch_all(&mut *conn)
        .await?)
    }
    pub async fn list_all(&self) -> Result<Vec<TaskFollowUp>> {
        Ok(sqlx::query_as(&format!(
            "SELECT {FIELDS} FROM task_follow_ups ORDER BY updated_at DESC, id"
        ))
        .fetch_all(&self.pool)
        .await?)
    }
    pub async fn list_all_with_titles(&self) -> Result<Vec<(TaskFollowUp, Option<String>)>> {
        let goals = self.list_all().await?;
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT t.id, t.title FROM bot_tasks t \
             JOIN task_follow_ups g ON g.task_id = t.id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut titles: std::collections::HashMap<String, String> = rows.into_iter().collect();
        Ok(goals
            .into_iter()
            .map(|g| {
                let title = titles.remove(&g.task_id);
                (g, title)
            })
            .collect())
    }
    pub async fn task_title(&self, task_id: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT title FROM bot_tasks WHERE id = ?1")
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }
    pub async fn update_status_operator(&self, id: &str, status: &str) -> Result<TaskFollowUp> {
        if !["active", "paused", "cancelled"].contains(&status) {
            return Err(AppError::Validation("invalid heartbeat status".into()));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed = sqlx::query(
            r#"
            UPDATE task_follow_ups
            SET status=?,blocker=NULL,generation=generation+1,updated_at=?
            WHERE id=?
            AND status IN ('active','paused','waiting_input')
            AND status<>?
            "#,
        )
        .bind(status)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .bind(status)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(AppError::Conflict(
                "goal unavailable or already in requested state".into(),
            ));
        }
        let g = sqlx::query_as(&format!("SELECT {FIELDS} FROM task_follow_ups WHERE id=?"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(g)
    }
    pub async fn delete(&self, id: &str) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM task_follow_up_checks WHERE goal_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let deleted = sqlx::query("DELETE FROM task_follow_ups WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(deleted > 0)
    }
    pub(crate) async fn set_status(
        &self,
        chat: &str,
        id: &str,
        status: &str,
    ) -> Result<TaskFollowUp> {
        if !["active", "paused", "cancelled"].contains(&status) {
            return Err(AppError::Validation("invalid heartbeat status".into()));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !valid_chat(&mut tx, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        let changed = sqlx::query(
            r#"
            UPDATE task_follow_ups
            SET status=?,blocker=NULL,generation=generation+1,updated_at=?
            WHERE id=?
            AND chat_id=?
            AND status IN ('active','paused','waiting_input')
            AND status<>?
            "#,
        )
        .bind(status)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .bind(chat)
        .bind(status)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(AppError::Conflict(
                "goal unavailable or already in requested state".into(),
            ));
        }
        let g = sqlx::query_as(&format!("SELECT {FIELDS} FROM task_follow_ups WHERE id=?"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(g)
    }
    pub(crate) async fn reschedule(
        &self,
        chat: &str,
        id: &str,
        wake: DateTime<Utc>,
    ) -> Result<TaskFollowUp> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !valid_chat(&mut tx, chat).await? {
            return Err(AppError::Validation("chat unavailable".into()));
        }
        let changed=sqlx::query("UPDATE task_follow_ups SET wake_at=?,generation=generation+1,updated_at=? WHERE id=? AND chat_id=? AND status IN ('active','paused')")
            .bind(wake.to_rfc3339())
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .bind(chat)
            .execute(&mut *tx).await?.rows_affected();
        if changed == 0 {
            return Err(AppError::NotFound("active heartbeat goal not found".into()));
        }
        let g = sqlx::query_as(&format!("SELECT {FIELDS} FROM task_follow_ups WHERE id=?"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(g)
    }
    /// Enqueue each due goal separately. A failed inbox receipt can be retried after a crash.
    pub(crate) async fn enqueue_due(
        &self,
        messages: &AgentMessageStore,
        now: DateTime<Utc>,
        limit: usize,
    ) -> Result<usize> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let enabled: bool = sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        if !enabled {
            return Ok(0);
        }
        sqlx::query(&format!(r#"
            UPDATE task_follow_ups
            SET status='waiting_input', blocker=CASE WHEN NOT EXISTS (SELECT 1
            FROM bot_tasks t
            WHERE t.id=task_follow_ups.task_id) THEN 'board_task_unavailable' ELSE 'chat_unavailable' END, updated_at=?
            WHERE status='active'
            AND julianday(wake_at)<=julianday(?)
            AND (NOT EXISTS (SELECT 1 FROM bot_tasks t WHERE t.id=task_follow_ups.task_id)
              OR NOT EXISTS (SELECT 1 FROM conversations c WHERE c.id=task_follow_ups.chat_id AND {ELIGIBLE_CHAT}))
            "#))
            .bind(now.to_rfc3339())
            .bind(now.to_rfc3339())
            .execute(&mut *tx).await?;
        let goals: Vec<TaskFollowUp> = sqlx::query_as(&format!(
            r#"
            SELECT {FIELDS}
            FROM task_follow_ups g
            WHERE g.status='active'
            AND julianday(g.wake_at)<=julianday(?)
            AND EXISTS(SELECT 1 FROM conversations c WHERE c.id=g.chat_id AND {ELIGIBLE_CHAT})
            AND EXISTS(SELECT 1
            FROM bot_tasks t
            WHERE t.id=g.task_id)
            AND NOT EXISTS(SELECT 1
            FROM task_follow_up_checks h LEFT JOIN bot_messages m ON m.id=h.message_id
            WHERE h.goal_id=g.id
            AND h.generation=g.generation
            AND (h.state='completed'
            OR (h.state='queued'
            AND m.state IN ('pending','processing'))))
            ORDER BY julianday(g.wake_at),g.id
            LIMIT ?
            "#
        ))
        .bind(now.to_rfc3339())
        .bind(limit.min(100) as i64)
        .fetch_all(&mut *tx)
        .await?;
        let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main=1")
            .fetch_one(&mut *tx)
            .await?;
        for goal in &goals {
            let id = Uuid::new_v4().to_string();
            insert_structured(
                &mut tx,
                SendMessageOptions {
                    id: Some(id.clone()),
                    from: super::SENDER.into(),
                    to: main_id.clone(),
                    content: goal.id.clone(),
                    kind: Some(super::KIND.into()),
                    root_chat_conversation_id: Some(goal.chat_id.clone()),
                    ..Default::default()
                },
            )
            .await?;
            sqlx::query("UPDATE bot_messages SET queue_key=? WHERE id=?")
                .bind(format!("{}{}", super::QUEUE_PREFIX, goal.id))
                .bind(&id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(r#"
            INSERT INTO task_follow_up_checks(goal_id,generation,message_id,state,due_at,queued_at,updated_at)
            VALUES(?,?,?,'queued',?,?,?)
            ON CONFLICT(goal_id,generation) DO UPDATE
            SET message_id=excluded.message_id,state='queued',attempt=task_follow_up_checks.attempt+1,updated_at=excluded.updated_at
            "#)
                .bind(&goal.id)
            .bind(goal.generation)
            .bind(&id)
            .bind(&goal.wake_at)
            .bind(now.to_rfc3339())
            .bind(now.to_rfc3339())
            .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        if !goals.is_empty() {
            messages.notify_pending();
        }
        Ok(goals.len())
    }
    /// The returned scope is valid only until the next await; finish rechecks under lock.
    pub(crate) async fn for_message(&self, id: &str) -> Result<Option<TaskFollowUp>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let enabled: bool = sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        if !enabled {
            sqlx::query(
                "UPDATE task_follow_up_checks SET state='retry' WHERE message_id=? AND state='queued'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(None);
        }
        block_lost_access(&mut tx, id).await?;
        // A retry changes the next wake time, but the observation still answers the original due time.
        let goal = sqlx::query_as(
            "SELECT g.id, g.request_key, g.chat_id, g.task_id, g.request, g.mode, g.condition,
                    h.due_at AS wake_at, g.status, g.blocker, g.generation
             FROM task_follow_ups g JOIN task_follow_up_checks h
               ON h.goal_id=g.id AND h.generation=g.generation
             WHERE g.status='active' AND h.message_id=? AND h.state='queued'",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(goal)
    }
    pub(crate) async fn retry(&self, id: &str, error: &str, next: DateTime<Utc>) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attempt: Option<i64> = sqlx::query_scalar(
            "SELECT attempt FROM task_follow_up_checks WHERE message_id=? AND state='queued'",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(attempt) = attempt else {
            return Ok(());
        };
        // The caller supplies the initial five-minute retry; cap the total at one hour.
        let factor = 1_i64 << (attempt - 1).clamp(0, 4);
        let next = next + Duration::minutes((5 * factor).min(60) - 5);
        sqlx::query(
            r#"
            UPDATE task_follow_ups
            SET wake_at=?,updated_at=?
            WHERE status='active'
            AND EXISTS(SELECT 1
            FROM task_follow_up_checks h
            WHERE h.goal_id=task_follow_ups.id
            AND h.generation=task_follow_ups.generation
            AND h.message_id=?
            AND h.state='queued')
            "#,
        )
        .bind(next.to_rfc3339())
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE task_follow_up_checks SET state='retry',error=?,updated_at=? WHERE message_id=? AND state='queued'")
            .bind(error)
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn block(&self, id: &str, reason: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            r#"
            UPDATE task_follow_ups
            SET status='waiting_input', blocker=?, updated_at=?
            WHERE status='active'
            AND EXISTS (SELECT 1
            FROM task_follow_up_checks h
            WHERE h.goal_id=task_follow_ups.id
            AND h.generation=task_follow_ups.generation
            AND h.message_id=?
            AND h.state='queued')
            "#,
        )
        .bind(reason)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
    /// Commits the evidence, terminal state and optional visible outcome in one transaction.
    #[cfg(test)]
    pub(crate) async fn finish(
        &self,
        conversations: &crate::conversation::ConversationManager,
        id: &str,
        evidence: &str,
        text: Option<&str>,
        observed_at: DateTime<Utc>,
        completed: bool,
    ) -> Result<bool> {
        let default_policy = rushdino_common::config::NotificationPolicyConfig::default();
        self.finish_with_policy(
            conversations,
            id,
            evidence,
            text,
            observed_at,
            completed,
            &default_policy,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn finish_with_policy(
        &self,
        conversations: &crate::conversation::ConversationManager,
        id: &str,
        evidence: &str,
        text: Option<&str>,
        observed_at: DateTime<Utc>,
        completed: bool,
        notification_policy: &rushdino_common::config::NotificationPolicyConfig,
    ) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let enabled: bool = sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        if !enabled {
            sqlx::query(
                "UPDATE task_follow_up_checks SET state='retry' WHERE message_id=? AND state='queued'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(false);
        }
        block_lost_access(&mut tx, id).await?;
        let goal: Option<TaskFollowUp> = sqlx::query_as(&format!(
            r#"
            SELECT {FIELDS}
            FROM task_follow_ups g
            WHERE g.status='active'
            AND EXISTS(SELECT 1
            FROM task_follow_up_checks h
            WHERE h.goal_id=g.id
            AND h.generation=g.generation
            AND h.message_id=?
            AND h.state='queued')
            AND EXISTS(SELECT 1
            FROM bot_tasks t
            WHERE t.id=g.task_id)
            "#
        ))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(goal) = goal else {
            tx.commit().await?;
            return Ok(false);
        };
        if !valid_chat(&mut tx, &goal.chat_id).await? {
            return Ok(false);
        }
        let peer_source = if let Some(peer) = goal.chat_id.strip_prefix("desktop-peer:") {
            let source = goal
                .request_key
                .strip_prefix("peer-v1:")
                .and_then(|key| serde_json::from_str::<(String, String)>(key).ok());
            let source = if let Some((source, digest)) = source {
                let content: Option<String> = sqlx::query_scalar(PEER_REQUEST)
                    .bind(&source)
                    .bind(peer)
                    .fetch_optional(&mut *tx)
                    .await?;
                content
                    .filter(|content| {
                        content.trim() == goal.request
                            && digest
                                == rushdino_common::digest::sha256_null_delimited(&[
                                    &source,
                                    &goal.task_id,
                                    &goal.mode,
                                    &goal.condition,
                                    &goal.request,
                                ])
                    })
                    .map(|_| source)
            } else {
                None
            };
            if source.is_none() {
                sqlx::query("UPDATE task_follow_ups SET status='waiting_input',blocker='operator_request_unavailable',updated_at=? WHERE id=?")
                    .bind(Utc::now().to_rfc3339()).bind(&goal.id).execute(&mut *tx).await?;
                tx.commit().await?;
                return Ok(false);
            }
            source
        } else {
            None
        };
        let stamp = Utc::now().to_rfc3339();
        sqlx::query("UPDATE task_follow_up_checks SET state='completed',evidence=?,observed_at=?,updated_at=?,error=NULL WHERE message_id=?")
            .bind(evidence)
            .bind(observed_at.to_rfc3339())
            .bind(&stamp)
            .bind(id)
            .execute(&mut *tx).await?;
        if goal.mode == "once" || completed {
            sqlx::query("UPDATE task_follow_ups SET status='completed',updated_at=? WHERE id=?")
                .bind(&stamp)
                .bind(&goal.id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("UPDATE task_follow_ups SET generation=generation+1,wake_at=?,updated_at=? WHERE id=?")
            .bind(super::next_review(observed_at).to_rfc3339())
            .bind(&stamp)
            .bind(&goal.id)
            .execute(&mut *tx).await?;
        }
        let previously_notified: bool =
            sqlx::query_scalar("SELECT notified FROM task_follow_ups WHERE id=?")
                .bind(&goal.id)
                .fetch_one(&mut *tx)
                .await?;
        let has_text = text.is_some_and(|s| !s.trim().is_empty());
        let mut notified = false;
        let mut next_notified = if has_text { previously_notified } else { false };
        if let Some(body) = text.filter(|s| !s.trim().is_empty() && !previously_notified) {
            let bot_id = match goal.chat_id.strip_prefix("desktop-peer:") {
                Some(peer) => peer.to_owned(),
                None => {
                    sqlx::query_scalar::<_, String>("SELECT id FROM bots WHERE is_main=1")
                        .fetch_one(&mut *tx)
                        .await?
                }
            };
            let target =
                crate::safety::destination_target_in(&mut tx, &goal.chat_id, Some(&bot_id)).await?;
            if let Some(target) = target {
                let decision = crate::safety::evaluate_proactive_in(
                    &mut tx,
                    notification_policy,
                    &goal.chat_id,
                    "follow_up",
                    &goal.id,
                    &bot_id,
                    body,
                    observed_at,
                )
                .await?;
                match decision {
                    crate::safety::DeliveryDecision::DeliverNow { .. } => {
                        let msg_id = format!("heartbeat:{}:{}", goal.id, goal.generation);
                        crate::safety::deliver_proactive_in(
                            &mut tx,
                            conversations,
                            &target,
                            &goal.chat_id,
                            &bot_id,
                            &msg_id,
                            body,
                            peer_source.as_deref(),
                            observed_at,
                            false,
                        )
                        .await?;
                        notified = true;
                        next_notified = true;
                    }
                    crate::safety::DeliveryDecision::Deferred { .. } => {
                        // Deferred into a quiet-hours digest: mark notified so we don't re-queue it.
                        next_notified = true;
                    }
                    crate::safety::DeliveryDecision::SuppressedDedup
                    | crate::safety::DeliveryDecision::SuppressedRate => {
                        // Suppressed deliveries do not count as notified.
                    }
                }
            }
        }
        sqlx::query("UPDATE task_follow_ups SET notified=? WHERE id=?")
            .bind(next_notified)
            .bind(&goal.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if notified {
            conversations.notify_commit(&goal.chat_id);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use crate::conversation::ConversationManager;
    use rushdino_common::config::NotificationPolicyConfig;
    use std::sync::Arc;

    #[tokio::test]
    async fn suppressed_rate_does_not_mark_goal_notified() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let convs = ConversationManager::new(pool.clone());
        let store = HeartbeatStore::new(pool.as_ref().clone());
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        sqlx::query(
            "INSERT OR IGNORE INTO conversations(id, title, kind, owner_id, source, created_at, updated_at) \
             VALUES ('desktop', 'Desktop', 'user', 'local', 'desktop', ?1, ?1)",
        )
        .bind(&now_str)
        .execute(pool.as_ref())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bot_tasks(id, title, status, assigned_agent, created_at, updated_at) \
             VALUES ('t-1', 'Check', 'in_progress', ?1, ?2, ?2)",
        )
        .bind(&main_id)
        .bind(&now_str)
        .execute(pool.as_ref())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO task_follow_ups(id, request_key, task_id, chat_id, mode, condition, request, status, generation, wake_at, initial_wake_at, notified, created_at, updated_at) \
             VALUES ('g-1', 'rk-1', 't-1', 'desktop', 'until_assigned', 'assigned', 'check', 'active', 1, ?1, ?1, 0, ?1, ?1)",
        )
        .bind(&now_str)
        .execute(pool.as_ref())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO task_follow_up_checks(goal_id, generation, message_id, state, due_at, queued_at, updated_at) \
             VALUES ('g-1', 1, 'm-1', 'queued', ?1, ?1, ?1)",
        )
        .bind(&now_str)
        .execute(pool.as_ref())
        .await
        .unwrap();
        // Saturate rate limit of 1/hour.
        sqlx::query(
            "INSERT INTO proactive_deliveries(id, destination, source_kind, source_id, bot_id, content_hash, body, state, created_at, delivered_at) \
             VALUES ('pd-1', 'desktop', 'routine', 'other', ?1, 'hash-prior', 'prior', 'delivered', ?2, ?2)",
        )
        .bind(&main_id)
        .bind(&now_str)
        .execute(pool.as_ref())
        .await
        .unwrap();

        let policy = NotificationPolicyConfig {
            max_proactive_per_hour: 1,
            dedup_window_secs: 60,
            ..Default::default()
        };
        let finished = store
            .finish_with_policy(
                &convs,
                "m-1",
                "ev",
                Some("Should be rate-suppressed"),
                now,
                false,
                &policy,
            )
            .await
            .unwrap();
        assert!(finished);
        let notified: bool =
            sqlx::query_scalar("SELECT notified FROM task_follow_ups WHERE id = 'g-1'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert!(!notified);
    }
}
