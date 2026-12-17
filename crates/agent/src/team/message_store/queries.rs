use sqlx::Row;

use rushdino_common::Result;

use super::{
    AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions, SELECT_COLUMNS,
};
use crate::team_inbox::MAX_MISSION_HOPS;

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
        self.list_page_filtered(limit, before, agent, state, since, None, None, None, None)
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
        exclude_root_source: Option<&str>,
    ) -> Result<Vec<AgentMessage>> {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "SELECT {SELECT_COLUMNS} FROM agent_messages WHERE 1=1"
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
            qb.push(" AND NOT EXISTS (SELECT 1 FROM conversations c WHERE c.id = agent_messages.root_chat_conversation_id AND c.source = ")
                .push_bind(source)
                .push(")");
        }
        qb.push(" ORDER BY created_at DESC, id DESC LIMIT ")
            .push_bind(limit);
        let rows = qb.build().fetch_all(self.pool.as_ref()).await?;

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
        let sql = format!(
            "UPDATE agent_messages SET state = 'processing' \
             WHERE id = ( \
                 SELECT id FROM agent_messages \
                 WHERE queue_key = ?1 AND state = 'pending' \
                 ORDER BY created_at ASC, rowid ASC LIMIT 1 \
             ) AND state = 'pending' \
             RETURNING {SELECT_COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(agent_name)
            .fetch_optional(self.pool.as_ref())
            .await?;

        row.map(Self::map_row).transpose()
    }

    /// Returns true if any non-main teammate still has pending or processing work for `mission_id`.
    pub(crate) async fn has_active_siblings_for_mission(&self, mission_id: &str) -> Result<bool> {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM agent_messages \
                 WHERE mission_id = ?1 \
                   AND to_agent != (SELECT id FROM bots WHERE is_main=1) \
                   AND state IN ('pending', 'processing') \
             )",
        )
        .bind(mission_id)
        .fetch_one(self.pool.as_ref())
        .await?;
        Ok(active)
    }

    /// Returns `(slug, state, kind)` for non-main teammates that still have pending or processing
    /// work for `mission_id`.
    pub(crate) async fn active_siblings_for_mission(
        &self,
        mission_id: &str,
    ) -> Result<Vec<(String, String, String)>> {
        let rows = sqlx::query(
            "SELECT b.slug, m.state, m.kind \
             FROM agent_messages m \
             JOIN bots b ON b.id = m.to_agent \
             WHERE m.mission_id = ?1 \
               AND b.is_main = 0 \
               AND m.state IN ('pending', 'processing') \
             ORDER BY m.created_at ASC, m.id ASC \
             LIMIT 12",
        )
        .bind(mission_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    row.try_get("slug")?,
                    row.try_get("state")?,
                    row.try_get("kind")?,
                ))
            })
            .collect()
    }

    /// Atomically claims all currently pending deliverables for `(queue_key, mission_id)` so
    /// parallel teammate replies coalesce into one synthesis turn on `main`.
    pub(crate) async fn claim_pending_mission_deliverables(
        &self,
        queue_key: &str,
        mission_id: &str,
    ) -> Result<Vec<AgentMessage>> {
        let sql = format!(
            "UPDATE agent_messages SET state = 'processing' \
             WHERE queue_key = ?1 \
               AND mission_id = ?2 \
               AND state = 'pending' \
               AND kind = 'deliverable' \
               AND loop_id IS NULL \
             RETURNING {SELECT_COLUMNS}"
        );
        let rows = sqlx::query(&sql)
            .bind(queue_key)
            .bind(mission_id)
            .fetch_all(self.pool.as_ref())
            .await?;
        let mut messages: Vec<AgentMessage> =
            rows.into_iter().map(Self::map_row).collect::<Result<_>>()?;
        messages.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(messages)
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

    /// Legacy scheduler notifications never consumed the direct-message hop budget.
    pub async fn mission_hop_count(&self, mission_id: &str) -> Result<i64> {
        let count = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE mission_id = ?1 AND from_agent <> 'system:room'")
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

    /// Fails inbox messages a server restart cut off (never replayed), and asks whoever gave out
    /// each interrupted teammate task, or Main, to finish it ([`Self::blocker_recipient`]).
    pub async fn reconcile_interrupted_processing(&self, reason: &str) -> Result<usize> {
        Ok(self.reconcile_interrupted_queues(reason, None).await?.len())
    }

    pub(crate) async fn reconcile_interrupted_queues(
        &self,
        reason: &str,
        queues: Option<&std::collections::HashSet<String>>,
    ) -> Result<Vec<AgentMessage>> {
        let main_id = rushdino_common::bot_identity::main_id(&self.pool).await?;
        // A completed runtime result is durable even if the server stopped before inbox delivery.
        let completed = sqlx::query(
            "SELECT m.id, m.queue_key, r.output_text FROM agent_messages m JOIN peer_inbox_runs p ON p.message_id=m.id \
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
                    crate::groups::wakes::after_turn(self, &id, &content).await?;
                    continue;
                }
                let enabled_teammate: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND inbox_enabled=1)",
                )
                .bind(&message.from_agent)
                .fetch_one(self.pool.as_ref())
                .await?;
                let pending = message.reply_to_message_id.is_none()
                    && (message.from_agent == main_id
                        || (enabled_teammate
                            && message.hop_count < crate::team_inbox::MAX_MISSION_HOPS));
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
                        kind: Some("deliverable".into()),
                        hop_count: Some(message.hop_count.saturating_add(1)),
                        ..Default::default()
                    },
                )
                .await?;
            }
        }
        let rows =
            sqlx::query("SELECT id, queue_key FROM agent_messages WHERE state = 'processing'")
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
            let changed = sqlx::query("UPDATE agent_messages SET state='failed', failure_reason=?2 WHERE id=?1 AND state='processing'")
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
                crate::bot_tasks::BotTaskStore::sync_from_message_in(
                    &mut tx,
                    &message.id,
                    crate::bot_tasks::BotTaskStatus::InProgress,
                )
                .await?;
                message.state = AgentMessageState::Failed;
                interrupted.push(message);
            }
        }
        let mut by_mission: Vec<(Option<String>, Vec<&AgentMessage>)> = Vec::new();
        for message in &interrupted {
            if message.to_agent == main_id
                || (message.loop_id.is_some() && message.root_chat_conversation_id.is_some())
            {
                continue;
            }
            if let Some(destination) = message.root_chat_conversation_id.as_deref() {
                // A routine may have handed work to another bot. Do not forward that
                // work to Main if its routine's originating chat is no longer available.
                let unavailable_routine_origin: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM agent_messages WHERE loop_id IS NOT NULL AND root_chat_conversation_id=?1) \
                     AND NOT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND owner_id='local' \
                       AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL)",
                ).bind(destination).fetch_one(&mut *tx).await?;
                if unavailable_routine_origin {
                    continue;
                }
            }
            match message
                .mission_id
                .as_ref()
                .and_then(|m| by_mission.iter_mut().find(|(id, _)| id.as_ref() == Some(m)))
            {
                Some((_, group)) => group.push(message),
                None => by_mission.push((message.mission_id.clone(), vec![message])),
            }
        }
        let mut queued = false;
        for (_, mut group) in by_mission {
            // The task closest to the chat that started the work carries the route back to it.
            group.sort_by_key(|m| m.hop_count);
            let anchor = group[0];
            let Some(to) = Self::blocker_recipient_in(&mut tx, &anchor.to_agent, anchor).await?
            else {
                continue;
            };
            let tasks: Vec<(&str, &str)> = group
                .iter()
                .map(|m| (m.to_agent.as_str(), m.content.as_str()))
                .collect();
            let body =
                crate::run_recovery::build_teammate_interrupted_message(&tasks, to == main_id);
            super::insert_structured(
                &mut tx,
                blocker_options(&to, &anchor.to_agent, anchor, body, to == main_id),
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

    /// Who hears that teammate `agent_id` could not finish `message`: the bot that gave it the
    /// work, when that bot is waiting on the answer and takes inbox messages now (it exists, its
    /// inbox is on and it is not auto-paused); otherwise Main, for work Main gave or a chat
    /// started. None for Main's own messages, group wakes, or past the mission hop bound.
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
        let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main=1")
            .fetch_one(&mut *conn)
            .await?;
        if agent_id == main_id
            || crate::groups::wakes::is_group_sender(&message.from_agent)
            || message.hop_count >= MAX_MISSION_HOPS
        {
            return Ok(None);
        }
        let sender = message.from_agent.as_str();
        // A reply, a deliverable or a blocker is an answer: nobody gave work with it.
        let sender_waits = message.reply_to_message_id.is_none()
            && !matches!(message.kind.as_str(), "deliverable" | "blocker");
        if sender_waits
            && sender != main_id
            && sender != agent_id
            && takes_inbox_now(conn, sender).await?
        {
            return Ok(Some(sender.to_owned()));
        }
        if sender != main_id && message.root_chat_conversation_id.is_none() {
            return Ok(None);
        }
        Ok(Some(main_id))
    }

    /// Queues a `blocker` from teammate `agent_id` to `to` about `message`, from
    /// [`Self::blocker_recipient`] ([`blocker_options`]).
    pub(crate) async fn queue_blocker(
        &self,
        to: &str,
        agent_id: &str,
        message: &AgentMessage,
        body: String,
    ) -> Result<()> {
        let main_id = rushdino_common::bot_identity::main_id(&self.pool).await?;
        self.send_structured(blocker_options(to, agent_id, message, body, to == main_id))
            .await?;
        Ok(())
    }

    pub async fn fail_undelivered_for_agent(
        &self,
        agent_name: &str,
        reason: &str,
    ) -> Result<usize> {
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
            .sync_from_message(message_id, crate::bot_tasks::BotTaskStatus::InProgress)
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

/// A `blocker` from teammate `agent_id` to `to` about `message`. To the bot that gave the work it
/// is the answer to that message, so that bot's answer to the blocker does not wake `agent_id`
/// again. To Main it rides the chat the work came from, so Main can recover or reassign it.
fn blocker_options(
    to: &str,
    agent_id: &str,
    message: &AgentMessage,
    body: String,
    to_main: bool,
) -> SendMessageOptions {
    let root_chat_conversation_id = if to_main {
        message
            .root_chat_conversation_id
            .clone()
            .or_else(|| Some(rushdino_common::models::DESKTOP_CONVERSATION_ID.to_owned()))
    } else {
        message.root_chat_conversation_id.clone()
    };
    SendMessageOptions {
        from: agent_id.to_owned(),
        to: to.to_owned(),
        content: body,
        state: AgentMessageState::Pending,
        kind: Some("blocker".to_owned()),
        reply_to_message_id: (!to_main).then(|| message.id.clone()),
        root_chat_conversation_id,
        root_run_id: message.root_run_id.clone(),
        mission_id: message.mission_id.clone(),
        hop_count: Some(message.hop_count.saturating_add(1)),
        ..Default::default()
    }
}

#[cfg(test)]
mod mission_sibling_tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn active_siblings_for_mission_lists_non_main_pending_and_processing() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let bot_a = uuid::Uuid::new_v4().to_string();
        let bot_b = uuid::Uuid::new_v4().to_string();
        let bot_c = uuid::Uuid::new_v4().to_string();
        for (id, slug) in [(&bot_a, "alice"), (&bot_b, "bob"), (&bot_c, "carol")] {
            sqlx::query(
                "INSERT INTO bots (id, slug, display_name, is_main) VALUES (?1, ?2, ?2, 0)",
            )
            .bind(id)
            .bind(slug)
            .execute(pool.as_ref())
            .await
            .unwrap();
        }
        let store = AgentMessageStore::new(pool.clone());
        {
            let mut conn = pool.acquire().await.unwrap();
            // Pending non-main sibling
            super::super::insert_structured(
                &mut conn,
                SendMessageOptions {
                    from: main_id.clone(),
                    to: bot_a.clone(),
                    content: "work a".into(),
                    state: AgentMessageState::Pending,
                    mission_id: Some("m1".into()),
                    kind: Some("request".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            // Processing non-main sibling
            super::super::insert_structured(
                &mut conn,
                SendMessageOptions {
                    from: main_id.clone(),
                    to: bot_b.clone(),
                    content: "work b".into(),
                    state: AgentMessageState::Processing,
                    mission_id: Some("m1".into()),
                    kind: Some("handoff".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            // Processed non-main sibling (should be excluded)
            super::super::insert_structured(
                &mut conn,
                SendMessageOptions {
                    from: main_id.clone(),
                    to: bot_c.clone(),
                    content: "work c".into(),
                    state: AgentMessageState::Processed,
                    mission_id: Some("m1".into()),
                    kind: Some("request".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            // Pending message to main (should be excluded)
            super::super::insert_structured(
                &mut conn,
                SendMessageOptions {
                    from: bot_c,
                    to: main_id,
                    content: "deliverable".into(),
                    state: AgentMessageState::Pending,
                    mission_id: Some("m1".into()),
                    kind: Some("deliverable".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }

        let siblings = store.active_siblings_for_mission("m1").await.unwrap();
        assert_eq!(
            siblings,
            vec![
                (
                    "alice".to_owned(),
                    "pending".to_owned(),
                    "request".to_owned()
                ),
                (
                    "bob".to_owned(),
                    "processing".to_owned(),
                    "handoff".to_owned()
                ),
            ]
        );
    }
}
