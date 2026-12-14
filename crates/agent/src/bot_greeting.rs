//! A teammate that was just created greets the operator first, in its own chat, without anyone
//! asking: the system queues one `greeting` inbox wake from `system:greeting` and the bot writes
//! the greeting itself. Its answer goes to the operator. Bots that already existed, Main, bots
//! created with `greet: false`, and bots with their inbox turned off are never greeted.

use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
};

/// The inbox sender of a greeting wake.
pub const GREETING_SENDER: &str = "system:greeting";
/// The inbox message kind of a greeting wake.
pub const GREETING_KIND: &str = "greeting";

pub fn is_greeting_sender(sender: &str) -> bool {
    sender == GREETING_SENDER
}

/// Frames the bot's first turn: greet the operator, start no work.
pub fn turn_input() -> String {
    "You were just added to the team. Greet the operator briefly in their language in your own chat. \
     If you already have a role, introduce what you own without asking them to repeat it. Otherwise, \
     ask what they want you to take on first. Invite them to share any sources or decisions that \
     need approval as they come up. Do not invent responsibilities, start work or contact other bots."
        .to_owned()
}

/// Queues the greeting wake for a bot that was just created. Returns whether one was queued.
pub async fn queue(store: &AgentMessageStore, bot: &AgentTemplate) -> Result<bool> {
    if bot.is_main || !bot.inbox_enabled {
        return Ok(false);
    }
    store
        .send_structured(SendMessageOptions {
            from: GREETING_SENDER.to_owned(),
            to: bot.id.clone(),
            content: "Greet the operator.".to_owned(),
            state: AgentMessageState::Pending,
            kind: Some(GREETING_KIND.to_owned()),
            hop_count: Some(0),
            ..Default::default()
        })
        .await?;
    tracing::info!(bot = %bot.id, "queued a greeting from a new bot");
    Ok(true)
}

/// Queues the greeting and logs a failure instead of failing the creation that called it.
pub async fn queue_or_warn(store: &AgentMessageStore, bot: &AgentTemplate) {
    if let Err(error) = queue(store, bot).await {
        tracing::warn!(bot = %bot.id, %error, "could not queue a new bot's greeting");
    }
}
