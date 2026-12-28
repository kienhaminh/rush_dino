use sqlx::Row;

use rushdino_common::Result;

use super::{
    AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions, SELECT_COLUMNS,
};
use crate::team_inbox::MAX_MISSION_HOPS;

impl AgentMessageStore {
    pub async fn get(&self, message_id: &str) -> Result<Option<AgentMessage>> {
        let sql = format!("SELECT {SELECT_COLUMNS} FROM bot_messages WHERE id = ?1");
        let row = sqlx::query(&sql)
            .bind(message_id)
            .fetch_optional(self.pool.as_ref())
            .await?;

        row.map(Self::map_row).transpose()
    }

    pub async fn inbox(&self, agent_name: &str, unread_only: bool) -> Result<Vec<AgentMessage>> {
        let query = if unread_only {
            format!(
                "SELECT {SELECT_COLUMNS} FROM bot_messages WHERE to_agent = ?1 AND read = 0 \
                 ORDER BY created_at DESC LIMIT 20"
            )
        } else {
            format!(
                "SELECT {SELECT_COLUMNS} FROM bot_messages WHERE to_agent = ?1 \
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
        let sql =
            format!("SELECT {SELECT_COLUMNS} FROM bot_messages ORDER BY created_at DESC LIMIT ?1");
        let rows = sqlx::query(&sql)
            .bind(limit)
            .fetch_all(self.pool.as_ref())
            .await?;

        rows.into_iter().map(Self::map_row).collect()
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
        exclude_root_source: Option<&str>,
    ) -> Result<Vec<AgentMessage>> {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "SELECT {SELECT_COLUMNS} FROM bot_messages WHERE 1=1"
        ));
        if let Some((created_at, id)) = before {
            qb.push(" AND (created_at < ")
                .push_bind(created_at)
                .push(" OR (created_at = ")
                .push_bind(created_at)
                .push(" AND id < ")
                .push_bind(id)
                .push("))");
        }
        if let Some(agent) = agent {
            qb.push(" AND (from_agent = ")
                .push_bind(agent)
                .push(" OR to_agent = ")
                .push_bind(agent)
                .push(")");
        }
        if let Some(state) = state {
            qb.push(" AND state = ").push_bind(state.as_str());
        }
        if let Some(since) = since {
            qb.push(" AND created_at >= ").push_bind(since);
        }
        if let Some(until) = until {
            qb.push(" AND created_at < ").push_bind(until);
        }
        if let Some(kind) = kind {
            qb.push(" AND kind = ").push_bind(kind);
        }
        if let Some(mission_id) = mission_id {
            qb.push(" AND mission_id = ").push_bind(mission_id);
        }
        if let Some(source) = exclude_root_source {
            qb.push(" AND NOT EXISTS (SELECT 1 FROM conversations c WHERE c.id = bot_messages.root_chat_conversation_id AND c.source = ")
                .push_bind(source)
                .push(")");
        }
        qb.push(" ORDER BY created_at DESC, id DESC LIMIT ")
            .push_bind(limit);
        let rows = qb.build().fetch_all(self.pool.as_ref()).await?;

        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn replies(&self, message_id: &str) -> Result<(Vec<AgentMessage>, bool)> {
        const REPLY_LIMIT: i64 = 100;
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM bot_messages WHERE reply_to_message_id = ?1 \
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
        let sql = format!(
            "UPDATE bot_messages SET state = 'processing', group_attempt=CASE WHEN from_agent='system:group' THEN lower(hex(randomblob(16))) END \
             WHERE id = ( \
                 SELECT id FROM bot_messages \
                 WHERE queue_key = ?1 AND state = 'pending' \
                   AND (not_before IS NULL OR not_before <= ?2) \
                 ORDER BY created_at ASC, rowid ASC LIMIT 1 \
             ) AND state = 'pending' \
             RETURNING {SELECT_COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(agent_name)
            .bind(chrono::Utc::now().to_rfc3339())
            .fetch_optional(self.pool.as_ref())
            .await?;

        row.map(Self::map_row).transpose()
    }

    pub async fn mark_processed(&self, message_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE bot_messages SET state = 'processed', failure_reason = NULL WHERE id = ?1",
        )
        .bind(message_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub(crate) async fn requeue_claim(&self, message: &AgentMessage) -> Result<()> {
        sqlx::query("UPDATE bot_messages SET state='pending' WHERE id=? AND state='processing' AND group_attempt IS ?")
            .bind(&message.id).bind(&message.group_attempt).execute(self.pool.as_ref()).await?;
        Ok(())
    }

    pub async fn requeue(&self, message_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE bot_messages SET state = 'pending' WHERE id = ? AND state = 'processing'",
        )
        .bind(message_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Legacy scheduler notifications never consumed the direct-message hop budget.
    pub async fn mission_hop_count(&self, mission_id: &str) -> Result<i64> {
        let count = sqlx::query_scalar("SELECT COUNT(*) FROM bot_messages WHERE mission_id = ?1 AND from_agent <> 'system:room'")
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
            "SELECT COUNT(*) FROM bot_messages \
             WHERE reply_to_message_id IS NULL \
               AND ((from_agent = ?1 AND to_agent = ?2) OR (from_agent = ?2 AND to_agent = ?1)) \
               AND created_at > ?3 \
               AND created_at > COALESCE((SELECT MAX(created_at) FROM bot_messages \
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
        sqlx::query("UPDATE bot_messages SET state = 'failed', failure_reason = ?2 WHERE id = ?1")
            .bind(message_id)
            .bind(reason)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    pub async fn mark_read(&self, message_id: &str) -> Result<()> {
        sqlx::query("UPDATE bot_messages SET read = 1 WHERE id = ?1")
            .bind(message_id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// Recover completed replies and report interrupted messages to their senders without replay.
    pub async fn reconcile_interrupted_processing(&self, reason: &str) -> Result<usize> {
        Ok(self.reconcile_interrupted_queues(reason, None).await?.len())
    }

    pub(crate) async fn reconcile_interrupted_queues(
        &self,
        reason: &str,
        queues: Option<&std::collections::HashSet<String>>,
    ) -> Result<Vec<AgentMessage>> {
        // A completed runtime result is durable even if the server stopped before inbox delivery.
        let completed = sqlx::query(
            "SELECT m.id, m.queue_key, p.run_id, r.output_text FROM bot_messages m JOIN peer_inbox_runs p ON p.message_id=m.id \
             JOIN runtime_runs r ON r.id=p.run_id WHERE m.state='processing' AND r.state='completed' AND r.output_text IS NOT NULL",
        ).fetch_all(self.pool.as_ref()).await?;
        for row in completed {
            let id: String = row.try_get("id")?;
            let queue_key: String = row.try_get("queue_key")?;
            if queues.is_some_and(|keys| !keys.contains(&queue_key)) {
                continue;
            }
            let content: String = row.try_get("output_text")?;
            if let Some(message) = self.get(&id).await? {
                if crate::groups::wakes::is_group_sender(&message.from_agent) {
                    crate::groups::wakes::after_turn(self, &id, row.try_get("run_id")?, &content)
                        .await?;
                    continue;
                }
                let enabled_teammate: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND inbox_enabled=1)",
                )
                .bind(&message.from_agent)
                .fetch_one(self.pool.as_ref())
                .await?;
                let pending = message.reply_to_message_id.is_none()
                    && enabled_teammate
                    && message.hop_count < crate::team_inbox::MAX_MISSION_HOPS;
                self.complete_request(
                    &id,
                    super::SendMessageOptions {
                        from: message.to_agent.clone(),
                        to: if crate::bot_greeting::is_greeting_sender(&message.from_agent) {
                            crate::team_ops::OPERATOR_ID.to_owned()
                        } else {
                            message.from_agent.clone()
                        },
                        content,
                        state: if pending {
                            AgentMessageState::Pending
                        } else {
                            AgentMessageState::Processed
                        },
                        assignment_profile_id: message.assignment_profile_id.clone(),
                        assignment_model: message.assignment_model.clone(),
                        mission_id: message.mission_id.clone(),
                        root_chat_conversation_id: message.root_chat_conversation_id.clone(),
                        root_run_id: message.root_run_id.clone(),
                        kind: Some(
                            if enabled_teammate {
                                "reply"
                            } else {
                                "deliverable"
                            }
                            .into(),
                        ),
                        outside_sources: message.outside_sources.clone(),
                        hop_count: Some(message.hop_count.saturating_add(1)),
                        ..Default::default()
                    },
                )
                .await?;
            }
        }
        let rows = sqlx::query("SELECT id, queue_key FROM bot_messages WHERE state = 'processing'")
            .fetch_all(self.pool.as_ref())
            .await?;
        let mut candidates = Vec::new();
        for row in rows {
            let id: String = row.try_get("id")?;
            let queue_key: String = row.try_get("queue_key")?;
            if queues.is_some_and(|keys| !keys.contains(&queue_key)) {
                continue;
            }
            if let Some(message) = self.get(&id).await? {
                candidates.push(message);
            }
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut interrupted = Vec::new();
        for mut message in candidates {
            let destination_blocked = if message.loop_id.is_some() {
                if let Some(destination) = message.root_chat_conversation_id.as_deref() {
                    !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND owner_id='local' AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL)")
                        .bind(destination).fetch_one(&mut *tx).await?
                } else {
                    false
                }
            } else {
                false
            };
            let failure = if destination_blocked {
                "original chat is unavailable"
            } else {
                reason
            };
            let changed = sqlx::query("UPDATE bot_messages SET state='failed', failure_reason=?2 WHERE id=?1 AND state='processing'")
                .bind(&message.id).bind(failure).execute(&mut *tx).await?.rows_affected();
            if changed > 0 {
                if let Some(loop_id) = message.loop_id.as_deref() {
                    crate::agent_loops::AgentLoopStore::finish_run_by_message_in(
                        &mut tx,
                        loop_id,
                        &message.id,
                        if destination_blocked {
                            "blocked"
                        } else {
                            "failed"
                        },
                        None,
                        Some(failure),
                        chrono::Utc::now(),
                    )
                    .await?;
                }
                message.state = AgentMessageState::Failed;
                interrupted.push(message);
            }
        }
        let mut queued = false;
        for message in &interrupted {
            if let Some(destination) = message.root_chat_conversation_id.as_deref() {
                // A routine may have handed work to another bot. Do not forward that
                // work to Main if its routine's originating chat is no longer available.
                let unavailable_routine_origin: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM bot_messages WHERE loop_id IS NOT NULL AND root_chat_conversation_id=?1) \
                     AND NOT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND owner_id='local' \
                       AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL)",
                ).bind(destination).fetch_one(&mut *tx).await?;
                if unavailable_routine_origin {
                    continue;
                }
            }
            let Some(to) = Self::blocker_recipient_in(&mut tx, &message.to_agent, message).await?
            else {
                continue;
            };
            let body = format!("Processing of message {} was interrupted.", message.id);
            super::insert_structured(
                &mut tx,
                blocker_options(&to, &message.to_agent, message, body),
            )
            .await?;
            queued = true;
        }
        tx.commit().await?;
        if queued {
            self.notify_pending();
        }
        Ok(interrupted)
    }

    /// A failure is a one-way reply to an available sender only.
    pub(crate) async fn blocker_recipient(
        &self,
        agent_id: &str,
        message: &AgentMessage,
    ) -> Result<Option<String>> {
        let mut conn = self.pool.acquire().await?;
        Self::blocker_recipient_in(&mut conn, agent_id, message).await
    }

    async fn blocker_recipient_in(
        conn: &mut sqlx::SqliteConnection,
        agent_id: &str,
        message: &AgentMessage,
    ) -> Result<Option<String>> {
        if crate::groups::wakes::is_group_sender(&message.from_agent)
            || message.hop_count >= MAX_MISSION_HOPS
        {
            return Ok(None);
        }
        let sender = message.from_agent.as_str();
        if message.reply_to_message_id.is_some()
            || message.loop_id.is_some()
            || matches!(message.kind.as_str(), "deliverable" | "blocker" | "reply")
            || sender == agent_id
            || !takes_inbox_now(conn, sender).await?
        {
            return Ok(None);
        }
        Ok(Some(sender.to_owned()))
    }

    pub(crate) async fn queue_blocker(
        &self,
        to: &str,
        agent_id: &str,
        message: &AgentMessage,
        body: String,
    ) -> Result<()> {
        self.send_structured(blocker_options(to, agent_id, message, body))
            .await?;
        Ok(())
    }

    pub async fn fail_undelivered_for_agent(
        &self,
        agent_name: &str,
        reason: &str,
    ) -> Result<usize> {
        let rows = sqlx::query(
            "SELECT id, loop_id FROM bot_messages \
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
            "UPDATE bot_messages SET state = 'failed', failure_reason = ?2 \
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
    }
}

async fn takes_inbox_now(conn: &mut sqlx::SqliteConnection, bot: &str) -> Result<bool> {
    let takes = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bots b WHERE b.id = ?1 AND b.inbox_enabled = 1 \
           AND NOT EXISTS(SELECT 1 FROM auto_pause a WHERE a.item_kind = 'agent' \
             AND a.item_id = b.id AND a.paused_reason IS NOT NULL))",
    )
    .bind(bot)
    .fetch_one(conn)
    .await?;
    Ok(takes)
}

fn blocker_options(
    to: &str,
    agent_id: &str,
    message: &AgentMessage,
    body: String,
) -> SendMessageOptions {
    SendMessageOptions {
        from: agent_id.to_owned(),
        to: to.to_owned(),
        content: body,
        state: AgentMessageState::Pending,
        kind: Some("blocker".to_owned()),
        reply_to_message_id: Some(message.id.clone()),
        root_chat_conversation_id: message.root_chat_conversation_id.clone(),
        outside_sources: message.outside_sources.clone(),
        root_run_id: message.root_run_id.clone(),
        mission_id: message.mission_id.clone(),
        hop_count: Some(message.hop_count.saturating_add(1)),
        ..Default::default()
    }
}
