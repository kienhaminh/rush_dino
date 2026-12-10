//! Channel turns enter a bot's inbox here (docs/features/channels.md#channel-turns).

use rushdino_common::{AppError, Result};

use super::AgentEngine;
use crate::{
    agent_message_store::{AgentMessageState, SendMessageOptions},
    channel_turn::{channel_conversation_id, channel_sender},
};

/// One routed message from an outside chat.
pub struct ChannelTurnInput<'a> {
    /// Local channel_messages row that triggered this turn.
    pub inbound_id: &'a str,
    pub channel_id: &'a str,
    pub channel_title: &'a str,
    pub bot_id: &'a str,
    pub text: &'a str,
    pub card: &'a str,
}

impl AgentEngine {
    /// Wake delivery workers after a Telegram card turn reaches its terminal reply.
    pub fn telegram_card_reply_notify(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.message_store.telegram_card_reply_notify()
    }

    /// Queues a paired Telegram card selection exactly once on the bot's DM inbox lane.
    pub async fn queue_telegram_card_selection(
        &self,
        bot: &str,
        conversation_id: &str,
        account: u64,
        chat_id: i64,
        callback_id: &str,
        text: &str,
    ) -> Result<Option<String>> {
        use sha2::{Digest, Sha256};
        let bot_id = crate::team_ops::normalize_agent_name(bot);
        let template = if bot_id == crate::agent_manager::MAIN_BOT_ID {
            self.agent_manager.get_main()
        } else {
            let peer = self
                .agent_manager
                .get(&bot_id)
                .ok_or_else(|| AppError::Validation(format!("unknown bot: {bot_id}")))?;
            if !peer.inbox_enabled {
                return Err(AppError::Validation("bot inbox is disabled".into()));
            }
            peer
        };
        if account == 0
            || callback_id.is_empty()
            || callback_id.len() > 256
            || text.trim().is_empty()
            || !crate::operator_chat::is_dm(&bot_id, conversation_id)
            || conversation_id != format!("telegram-dm:{bot_id}:{account}:{chat_id}")
        {
            return Err(AppError::Validation(
                "invalid Telegram card selection".into(),
            ));
        }
        let selected = self.background.selected_profile().await?;
        let model = template
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| selected.provider.model())
            .to_owned();
        let mut hash = Sha256::new();
        hash.update(account.to_be_bytes());
        hash.update((bot_id.len() as u64).to_be_bytes());
        hash.update(bot_id.as_bytes());
        hash.update(callback_id.as_bytes());
        let id = format!("telegram-card:{:x}", hash.finalize());
        self.message_store
            .send_telegram_card_once(
                &id,
                conversation_id,
                account,
                chat_id,
                SendMessageOptions {
                    from: crate::agent_message_store::TELEGRAM_CARD_SENDER.to_owned(),
                    to: bot_id,
                    content: text.to_owned(),
                    state: AgentMessageState::Pending,
                    assignment_profile_id: Some(selected.profile_id),
                    assignment_model: Some(model),
                    root_chat_conversation_id: Some(conversation_id.to_owned()),
                    kind: Some("request".to_owned()),
                    ..Default::default()
                },
            )
            .await
    }

    /// Queues a channel message for the bot chosen to answer it and returns the inbox message id.
    ///
    /// The message is untrusted whoever wrote it, and is rooted in the channel's own conversation,
    /// so Main answers on `channel-<id>` and a teammate on its own lane for that channel.
    pub async fn enqueue_channel_turn(&self, input: ChannelTurnInput<'_>) -> Result<String> {
        self.enqueue_channel_turn_once(input).await?.ok_or_else(|| {
            AppError::Validation("channel turn was already admitted or is not routable".into())
        })
    }

    /// Admits at most one turn per bot for an archived inbound message.
    /// Returns `None` when it was already admitted or is no longer eligible for routing.
    pub async fn enqueue_channel_turn_once(
        &self,
        input: ChannelTurnInput<'_>,
    ) -> Result<Option<String>> {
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
        self.message_store
            .send_channel_once(
                input.inbound_id,
                input.channel_id,
                &conversation_id,
                &title,
                SendMessageOptions {
                    from: channel_sender(input.channel_id),
                    to: bot_id,
                    content: input.text.to_owned(),
                    state,
                    assignment_profile_id: Some(selected.profile_id),
                    assignment_model: Some(model),
                    root_chat_conversation_id: Some(conversation_id.clone()),
                    kind: Some("request".to_owned()),
                    hop_count: Some(0),
                    channel_card: Some(input.card.to_owned()),
                    ..Default::default()
                },
            )
            .await
    }
}
