//! What the menu bar says, worked out from the app's state alone: how the icon looks, which bots
//! are at work, and the last words between the operator and Dino.

use chrono::{DateTime, Utc};

use crate::models::{AgentSummary, ChatMessage, ChatRole, turn_senders};
use crate::state::AppState;
use crate::views::chat::presence::BotPresence;
use crate::views::chat::renderable_message_markdown;

/// How long a bot that finished keeps its row before it joins the resting ones.
const JUST_FINISHED_MINUTES: i64 = 30;
/// Dino's newest replies the panel shows; the ones before them are in the chat.
const SHOWN_REPLIES: usize = 3;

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
    /// How many things wait for the operator, set beside the icon.
    pub waiting: usize,
    pub says: String,
}

/// A bot that is at work, or stopped until the operator helps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Busy {
    pub id: String,
    pub presence: BotPresence,
}

/// Dino's team as the panel lists it. Dino leads the panel and is not in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Team {
    /// Those that need the operator, then those at work.
    pub busy: Vec<Busy>,
    /// Done a moment ago, the latest first, with when.
    pub finished: Vec<(String, String)>,
    pub resting: Vec<String>,
}

impl Team {
    pub fn is_empty(&self) -> bool {
        self.busy.is_empty() && self.finished.is_empty() && self.resting.is_empty()
    }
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

pub(crate) fn team(state: &AppState, now: DateTime<Utc>) -> Team {
    // What a bot asks stands under "Needs you"; its row here would say it twice.
    let asks = |agent: &AgentSummary| {
        state.needs_you.iter().any(|request| {
            request
                .agent_id
                .as_deref()
                .is_some_and(|id| agent.matches_id(id))
        })
    };
    let mut team = Team::default();
    let mut finished: Vec<(DateTime<Utc>, String)> = Vec::new();
    for agent in state.agents.iter().filter(|agent| !agent.is_main()) {
        let presence = BotPresence::of_peer(agent, false);
        if presence.needs_you() && asks(agent) {
            continue;
        }
        if presence != BotPresence::Idle {
            team.busy.push(Busy {
                id: agent.id.clone(),
                presence,
            });
        } else if let Some(at) = finished_lately(agent, now) {
            finished.push((at, agent.id.clone()));
        } else {
            team.resting.push(agent.id.clone());
        }
    }
    team.busy.sort_by_key(|bot| !bot.presence.needs_you());
    finished.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    team.finished = finished
        .into_iter()
        .map(|(at, id)| (id, finished_when((now - at).num_minutes())))
        .collect();
    team
}

fn finished_lately(agent: &AgentSummary, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(agent.last_completed_at.as_deref()?)
        .ok()?
        .with_timezone(&Utc);
    ((now - at).num_minutes() < JUST_FINISHED_MINUTES).then_some(at)
}

fn finished_when(minutes: i64) -> String {
    match minutes {
        ..=0 => "Finished just now".to_owned(),
        minutes => format!("Finished {minutes}m ago"),
    }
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
    let dino_works = BotPresence::of_main(state, main_agent(state)).is_busy();
    let others = state
        .agents
        .iter()
        .filter(|agent| !agent.is_main() && BotPresence::of_peer(agent, false).is_busy())
        .count();
    let waiting = state.needs_you.len();
    let at_work = match (dino_works, others) {
        (false, 0) => None,
        (true, 0) => Some(format!("{dino} is working")),
        (true, 1) => Some(format!("{dino} and 1 bot are working")),
        (true, n) => Some(format!("{dino} and {n} bots are working")),
        (false, 1) => Some("1 bot is working".to_owned()),
        (false, n) => Some(format!("{n} bots are working")),
    };
    let face = if at_work.is_some() {
        Face::Awake
    } else {
        Face::Asleep
    };
    let mut says: Vec<String> = Vec::new();
    match waiting {
        0 => {}
        1 => says.push("1 thing needs you".to_owned()),
        n => says.push(format!("{n} things need you")),
    }
    if unread {
        says.push(format!("New reply from {dino}"));
    }
    says.extend(at_work);
    if says.is_empty() {
        says.push("All bots are resting".to_owned());
    }
    Look {
        face,
        unread,
        waiting,
        says: says.join("\n"),
    }
}

/// The last thing the operator asked Dino and what Dino said since.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Exchange<'a> {
    /// What Dino had said before that, until the answer is there: the talk does not go empty, nor
    /// the panel small, for the moment in between.
    pub before: Option<&'a ChatMessage>,
    pub asked: Option<&'a ChatMessage>,
    pub replies: Vec<&'a ChatMessage>,
}

impl Exchange<'_> {
    pub fn is_empty(&self) -> bool {
        self.asked.is_none() && self.replies.is_empty()
    }
}

pub(crate) fn exchange(messages: &[ChatMessage]) -> Exchange<'_> {
    let asked = messages.iter().rposition(is_operators);
    let since = asked.map_or(0, |at| at + 1);
    let mut replies: Vec<&ChatMessage> = messages[since..]
        .iter()
        .rev()
        .filter(|message| is_reply(message))
        // With nothing asked in what is loaded, the newest reply alone says where things are.
        .take(if asked.is_some() { SHOWN_REPLIES } else { 1 })
        .collect();
    replies.reverse();
    Exchange {
        before: asked
            .filter(|_| replies.is_empty())
            .and_then(|at| messages[..at].iter().rfind(|message| is_reply(message))),
        asked: asked.map(|at| &messages[at]),
        replies,
    }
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
fn is_operators(message: &ChatMessage) -> bool {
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
