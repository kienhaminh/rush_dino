//! A bot posts into an outside chat where it holds a seat, or into its operator's paired
//! Telegram DM (docs/features/channels.md#speaking-out). `channel_send` adapts it.

use std::{path::PathBuf, sync::Arc};

use chrono::Utc;
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::{caller::TurnAuthority, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{attachment::AttachmentArgs, ChannelPlatformSlot};
use crate::telegram::{
    cards::{Button, Card},
    TelegramMediaSource, TELEGRAM_MAX_MESSAGE_CHARS,
};

pub(crate) const MAX_TEXT_CHARS: usize = 20_000;

/// What a bot asks to post: text, one attachment with an optional caption (text with media also
/// works as the caption) and buttons.
pub(crate) struct Post {
    pub channel_id: Option<String>,
    pub text: Option<String>,
    pub caption: Option<String>,
    pub media: Option<AttachmentArgs>,
    pub buttons: Option<Vec<Vec<Button>>>,
    pub deliver_now: bool,
    pub reply_to_message_id: Option<String>,
    pub edit_message_id: Option<String>,
    pub poll_options: Option<Vec<String>>,
    pub pin_message_id: Option<String>,
    pub unpin_message_id: Option<String>,
}

pub(crate) enum Posted {
    PinChanged {
        channel_id: String,
        message_id: String,
        pinned: bool,
    },
    Delivered {
        channel_id: String,
        message_id: String,
        edited: bool,
    },
    /// Delivered at once into the operator's paired DM.
    PairedDm { message_id: Option<String> },
    /// Recorded and handed to the outbox.
    Queued {
        channel_id: String,
        message_id: String,
    },
}

/// A channel where the bot holds a seat.
#[derive(Serialize)]
pub(crate) struct SeatedChannel {
    channel_id: String,
    platform: String,
    kind: String,
    title: String,
    state: String,
    seat: String,
}

pub(crate) struct Poster {
    pool: Arc<SqlitePool>,
    home: PathBuf,
    platforms: ChannelPlatformSlot,
    outbox: Arc<tokio::sync::Notify>,
}

impl Poster {
    pub(crate) fn new(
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

    /// Posts `post` for the calling bot.
    pub(crate) async fn post(&self, ctx: &ToolContext, post: Post) -> Result<Posted> {
        let bot_id = poster(ctx)?;
        let from_channel = channel_of_context(ctx);
        let callback_dm = ctx.telegram_card_dm_id.as_deref();
        let bound_dm = callback_dm.or_else(|| {
            ctx.operator_chat_id
                .as_deref()
                .filter(|id| id.starts_with("telegram-dm:"))
        });
        let text = post.text.as_deref().unwrap_or_default().trim();
        let caption = post.caption.as_deref().unwrap_or_default().trim();
        if !caption.is_empty() {
            if post.media.is_none() {
                return Err(AppError::Validation(
                    "caption requires a media attachment; use text for a plain message".into(),
                ));
            }
            if !text.is_empty() && text != caption {
                return Err(AppError::Validation(
                    "use one caption for this attachment; text and caption contain different messages"
                        .into(),
                ));
            }
        }
        let text = if caption.is_empty() { text } else { caption };
        if text.is_empty()
            && post.media.is_none()
            && post.buttons.is_none()
            && post.pin_message_id.is_none()
            && post.unpin_message_id.is_none()
        {
            return Err(AppError::Validation(
                "give text, media or buttons to send, or set list_channels".into(),
            ));
        }
        if callback_dm.is_some()
            && post
                .channel_id
                .as_deref()
                .is_some_and(|id| id.trim() != "paired_dm")
        {
            return Err(card_dm_only());
        }
        let Some(channel_id) = post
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
            return Err(forbidden(
                "channel_turn_own_channel_only",
                "a turn from an outside channel can post only into that same channel",
            ));
        }
        if post.pin_message_id.is_some() || post.unpin_message_id.is_some() {
            if post.pin_message_id.is_some() && post.unpin_message_id.is_some()
                || post.text.is_some()
                || post.caption.is_some()
                || post.media.is_some()
                || post.buttons.is_some()
                || post.deliver_now
                || post.reply_to_message_id.is_some()
                || post.edit_message_id.is_some()
                || post.poll_options.is_some()
            {
                return Err(AppError::Validation(
                    "pin and unpin must be used alone".into(),
                ));
            }
            let pin = post.pin_message_id.is_some();
            let id = post
                .pin_message_id
                .as_deref()
                .or(post.unpin_message_id.as_deref())
                .unwrap_or_default();
            return self
                .set_pin(ctx, bot_id, channel_id, from_channel.as_deref(), id, pin)
                .await;
        }
        if let Some(options) = post.poll_options {
            if post.media.is_some()
                || post.buttons.is_some()
                || post.caption.is_some()
                || post.deliver_now
                || post.reply_to_message_id.is_some()
                || post.edit_message_id.is_some()
            {
                return Err(AppError::Validation(
                    "a poll cannot be combined with media, buttons, replies or edits".into(),
                ));
            }
            return self
                .poll(
                    ctx,
                    bot_id,
                    channel_id,
                    from_channel.as_deref(),
                    text,
                    options,
                )
                .await;
        }
        if post.deliver_now || post.reply_to_message_id.is_some() || post.edit_message_id.is_some()
        {
            if post.media.is_some() || post.buttons.is_some() || post.caption.is_some() {
                return Err(AppError::Validation(
                    "immediate delivery and edits support plain text only".into(),
                ));
            }
            if post.reply_to_message_id.is_some() && post.edit_message_id.is_some() {
                return Err(AppError::Validation(
                    "choose a reply or an edit, not both".into(),
                ));
            }
            if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
                return Err(AppError::Validation(format!(
                    "text must contain 1 to {MAX_TEXT_CHARS} characters"
                )));
            }
            return self
                .interactive(
                    ctx,
                    bot_id,
                    channel_id,
                    from_channel.as_deref(),
                    bound_dm,
                    text,
                    post.reply_to_message_id.as_deref(),
                    post.edit_message_id.as_deref(),
                )
                .await;
        }
        if post.media.is_none() && (text.is_empty() || text.chars().count() > MAX_TEXT_CHARS) {
            return Err(AppError::Validation(format!(
                "text must contain 1 to {MAX_TEXT_CHARS} characters"
            )));
        }
        let card = match post.buttons {
            Some(buttons) => {
                if post.media.is_none() && text.chars().count() > TELEGRAM_MAX_MESSAGE_CHARS {
                    return Err(AppError::Validation(format!(
                        "a Telegram card must fit in one message (at most {TELEGRAM_MAX_MESSAGE_CHARS} characters)"
                    )));
                }
                Some(Card::new(buttons, text)?)
            }
            None => None,
        };
        if callback_dm.is_some()
            && post
                .media
                .as_ref()
                .is_some_and(|m| m.path.is_some() || m.file_id.is_some())
        {
            return Err(forbidden(
                "telegram_card_dm_only",
                "a card response cannot send private files or Telegram file IDs",
            ));
        }
        if channel_id == "paired_dm" {
            self.send_paired(ctx, bot_id, bound_dm, post.media, text, card)
                .await
        } else {
            self.queue_channel(ctx, bot_id, channel_id, post.media, text, card)
                .await
        }
    }

    async fn set_pin(
        &self,
        ctx: &ToolContext,
        bot_id: &str,
        channel_id: &str,
        from_channel: Option<&str>,
        id: &str,
        pin: bool,
    ) -> Result<Posted> {
        let unavailable = || {
            forbidden("telegram_pin_not_available", "pinning requires a direct paired operator turn in the current active Telegram group or topic")
        };
        if id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || id.parse::<i64>().ok().filter(|n| *n > 0).is_none()
        {
            return Err(AppError::Validation(
                "message IDs must be positive decimal Telegram IDs".into(),
            ));
        }
        if from_channel != Some(channel_id)
            || ctx.telegram_card_dm_id.is_some()
            || !rushdino_agent::action_origin::channel_request_is_from_operator(ctx, channel_id)
                .await
        {
            return Err(unavailable());
        }
        let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(unavailable)?;
        let mut conn = self.pool.acquire().await?;
        let live =
            rushdino_agent::channel_receipt::live_receipt(&mut conn, receipt, bot_id, channel_id)
                .await?
                .ok_or_else(unavailable)?;
        let visible: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=? AND platform_message_id=? AND message_number>0)")
            .bind(channel_id).bind(id).fetch_one(&mut *conn).await?;
        if !visible {
            return Err(forbidden(
                "telegram_message_not_available",
                "message is not visible in this group or topic",
            ));
        }
        drop(conn);
        let adapter = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
        let account = adapter.telegram_account_id(bot_id).ok_or_else(|| {
            AppError::Validation("this bot has no connected Telegram account".into())
        })?;
        rushdino_agent::tracing::scope::record_bot_service(bot_id, "telegram").await;
        adapter
            .set_pin(bot_id, account, &live.external_chat_id, id, pin)
            .await
            .map_err(|e| AppError::Agent(format!("Telegram pin action failed: {e}")))?;
        Ok(Posted::PinChanged {
            channel_id: channel_id.to_owned(),
            message_id: id.to_owned(),
            pinned: pin,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn poll(
        &self,
        ctx: &ToolContext,
        bot_id: &str,
        channel_id: &str,
        from_channel: Option<&str>,
        question: &str,
        options: Vec<String>,
    ) -> Result<Posted> {
        let unavailable = || {
            forbidden("telegram_poll_not_available", "a poll needs a live turn in the current Telegram group or topic where you can speak")
        };
        if from_channel != Some(channel_id)
            || ctx.delegation_depth != 0
            || ctx.telegram_card_dm_id.is_some()
        {
            return Err(unavailable());
        }
        if question.is_empty()
            || question.chars().count() > 300
            || !(2..=10).contains(&options.len())
        {
            return Err(AppError::Validation(
                "polls require a question of 1 to 300 characters and 2 to 10 options".into(),
            ));
        }
        let options: Vec<String> = options.into_iter().map(|s| s.trim().to_owned()).collect();
        let unique: std::collections::HashSet<&str> = options.iter().map(String::as_str).collect();
        if unique.len() != options.len()
            || options
                .iter()
                .any(|s| s.is_empty() || s.chars().count() > 100)
        {
            return Err(AppError::Validation(
                "poll options must be distinct and contain 1 to 100 characters".into(),
            ));
        }
        let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(unavailable)?;
        let mut conn = self.pool.acquire().await?;
        let live =
            rushdino_agent::channel_receipt::live_receipt(&mut conn, receipt, bot_id, channel_id)
                .await?
                .ok_or_else(unavailable)?;
        let thread: String =
            sqlx::query_scalar("SELECT external_thread_id FROM channels WHERE id=?")
                .bind(channel_id)
                .fetch_one(&mut *conn)
                .await?;
        drop(conn);
        let adapter = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
        let account = adapter.telegram_account_id(bot_id).ok_or_else(|| {
            AppError::Validation("this bot has no connected Telegram account".into())
        })?;
        rushdino_agent::tracing::scope::record_bot_service(bot_id, "telegram").await;
        let id = adapter
            .send_poll(
                bot_id,
                account,
                &live.external_chat_id,
                &thread,
                question,
                &options,
            )
            .await
            .map_err(|e| AppError::Agent(format!("Telegram poll failed: {e}")))?;
        let now = Utc::now().to_rfc3339();
        let history = format!(
            "{}\n{}",
            question,
            options
                .iter()
                .map(|s| format!("- {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,bot_id,text,state,platform_message_id,created_at,updated_at) VALUES (?,?,'out',?,?,'sent',?,?,?)")
            .bind(Uuid::new_v4().to_string()).bind(channel_id).bind(bot_id).bind(history).bind(&id).bind(&now).bind(&now)
            .execute(self.pool.as_ref()).await.map_err(|_| AppError::Agent("Telegram delivered the poll, but its local history could not be saved; do not retry blindly".into()))?;
        Ok(Posted::Delivered {
            channel_id: channel_id.to_owned(),
            message_id: id,
            edited: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn interactive(
        &self,
        ctx: &ToolContext,
        bot_id: &str,
        channel_id: &str,
        from_channel: Option<&str>,
        bound_dm: Option<&str>,
        text: &str,
        reply: Option<&str>,
        edit: Option<&str>,
    ) -> Result<Posted> {
        if ctx.telegram_card_dm_id.is_some() || ctx.delegation_depth != 0 {
            return Err(forbidden(
                "interactive_current_chat_only",
                "replies and edits require a direct Telegram turn",
            ));
        }
        if ctx.channel_group {
            let unavailable = || {
                forbidden(
                    "interactive_current_chat_only",
                    "a current Telegram group receipt is required",
                )
            };
            let receipt = ctx.channel_receipt_id.as_deref().ok_or_else(unavailable)?;
            let mut conn = self.pool.acquire().await?;
            rushdino_agent::channel_receipt::live_receipt(&mut conn, receipt, bot_id, channel_id)
                .await?
                .ok_or_else(unavailable)?;
        }
        let adapter = self
            .platforms
            .get()
            .and_then(|p| p.get("telegram"))
            .ok_or_else(|| AppError::Agent("Telegram is unavailable".into()))?;
        let account = adapter.telegram_account_id(bot_id).ok_or_else(|| {
            AppError::Validation("this bot has no connected Telegram account".into())
        })?;
        let (chat, thread) = if channel_id == "paired_dm" {
            let chat: i64 = sqlx::query_scalar("SELECT allowed_chat_id FROM bot_telegram_connections WHERE agent_id=? AND enabled=1 AND allowed_chat_id IS NOT NULL")
                .bind(bot_id).fetch_optional(self.pool.as_ref()).await?
                .ok_or_else(|| AppError::Validation("this bot has no paired Telegram DM".into()))?;
            if bound_dm != Some(format!("telegram-dm:{bot_id}:{account}:{chat}").as_str()) {
                return Err(forbidden(
                    "interactive_current_chat_only",
                    "immediate delivery requires the current Telegram chat",
                ));
            }
            (chat, String::new())
        } else {
            if from_channel != Some(channel_id) {
                return Err(forbidden(
                    "interactive_current_chat_only",
                    "immediate delivery requires the current Telegram chat",
                ));
            }
            let row: Option<(String, String)> = sqlx::query_as("SELECT c.external_chat_id,c.external_thread_id FROM channels c JOIN channel_seats s ON s.channel_id=c.id WHERE c.id=? AND c.platform='telegram' AND c.state='active' AND s.bot_id=? AND s.role IN ('lead','member')")
                .bind(channel_id).bind(bot_id).fetch_optional(self.pool.as_ref()).await?;
            let (chat, thread) = row.ok_or_else(|| {
                forbidden(
                    "channel_speaking_seat_required",
                    "an active Telegram speaking seat is required",
                )
            })?;
            (
                chat.parse::<i64>()
                    .map_err(|_| AppError::Validation("invalid Telegram chat ID".into()))?,
                thread,
            )
        };
        let account_string = account.to_string();
        if let Some(id) = edit.or(reply) {
            if id.is_empty()
                || !id.bytes().all(|b| b.is_ascii_digit())
                || id.parse::<i64>().ok().filter(|n| *n > 0).is_none()
            {
                return Err(AppError::Validation(
                    "message IDs must be positive decimal Telegram IDs".into(),
                ));
            }
            // A different group participant must not be able to rewrite another
            // task's progress. Only a direct operator request may edit across turns.
            let same_turn = edit.is_some()
                && ctx.channel_group
                && !rushdino_agent::action_origin::channel_request_is_from_operator(
                    ctx, channel_id,
                )
                .await;
            let own: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_interactive_messages WHERE bot_id=? AND account_id=? AND chat_id=? AND thread_id=? AND message_id=? AND (NOT ? OR receipt_id=?))")
                .bind(bot_id).bind(&account_string).bind(chat).bind(&thread).bind(id)
                .bind(same_turn).bind(ctx.channel_receipt_id.as_deref()).fetch_one(self.pool.as_ref()).await?;
            let visible = if edit.is_some() || own {
                own
            } else if channel_id == "paired_dm" {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_inbound_messages WHERE bot_id=? AND account_id=? AND chat_id=? AND thread_id=? AND message_id=?)")
                    .bind(bot_id).bind(&account_string).bind(chat).bind(&thread).bind(id).fetch_one(self.pool.as_ref()).await?
            } else {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=? AND platform_message_id=? AND message_number>0)")
                    .bind(channel_id).bind(id).fetch_one(self.pool.as_ref()).await?
            };
            if !visible {
                return Err(forbidden(
                    "telegram_message_not_available",
                    "message is not available in this chat for this action",
                ));
            }
        }
        rushdino_agent::tracing::scope::record_bot_service(bot_id, "telegram").await;
        let message_id = if let Some(id) = edit {
            adapter
                .edit_text(bot_id, account, &chat.to_string(), id, text)
                .await
                .map_err(|e| AppError::Agent(format!("Telegram edit failed: {e}")))?;
            if channel_id != "paired_dm" {
                sqlx::query("UPDATE channel_messages SET text=?, updated_at=? WHERE channel_id=? AND bot_id=? AND direction='out' AND state='sent' AND platform_message_id=?")
                    .bind(text).bind(Utc::now().to_rfc3339()).bind(channel_id).bind(bot_id).bind(id)
                    .execute(self.pool.as_ref()).await
                    .map_err(|_| AppError::Agent("Telegram edited the message, but its local history could not be updated".into()))?;
            }
            id.to_owned()
        } else {
            let id = adapter
                .send_interactive(bot_id, account, &chat.to_string(), &thread, reply, text)
                .await
                .map_err(|e| AppError::Agent(format!("Telegram delivery failed: {e}")))?;
            let mut tx = self.pool.begin().await.map_err(|_| AppError::Agent("Telegram delivered the message, but its receipt could not be saved; do not retry blindly".into()))?;
            sqlx::query("INSERT INTO telegram_interactive_messages(bot_id,account_id,chat_id,thread_id,message_id,receipt_id) VALUES (?,?,?,?,?,?)")
                .bind(bot_id).bind(&account_string).bind(chat).bind(&thread).bind(&id)
                .bind(ctx.channel_receipt_id.as_deref()).execute(&mut *tx).await
                .map_err(|_| AppError::Agent("Telegram delivered the message, but its receipt could not be saved; do not retry blindly".into()))?;
            if channel_id != "paired_dm" {
                let now = Utc::now().to_rfc3339();
                sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,bot_id,text,state,platform_message_id,telegram_reply_to,created_at,updated_at) VALUES (?,?,'out',?,?,'sent',?,?,?,?)")
                    .bind(Uuid::new_v4().to_string()).bind(channel_id).bind(bot_id).bind(text).bind(&id).bind(reply).bind(&now).bind(&now)
                    .execute(&mut *tx).await.map_err(|_| AppError::Agent("Telegram delivered the message, but its receipt could not be saved; do not retry blindly".into()))?;
            }
            tx.commit().await.map_err(|_| AppError::Agent("Telegram delivered the message, but its receipt could not be saved; do not retry blindly".into()))?;
            id
        };
        Ok(Posted::Delivered {
            channel_id: channel_id.to_owned(),
            message_id,
            edited: edit.is_some(),
        })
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
    ) -> Result<Posted> {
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
                    Ok(Posted::PairedDm {
                        message_id: Some(message_id),
                    })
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
        Ok(Posted::PairedDm { message_id: result })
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
    ) -> Result<Posted> {
        let seat: Option<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT s.role, c.state, c.platform, c.external_chat_id, c.external_thread_id FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.channel_id = ?1 AND s.bot_id = ?2",
        )
        .bind(channel_id)
        .bind(bot_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some((role, state, platform, chat, thread)) = seat else {
            return Err(forbidden(
                "channel_seat_required",
                &format!("you hold no seat in channel {channel_id}"),
            ));
        };
        if role == "observer" {
            return Err(forbidden(
                "channel_speaking_seat_required",
                "an observer seat only reads; it cannot post",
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
        Ok(Posted::Queued {
            channel_id: channel_id.to_owned(),
            message_id: id,
        })
    }

    /// The channels the calling bot can post into: those where it holds a seat, only the turn's
    /// own channel in a channel turn.
    pub(crate) async fn list(&self, ctx: &ToolContext) -> Result<Vec<SeatedChannel>> {
        let bot_id = poster(ctx)?;
        if ctx.telegram_card_dm_id.is_some() {
            return Err(card_dm_only());
        }
        let only = channel_of_context(ctx);
        let rows = sqlx::query(
            "SELECT c.id, c.platform, c.kind, c.title, c.state, s.role \
             FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
             WHERE s.bot_id = ?1 AND (?2 IS NULL OR c.id = ?2) \
             ORDER BY c.updated_at DESC LIMIT 100",
        )
        .bind(bot_id)
        .bind(only.as_deref())
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| SeatedChannel {
                channel_id: row.get("id"),
                platform: row.get("platform"),
                kind: row.get("kind"),
                title: row.get("title"),
                state: row.get("state"),
                seat: row.get("role"),
            })
            .collect())
    }
}

/// The bot posting: never a background session, never a non-bot caller.
fn poster(ctx: &ToolContext) -> Result<&str> {
    let bot_id = ctx.actor_id.trim();
    if ctx.turn == TurnAuthority::Background || bot_id.is_empty() || bot_id.contains(':') {
        return Err(forbidden(
            "channel_send_not_available",
            "only a bot's own turn posts into channels; a background session cannot",
        ));
    }
    Ok(bot_id)
}

fn card_dm_only() -> AppError {
    forbidden(
        "telegram_card_dm_only",
        "a card response can only send to its Telegram DM",
    )
}

fn forbidden(code: &'static str, message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message: message.to_owned(),
    }
}
