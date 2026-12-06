//! A teammate that was just created greets the operator first, in its own chat, without anyone
//! asking: the system queues one `greeting` inbox wake from `system:greeting` and the bot writes
//! the greeting itself. Its answer goes to the operator. Bots that already existed, Main, bots a
//! Space seeds as its starter team, and bots with their inbox turned off are never greeted.

use rushdino_common::Result;

use crate::{
    agent_manager::{AgentTemplate, MAIN_BOT_ID},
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
    "You were just added to the team, and the operator has not talked to you yet. RushDino woke \
     you so you can greet them first.\n\n\
     Introduce yourself to the operator in a few short sentences, in your own words: who you are \
     and what you can help them with, from your role and rules. Write in the language the \
     operator uses with the team. Your answer is shown to the operator in your chat with them. \
     Do not start any work, and do not message other bots."
        .to_owned()
}

/// Queues the greeting wake for a bot that was just created. Returns whether one was queued.
pub async fn queue(store: &AgentMessageStore, bot: &AgentTemplate) -> Result<bool> {
    if bot.name == MAIN_BOT_ID || !bot.inbox_enabled {
        return Ok(false);
    }
    store
        .send_structured(SendMessageOptions {
            from: GREETING_SENDER.to_owned(),
            to: bot.name.clone(),
            content: "Greet the operator.".to_owned(),
            state: AgentMessageState::Pending,
            kind: Some(GREETING_KIND.to_owned()),
            hop_count: Some(0),
            ..Default::default()
        })
        .await?;
    tracing::info!(bot = %bot.name, "queued a greeting from a new bot");
    Ok(true)
}

/// Queues the greeting and logs a failure instead of failing the creation that called it.
pub async fn queue_or_warn(store: &AgentMessageStore, bot: &AgentTemplate) {
    if let Err(error) = queue(store, bot).await {
        tracing::warn!(bot = %bot.name, %error, "could not queue a new bot's greeting");
    }
}
