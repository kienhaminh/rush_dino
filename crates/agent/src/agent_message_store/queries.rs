use sqlx::Row;

use rushdino_common::Result;

use super::{
    AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions, SELECT_COLUMNS,
};
use crate::{agent_manager::MAIN_BOT_ID, team_inbox::MAX_MISSION_HOPS};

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
                   AND to_agent != 'main' \
                   AND state IN ('pending', 'processing') \
             )",
        )
        .bind(mission_id)
        .fetch_one(self.pool.as_ref())
        .await?;
        Ok(active)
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

    /// Messages in a mission, not counting team room wakes: a room keeps its own budget.
    pub async fn mission_hop_count(&self, mission_id: &str) -> Result<i64> {
        let count = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE mission_id = ?1 AND from_agent <> ?2",
        )
        .bind(mission_id)
        .bind(crate::team_room::ROOM_SENDER)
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
    /// each interrupted teammate task, or Main, to finish it ([`Self::queue_interrupted_blockers`]).
    pub async fn reconcile_interrupted_processing(&self, reason: &str) -> Result<usize> {
        let rows = sqlx::query("SELECT id, loop_id FROM agent_messages WHERE state = 'processing'")
            .fetch_all(self.pool.as_ref())
            .await?;
        let ids: Vec<String> = rows
            .iter()
            .map(|row| row.try_get("id"))
            .collect::<std::result::Result<_, _>>()?;
        let failed = self
            .fail_rows_and_sync(rows, reason, "state = 'processing'")
            .await?;
        let mut interrupted = Vec::with_capacity(ids.len());
        for id in ids {
            if let Ok(Some(message)) = self.get(&id).await {
                interrupted.push(message);
            }
        }
        self.queue_interrupted_blockers(interrupted).await;
        Ok(failed)
    }

    /// Reports teammate tasks a restart, reload or shutdown cut off: one blocker per mission, so
    /// one interrupted chain is recovered once, to whoever gave out the task closest to the chat
    /// that started it ([`Self::blocker_recipient`]). Logs instead of failing.
    pub(crate) async fn queue_interrupted_blockers(&self, messages: Vec<AgentMessage>) {
        let mut by_mission: Vec<(Option<String>, Vec<AgentMessage>)> = Vec::new();
        for message in messages {
            if message.state != AgentMessageState::Failed || message.to_agent == MAIN_BOT_ID {
                continue;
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
        for (_, mut group) in by_mission {
            // The task closest to the chat that started the work carries the route back to it.
            group.sort_by_key(|m| m.hop_count);
            let anchor = &group[0];
            let to = match self.blocker_recipient(&anchor.to_agent, anchor).await {
                Ok(Some(to)) => to,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(message_id = %anchor.id, %error, "failed to find who hears of interrupted teammate work");
                    continue;
                }
            };
            let tasks: Vec<(&str, &str)> = group
                .iter()
                .map(|m| (m.to_agent.as_str(), m.content.as_str()))
                .collect();
            let body =
                crate::run_recovery::build_teammate_interrupted_message(&tasks, to == MAIN_BOT_ID);
            if let Err(error) = self
                .queue_blocker(&to, &anchor.to_agent, anchor, body)
                .await
            {
                tracing::warn!(message_id = %anchor.id, %error, "failed to report interrupted teammate work");
            }
        }
    }

    /// Who hears that teammate `agent_id` could not finish `message`: the bot that gave it the
    /// work, when that bot is waiting on the answer and takes inbox messages now (it exists, its
    /// inbox is on and it is not auto-paused); otherwise Main, for work Main gave or a chat
    /// started. None for Main's own messages, a team room's steps (the room reports its own,
    /// docs/features/team.md#team-rooms), and past the mission hop bound.
    pub(crate) async fn blocker_recipient(
        &self,
        agent_id: &str,
        message: &AgentMessage,
    ) -> Result<Option<String>> {
        if agent_id == MAIN_BOT_ID
            || crate::team_room::is_room_sender(&message.from_agent)
            || message.hop_count >= MAX_MISSION_HOPS
        {
            return Ok(None);
        }
        let sender = message.from_agent.as_str();
        // A reply, a deliverable or a blocker is an answer: nobody gave work with it.
        let sender_waits = message.reply_to_message_id.is_none()
            && !matches!(message.kind.as_str(), "deliverable" | "blocker");
        if sender_waits
            && sender != MAIN_BOT_ID
            && sender != agent_id
            && self.takes_inbox_now(sender).await?
        {
            return Ok(Some(sender.to_owned()));
        }
        if sender != MAIN_BOT_ID && message.root_chat_conversation_id.is_none() {
            return Ok(None);
        }
        Ok(Some(MAIN_BOT_ID.to_owned()))
    }

    async fn takes_inbox_now(&self, bot: &str) -> Result<bool> {
        let takes = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bots b WHERE b.id = ?1 AND b.inbox_enabled = 1 \
               AND NOT EXISTS(SELECT 1 FROM auto_pause a WHERE a.item_kind = 'agent' \
                 AND a.item_id = b.id AND a.paused_reason IS NOT NULL))",
        )
        .bind(bot)
        .fetch_one(self.pool.as_ref())
        .await?;
        Ok(takes)
    }

    /// Queues a `blocker` from teammate `agent_id` to `to` about `message`, from
    /// [`Self::blocker_recipient`]. To the bot that gave the work it is the answer to that
    /// message, so that bot's answer to the blocker does not wake `agent_id` again. To Main it
    /// rides the chat the work came from, so Main can recover or reassign it.
    pub(crate) async fn queue_blocker(
        &self,
        to: &str,
        agent_id: &str,
        message: &AgentMessage,
        body: String,
    ) -> Result<()> {
        let to_main = to == MAIN_BOT_ID;
        let root_chat_conversation_id = if to_main {
            message
                .root_chat_conversation_id
                .clone()
                .or_else(|| Some(rushdino_common::models::DESKTOP_CONVERSATION_ID.to_owned()))
        } else {
            message.root_chat_conversation_id.clone()
        };
        self.send_structured(SendMessageOptions {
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
        })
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
