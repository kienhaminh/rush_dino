//! `channel_send`: a bot posts into an outside chat where it holds a seat
//! (docs/features/channels.md#speaking-out). The rules live in `crate::channels::posting`.

use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::channels::{
    attachment::AttachmentArgs,
    posting::{Post, Posted, Poster},
    ChannelPlatformSlot,
};
use crate::telegram::cards::Button;
use rushdino_agent::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};

pub struct ChannelSendTool {
    poster: Poster,
    pool: Arc<SqlitePool>,
    platforms: ChannelPlatformSlot,
}

impl ChannelSendTool {
    pub(super) fn new(
        pool: Arc<SqlitePool>,
        home: PathBuf,
        platforms: ChannelPlatformSlot,
        outbox: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            poster: Poster::new(pool.clone(), home, platforms.clone(), outbox),
            pool,
            platforms,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelSendArgs {
    /// Channel ID, or paired_dm for your operator's linked Telegram DM. Defaults to the current Telegram chat.
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Message text. When sent with media, this also works as its caption.
    #[serde(default)]
    #[schemars(length(max = 20000))]
    pub text: Option<String>,
    /// Text under the media in the same Telegram post. Omit for media alone.
    #[serde(default)]
    #[schemars(length(max = 1024))]
    caption: Option<String>,
    /// One native Telegram attachment, using exactly one of path, url or file_id.
    #[serde(default)]
    media: Option<AttachmentArgs>,
    /// Rows of buttons, for example [[{"text":"Yes","value":"yes"},{"text":"No","value":"no"}]] or [[{"text":"Open","url":"https://example.com"}]]. A card must fit in one Telegram message.
    #[serde(default)]
    buttons: Option<Vec<Vec<Button>>>,
    /// Deliver one text message immediately and return its Telegram message ID for later edits.
    #[serde(default)]
    deliver_now: bool,
    /// Reply to a visible message in the current Telegram chat or topic.
    #[serde(default)]
    reply_to_message_id: Option<String>,
    /// Edit a text message previously delivered by this bot in the current chat or topic.
    #[serde(default)]
    edit_message_id: Option<String>,
    /// Native anonymous Telegram poll options (2 to 10); use text for the question.
    #[serde(default)]
    poll_options: Option<Vec<String>>,
    /// Pin a visible message in the current group or topic when the paired operator requests it.
    #[serde(default)]
    pin_message_id: Option<String>,
    /// Unpin a specific visible message in the current group or topic when the paired operator requests it.
    #[serde(default)]
    unpin_message_id: Option<String>,
    /// Set alone to list the channels you can post into.
    #[serde(default)]
    list_channels: bool,
    /// Set alone with one standard Telegram emoji (such as 👍, ❤, 🎉, 🤔 or 👏) to react to the human message that triggered this group or topic turn.
    #[serde(default)]
    react_emoji: Option<String>,
    /// Bot ID to invite to speak next after your final reply in this Telegram group or topic (set without posting fields to configure final-reply delivery).
    #[serde(default)]
    next_bot_id: Option<String>,
}

#[async_trait]
impl TypedTool for ChannelSendTool {
    type Args = ChannelSendArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CHANNEL_SEND;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Messaging)
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::PublicOrCurrentChat
    }

    /// What a post shows people in a shared chat; nothing for the operator's own paired DM.
    fn outbound_text(&self, ctx: &ToolContext, args: &Value) -> Option<String> {
        let to_operator = match args
            .get("channel_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|channel| !channel.is_empty())
        {
            Some(channel) => channel == "paired_dm",
            // The current chat: a paired DM, whether this turn runs in it or in an inbox lane
            // that reports to it.
            None => ctx
                .conversation_id
                .iter()
                .map(String::as_str)
                .chain(
                    ctx.root_chat
                        .as_ref()
                        .map(|root| root.conversation_id.as_str()),
                )
                .any(|id| id.contains("telegram-dm:")),
        };
        if to_operator {
            return None;
        }
        let mut parts: Vec<&str> = ["text", "caption"]
            .iter()
            .filter_map(|key| args.get(*key).and_then(Value::as_str))
            .collect();
        parts.extend(args.pointer("/media/url").and_then(Value::as_str));
        for row in args
            .get("buttons")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for button in row.as_array().into_iter().flatten() {
                parts.extend(
                    ["text", "url"]
                        .iter()
                        .filter_map(|key| button.get(*key)?.as_str()),
                );
            }
        }
        for option in args
            .get("poll_options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            parts.extend(option.as_str());
        }
        let text = parts.join("\n");
        (!text.trim().is_empty()).then_some(text)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let has_post_fields = args.channel_id.is_some()
            || args.text.is_some()
            || args.caption.is_some()
            || args.media.is_some()
            || args.buttons.is_some()
            || args.deliver_now
            || args.edit_message_id.is_some()
            || args.poll_options.is_some()
            || args.pin_message_id.is_some()
            || args.unpin_message_id.is_some();
        if args.list_channels {
            if has_post_fields
                || args.reply_to_message_id.is_some()
                || args.react_emoji.is_some()
                || args.next_bot_id.is_some()
            {
                return Err(AppError::Validation(
                    "list_channels lists channels; send without it".into(),
                ));
            }
            let channels = self.poster.list(ctx).await?;
            return Ok(json!({ "channels": channels }));
        }
        if let Some(emoji) = args.react_emoji.as_deref() {
            if has_post_fields || args.reply_to_message_id.is_some() || args.next_bot_id.is_some() {
                return Err(AppError::Validation(
                    "react_emoji reacts to the triggering message; call it alone".into(),
                ));
            }
            let sent = crate::channels::reaction::react_to_turn_message(
                self.pool.as_ref(),
                &self.platforms,
                ctx,
                emoji,
            )
            .await?;
            return Ok(json!({ "reacted": true, "emoji": sent }));
        }
        if args.next_bot_id.is_some() || (args.reply_to_message_id.is_some() && !has_post_fields) {
            if has_post_fields {
                return Err(AppError::Validation(
                    "next_bot_id configures your final reply delivery; call it without posting a separate message".into(),
                ));
            }
            rushdino_agent::channel_receipt::save_delivery_choice(
                self.pool.as_ref(),
                ctx,
                args.next_bot_id.as_deref(),
                args.reply_to_message_id.as_deref(),
            )
            .await?;
            return Ok(json!({
                "saved": true,
                "next_bot_id": args.next_bot_id,
                "reply_to_message_id": args.reply_to_message_id,
            }));
        }
        let post = Post {
            channel_id: args.channel_id,
            text: args.text,
            caption: args.caption,
            media: args.media,
            buttons: args.buttons,
            deliver_now: args.deliver_now,
            reply_to_message_id: args.reply_to_message_id,
            edit_message_id: args.edit_message_id,
            poll_options: args.poll_options,
            pin_message_id: args.pin_message_id,
            unpin_message_id: args.unpin_message_id,
        };
        Ok(match self.poster.post(ctx, post).await? {
            Posted::PairedDm { message_id } => {
                json!({ "sent": true, "channel_id": "paired_dm", "message_id": message_id })
            }
            Posted::Delivered {
                channel_id,
                message_id,
                edited,
            } => {
                json!({ "sent": true, "channel_id": channel_id, "message_id": message_id, "edited": edited })
            }
            Posted::Queued {
                channel_id,
                message_id,
            } => json!({ "queued": true, "channel_id": channel_id, "message_id": message_id }),
            Posted::PinChanged {
                channel_id,
                message_id,
                pinned,
            } => {
                if pinned {
                    json!({ "channel_id": channel_id, "message_id": message_id, "pinned": true })
                } else {
                    json!({ "channel_id": channel_id, "message_id": message_id, "unpinned": true })
                }
            }
        })
    }
}

#[cfg(test)]
#[path = "channel_send_tests.rs"]
mod tests;
