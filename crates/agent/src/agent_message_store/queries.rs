use sqlx::Row;

use rushdino_common::Result;

use super::{AgentMessage, AgentMessageState, AgentMessageStore, SELECT_COLUMNS};

impl AgentMessageStore {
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

    pub async fn reconcile_interrupted_processing(&self, reason: &str) -> Result<usize> {
        let rows = sqlx::query(
            "SELECT id, loop_id FROM agent_messages WHERE state = 'processing'",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        self.fail_rows_and_sync(rows, reason, "state = 'processing'")
            .await
    }

    pub async fn fail_undelivered_for_agent(&self, agent_name: &str, reason: &str) -> Result<usize> {
        let rows = sqlx::query(
            "SELECT id, loop_id FROM agent_messages \
             WHERE to_agent = ?1 AND state IN ('pending', 'processing')",
        )
        .bind(agent_name)
        .fetch_all(self.pool.as_ref())
        .await?;
        self.fail_rows_and_sync(rows, reason, "state IN ('pending', 'processing')")
            .await
    }

    async fn fail_rows_and_sync(
        &self,
        rows: Vec<sqlx::sqlite::SqliteRow>,
        reason: &str,
        allowed_states_sql: &str,
    ) -> Result<usize> {
        let update_sql = format!(
            "UPDATE agent_messages SET state = 'failed', failure_reason = ?2 \
             WHERE id = ?1 AND {allowed_states_sql}"
        );
        let mut updated = 0usize;
        for row in rows {
            let id: String = row.try_get("id")?;
            let loop_id: Option<String> = row.try_get("loop_id")?;
            let res = sqlx::query(&update_sql)
                .bind(&id)
                .bind(reason)
                .execute(self.pool.as_ref())
                .await?;
            if res.rows_affected() > 0 {
                self.sync_failed_dependents(&id, loop_id.as_deref(), reason)
                    .await;
                updated += 1;
            }
        }
        Ok(updated)
    }

    pub(crate) async fn sync_failed_dependents(
        &self,
        message_id: &str,
        loop_id: Option<&str>,
        reason: &str,
    ) {
        if let Some(loop_id) = loop_id {
            let store = crate::agent_loops::AgentLoopStore::new(self.pool.clone());
            if let Err(error) = store
                .finish_run_by_message(
                    loop_id,
                    message_id,
                    "failed",
                    None,
                    Some(reason),
                    chrono::Utc::now(),
                )
                .await
            {
                tracing::warn!(
                    %message_id,
                    %loop_id,
                    %error,
                    "failed to fail loop run during inbox reconciliation"
                );
            }
        }
        if let Err(error) = crate::bot_tasks::BotTaskStore::new(self.pool.clone())
            .sync_from_message(message_id, crate::bot_tasks::BotTaskStatus::Blocked)
            .await
        {
            tracing::warn!(
                %message_id,
                %error,
                "failed to sync bot task during inbox reconciliation"
            );
        }
    }
}
