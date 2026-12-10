//! `channel_send`: a bot posts into an outside chat where it holds a seat
//! (docs/features/channels.md#speaking-out).

use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use chrono::Utc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::telegram::{
    cards::{Button, Card},
    TelegramMediaSource, TELEGRAM_MAX_MESSAGE_CHARS,
};
use rushdino_agent::{
    caller::Turn, channel_turn::channel_of_context, ActionScope, ToolCategory, ToolContext,
    ToolMetadata, TypedTool,
};
use rushdino_common::{AppError, Result};

use super::telegram_attachment::AttachmentArgs;
use crate::channels::ChannelPlatformSlot;

const MAX_TEXT_CHARS: usize = 20_000;

pub struct ChannelSendTool {
    pool: Arc<SqlitePool>,
    home: PathBuf,
    platforms: ChannelPlatformSlot,
    outbox: Arc<tokio::sync::Notify>,
}

impl ChannelSendTool {
    pub(super) fn new(
        pool: Arc<SqlitePool>,
        home: PathBuf,
        platforms: ChannelPlatformSlot,
        outbox: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            pool,
            home,
            platforms,
            outbox,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_paired(
        &self,
        ctx: &ToolContext,
        bot_id: &str,
        bound_dm: Option<&str>,
        attachment: Option<AttachmentArgs>,
        text: &str,
        card: Option<Card>,
    ) -> Result<String> {
        let adapter = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
        let media = match attachment {
            Some(m) => Some(m.prepare(&self.home, ctx, text).await?),
            None => None,
        };
        let chat = sqlx::query_scalar::<_, i64>(
            "SELECT allowed_chat_id FROM bot_telegram_connections WHERE agent_id=? AND enabled=1 AND allowed_chat_id IS NOT NULL"
        ).bind(bot_id).fetch_optional(self.pool.as_ref()).await?
            .ok_or_else(|| AppError::Validation("this bot has no paired Telegram DM".into()))?;
        let account = adapter.telegram_account_id(bot_id).ok_or_else(|| {
            AppError::Validation("this bot has no connected Telegram account".into())
        })?;
        if bound_dm.is_some_and(|id| id != format!("telegram-dm:{bot_id}:{account}:{chat}")) {
            return Err(AppError::Validation(
                "this Telegram conversation is no longer paired".into(),
            ));
        }
        rushdino_agent::tracing::scope::record_bot_service(bot_id, "telegram").await;
        if let Some(card) = card {
            let mut tx = self.pool.begin().await?;
            card.store(&mut tx, bot_id, account, chat, "", None).await?;
            tx.commit().await?;
            let result = adapter
                .deliver_card(
                    bot_id,
                    account,
                    &chat.to_string(),
                    "",
                    None,
                    text,
                    media,
                    &card.markup,
                )
                .await;
            return match result {
                Ok(Some(message_id)) => {
                    let mut tx = self.pool.begin().await?;
                    crate::telegram::cards::bind(&mut tx, &card.id, &message_id).await?;
                    tx.commit().await?;
                    Ok(
                        json!({"sent":true, "channelId":"paired_dm", "messageId":message_id})
                            .to_string(),
                    )
                }
                Ok(None) => Err(AppError::Agent(
                    "Telegram delivered the card without a message ID; its buttons cannot be bound"
                        .into(),
                )),
                Err(error) => {
                    crate::telegram::cards::discard(self.pool.as_ref(), &card.id).await?;
                    Err(AppError::Agent(format!(
                        "Telegram delivery failed: {error}"
                    )))
                }
            };
        }
        let chat = chat.to_string();
        let result = match media {
            Some(media) => {
                adapter
                    .deliver_media(bot_id, &chat, "", None, media, text)
                    .await
            }
            None => adapter.deliver(bot_id, &chat, "", None, text).await,
        }
        .map_err(|e| AppError::Agent(format!("Telegram delivery failed: {e}")))?;
        Ok(json!({"sent":true, "channelId":"paired_dm", "messageId":result}).to_string())
    }

    #[allow(clippy::too_many_arguments)]
    async fn queue_channel(
        &self,
        ctx: &ToolContext,
        bot_id: &str,
        channel_id: &str,
        attachment: Option<AttachmentArgs>,
        text: &str,
        card: Option<Card>,
    ) -> Result<String> {
        let seat: Option<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT s.role, c.state, c.platform, c.external_chat_id, c.external_thread_id FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.channel_id = ?1 AND s.bot_id = ?2",
        )
        .bind(channel_id)
        .bind(bot_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some((role, state, platform, chat, thread)) = seat else {
            return Err(AppError::Validation(format!(
                "you hold no seat in channel {channel_id}"
            )));
        };
        if role == "observer" {
            return Err(AppError::Validation(
                "an observer seat only reads; it cannot post".into(),
            ));
        }
        if state != "active" {
            return Err(AppError::Validation(format!(
                "channel {channel_id} is {state}; only an active channel takes messages"
            )));
        }
        let card_account = if card.is_some() {
            if platform != "telegram" {
                return Err(AppError::Validation(
                    "interactive cards are supported only on Telegram".into(),
                ));
            }
            let account = self
                .platforms
                .get()
                .and_then(|p| p.get("telegram"))
                .and_then(|adapter| adapter.telegram_account_id(bot_id))
                .ok_or_else(|| {
                    AppError::Validation("this bot has no connected Telegram account".into())
                })?;
            let chat = chat
                .parse::<i64>()
                .map_err(|_| AppError::Validation("invalid Telegram chat ID".into()))?;
            Some((account, chat))
        } else {
            None
        };
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let media = match attachment {
            Some(args) if platform == "telegram" => {
                Some(args.prepare_for_channel(&self.home, ctx, text).await?)
            }
            Some(_) => {
                return Err(AppError::Validation(
                    "this platform does not support Telegram attachments".into(),
                ))
            }
            None => None,
        };
        let history_text = match &media {
            Some(media) => {
                let label = media.kind.as_str();
                match &media.source {
                    TelegramMediaSource::Upload { filename, .. } => {
                        format!("[{label}: {filename}] {text}")
                    }
                    _ => format!("[{label}] {text}"),
                }
            }
            None => text.to_owned(),
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO channel_messages \
             (id, channel_id, direction, bot_id, text, state, source_ref, created_at, updated_at) \
             VALUES (?1, ?2, 'out', ?3, ?4, 'pending', ?5, ?6, ?6)",
        )
        .bind(&id)
        .bind(channel_id)
        .bind(bot_id)
        .bind(history_text.trim_end())
        .bind(format!("tool:{id}"))
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        if let Some(media) = media {
            crate::channels::media::store(&mut tx, &id, media, text).await?;
        }
        if let (Some(card), Some((account, chat))) = (card, card_account) {
            card.store(&mut tx, bot_id, account, chat, &thread, Some(&id))
                .await?;
        }
        tx.commit().await?;
        rushdino_agent::tracing::scope::record_bot_service(bot_id, &platform).await;
        self.outbox.notify_one();
        Ok(json!({ "queued": true, "channelId": channel_id, "messageId": id }).to_string())
    }

    async fn list(&self, bot_id: &str, only: Option<&str>) -> Result<String> {
        let rows = sqlx::query(
            "SELECT c.id, c.platform, c.kind, c.title, c.state, s.role \
             FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.bot_id = ?1 AND (?2 IS NULL OR c.id = ?2) \
             ORDER BY c.updated_at DESC LIMIT 100",
        )
        .bind(bot_id)
        .bind(only)
        .fetch_all(self.pool.as_ref())
        .await?;
        let channels: Vec<Value> = rows
            .into_iter()
            .map(|row| {
                json!({
                    "channelId": row.get::<String, _>("id"),
                    "platform": row.get::<String, _>("platform"),
                    "kind": row.get::<String, _>("kind"),
                    "title": row.get::<String, _>("title"),
                    "state": row.get::<String, _>("state"),
                    "seat": row.get::<String, _>("role"),
                })
            })
            .collect();
        Ok(json!({ "channels": channels }).to_string())
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelSendArgs {
    /// Channel ID, or paired_dm for your operator's linked Telegram DM. Defaults to the current Telegram chat.
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Plain message text. When sent with media, this also works as its caption.
    #[serde(default)]
    #[schemars(length(max = 20000))]
    pub text: Option<String>,
    /// Text attached to the media in the same Telegram post (up to 1024 characters). Omit for media alone.
    #[schemars(length(max = 1024))]
    caption: Option<String>,
    /// Send one native Telegram attachment using exactly one of path, url, or file_id.
    media: Option<AttachmentArgs>,
    /// Rows of buttons, for example [[{"text":"Yes","value":"yes"},{"text":"No","value":"no"}]] or [[{"text":"Open","url":"https://example.com"}]].
    buttons: Option<Vec<Vec<Button>>>,
}

#[async_trait]
impl TypedTool for ChannelSendTool {
    type Args = ChannelSendArgs;
    type Output = String;

    fn name(&self) -> &str {
        "channel_send"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("channel_send", ToolCategory::Messaging)
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::PublicOrCurrentChat
    }

    fn description(&self) -> &str {
        "Send text or native media from your own Telegram account. For media.url, supply a public \
         link to the media file itself. If a link opens a web page, find the media source first. \
         For local attachments from an outside channel, use an image generated in this turn, or a \
         workspace file requested by the paired operator. Select the matching media.kind. Photos \
         use PNG or JPEG; videos use MP4. Add caption to include text in the same post. Reusing a \
         Telegram file_id from an outside channel requires the paired operator. \
         When asking for a decision, propose options and send them as buttons in the same post. \
         Buttons are arranged in rows, e.g. buttons: [[{\"text\":\"Yes\",\"value\":\"yes\"},{\"text\":\"No\",\"value\":\"no\"}]] \
         or [[{\"text\":\"Open\",\"url\":\"https://example.com\"}]]. Cards must fit in one Telegram message. \
         A choice returns to you as a new message, including in the paired DM; link buttons open the URL without a reply. \
         Omit channel_id to send in this Telegram conversation, or call with \
         no arguments to list channels. Use paired_dm for your operator's linked DM. Outside channel \
         turns can post only in their own channel. If the card or attachment is your entire Telegram response, \
         finish with [NO_REPLY] to avoid an extra text message."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if ctx.turn == Turn::Background {
            return Err(AppError::Validation(
                "a background session cannot post into channels".into(),
            ));
        }
        let bot_id = ctx.actor_id.trim();
        if bot_id.is_empty() || bot_id.contains(':') {
            return Err(AppError::Validation(
                "channel_send requires a bot caller".into(),
            ));
        }
        let from_channel = channel_of_context(ctx);
        let callback_dm = ctx.telegram_card_dm_id.as_deref();
        let bound_dm = callback_dm.or_else(|| {
            ctx.operator_chat_id
                .as_deref()
                .filter(|id| id.starts_with("telegram-dm:"))
        });
        let text = args.text.as_deref().unwrap_or_default().trim();
        let caption = args.caption.as_deref().unwrap_or_default().trim();
        if !caption.is_empty() {
            if args.media.is_none() {
                return Err(AppError::Validation(
                    "caption requires a media attachment; use text for a plain message".into(),
                ));
            }
            if !text.is_empty() && text != caption {
                return Err(AppError::Validation("use one caption for this attachment; text and caption contain different messages".into()));
            }
        }
        if args.channel_id.is_none()
            && args.text.is_none()
            && args.caption.is_none()
            && args.media.is_none()
            && args.buttons.is_none()
        {
            if callback_dm.is_some() {
                return Err(AppError::Validation(
                    "a card response can only send to its Telegram DM".into(),
                ));
            }
            return self.list(bot_id, from_channel.as_deref()).await;
        }
        if callback_dm.is_some()
            && args
                .channel_id
                .as_deref()
                .is_some_and(|id| id.trim() != "paired_dm")
        {
            return Err(AppError::Validation(
                "a card response can only send to its Telegram DM".into(),
            ));
        }
        let Some(channel_id) = args
            .channel_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .or(from_channel.as_deref())
            .or(bound_dm.map(|_| "paired_dm"))
        else {
            return Err(AppError::Validation(
                "choose a channel_id or paired_dm when sending from the office".into(),
            ));
        };
        if from_channel.as_deref().is_some_and(|own| own != channel_id) {
            return Err(AppError::Validation(
                "a turn from an outside channel can post only into that same channel".into(),
            ));
        }
        let text = if caption.is_empty() { text } else { caption };
        if args.media.is_none() && (text.is_empty() || text.chars().count() > MAX_TEXT_CHARS) {
            return Err(AppError::Validation(format!(
                "text must contain 1 to {MAX_TEXT_CHARS} characters"
            )));
        }
        let card = match args.buttons {
            Some(buttons) => {
                if args.media.is_none() && text.chars().count() > TELEGRAM_MAX_MESSAGE_CHARS {
                    return Err(AppError::Validation(format!(
                        "a Telegram card must fit in one message (at most {TELEGRAM_MAX_MESSAGE_CHARS} characters)"
                    )));
                }
                Some(Card::new(buttons, text)?)
            }
            None => None,
        };
        if callback_dm.is_some()
            && args
                .media
                .as_ref()
                .is_some_and(|m| m.path.is_some() || m.file_id.is_some())
        {
            return Err(AppError::Validation(
                "a card response cannot send private files or Telegram file IDs".into(),
            ));
        }
        if channel_id == "paired_dm" {
            self.send_paired(ctx, bot_id, bound_dm, args.media, text, card)
                .await
        } else {
            self.queue_channel(ctx, bot_id, channel_id, args.media, text, card)
                .await
        }
    }
}

#[cfg(test)]
#[path = "channel_send_tests.rs"]
mod tests;
