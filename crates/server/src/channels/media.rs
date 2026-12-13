//! Durable Telegram attachments for channel outbox messages.

use crate::telegram::{TelegramMedia, TelegramMediaSource};
use rushdino_common::{AppError, Result};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

pub(crate) async fn store(
    tx: &mut Transaction<'_, Sqlite>,
    message_id: &str,
    media: TelegramMedia,
    caption: &str,
) -> Result<()> {
    let (source_kind, reference, blob) = match media.source {
        TelegramMediaSource::Url(url) => ("url", url, None),
        TelegramMediaSource::FileId(id) => ("file_id", id, None),
        TelegramMediaSource::Upload { filename, bytes } => ("upload", filename, Some(bytes)),
    };
    sqlx::query("INSERT INTO telegram_message_media (message_id, kind, source_kind, reference, blob, caption) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")
        .bind(message_id).bind(media.kind).bind(source_kind).bind(reference).bind(blob).bind(caption)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn load(pool: &SqlitePool, message_id: &str) -> Result<(TelegramMedia, String)> {
    let row = sqlx::query("SELECT kind, source_kind, reference, blob, caption FROM telegram_message_media WHERE message_id = ?1")
        .bind(message_id).fetch_one(pool).await?;
    let kind = row.try_get("kind")?;
    let reference: String = row.try_get("reference")?;
    let source = match row.try_get::<&str, _>("source_kind")? {
        "url" => TelegramMediaSource::Url(reference),
        "file_id" => TelegramMediaSource::FileId(reference),
        "upload" => TelegramMediaSource::Upload {
            filename: reference,
            bytes: row
                .try_get::<Option<Vec<u8>>, _>("blob")?
                .ok_or_else(|| AppError::Validation("stored Telegram upload has no data".into()))?,
        },
        _ => {
            return Err(AppError::Validation(
                "invalid stored Telegram media source".into(),
            ))
        }
    };
    Ok((TelegramMedia { kind, source }, row.try_get("caption")?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{outbox, ChannelPlatform, ChannelPlatformRegistry, DeliveryError};
    use crate::telegram::TelegramMediaKind;
    use async_trait::async_trait;
    use std::{
        collections::{HashMap, HashSet},
        sync::{Arc, Mutex},
        time::Duration,
    };

    struct Adapter(Mutex<usize>, String);
    #[async_trait]
    impl ChannelPlatform for Adapter {
        fn id(&self) -> &'static str {
            "telegram"
        }
        fn max_message_len(&self) -> usize {
            4000
        }
        fn format_hint(&self) -> String {
            String::new()
        }
        async fn deliver(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &str,
        ) -> std::result::Result<Option<String>, DeliveryError> {
            panic!("media must use native delivery")
        }
        async fn deliver_media(
            &self,
            bot: &str,
            chat: &str,
            thread: &str,
            reply: Option<&str>,
            media: TelegramMedia,
            caption: &str,
        ) -> std::result::Result<Option<String>, DeliveryError> {
            assert_eq!(
                (bot, chat, thread, reply, caption),
                (self.1.as_str(), "-1", "12", Some("34"), "caption")
            );
            assert!(
                matches!(media.source, TelegramMediaSource::Upload { filename, bytes } if filename == "a.bin" && bytes == b"attachment")
            );
            let mut attempts = self.0.lock().unwrap();
            *attempts += 1;
            if *attempts == 1 {
                Err(DeliveryError::Transient {
                    message: "retry".into(),
                    retry_after: Some(Duration::ZERO),
                })
            } else {
                Ok(Some("55".into()))
            }
        }
        async fn resolve_bot_usernames(
            &self,
            _: &SqlitePool,
            _: &[String],
        ) -> Result<HashMap<String, String>> {
            Ok(HashMap::new())
        }
        async fn is_operator(&self, _: &SqlitePool, _: &str) -> Result<bool> {
            Ok(false)
        }
        async fn operator_user_ids(&self, _: &SqlitePool) -> Result<HashSet<String>> {
            Ok(HashSet::new())
        }
    }

    #[tokio::test]
    async fn persisted_upload_survives_retry_and_releases_on_success_and_recovery() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap();
        for sql in [
            "INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('c','telegram','-1','12','topic','active','conv')",
            "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('c',(SELECT id FROM bots WHERE is_main=1),'lead')",
            "INSERT INTO channel_messages(id,channel_id,direction,bot_id,text,state,telegram_reply_to) VALUES ('m','c','out',(SELECT id FROM bots WHERE is_main=1),'caption','pending','34'), ('interrupted','c','out',(SELECT id FROM bots WHERE is_main=1),'caption','sending','34')",
        ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
        let mut tx = pool.begin().await.unwrap();
        for id in ["m", "interrupted"] {
            store(
                &mut tx,
                id,
                TelegramMedia {
                    kind: TelegramMediaKind::Document,
                    source: TelegramMediaSource::Upload {
                        filename: "a.bin".into(),
                        bytes: b"attachment".to_vec(),
                    },
                },
                "caption",
            )
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        outbox::recover_interrupted_sends(&pool).await.unwrap();
        let interrupted: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT blob FROM telegram_message_media WHERE message_id='interrupted'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(interrupted.is_none());
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let adapter = Arc::new(Adapter(Mutex::new(0), main_id));
        let mut registry = ChannelPlatformRegistry::new();
        registry.register(adapter.clone());
        outbox::send_pending(&pool, &registry).await.unwrap();
        let row = sqlx::query("SELECT m.state, a.blob FROM channel_messages m JOIN telegram_message_media a ON a.message_id=m.id WHERE m.id='m'").fetch_one(&pool).await.unwrap();
        assert_eq!(row.get::<String, _>("state"), "pending");
        assert_eq!(
            row.get::<Option<Vec<u8>>, _>("blob"),
            Some(b"attachment".to_vec())
        );
        outbox::send_pending(&pool, &registry).await.unwrap();
        let row = sqlx::query("SELECT m.state, m.platform_message_id, a.blob FROM channel_messages m JOIN telegram_message_media a ON a.message_id=m.id WHERE m.id='m'").fetch_one(&pool).await.unwrap();
        assert_eq!(row.get::<String, _>("state"), "sent");
        assert_eq!(
            row.get::<Option<String>, _>("platform_message_id")
                .as_deref(),
            Some("55")
        );
        assert!(row.get::<Option<Vec<u8>>, _>("blob").is_none());
    }
}
