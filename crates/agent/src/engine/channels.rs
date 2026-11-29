//! Channel turns enter a bot's inbox here (docs/features/channels.md#channel-turns).

use rushdino_common::{AppError, Result};

use super::AgentEngine;
use crate::{
    agent_message_store::{AgentMessageState, SendMessageOptions},
    channel_turn::{channel_conversation_id, channel_sender},
};

/// One routed message from an outside chat.
pub struct ChannelTurnInput<'a> {
    pub channel_id: &'a str,
    pub channel_title: &'a str,
    pub bot_id: &'a str,
    pub text: &'a str,
    pub card: &'a str,
}

impl AgentEngine {
    /// Queues a channel message for the bot chosen to answer it and returns the inbox message id.
    ///
    /// The message is untrusted whoever wrote it, and is rooted in the channel's own conversation,
    /// so Main answers on `channel-<id>` and a teammate on its own lane for that channel.
    pub async fn enqueue_channel_turn(&self, input: ChannelTurnInput<'_>) -> Result<String> {
        let bot_id = crate::team_ops::normalize_agent_name(input.bot_id);
        let is_main = bot_id == crate::agent_manager::MAIN_BOT_ID;
        let bot = if is_main {
            self.agent_manager.get_main()
        } else {
            self.agent_manager
                .get(&bot_id)
                .ok_or_else(|| AppError::Validation(format!("unknown bot: {bot_id}")))?
        };
        if input.text.trim().is_empty() {
            return Err(AppError::Validation("channel message is empty".into()));
        }
        let conversation_id = channel_conversation_id(input.channel_id);
        let title = if input.channel_title.trim().is_empty() {
            "Channel".to_owned()
        } else {
            format!("Channel: {}", input.channel_title.trim())
        };
        self.conversation
            .create_user_conversation_with_id(&conversation_id, &title, "local", "channel")
            .await?;
        let selected = self.background.selected_profile().await?;
        let model = bot
            .model
            .as_deref()
            .map(str::trim)
            .filter(|own| !own.is_empty())
            .unwrap_or_else(|| selected.provider.model())
            .to_owned();
        let state = if is_main || bot.inbox_enabled {
            AgentMessageState::Pending
        } else {
            AgentMessageState::Processed
        };
        let message = self
            .message_store
            .send_structured(SendMessageOptions {
                from: channel_sender(input.channel_id),
                to: bot_id,
                content: input.text.to_owned(),
                state,
                assignment_profile_id: Some(selected.profile_id),
                assignment_model: Some(model),
                root_chat_conversation_id: Some(conversation_id),
                kind: Some("request".to_owned()),
                hop_count: Some(0),
                permission_verified: Some(false),
                channel_card: Some(input.card.to_owned()),
                ..Default::default()
            })
            .await?;
        Ok(message.id)
    }
}
