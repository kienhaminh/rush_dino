//! Durable, at-most-once scheduled messages to an authenticated paired Telegram DM.
use super::platform::ChannelPlatformRegistry;
use chrono::Utc;
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};

use super::ChannelPlatformSlot;
use chrono::DateTime;
use rushdino_agent::ToolContext;
use rushdino_common::AppError;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelScheduleAction {
    Create,
    List,
    Cancel,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelScheduleArgs {
    /// One of create, list, cancel.
    pub(crate) action: ChannelScheduleAction,
    /// Message to send, for create only (up to 4000 characters).
    pub(crate) text: Option<String>,
    /// Exact future date and time in RFC 3339, including UTC offset, for create only.
    #[serde(alias = "due_time")]
    pub(crate) run_at: Option<String>,
    /// Scheduled message ID, for cancel only.
    pub(crate) id: Option<String>,
}

pub(crate) struct Scheduler {
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
    outbox: Arc<tokio::sync::Notify>,
}
impl Scheduler {
    pub(crate) fn new(
        pool: Arc<SqlitePool>,
        platforms: ChannelPlatformSlot,
        outbox: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            pool,
            platforms,
            outbox,
        }
    }
    pub(crate) async fn call(&self, ctx: &ToolContext, args: ChannelScheduleArgs) -> Result<Value> {
        let bot = ctx.actor_id.trim();
        let dm = ctx.operator_chat_id.as_deref().unwrap_or("");
        if bot.is_empty()
            || bot.contains(':')
            || ctx.delegation_depth != 0
            || ctx.telegram_card_dm_id.is_some()
            || ctx.channel_receipt_id.is_some()
            || ctx
                .action_request
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(AppError::Validation(
                "a direct paired Telegram operator request is required".into(),
            ));
        }
        let request_id = ctx
            .operator_messages
            .read()
            .ok()
            .and_then(|messages| {
                messages
                    .iter()
                    .find(|m| m.conversation_id == dm && !m.text.trim().is_empty())
                    .map(|m| m.id.clone())
            })
            .ok_or_else(|| {
                AppError::Validation("a direct paired Telegram operator request is required".into())
            })?;
        let adapter = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Validation("Telegram is unavailable".into()))?;
        let account = adapter
            .telegram_account_id(bot)
            .ok_or_else(|| AppError::Validation("Telegram account is unavailable".into()))?;
        let chat: i64 = sqlx::query_scalar("SELECT allowed_chat_id FROM bot_telegram_connections WHERE agent_id=?1 AND enabled=1 AND allowed_chat_id IS NOT NULL")
            .bind(bot).fetch_optional(self.pool.as_ref()).await?.ok_or_else(|| AppError::Validation("this bot has no paired Telegram DM".into()))?;
        if dm != format!("telegram-dm:{bot}:{account}:{chat}") {
            return Err(AppError::Validation(
                "this Telegram conversation is no longer paired".into(),
            ));
        }
        let account = account.to_string();
        match args.action {
            ChannelScheduleAction::Create if args.id.is_none() => {
                let text = args.text.as_deref().unwrap_or("").trim();
                if text.is_empty() || text.chars().count() > 4000 {
                    return Err(AppError::Validation(
                        "text must contain 1 to 4000 characters".into(),
                    ));
                }
                let run_at = args.run_at.as_deref().ok_or_else(|| {
                    AppError::Validation("run_at must include a date, time and UTC offset".into())
                })?;
                let due = DateTime::parse_from_rfc3339(run_at).map_err(|_| {
                    AppError::Validation(
                        "run_at must be RFC 3339 with an explicit UTC offset".into(),
                    )
                })?;
                if due <= Utc::now() {
                    return Err(AppError::Validation("run_at must be in the future".into()));
                }
                let id = Uuid::new_v4().to_string();
                let now = Utc::now().to_rfc3339();
                sqlx::query("INSERT INTO telegram_scheduled_messages(id,bot_id,account_id,chat_id,request_id,text,due_at,due_time,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)")
                    .bind(&id).bind(bot).bind(&account).bind(chat).bind(request_id).bind(text).bind(due.timestamp_millis()).bind(run_at).bind(now).execute(self.pool.as_ref()).await?;
                self.outbox.notify_one();
                Ok(json!({"id":id,"state":"pending","run_at":run_at,"due_time":run_at}))
            }
            ChannelScheduleAction::List
                if args.id.is_none() && args.text.is_none() && args.run_at.is_none() =>
            {
                let rows = sqlx::query("SELECT id,text,due_time,state,error FROM telegram_scheduled_messages WHERE bot_id=?1 AND account_id=?2 AND chat_id=?3 ORDER BY due_at DESC LIMIT 100")
                    .bind(bot).bind(&account).bind(chat).fetch_all(self.pool.as_ref()).await?;
                let messages: Vec<Value> = rows
                    .into_iter()
                    .map(|r| {
                        let due_time = r.get::<String, _>("due_time");
                        json!({"id":r.get::<String,_>("id"),"text":r.get::<String,_>("text"),"run_at":due_time,"due_time":due_time,"state":r.get::<String,_>("state"),"error":r.get::<Option<String>,_>("error")})
                    })
                    .collect();
                Ok(json!({"messages":messages}))
            }
            ChannelScheduleAction::Cancel if args.text.is_none() && args.run_at.is_none() => {
                let id = args
                    .id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("id is required".into()))?;
                let changed = sqlx::query("UPDATE telegram_scheduled_messages SET state='cancelled', updated_at=?5 WHERE id=?1 AND bot_id=?2 AND account_id=?3 AND chat_id=?4 AND state='pending'")
                    .bind(id).bind(bot).bind(&account).bind(chat).bind(Utc::now().to_rfc3339()).execute(self.pool.as_ref()).await?.rows_affected();
                Ok(json!({"cancelled":changed == 1}))
            }
            _ => Err(AppError::Validation(
                "choose create with text and run_at, list alone, or cancel with id".into(),
            )),
        }
    }
}

/// A send interrupted after claim has an unknown outcome; never replay it.
pub(crate) async fn recover_interrupted(pool: &SqlitePool) -> Result<()> {
    sqlx::query("UPDATE telegram_scheduled_messages SET state='failed', error='interrupted before delivery was confirmed', updated_at=?1 WHERE state='sending'")
        .bind(Utc::now().to_rfc3339()).execute(pool).await?;
    Ok(())
}

/// Claim and send due messages. An uncertain delivery is failed, never retried.
pub(crate) async fn send_due(pool: &SqlitePool, platforms: &ChannelPlatformRegistry) -> Result<()> {
    let rows = sqlx::query("SELECT id FROM telegram_scheduled_messages WHERE state='pending' AND due_at<=?1 ORDER BY due_at, id LIMIT 50")
        .bind(Utc::now().timestamp_millis()).fetch_all(pool).await?;
    for row in rows {
        let id: String = row.get("id");
        let claimed = sqlx::query("UPDATE telegram_scheduled_messages SET state='sending', updated_at=?2 WHERE id=?1 AND state='pending' RETURNING bot_id, account_id, chat_id, text")
            .bind(&id).bind(Utc::now().to_rfc3339()).fetch_optional(pool).await?;
        let Some(row) = claimed else { continue };
        let bot: String = row.get("bot_id");
        let account: String = row.get("account_id");
        let chat: i64 = row.get("chat_id");
        let text: String = row.get("text");
        let paired: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bot_telegram_connections WHERE agent_id=?1 AND enabled=1 AND allowed_chat_id=?2)")
            .bind(&bot).bind(chat).fetch_one(pool).await?;
        let result = match (paired, account.parse::<u64>(), platforms.get("telegram")) {
            (true, Ok(account), Some(adapter))
                if adapter.telegram_account_id(&bot) == Some(account) =>
            {
                adapter
                    .send_interactive(&bot, account, &chat.to_string(), "", None, &text)
                    .await
                    .map_err(|_| "Telegram delivery failed".to_owned())
            }
            _ => Err("Telegram pairing or account is no longer active".to_owned()),
        };
        let (state, message_id, error) = match result {
            Ok(id) => ("sent", Some(id), None),
            Err(error) => ("failed", None, Some(error)),
        };
        sqlx::query("UPDATE telegram_scheduled_messages SET state=?2, platform_message_id=?3, error=?4, updated_at=?5 WHERE id=?1 AND state='sending'")
            .bind(&id).bind(state).bind(message_id).bind(error).bind(Utc::now().to_rfc3339()).execute(pool).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sends_a_due_message_to_the_active_bound_account() {
        use crate::channels::platform::{ChannelPlatform, DeliveryError};
        use std::{
            collections::{HashMap, HashSet},
            sync::{
                atomic::{AtomicUsize, Ordering},
                Arc,
            },
        };
        struct Telegram(AtomicUsize, String);
        #[async_trait::async_trait]
        impl ChannelPlatform for Telegram {
            fn id(&self) -> &'static str {
                "telegram"
            }
            fn max_message_len(&self) -> usize {
                4000
            }
            fn format_hint(&self) -> String {
                String::new()
            }
            fn telegram_account_id(&self, _: &str) -> Option<u64> {
                Some(123)
            }
            async fn deliver(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<&str>,
                _: &str,
            ) -> std::result::Result<Option<String>, DeliveryError> {
                unreachable!()
            }
            async fn send_interactive(
                &self,
                bot: &str,
                account: u64,
                chat: &str,
                _: &str,
                _: Option<&str>,
                text: &str,
            ) -> std::result::Result<String, DeliveryError> {
                assert_eq!(
                    (bot, account, chat, text),
                    (self.1.as_str(), 123, "42", "hello")
                );
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok("10".into())
            }
            async fn resolve_bot_usernames(
                &self,
                _: &SqlitePool,
                _: &[String],
            ) -> Result<HashMap<String, String>> {
                Ok(HashMap::new())
            }
            async fn is_operator(&self, _: &SqlitePool, _: &str) -> Result<bool> {
                Ok(true)
            }
            async fn operator_user_ids(&self, _: &SqlitePool) -> Result<HashSet<String>> {
                Ok(HashSet::new())
            }
        }
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id,state) VALUES((SELECT id FROM bots WHERE is_main=1),1,42,'connected')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO telegram_scheduled_messages(id,bot_id,account_id,chat_id,request_id,text,due_at,due_time,created_at,updated_at) VALUES('id',(SELECT id FROM bots WHERE is_main=1),'123',42,'request','hello',0,'past','now','now')").execute(&pool).await.unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let adapter = Arc::new(Telegram(AtomicUsize::new(0), main_id));
        let mut registry = ChannelPlatformRegistry::new();
        registry.register(adapter.clone());
        send_due(&pool, &registry).await.unwrap();
        send_due(&pool, &registry).await.unwrap();
        assert_eq!(adapter.0.load(Ordering::SeqCst), 1);
        let state: (String, Option<String>) = sqlx::query_as(
            "SELECT state,platform_message_id FROM telegram_scheduled_messages WHERE id='id'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(state, ("sent".into(), Some("10".into())));
    }

    #[tokio::test]
    async fn due_messages_fail_closed_without_pairing_and_interrupted_sends_are_not_replayed() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO telegram_scheduled_messages(id,bot_id,account_id,chat_id,request_id,text,due_at,due_time,state,created_at,updated_at) VALUES ('due',(SELECT id FROM bots WHERE is_main=1),'123',42,'request','hello',0,'2000-01-01T00:00:00Z','pending','now','now'),('future',(SELECT id FROM bots WHERE is_main=1),'123',42,'request','later',9223372036854775807,'future','pending','now','now'),('interrupted',(SELECT id FROM bots WHERE is_main=1),'123',42,'request','unknown',0,'past','sending','now','now')")
            .execute(&pool).await.unwrap();
        recover_interrupted(&pool).await.unwrap();
        send_due(&pool, &ChannelPlatformRegistry::new())
            .await
            .unwrap();
        send_due(&pool, &ChannelPlatformRegistry::new())
            .await
            .unwrap();
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id,state FROM telegram_scheduled_messages ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![
                ("due".into(), "failed".into()),
                ("future".into(), "pending".into()),
                ("interrupted".into(), "failed".into())
            ]
        );
    }
}
