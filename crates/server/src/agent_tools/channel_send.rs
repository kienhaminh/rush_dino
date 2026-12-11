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
}

impl ChannelSendTool {
    pub(super) fn new(
        pool: Arc<SqlitePool>,
        home: PathBuf,
        platforms: ChannelPlatformSlot,
        outbox: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            poster: Poster::new(pool, home, platforms, outbox),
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
    /// Set alone to list the channels you can post into.
    #[serde(default)]
    list_channels: bool,
}

#[async_trait]
impl TypedTool for ChannelSendTool {
    type Args = ChannelSendArgs;
    type Output = Value;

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
        "Send a message, a card of buttons or one native media item from your own Telegram \
         account, into a channel where you hold a speaking seat or into your operator's paired DM. \
         When you need someone to choose, state a preference or review a proposal, offer concrete \
         options as one clearly labeled button each in the same post, with a short reason for your \
         recommendation when useful; each choice comes back to you as a new message, while link \
         buttons only open their URL. Keep conversation, explanations and open questions in plain \
         text. A turn from an outside channel posts only into that channel."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if args.list_channels {
            if args.channel_id.is_some()
                || args.text.is_some()
                || args.caption.is_some()
                || args.media.is_some()
                || args.buttons.is_some()
            {
                return Err(AppError::Validation(
                    "list_channels lists channels; send without it".into(),
                ));
            }
            let channels = self.poster.list(ctx).await?;
            return Ok(json!({ "channels": channels }));
        }
        let post = Post {
            channel_id: args.channel_id,
            text: args.text,
            caption: args.caption,
            media: args.media,
            buttons: args.buttons,
        };
        Ok(match self.poster.post(ctx, post).await? {
            Posted::PairedDm { message_id } => {
                json!({ "sent": true, "channel_id": "paired_dm", "message_id": message_id })
            }
            Posted::Queued {
                channel_id,
                message_id,
            } => json!({ "queued": true, "channel_id": channel_id, "message_id": message_id }),
        })
    }
}

#[cfg(test)]
#[path = "channel_send_tests.rs"]
mod tests;
