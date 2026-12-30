//! Scope model access to the exact source conversation or executing task.
use super::*;
use crate::tool_contract::ToolContext;
use sqlx::{FromRow, Row};

pub(crate) fn denied() -> AppError {
    AppError::forbidden(
        "task_scope",
        "Use the original operator conversation and a current task or question.",
    )
}

pub(crate) fn same_source(a: &TaskOrigin, b: &TaskOrigin) -> bool {
    a.channel == b.channel
        && a.account_id == b.account_id
        && a.conversation_id == b.conversation_id
        && a.thread_id == b.thread_id
        && a.requester_id == b.requester_id
        && a.reply_bot_id == b.reply_bot_id
}

pub(crate) async fn external_origin(
    pool: &SqlitePool,
    c: &ToolContext,
    bot: &str,
    conversation: &str,
) -> Result<TaskOrigin> {
    // A direct DM receipt is the admission run ID. Later steering messages
    // must not redirect an existing turn to another external receipt.
    let receipt = c.channel_receipt_id.as_deref().or(c.run_id.as_deref());
    let row: Option<sqlx::types::Json<TaskOrigin>> =
        sqlx::query_scalar("SELECT origin FROM task_external_sources WHERE receipt_id=?")
            .bind(receipt)
            .fetch_optional(pool)
            .await?;
    let origin = row
        .map(|j| j.0)
        .filter(|o| {
            o.reply_bot_id == bot
                && match o.channel.as_str() {
                    "channel" => {
                        c.channel_receipt_id.is_some()
                            && crate::channel_turn::channel_of_context(c).as_deref()
                                == Some(&o.conversation_id)
                    }
                    "telegram_dm" => {
                        o.conversation_id == conversation
                            && c.channel_receipt_id.is_none()
                            && crate::channel_turn::channel_of_context(c).is_none()
                    }
                    _ => false,
                }
        })
        .ok_or_else(|| AppError::forbidden("task_source", "No verified external reply address"))?;
    ensure_member(pool, &origin, bot).await?;
    Ok(origin)
}

pub(crate) async fn ensure_member(pool: &SqlitePool, o: &TaskOrigin, bot: &str) -> Result<()> {
    let mut conn = pool.acquire().await?;
    check_member(&mut conn, o, bot).await
}

pub(super) async fn check_member(
    db: &mut SqliteConnection,
    o: &TaskOrigin,
    bot: &str,
) -> Result<()> {
    if !member(db, o, bot).await? {
        return Err(denied());
    }
    Ok(())
}

pub(super) async fn member(db: &mut SqliteConnection, o: &TaskOrigin, bot: &str) -> Result<bool> {
    Ok(match o.channel.as_str() {
        "desktop" => true,
        "group" => {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=?1 AND bot_id=?2)
                AND EXISTS(SELECT 1 FROM group_members WHERE group_id=?1 AND bot_id=?3)",
            )
            .bind(&o.conversation_id)
            .bind(bot)
            .bind(&o.reply_bot_id)
            .fetch_one(db)
            .await?
        }
        "channel" | "telegram_dm" => {
            current_address(db, o).await?.is_some()
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM bots b WHERE b.id=?1 AND b.inbox_enabled=1
                 AND NOT EXISTS(SELECT 1 FROM auto_pause WHERE item_kind='agent' AND item_id=b.id AND paused_reason IS NOT NULL)
                 AND (?2='telegram_dm' OR EXISTS(SELECT 1 FROM channel_seats s
                   WHERE s.channel_id=?3 AND s.bot_id=b.id AND s.role IN ('lead','member'))))",
                )
                .bind(bot)
                .bind(&o.channel)
                .bind(&o.conversation_id)
                .fetch_one(db)
                .await?
        }
        _ => false,
    })
}

/// Recheck the immutable Telegram destination for admission, execution and delivery.
pub async fn current_address(
    pool: &mut sqlx::SqliteConnection,
    origin: &TaskOrigin,
) -> sqlx::Result<Option<(String, String)>> {
    let bot = &origin.reply_bot_id;
    match origin.channel.as_str(){
        "channel"=>sqlx::query_as("SELECT c.external_chat_id,m.platform_message_id
          FROM channels c JOIN channel_messages m ON m.channel_id=c.id
          JOIN channel_seats seat ON seat.channel_id=c.id AND seat.role IN ('lead','member')
          JOIN channel_message_turns t ON t.inbound_id=m.id AND t.bot_id=seat.bot_id
          JOIN task_external_sources src ON src.receipt_id=t.agent_message_id
          JOIN bot_telegram_connections b ON b.agent_id=seat.bot_id AND b.enabled=1 AND b.state='connected'
          WHERE c.platform='telegram' AND c.state='active' AND c.id=? AND c.external_thread_id=?
          AND EXISTS (SELECT 1 FROM bot_telegram_connections paired WHERE paired.enabled=1
              AND CAST(paired.allowed_chat_id AS TEXT)=m.sender_user_id)
          AND m.indirect=0 AND m.id=? AND m.direction='in' AND m.sender_user_id=? AND seat.bot_id=?
          AND json_extract(src.origin,'$.chatId')=c.external_chat_id
          AND json_extract(src.origin,'$.platformMessageId')=m.platform_message_id
          AND json_extract(src.origin,'$.accountId')=?
          AND NOT EXISTS(SELECT 1 FROM channel_participants p WHERE p.platform='telegram' AND p.platform_user_id=m.sender_user_id AND p.role='blocked')")
          .bind(&origin.conversation_id).bind(origin.thread_id.as_deref().unwrap_or_default())
          .bind(&origin.source_message_id).bind(&origin.requester_id).bind(bot).bind(&origin.account_id).fetch_optional(pool).await,
        "telegram_dm" if origin.thread_id.is_none()=>sqlx::query_as("SELECT CAST(i.chat_id AS TEXT),i.message_id
          FROM telegram_inbound_messages i JOIN bot_telegram_connections b ON b.agent_id=i.bot_id AND b.allowed_chat_id=i.chat_id
          JOIN conversations c ON c.id='telegram-dm:'||i.bot_id||':'||i.account_id||':'||i.chat_id
          WHERE c.id=? AND c.source='telegram_dm' AND c.archived_at IS NULL AND c.owner_id='local'
          AND b.enabled=1 AND b.state='connected' AND i.bot_id=? AND i.account_id=? AND i.message_id=? AND i.thread_id='' AND CAST(i.chat_id AS TEXT)=?")
          .bind(&origin.conversation_id).bind(bot).bind(&origin.account_id).bind(&origin.source_message_id).bind(&origin.requester_id).fetch_optional(pool).await,
        _=>Ok(None),
    }
}

impl TaskStore {
    /// Read the worker and its direct assignments from the same snapshot as
    /// the lease check. A concurrent revision must not reveal new children.
    pub(crate) async fn worker_tasks(&self, lease: &TaskLease) -> Result<Vec<Task>> {
        let mut tx = self.pool.begin().await?;
        let worker = lifecycle::leased(&mut tx, lease).await?;
        if worker.coordinator_run_id.is_some() {
            return Err(denied());
        }

        let children: Vec<Task> = sqlx::query_as(
            "SELECT * FROM task_state WHERE parent_task_id=? AND parent_revision=?
             ORDER BY created_at,task_id",
        )
        .bind(&worker.task_id)
        .bind(worker.revision)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(std::iter::once(worker).chain(children).collect())
    }

    pub(crate) async fn visible_tasks(
        &self,
        origin: &TaskOrigin,
        mode: Option<TaskMode>,
        offset: i64,
    ) -> Result<Vec<Task>> {
        if offset < 0 {
            return Err(AppError::Validation(
                "List offset cannot be negative.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        check_member(&mut tx, origin, &origin.reply_bot_id).await?;
        // Match same_source before paging, including nullable account and thread IDs.
        let rows = sqlx::query_as(
            "SELECT * FROM operator_task_state
             WHERE json_extract(origin,'$.conversationId')=?1
               AND json_extract(origin,'$.channel')=?2
               AND json_extract(origin,'$.accountId') IS ?3
               AND json_extract(origin,'$.threadId') IS ?4
               AND json_extract(origin,'$.requesterId')=?5
               AND json_extract(origin,'$.replyBotId')=?6
               AND (?7 IS NULL OR mode=?7)
             ORDER BY (status IN ('done','cancelled')), (status='waiting') DESC,
                      created_at DESC, task_id
             LIMIT 50 OFFSET ?8",
        )
        .bind(&origin.conversation_id)
        .bind(&origin.channel)
        .bind(&origin.account_id)
        .bind(&origin.thread_id)
        .bind(&origin.requester_id)
        .bind(&origin.reply_bot_id)
        .bind(mode)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub(crate) async fn current_lease(&self, c: &ToolContext) -> Result<TaskLease> {
        let run = c.run_id.as_deref().ok_or_else(denied)?;
        let row = sqlx::query(
            "SELECT * FROM task_state WHERE run_id=?1 AND assignee_bot_id=?2
             AND execution_conversation_id=?3 AND status='in_progress' AND lease_expires_at>unixepoch()
             AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE id=?1
                AND (abort_requested=1 OR state IN ('aborted','failed','completed')))",
        )
        .bind(run)
        .bind(c.actor())
        .bind(&c.conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(denied)?;
        Ok(TaskLease {
            task: Task::from_row(&row)?,
            lease_token: row.try_get("lease_token")?,
        })
    }
}
