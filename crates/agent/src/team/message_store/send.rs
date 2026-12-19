use chrono::Utc;
use uuid::Uuid;

use rushdino_common::Result;
use sqlx::{Row, SqliteConnection};

use super::{
    inbox_queue_key, origin_of_conversation, AgentMessage, AgentMessageState, AgentMessageStore,
    SendMessageOptions,
};

impl AgentMessageStore {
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
        let mut conn = self.pool.acquire().await?;
        let message = insert_structured(&mut conn, opts).await?;
        if message.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }
        Ok(message)
    }

    /// Publish a board delivery only once the card, assignee and receipt agree. The
    /// dispatcher can claim a pending message as soon as its transaction commits.
    pub async fn send_board_task(
        &self,
        task: &str,
        mut options: SendMessageOptions,
    ) -> Result<AgentMessage> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // A group assignment is never a direct message, including on auto-pull
        // after a card from another chat. Bind its queue before inserting the receipt.
        let group: Option<String> = sqlx::query_scalar(
            "SELECT origin_group_id FROM bot_tasks WHERE id=? AND origin_group_id IS NOT NULL",
        )
        .bind(task)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(group) = group {
            options.root_chat_conversation_id =
                Some(crate::groups::wakes::conversation_id(&group, &options.to));
        }
        let message = insert_structured(&mut tx, options).await?;
        crate::bot_tasks::BotTaskStore::mark_dispatched_in(
            &mut tx,
            task,
            &message.to_agent,
            &message.id,
        )
        .await?;
        rushdino_context::link_wake_origin_in(
            &mut tx,
            &rushdino_context::task_node_id(task),
            "spawned_by",
            &rushdino_context::msg_node_id(&message.id),
            &message.created_at,
        )
        .await?;
        tx.commit().await?;
        if message.state == AgentMessageState::Pending {
            self.notify_pending();
        }
        Ok(message)
    }

    /// Look up an operator assignment receipt, rejecting reuse for different work.
    pub async fn operator_assignment_receipt(
        &self,
        request_id: &str,
        agent_id: &str,
        content: &str,
    ) -> Result<Option<crate::team_ops::AssignmentRecord>> {
        let row = sqlx::query("SELECT agent_id, message, assignment_id, agent_name, conversation_id FROM peer_assignment_receipts WHERE request_id = ?")
            .bind(request_id).fetch_optional(self.pool.as_ref()).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let previous_agent: String = row.get("agent_id");
        let previous_message: String = row.get("message");
        if previous_agent != agent_id || previous_message != content {
            return Err(rushdino_common::AppError::Conflict(
                "requestId already used for different assignment".into(),
            ));
        }
        Ok(Some(crate::team_ops::AssignmentRecord {
            assignment_id: row.get("assignment_id"),
            agent_id: previous_agent.clone(),
            agent_name: row.get("agent_name"),
            conversation_id: row.get("conversation_id"),
            from: "operator".into(),
            to: previous_agent,
            message: previous_message,
        }))
    }

    /// Commit the inbox wake, transcript, and receipt together for a retriable operator turn.
    pub(crate) async fn send_operator_assignment_once(
        &self,
        conversations: &crate::conversation::ConversationManager,
        request_id: &str,
        agent_name: &str,
        title: &str,
        mut opts: SendMessageOptions,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT agent_id, message, assignment_id, agent_name, conversation_id FROM peer_assignment_receipts WHERE request_id = ?")
            .bind(request_id).fetch_optional(&mut *tx).await?;
        if let Some(row) = row {
            let agent_id: String = row.get("agent_id");
            let message: String = row.get("message");
            if agent_id != opts.to || message != opts.content {
                return Err(rushdino_common::AppError::Conflict(
                    "requestId already used for different assignment".into(),
                ));
            }
            return Ok(crate::team_ops::AssignmentRecord {
                assignment_id: row.get("assignment_id"),
                agent_id: agent_id.clone(),
                agent_name: row.get("agent_name"),
                conversation_id: row.get("conversation_id"),
                from: "operator".into(),
                to: agent_id,
                message,
            });
        }
        let conversation_id = opts.to.clone();
        let now = Utc::now().to_rfc3339();
        sqlx::query("INSERT OR IGNORE INTO conversations (id, title, created_at, updated_at, archived_at, kind, owner_id, source, background_kind) VALUES (?, ?, ?, ?, NULL, 'agent', 'local', 'agent', NULL)")
            .bind(&conversation_id).bind(title).bind(&now).bind(&now).execute(&mut *tx).await?;
        let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND kind='agent' AND owner_id='local' AND source='agent')")
            .bind(&conversation_id).fetch_one(&mut *tx).await?;
        if !valid {
            return Err(rushdino_common::AppError::Validation(
                "conversation ID already belongs to a different identity".into(),
            ));
        }
        let assignment_id = Uuid::new_v4().to_string();
        opts.id = Some(assignment_id.clone());
        let message = insert_structured(&mut tx, opts).await?;
        let transcript = rushdino_common::models::Message::new(
            Uuid::new_v4().to_string(),
            rushdino_common::models::Role::User,
            &message.content,
        );
        conversations
            .insert_message(&mut tx, &conversation_id, &transcript, false)
            .await?;
        sqlx::query("UPDATE conversations SET updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(&conversation_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO peer_assignment_receipts (request_id, agent_id, message, assignment_id, agent_name, conversation_id) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(request_id).bind(&message.to_agent).bind(&message.content).bind(&assignment_id).bind(agent_name).bind(&conversation_id).execute(&mut *tx).await?;
        tx.commit().await?;
        conversations.notify_commit(&conversation_id);
        if message.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }
        Ok(crate::team_ops::AssignmentRecord {
            assignment_id,
            agent_id: message.to_agent.clone(),
            agent_name: agent_name.to_owned(),
            conversation_id,
            from: "operator".into(),
            to: message.to_agent,
            message: message.content,
        })
    }

    /// Atomically admit a Telegram callback once, using its scoped receipt as the durable id.
    pub(crate) async fn send_telegram_card_once(
        &self,
        id: &str,
        conversation_id: &str,
        account: u64,
        chat_id: i64,
        mut opts: SendMessageOptions,
    ) -> Result<Option<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND owner_id='local' \
             AND source='telegram_dm' AND kind='user' AND parent_id IS NULL AND archived_at IS NULL)",
        )
        .bind(conversation_id)
        .fetch_one(&mut *tx).await?;
        if !valid {
            return Err(rushdino_common::AppError::Validation(
                "card selection requires an active Telegram DM conversation".into(),
            ));
        }
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_messages WHERE id=?1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if exists {
            return Ok(None);
        }
        let paired: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bot_telegram_connections WHERE agent_id=?1 AND enabled=1 AND allowed_chat_id=?2)",
        ).bind(&opts.to).bind(chat_id).fetch_one(&mut *tx).await?;
        if !paired {
            return Ok(None);
        }
        opts.id = Some(id.to_owned());
        let message = insert_structured(&mut tx, opts).await?;
        sqlx::query("INSERT INTO telegram_card_replies(assignment_id,bot_id,account_id,chat_id) VALUES (?1,?2,?3,?4)")
            .bind(id).bind(&message.to_agent).bind(account.to_string()).bind(chat_id)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        if message.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }
        Ok(Some(message.id))
    }

    /// Completes a channel request with a terminal reply.
    pub(crate) async fn complete_channel_request(
        &self,
        request_id: &str,
        mut reply: SendMessageOptions,
    ) -> Result<()> {
        reply.state = AgentMessageState::Processed;
        self.complete_request(request_id, reply).await
    }

    /// Completes a request and stores its reply atomically, idempotently.
    pub(crate) async fn complete_request(
        &self,
        request_id: &str,
        mut reply: SendMessageOptions,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let state: Option<String> =
            sqlx::query_scalar("SELECT state FROM agent_messages WHERE id = ?1")
                .bind(request_id)
                .fetch_optional(&mut *tx)
                .await?;
        let Some(state) = state else {
            return Err(rushdino_common::AppError::NotFound(format!(
                "agent message '{request_id}' not found"
            )));
        };
        if state == "processed" || state == "failed" {
            return Ok(());
        }
        let is_telegram_card = reply.to == super::TELEGRAM_CARD_SENDER;
        let pending = reply.state == AgentMessageState::Pending;
        reply.reply_to_message_id = Some(request_id.to_owned());
        if reply.to == crate::team_ops::OPERATOR_ID {
            if let (Some(op_chat), Some(root_run_id)) = (
                reply
                    .root_chat_conversation_id
                    .as_deref()
                    .filter(|chat| chat.starts_with("desktop-peer:")),
                reply.root_run_id.as_deref(),
            ) {
                let latest_progress: Option<(String, String)> = sqlx::query_as(
                    "SELECT id, content FROM agent_messages \
                     WHERE from_agent = ?1 AND to_agent = ?2 AND root_chat_conversation_id = ?3 \
                     AND root_run_id = ?4 AND kind = 'progress' \
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                )
                .bind(&reply.from)
                .bind(&reply.to)
                .bind(op_chat)
                .bind(root_run_id)
                .fetch_optional(&mut *tx)
                .await?;
                if let Some((prog_id, prog_content)) = latest_progress {
                    if prog_content.trim() == reply.content.trim() {
                        sqlx::query("DELETE FROM agent_messages WHERE id = ?1")
                            .bind(prog_id)
                            .execute(&mut *tx)
                            .await?;
                    }
                }
            }
        }
        insert_structured(&mut tx, reply).await?;
        sqlx::query(
            "UPDATE agent_messages SET state = 'processed', failure_reason = NULL WHERE id = ?1",
        )
        .bind(request_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if is_telegram_card {
            self.telegram_card_notify.notify_waiters();
        }
        if pending {
            self.notify_pending();
        }
        Ok(())
    }

    /// Atomically admits one bot turn for an archived inbound channel message.
    pub(crate) async fn send_channel_once(
        &self,
        inbound_id: &str,
        channel_id: &str,
        conversation_id: &str,
        conversation_title: &str,
        mut opts: SendMessageOptions,
    ) -> Result<Option<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT direction, state, text, per_account_turns, (SELECT COUNT(*) FROM channel_message_turns WHERE inbound_id = ?1) AS turns \
             FROM channel_messages WHERE id = ?1 AND channel_id = ?2",
        )
        .bind(inbound_id)
        .bind(channel_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Err(rushdino_common::AppError::NotFound(format!(
                "inbound channel message '{inbound_id}' not found"
            )));
        };
        let direction: String = row.try_get("direction")?;
        let state: String = row.try_get("state")?;
        let turns: i64 = row.try_get("turns")?;
        let per_account_turns: bool = row.try_get("per_account_turns")?;
        // A held message and a routed message created before receipt mapping are final.
        if direction == "in"
            && state != "received"
            && !(state == "skipped" && per_account_turns)
            && !(state == "routed" && per_account_turns && turns > 0)
        {
            return Ok(None);
        }
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM channel_message_turns WHERE inbound_id = ?1 AND bot_id = ?2",
        )
        .bind(inbound_id)
        .bind(&opts.to)
        .fetch_one(&mut *tx)
        .await?;
        if exists > 0 {
            return Ok(None);
        }
        if direction == "out" {
            // A peer handoff is based only on a confirmed public post and a real,
            // previously routed human receipt. Count all admitted peer turns for
            // this root while holding the same writer lock as the insertion.
            let prior_turns: Option<i64> = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*) FROM channel_messages prior
                         JOIN channel_message_turns t ON t.inbound_id=prior.id
                         WHERE prior.direction='out' AND prior.discussion_root_id=root.id)
                 FROM channel_messages m
                 JOIN channels c ON c.id=m.channel_id AND c.platform='telegram'
                    AND c.kind IN ('group','topic') AND c.state='active'
                 JOIN channel_messages root ON root.id=m.discussion_root_id
                    AND root.channel_id=m.channel_id AND root.direction='in'
                    AND root.state='routed' AND root.error IS NULL
                    AND length(trim(COALESCE(root.sender_user_id,'')))>0
                 JOIN channel_seats sender ON sender.channel_id=c.id AND sender.bot_id=m.bot_id
                    AND sender.role IN ('lead','member')
                 JOIN channel_seats recipient ON recipient.channel_id=c.id AND recipient.bot_id=?3
                    AND recipient.role IN ('lead','member')
                 JOIN bots bot ON bot.id=recipient.bot_id AND bot.inbox_enabled=1
                 JOIN bot_telegram_connections conn ON conn.agent_id=bot.id AND conn.enabled=1
                 WHERE m.id=?1 AND m.channel_id=?2 AND m.direction='out' AND m.state='sent'
                    AND m.error IS NULL AND m.next_bot_id=?3 AND m.bot_id<>?3
                    AND m.platform_message_id<>'' AND m.platform_message_id NOT GLOB '*[^0-9]*'
                    AND CAST(m.platform_message_id AS INTEGER)>0
                    AND (length(m.platform_message_id)<19 OR
                         (length(m.platform_message_id)=19 AND m.platform_message_id<='9223372036854775807'))
                    AND (root.agent_message_id IS NOT NULL OR EXISTS
                         (SELECT 1 FROM channel_message_turns rt WHERE rt.inbound_id=root.id))
                    AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
                         AND p.platform_user_id=root.sender_user_id AND p.role='blocked')"
            ).bind(inbound_id).bind(channel_id).bind(&opts.to).fetch_optional(&mut *tx).await?;
            const MAX_PEER_TURNS: i64 = 8;
            let Some(used) = prior_turns.filter(|used| *used < MAX_PEER_TURNS) else {
                return Ok(None);
            };
            if used + 1 == MAX_PEER_TURNS {
                if let Some(card) = &mut opts.channel_card {
                    card.push_str("\n- Final peer turn for this exchange. Answer any open question and bring the conversation to a close.");
                }
            }
            if opts.state != AgentMessageState::Pending {
                return Ok(None);
            }
            opts.content = row.try_get("text")?;
            if opts.content.trim().is_empty() {
                return Ok(None);
            }
        }
        // Recheck routing eligibility under the writer lock: the channel or seat may
        // have changed since ingress selected the bot.
        let eligible: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM channels c JOIN channel_seats s ON s.channel_id = c.id \
             WHERE c.id = ?1 AND c.state = 'active' AND s.bot_id = ?2 AND s.role IN ('lead', 'member')",
        )
        .bind(channel_id)
        .bind(&opts.to)
        .fetch_one(&mut *tx)
        .await?;
        if eligible == 0 {
            return Ok(None);
        }
        // Create the channel conversation only after admission, in the same transaction.
        sqlx::query(
            "INSERT OR IGNORE INTO conversations \
             (id, title, created_at, updated_at, archived_at, kind, owner_id, source, background_kind) \
             VALUES (?1, ?2, ?3, ?3, NULL, 'user', 'local', 'channel', NULL)",
        )
        .bind(conversation_id)
        .bind(conversation_title)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        let valid_identity: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM conversations WHERE id = ?1 AND kind = 'user' AND owner_id = 'local' AND source = 'channel'",
        )
        .bind(conversation_id)
        .fetch_one(&mut *tx)
        .await?;
        if valid_identity == 0 {
            return Err(rushdino_common::AppError::Validation(
                "conversation ID already belongs to a different identity".to_owned(),
            ));
        }
        let id = if direction == "in" && turns == 0 {
            inbound_id.to_owned()
        } else {
            Uuid::new_v4().to_string()
        };
        opts.id = Some(id.clone());
        sqlx::query("INSERT INTO channel_message_turns (inbound_id, bot_id, agent_message_id) VALUES (?1, ?2, ?3)")
            .bind(inbound_id)
            .bind(&opts.to)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        let message = insert_structured(&mut tx, opts).await?;
        if direction == "in" {
            sqlx::query(
            "UPDATE channel_messages SET state = 'routed', error = NULL, \
             bot_id = COALESCE(bot_id, ?2), agent_message_id = COALESCE(agent_message_id, ?3), updated_at = ?4 WHERE id = ?1",
        )
        .bind(inbound_id)
        .bind(&message.to_agent)
        .bind(&id)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        }
        tx.commit().await?;
        if message.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }
        Ok(Some(id))
    }
}

pub(crate) async fn insert_structured(
    conn: &mut SqliteConnection,
    opts: SendMessageOptions,
) -> Result<AgentMessage> {
    let id = opts
        .id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let now = Utc::now().to_rfc3339();

    let root_chat_conversation_id = opts.root_chat_conversation_id;
    let root_run_id = opts.root_run_id;
    let mission_id = opts.mission_id;
    let hop_count = opts.hop_count.unwrap_or(0);

    let origin = root_chat_conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| origin_of_conversation(opts.source_conversation_id.as_deref()));
    let queue_key = inbox_queue_key(&opts.to, origin);

    let kind = opts
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("request")
        .to_owned();
    let artifact_refs_json =
        if opts.artifact_refs.is_empty() {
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

    let rich_content_json = opts
        .rich_content
        .as_ref()
        .and_then(|rc| serde_json::to_string(rc).ok());

    sqlx::query(
            "INSERT INTO agent_messages \
             (id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, \
              failure_reason, queue_key, assignment_tier, \
              assignment_profile_id, assignment_model, mission_id, root_chat_conversation_id, \
              root_run_id, loop_id, kind, expected_proof, boundaries, artifact_refs_json, \
              hop_count, channel_card, outside_sources_json, rich_content) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
        )
        .bind(&id)
        .bind(&opts.from)
        .bind(&opts.to)
        .bind(&opts.content)
        .bind(&now)
        .bind(opts.state.as_str())
        .bind(&opts.reply_to_message_id)
        .bind(&queue_key)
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
        .bind(&artifact_refs_json)
        .bind(i64::from(hop_count))
        .bind(&opts.channel_card)
        .bind(
            (!opts.outside_sources.is_empty())
                .then(|| serde_json::to_string(&opts.outside_sources).ok())
                .flatten(),
        )
        .bind(&rich_content_json)
        .execute(&mut *conn)
        .await?;

    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_agent_message_in(
        conn,
        &rushdino_context::AgentMessageGraphRecord {
            id: id.clone(),
            from_agent: opts.from.clone(),
            to_agent: opts.to.clone(),
            content: opts.content.clone(),
            kind: kind.clone(),
            reply_to_message_id: opts.reply_to_message_id.clone(),
            mission_id: mission_id.clone(),
            artifact_refs: opts.artifact_refs.clone(),
            root_chat_conversation_id: root_chat_conversation_id.clone(),
            created_at: now.clone(),
        },
        &extractor,
    )
    .await?;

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
        artifact_refs: opts.artifact_refs,
        hop_count,
        channel_card: opts.channel_card,
        outside_sources: opts.outside_sources,
        rich_content: opts.rich_content,
    })
}
