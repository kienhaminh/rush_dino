//! Task deliveries use the immutable inbound address and never fall back to another chat.
use super::platform::ChannelPlatformRegistry;
use rushdino_agent::tasks::{DeliveryStatus, TaskDelivery, TaskOrigin, TaskStore};
use sqlx::SqlitePool;

pub(crate) async fn deliver_task(
    registry: &ChannelPlatformRegistry,
    pool: &SqlitePool,
    d: &TaskDelivery,
) -> DeliveryStatus {
    let origin = &d.origin;
    let Some(platform) = registry.get("telegram") else {
        return DeliveryStatus::Blocked;
    };
    let Some(account) = origin
        .account_id
        .as_deref()
        .and_then(|a| a.parse::<u64>().ok())
        .filter(|a| *a > 0)
    else {
        return DeliveryStatus::Blocked;
    };
    let bot = &origin.reply_bot_id;
    if platform.telegram_account_id(bot) != Some(account)
        || d.text.trim().is_empty()
        || platform.max_message_len() == 0
    {
        return DeliveryStatus::Blocked;
    }
    let mut rest = d.text.trim();
    let mut part = 0_i64;
    while !rest.is_empty() {
        let Some((chat, message)) = address(pool, d).await else {
            return DeliveryStatus::Blocked;
        };
        let end =
            rest.char_indices()
                .nth(platform.max_message_len())
                .map_or(rest.len(), |(i, _)| {
                    rest[..i]
                        .rfind(char::is_whitespace)
                        .filter(|pos| *pos > 0)
                        .unwrap_or(i)
                });
        let text = rest[..end].trim_end();
        rest = rest[end..].trim_start();
        let Ok(claim) =
            sqlx::query("INSERT OR IGNORE INTO task_telegram_parts(delivery_id,part) VALUES(?,?)")
                .bind(&d.delivery_id)
                .bind(part)
                .execute(pool)
                .await
        else {
            return DeliveryStatus::Unknown;
        };
        if claim.rows_affected() == 0 {
            let acknowledged=sqlx::query_scalar::<_,bool>("SELECT platform_message_id IS NOT NULL FROM task_telegram_parts WHERE delivery_id=? AND part=?")
                .bind(&d.delivery_id).bind(part).fetch_one(pool).await;
            if !matches!(acknowledged, Ok(true)) {
                return DeliveryStatus::Unknown;
            }
        } else {
            let active=sqlx::query_scalar::<_,sqlx::types::Json<rushdino_agent::tasks::TaskOrigin>>(
                "SELECT t.origin FROM task_deliveries d JOIN task_state t ON t.task_id=d.task_id AND d.revision=t.revision
                AND t.question_id IS d.question_id WHERE d.status='sending' AND (t.status IN ('waiting','done') OR (t.status='in_review' AND t.review_mode='user'))
                AND d.delivery_id=? AND d.task_id=? AND d.question_id IS ? AND d.text=?")
                .bind(&d.delivery_id).bind(&d.task_id).bind(&d.question_id).bind(&d.text).fetch_optional(pool).await;
            if !matches!(active,Ok(Some(current)) if current.0==*origin) {
                return DeliveryStatus::Blocked;
            }
            let Ok(sent) = platform
                .send_interactive(
                    bot,
                    account,
                    &chat,
                    origin.thread_id.as_deref().unwrap_or_default(),
                    Some(&message),
                    text,
                )
                .await
            else {
                return DeliveryStatus::Unknown;
            };
            let ack=sqlx::query("UPDATE task_telegram_parts SET platform_message_id=? WHERE delivery_id=? AND part=?")
                .bind(sent).bind(&d.delivery_id).bind(part).execute(pool).await;
            if !matches!(ack,Ok(result) if result.rows_affected()==1) {
                return DeliveryStatus::Unknown;
            }
        }
        part += 1;
    }
    DeliveryStatus::Sent
}

async fn address(pool: &SqlitePool, d: &TaskDelivery) -> Option<(String, String)> {
    let mut conn = pool.acquire().await.ok()?;
    current_address(&mut conn, &d.origin).await.ok().flatten()
}

async fn current_address(
    pool: &mut sqlx::SqliteConnection,
    origin: &TaskOrigin,
) -> sqlx::Result<Option<(String, String)>> {
    let bot = &origin.reply_bot_id;
    let target:sqlx::Result<Option<(String,String)>>=match origin.channel.as_str(){
        "channel"=>sqlx::query_as("SELECT c.external_chat_id,m.platform_message_id
          FROM channels c JOIN channel_messages m ON m.channel_id=c.id
          JOIN channel_seats seat ON seat.channel_id=c.id AND seat.role IN ('lead','member')
          JOIN channel_message_turns t ON t.inbound_id=m.id AND t.bot_id=seat.bot_id
          JOIN task_external_sources src ON src.receipt_id=t.agent_message_id
          JOIN bot_telegram_connections b ON b.agent_id=seat.bot_id AND b.enabled=1 AND b.state='connected'
          WHERE c.platform='telegram' AND c.state='active' AND c.id=? AND c.external_thread_id=?
          AND m.id=? AND m.direction='in' AND m.sender_user_id=? AND seat.bot_id=?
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
        _=>return Ok(None),
    };
    target
}

/// A Telegram message id is only unique within the chat. Match the trusted
/// incoming envelope as well as the acknowledged message, never quoted text.
pub(super) async fn answer(
    pool: &SqlitePool,
    mut origin: TaskOrigin,
    chat: &str,
    parent: &str,
    text: &str,
) -> rushdino_common::Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let question:Option<(String,sqlx::types::Json<TaskOrigin>,bool)>=sqlx::query_as(
        "SELECT d.question_id,t.origin,t.status='waiting' AND t.revision=d.revision AND t.question_id IS d.question_id
        FROM task_telegram_parts part JOIN task_deliveries d ON d.delivery_id=part.delivery_id
        JOIN tasks t ON t.task_id=d.task_id
        WHERE part.platform_message_id=? AND d.question_id IS NOT NULL
          AND json_extract(t.origin,'$.channel')=? AND json_extract(t.origin,'$.conversationId')=?
          AND json_extract(t.origin,'$.threadId') IS ? AND json_extract(t.origin,'$.requesterId')=?
          AND json_extract(t.origin,'$.replyBotId')=? AND json_extract(t.origin,'$.accountId')=?")
        .bind(parent).bind(&origin.channel).bind(&origin.conversation_id).bind(&origin.thread_id)
        .bind(&origin.requester_id).bind(&origin.reply_bot_id).bind(&origin.account_id)
        .fetch_optional(&mut *tx).await?;
    let Some((id, original, waiting)) = question else {
        return Ok(false);
    };
    if current_address(&mut tx, &original.0)
        .await?
        .is_none_or(|(current, _)| current != chat)
    {
        return Ok(false);
    }
    if origin.channel == "channel" {
        let channel_message_id = uuid::Uuid::new_v4().to_string();
        let changed=sqlx::query("INSERT OR IGNORE INTO channel_messages
          (id,channel_id,direction,platform_message_id,sender_user_id,reply_to_platform_message_id,text,state)
          VALUES(?,?,'in',?,?,?,?,'skipped')")
          .bind(&channel_message_id).bind(&origin.conversation_id).bind(&origin.source_message_id)
          .bind(&origin.requester_id).bind(parent).bind(text).execute(&mut *tx).await?;
        if changed.rows_affected() == 0 {
            return Ok(true);
        }
        origin.source_message_id = channel_message_id;
    }
    if waiting {
        TaskStore::answer_in(&mut tx, &origin, &id, text).await?;
    }
    tx.commit().await?;
    if waiting {
        rushdino_agent::engine::task_runtime::signal();
    }
    Ok(true)
}

pub(super) async fn channel_answer(
    pool: &SqlitePool,
    registry: &ChannelPlatformRegistry,
    channel_id: &str,
    inbound: &super::InboundMessage,
) -> rushdino_common::Result<bool> {
    if inbound.indirect || inbound.platform != "telegram" || inbound.text.trim().is_empty() {
        return Ok(false);
    }
    let Some(parent) = inbound.reply_to_message_id.as_deref() else {
        return Ok(false);
    };
    let Some(account) = registry
        .get("telegram")
        .and_then(|p| p.telegram_account_id(&inbound.bot_id))
    else {
        return Ok(false);
    };
    // A different seated bot may receive the Telegram update first. Leave
    // its receipt untouched for the account that actually asked the question.
    let other:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_telegram_parts part
       JOIN task_deliveries d ON d.delivery_id=part.delivery_id JOIN tasks t ON t.task_id=d.task_id
       WHERE part.platform_message_id=? AND d.question_id IS NOT NULL AND json_extract(t.origin,'$.channel')='channel'
       AND json_extract(t.origin,'$.conversationId')=? AND json_extract(t.origin,'$.replyBotId')<>?
       AND json_extract(t.origin,'$.requesterId')=?)")
        .bind(parent).bind(channel_id).bind(&inbound.bot_id).bind(&inbound.sender_user_id).fetch_one(pool).await?;
    if other {
        return Ok(true);
    }
    let origin = TaskOrigin {
        channel: "channel".into(),
        account_id: Some(account.to_string()),
        conversation_id: channel_id.into(),
        thread_id: (!inbound.thread_id.is_empty()).then(|| inbound.thread_id.clone()),
        source_message_id: inbound.message_id.clone(),
        requester_id: inbound.sender_user_id.clone(),
        reply_bot_id: inbound.bot_id.clone(),
    };
    answer(pool, origin, &inbound.chat_id, parent, &inbound.text).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::platform::{ChannelPlatform, DeliveryError};
    use std::{
        collections::{HashMap, HashSet},
        sync::{Arc, Mutex},
    };

    #[derive(Default)]
    struct Telegram(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl ChannelPlatform for Telegram {
        fn id(&self) -> &'static str {
            "telegram"
        }
        fn max_message_len(&self) -> usize {
            4096
        }
        fn format_hint(&self) -> String {
            String::new()
        }
        fn telegram_account_id(&self, _: &str) -> Option<u64> {
            Some(42)
        }
        async fn deliver(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &str,
        ) -> Result<Option<String>, DeliveryError> {
            panic!("unbound send")
        }
        async fn send_interactive(
            &self,
            _: &str,
            account: u64,
            chat: &str,
            thread: &str,
            reply: Option<&str>,
            text: &str,
        ) -> Result<String, DeliveryError> {
            self.0
                .lock()
                .unwrap()
                .push(format!("{account}/{chat}/{thread}/{}", reply.unwrap()));
            if text == "timeout" {
                Err(DeliveryError::Permanent("ambiguous".into()))
            } else {
                Ok("8".into())
            }
        }
        async fn resolve_bot_usernames(
            &self,
            _: &SqlitePool,
            _: &[String],
        ) -> rushdino_common::Result<HashMap<String, String>> {
            Ok(HashMap::new())
        }
        async fn is_operator(&self, _: &SqlitePool, _: &str) -> rushdino_common::Result<bool> {
            Ok(false)
        }
        async fn operator_user_ids(
            &self,
            _: &SqlitePool,
        ) -> rushdino_common::Result<HashSet<String>> {
            Ok(HashSet::new())
        }
    }

    async fn fixture(pool: &SqlitePool, d: &TaskDelivery) {
        sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,execution_conversation_id,goal,status,result)
            VALUES (?1,?1,?1,?2,?3,?3,?1,'goal','done',?4)").bind(&d.task_id).bind(sqlx::types::Json(&d.origin)).bind(&d.origin.reply_bot_id).bind(&d.text).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_deliveries VALUES (?,?,1,NULL,?,'sending')")
            .bind(&d.delivery_id)
            .bind(&d.task_id)
            .bind(&d.text)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn answer_fixture(pool: &SqlitePool, d: &TaskDelivery, chat: &str, parent: &str) {
        sqlx::query(
            "UPDATE tasks SET status='waiting',result=NULL,question_id=?1 WHERE task_id=?1",
        )
        .bind(&d.task_id)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE task_deliveries SET question_id=task_id,status='sent' WHERE delivery_id=?",
        )
        .bind(&d.delivery_id)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE task_telegram_parts SET platform_message_id=? WHERE delivery_id=? AND part=0",
        )
        .bind(parent)
        .bind(&d.delivery_id)
        .execute(pool)
        .await
        .unwrap();
        let mut origin = d.origin.clone();
        origin.source_message_id = "144".into();
        let mut wrong = origin.clone();
        wrong.requester_id = "111".into();
        assert!(!answer(pool, wrong, chat, parent, "wrong").await.unwrap());
        assert!(!answer(pool, origin.clone(), "999", parent, "wrong")
            .await
            .unwrap());
        assert!(answer(pool, origin.clone(), chat, parent, "first answer")
            .await
            .unwrap());
        assert!(answer(pool, origin, chat, parent, "duplicate")
            .await
            .unwrap());
        let saved: String =
            sqlx::query_scalar("SELECT answer FROM tasks WHERE task_id=? AND status='todo'")
                .bind(&d.task_id)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(saved, "first answer");
    }

    #[tokio::test]
    async fn exact_telegram_topic_and_pairing_are_rechecked_before_delivery() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let adapter = Arc::new(Telegram::default());
        let mut registry = ChannelPlatformRegistry::new();
        registry.register(adapter.clone());
        sqlx::raw_sql("INSERT INTO bot_telegram_connections(agent_id,allowed_chat_id,state) SELECT id,9,'connected' FROM bots WHERE is_main=1;
            INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('chan','telegram','-7','12','topic','active','channel:chan');
            INSERT INTO channel_seats(channel_id,bot_id,role) SELECT 'chan',id,'lead' FROM bots WHERE is_main=1;
            INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,text,state) VALUES ('source','chan','in','88','9','hello','routed');
            INSERT INTO context_channel_accounts SELECT 'source',id,'telegram:42' FROM bots WHERE is_main=1;
            INSERT INTO channel_message_turns SELECT 'source',id,'receipt' FROM bots WHERE is_main=1;")
            .execute(&pool).await.unwrap();
        let origin: sqlx::types::Json<TaskOrigin> = sqlx::query_scalar(
            "SELECT origin FROM task_external_sources WHERE receipt_id='receipt'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut d = TaskDelivery {
            delivery_id: "d".into(),
            task_id: "t".into(),
            origin: origin.0,
            text: "timeout".into(),
            question_id: None,
        };
        fixture(&pool, &d).await;
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Unknown
        );
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Unknown
        );
        answer_fixture(&pool, &d, "-7", "77").await;
        d.delivery_id = "paired".into();
        d.text = "ế".repeat(4100);
        sqlx::query("UPDATE channels SET external_thread_id='13'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Blocked
        );
        sqlx::query("UPDATE channels SET external_thread_id='12', external_chat_id='-8'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Blocked
        );
        d.origin.channel = "telegram_dm".into();
        d.origin.thread_id = None;
        d.origin.conversation_id = format!("telegram-dm:{}:42:9", d.origin.reply_bot_id);
        d.origin.source_message_id = "33".into();
        d.task_id = "paired".into();
        fixture(&pool, &d).await;
        sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES (?,'DM','telegram_dm','now','now')").bind(&d.origin.conversation_id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO telegram_inbound_messages VALUES (?,'42',9,'','33')")
            .bind(&d.origin.reply_bot_id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Sent
        );
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Sent
        );
        let counts: (i64, i64) =
            sqlx::query_as("SELECT count(*),count(platform_message_id) FROM task_telegram_parts")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(counts, (3, 3));
        answer_fixture(&pool, &d, "9", "8").await;
        // A user submission uses the same trusted DM. Replaying the delivery
        // must not publish a second copy, even after the operator accepts it.
        d.delivery_id = "draft".into();
        d.task_id = "draft".into();
        d.text = "Review on Board".into();
        fixture(&pool, &d).await;
        sqlx::raw_sql("UPDATE tasks SET status='waiting',result=NULL,review_mode='user' WHERE task_id='draft';
            INSERT INTO task_reviews(task_id,revision,result,mode) VALUES ('draft',1,'draft','user')")
            .execute(&pool).await.unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Sent
        );
        sqlx::query("UPDATE tasks SET status='done',result='draft' WHERE task_id='draft'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Sent
        );
        d.origin.account_id = Some("51".into());
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Blocked
        );
        d.origin.account_id = Some("42".into());
        sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=NULL")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            deliver_task(&registry, &pool, &d).await,
            DeliveryStatus::Blocked
        );
        assert_eq!(
            *adapter.0.lock().unwrap(),
            ["42/-7/12/88", "42/9//33", "42/9//33", "42/9//33"]
        );
    }
}
