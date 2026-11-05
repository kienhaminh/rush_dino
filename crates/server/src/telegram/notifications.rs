//! Durable progress and origin-routed outcomes for private Telegram chats.
use std::path::Path;

use chrono::Utc;
use rushdino_agent::system_broker::UserMessageRequest;
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use sqlx::{Row, SqlitePool};

use super::{connection_fingerprint, pairing_storage, storage, TelegramGateway};

pub(crate) async fn publish_progress(
    pool: &SqlitePool,
    config_path: &Path,
    credentials_path: &Path,
    request: UserMessageRequest,
) -> Result<String> {
    let config = AppConfig::load_from_path(config_path)?;
    let credentials = CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
    if config
        .capabilities
        .disabled_tools
        .iter()
        .any(|tool| tool == "send_message")
    {
        return Err(AppError::Validation("send_message is disabled.".into()));
    }
    if !config.telegram.enabled {
        return Err(AppError::Conflict("Telegram is disabled.".into()));
    }
    let token = credentials
        .telegram_bot_token
        .as_deref()
        .unwrap_or_default();
    let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
    let destination: Option<(i64, i64)> = sqlx::query_as(
        "SELECT u.bot_id,u.user_id FROM runtime_runs r \
         JOIN telegram_updates u ON u.run_id=r.id OR (u.run_id IS NULL AND r.session_id='telegram:'||u.bot_id||':'||u.update_id) \
         JOIN telegram_chat_bindings b ON b.bot_id=u.bot_id AND b.chat_id=u.chat_id AND b.user_id=u.user_id AND b.conversation_id=u.conversation_id \
         JOIN conversations c ON c.id=u.conversation_id \
         WHERE r.id=? AND r.conversation_id=? AND u.conversation_id=? AND r.state='running' AND r.abort_requested=0 \
         AND u.chat_type='private' AND c.source='telegram' AND c.owner_id='local' LIMIT 1",
    ).bind(&request.run_id).bind(&request.conversation_id).bind(&request.conversation_id)
        .fetch_optional(pool).await?;
    let Some((bot_id, user_id)) = destination else {
        return Err(AppError::Validation(
            "send_message requires the current private Telegram run.".into(),
        ));
    };
    let status = storage::get_runtime_status(pool).await?;
    if status.state != "connected"
        || status.bot_id != Some(bot_id)
        || status.token_fingerprint.as_deref() != Some(&fingerprint)
        || !pairing_storage::is_owner(
            pool,
            &config.telegram.allowed_user_ids,
            &fingerprint,
            bot_id,
            user_id,
        )
        .await?
    {
        return Err(AppError::Validation(
            "The Telegram destination is no longer authorized.".into(),
        ));
    }
    let redactor = rushdino_agent::tracing::redact::ExcerptRedactor::new(
        crate::provider_runtime::collect_trace_secrets(&credentials),
        20_000,
    );
    let text = redactor.redact(&request.text);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let running: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=? AND conversation_id=? AND state='running' AND abort_requested=0)")
        .bind(&request.run_id).bind(&request.conversation_id).fetch_one(&mut *tx).await?;
    if !running {
        return Err(AppError::Conflict("The Telegram run has ended.".into()));
    }
    let id = rushdino_common::user_notifications::publish_progress(
        &mut tx,
        &request.conversation_id,
        &request.run_id,
        &text,
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// Delivery events are visible in the channel transcript, but never inserted between
/// an assistant tool call and its tool result in model history.
pub(crate) async fn append_progress(
    pool: &SqlitePool,
    conversation_id: &str,
    messages: &mut Vec<rushdino_common::models::Message>,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT n.id,n.text,n.created_at FROM user_notifications n WHERE n.conversation_id=? AND n.kind='progress' \
         AND n.final_message_id IS NULL \
         ORDER BY n.created_at,n.id",
    ).bind(conversation_id).fetch_all(pool).await?;
    for row in rows {
        let mut message = rushdino_common::models::Message::new(
            format!("notification:{}", row.get::<String, _>("id")),
            rushdino_common::models::Role::Assistant,
            row.get::<String, _>("text"),
        );
        message.created_at = row
            .get::<String, _>("created_at")
            .parse()
            .map_err(|_| AppError::Validation("Invalid stored notification timestamp.".into()))?;
        messages.push(message);
    }
    messages.sort_by_key(|message| message.created_at);
    Ok(())
}

impl TelegramGateway {
    pub(super) async fn enqueue_notifications(&self) -> Result<()> {
        let Ok((config, credentials)) = self.load_settings() else {
            return Ok(());
        };
        if !config.telegram.enabled {
            return Ok(());
        }
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .unwrap_or_default();
        let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
        let status = storage::get_runtime_status(self.pool.as_ref()).await?;
        let Some(bot_id) = status.bot_id.filter(|_| {
            status.state == "connected" && status.token_fingerprint.as_deref() == Some(&fingerprint)
        }) else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT n.id,n.text,n.kind,b.chat_id,b.user_id FROM user_notifications n \
             JOIN conversations c ON c.id=n.conversation_id \
             JOIN telegram_chat_bindings b ON b.conversation_id=c.id AND b.bot_id=? \
             WHERE c.owner_id='local' AND c.source='telegram' \
             AND NOT EXISTS(SELECT 1 FROM telegram_outbox o WHERE o.id='notification:'||n.id||':0') \
             ORDER BY n.created_at,n.id LIMIT 100",
        ).bind(bot_id).fetch_all(self.pool.as_ref()).await?;
        let redactor = rushdino_agent::tracing::redact::ExcerptRedactor::new(
            crate::provider_runtime::collect_trace_secrets(&credentials),
            40_000,
        );
        for row in rows {
            let id: String = row.get("id");
            let user_id: i64 = row.get("user_id");
            let chat_id: i64 = row.get("chat_id");
            // Delivery rechecks ownership immediately before the HTTP send.
            let authorized = pairing_storage::is_owner(
                self.pool.as_ref(),
                &config.telegram.allowed_user_ids,
                &fingerprint,
                bot_id,
                user_id,
            )
            .await?;
            let text: String = row.get("text");
            let mut text = redactor.redact(&text);
            if row.get::<String, _>("kind") == "outcome" && text.chars().count() > 2000 {
                text = text.chars().take(2000).collect();
                text.push_str("\nDetails are available in RushDino.");
            }
            let now = Utc::now().to_rfc3339();
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for (index, chunk) in storage::split_telegram_text(&text).into_iter().enumerate() {
                sqlx::query("INSERT OR IGNORE INTO telegram_outbox(id,bot_id,chat_id,user_id,update_id,kind,chunk_index,text,state,attempts,next_attempt_at,created_at,updated_at,is_proactive) VALUES(?,?,?,?,NULL,?,?,?, ?,0,?,?,?,1)")
                    .bind(format!("notification:{id}:{index}")).bind(bot_id).bind(chat_id).bind(user_id)
                    .bind(format!("notification:{id}")).bind(index as i64).bind(chunk)
                    .bind(if authorized { "pending" } else { "cancelled" }).bind(&now).bind(&now).bind(&now)
                    .execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        Ok(())
    }

    pub(super) async fn final_already_notified(
        &self,
        update: &storage::InboxRecord,
        run_id: &str,
        text: &str,
    ) -> Result<bool> {
        if !matches!(
            self.dispatch_admission(update).await,
            super::Admission::Allowed
        ) {
            return Ok(false);
        }
        let latest: Option<(String, bool)> = sqlx::query_as(
            "SELECT n.text,EXISTS(SELECT 1 FROM telegram_outbox o WHERE o.id='notification:'||n.id||':0' AND o.bot_id=? AND o.chat_id=? AND o.user_id=? AND o.state IN ('pending','sending','uncertain','sent')) FROM user_notifications n WHERE n.run_id=? AND n.kind='progress' ORDER BY julianday(n.created_at) DESC,n.id DESC LIMIT 1",
        ).bind(update.bot_id).bind(update.chat_id).bind(update.user_id).bind(run_id).fetch_optional(self.pool.as_ref()).await?;
        Ok(latest.is_some_and(|(latest, deliverable)| deliverable && latest.trim() == text.trim()))
    }
}
