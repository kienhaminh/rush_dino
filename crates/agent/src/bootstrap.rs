//! Fresh-workspace bootstrap: proactive opening welcome messages and ephemeral onboarding prompt.
use rushdino_common::{
    Result,
    models::{Message, Role},
};

use crate::{constants::BOOTSTRAP_MAX_USER_TURNS, memory::MemoryStore, session::SessionStore};

const BOOTSTRAP_PROMPT: &str = include_str!("prompts/bootstrap.md");
const GREET_PROMPT: &str = include_str!("prompts/greet.md");

const WELCOME_MSG_1_ID: &str = "bootstrap:welcome:1";
const WELCOME_MSG_2_ID: &str = "bootstrap:welcome:2";

fn welcome_messages(bot_name: &str) -> Vec<Message> {
    let name = match bot_name.trim() {
        "" => "Dino",
        trimmed => trimmed,
    };
    vec![
        Message::new(
            WELCOME_MSG_1_ID,
            Role::Assistant,
            format!("Hey, I'm {name}, your personal assistant."),
        ),
        Message::new(
            WELCOME_MSG_2_ID,
            Role::Assistant,
            "What should I call you, and what are you working on? Or just drop a task whenever you're ready.",
        ),
    ]
}

/// Seeds opening welcome messages when `session_id` has no messages yet and no shared user
/// profile exists in `memory`. Idempotent across restarts and skips post-onboarding resets.
pub async fn seed_if_fresh(
    store: &SessionStore,
    memory: &MemoryStore,
    session_id: &str,
    bot_id: &str,
    bot_name: &str,
) -> Result<bool> {
    if store.latest_seq(session_id).await?.is_some() {
        return Ok(false);
    }
    if memory.has_shared_profile().await? {
        return Ok(false);
    }
    let messages = welcome_messages(bot_name);
    store.append_for_bot(session_id, bot_id, &messages).await?;
    Ok(true)
}

/// Returns the ephemeral `[Bootstrap]` context block only while the workspace still lacks a
/// shared user `profile` rule and user turns remain within [`BOOTSTRAP_MAX_USER_TURNS`].
/// Automatically returns `None` once done so zero bootstrap tokens remain in the context window.
pub async fn context_if_needed(
    memory: &MemoryStore,
    history: &[Message],
) -> Result<Option<String>> {
    let user_turns = history.iter().filter(|m| m.role == Role::User).count();
    if user_turns == 0 || user_turns > BOOTSTRAP_MAX_USER_TURNS {
        return Ok(None);
    }
    if memory.has_shared_profile().await? {
        return Ok(None);
    }
    Ok(Some(format!("[Bootstrap]\n{}", BOOTSTRAP_PROMPT.trim())))
}

/// Returns the ephemeral `[Greeting]` prompt for a newly created custom bot's opening message.
pub fn greeting_context() -> String {
    format!("[Greeting]\n{}", GREET_PROMPT.trim())
}
