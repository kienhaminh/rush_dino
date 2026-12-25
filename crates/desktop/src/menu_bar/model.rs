//! What the menu bar says, worked out from the app's state alone: how the icon looks, and Dino's
//! last words to the operator.

use chrono::{DateTime, TimeDelta, Utc};

use super::brief::brief;
use crate::models::{AgentSummary, ChatMessage, ChatRole, turn_senders};
use crate::state::AppState;
use crate::views::chat::renderable_message_markdown;

/// How long the panel goes on showing a reply that the operator has seen.
const NEWS: TimeDelta = TimeDelta::minutes(30);

/// The face of the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// A bot is at work.
    Awake,
    /// Every bot rests.
    Asleep,
    /// No server to talk to.
    Away,
}

/// The icon as it should look now, and the same in words for its tooltip and for VoiceOver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub face: Face,
    /// Dino answered and nobody has looked yet.
    pub unread: bool,
    /// How many things are stuck or wait for the operator, set beside the icon.
    pub waiting: usize,
    pub says: String,
}

pub(crate) fn main_agent(state: &AppState) -> Option<&AgentSummary> {
    state.agents.iter().find(|agent| agent.is_main())
}

/// Dino's name, which the operator can change.
pub(crate) fn main_name(state: &AppState) -> String {
    main_agent(state)
        .map(|agent| agent.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or("Dino")
        .to_owned()
}

pub(crate) fn look(state: &AppState, unread: bool) -> Look {
    if !state.server_status.is_ready() || state.server_gated() {
        return Look {
            face: Face::Away,
            unread: false,
            waiting: 0,
            says: "RushDino is not connected".to_owned(),
        };
    }
    let dino = main_name(state);
    let brief = brief(state, Utc::now());
    let working = brief.working_says(&dino);
    let face = if working.is_some() {
        Face::Awake
    } else {
        Face::Asleep
    };
    let news = unread.then(|| format!("New reply from {dino}"));
    let says = [brief.stuck_says(), brief.needs_you_says(), news, working];
    let mut says: Vec<String> = says.into_iter().flatten().collect();
    if says.is_empty() {
        says.push("All bots are resting".to_owned());
    }
    Look {
        face,
        unread,
        waiting: brief.calls(),
        says: says.join("\n"),
    }
}

/// Dino's last words, while they are news: said since the operator last wrote, and either not seen
/// yet or a short while ago.
pub(crate) fn answer(
    messages: &[ChatMessage],
    unread: bool,
    now: DateTime<Utc>,
) -> Option<&ChatMessage> {
    let since = messages
        .iter()
        .rposition(is_operators)
        .map_or(0, |at| at + 1);
    let reply = messages[since..]
        .iter()
        .rfind(|message| is_reply(message))?;
    let said_at = reply
        .created_at
        .as_deref()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    let lately = said_at.is_some_and(|at| now - at.with_timezone(&Utc) < NEWS);
    (unread || lately).then_some(reply)
}

/// Dino's newest reply, to tell whether the operator has seen it.
pub(crate) fn newest_reply(messages: &[ChatMessage]) -> Option<&str> {
    messages
        .iter()
        .rev()
        .find(|message| is_reply(message))
        .map(|message| message.id.as_str())
}

/// The operator's own words, not a turn a bot or the app started.
pub(super) fn is_operators(message: &ChatMessage) -> bool {
    message.role == ChatRole::User && turn_senders(&message.content).is_none()
}

fn is_reply(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant
        && (!renderable_message_markdown(message).is_empty()
            || message
                .rich_content
                .as_ref()
                .is_some_and(|rich| !rich.ui_widgets().is_empty()))
}

/// Whether Dino has answered since the operator last looked at the chat.
#[derive(Debug, Default)]
pub(crate) struct Unread {
    /// The conversation, and the newest reply the operator has seen in it.
    seen: Option<(String, Option<String>)>,
    unread: bool,
}

impl Unread {
    pub fn get(&self) -> bool {
        self.unread
    }

    /// The chat as it stands now. `looking` is that the operator sees it: the panel is open, or
    /// the app shows Dino's chat in front. What was there when it loaded, or in a conversation
    /// just switched to, is not news. Returns whether a reply waits to be read.
    pub fn update(&mut self, conversation: &str, newest: Option<&str>, looking: bool) -> bool {
        let known = self
            .seen
            .as_ref()
            .filter(|(seen, _)| seen == conversation)
            .map(|(_, reply)| reply.as_deref());
        match known {
            Some(reply) if !looking && reply != newest && newest.is_some() => self.unread = true,
            Some(_) if !looking => {}
            _ => {
                self.seen = Some((conversation.to_owned(), newest.map(str::to_owned)));
                self.unread = false;
            }
        }
        self.unread
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
