//! How the work goes, for the panel and the icon: what is stuck, what waits for the operator, what
//! every bot is on, what was done a moment ago, and the whole of it in one sentence.

use chrono::{DateTime, Utc};

use super::model::{is_operators, main_agent, main_name};
use crate::models::spaces::{ago, tags_as_text};
use crate::models::{AgentSummary, ChatMessage, ChatRole};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::parse_operator_message;
use crate::views::chat::presence::{BotPresence, Work};
use crate::views::chat::roster::{clean_message_preview, split_bot_name_and_role};

/// Dino's id for faces and chats, whichever id the server gave it.
pub(crate) const DINO: &str = "main";

/// Where a line leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opens {
    Chat(String),
}

/// One thing that goes on, or does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub opens: Opens,
    /// The bot whose face it carries.
    pub bot: Option<String>,
    pub presence: BotPresence,
    pub title: String,
    /// The bot's name, unless it is the title.
    pub who: String,
    /// What the bot does, or what keeps the work.
    pub says: String,
    /// For how long, or how long ago.
    pub when: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Brief {
    /// Does not go on by itself.
    pub stuck: Vec<Line>,
    /// Requests to the operator. The panel shows them with their answers.
    pub asks: usize,
    /// Work left for the operator to look at.
    pub reviews: Vec<Line>,
    /// A line for each bot at work: Dino, then the one at it for longest.
    pub working: Vec<Line>,
    /// Tasks begun that no bot is on right now.
    pub waiting: Vec<Line>,
    /// The latest first.
    pub done: Vec<Line>,
    pub todo: usize,
    /// Bots with nothing begun.
    pub resting: Vec<String>,
}

impl Brief {
    pub fn needs_you(&self) -> usize {
        self.asks + self.reviews.len()
    }

    /// How many things the operator should look at.
    pub fn calls(&self) -> usize {
        self.stuck.len() + self.needs_you()
    }

    pub fn stuck_says(&self) -> Option<String> {
        match self.stuck.len() {
            0 => None,
            1 => Some("1 thing is stuck".to_owned()),
            n => Some(format!("{n} things are stuck")),
        }
    }

    pub fn needs_you_says(&self) -> Option<String> {
        match self.needs_you() {
            0 => None,
            1 => Some("1 thing needs you".to_owned()),
            n => Some(format!("{n} things need you")),
        }
    }

    pub fn working_says(&self, dino: &str) -> Option<String> {
        match &self.working[..] {
            [] => None,
            [only] if only.bot.as_deref() == Some(DINO) => Some(format!("{dino} is working")),
            [_] => Some("1 bot is working".to_owned()),
            bots => Some(format!("{} bots are working", bots.len())),
        }
    }

    /// What matters most, and in fewer words what else there is.
    pub fn headline(&self, dino: &str) -> (String, String) {
        let (needs, working) = (self.needs_you(), self.working.len());
        let mut rest: Vec<String> = Vec::new();
        let first = if let Some(stuck) = self.stuck_says() {
            rest.extend((needs > 0).then(|| match needs {
                1 => "1 needs you".to_owned(),
                n => format!("{n} need you"),
            }));
            rest.extend((working > 0).then(|| format!("{working} working")));
            stuck
        } else if let Some(needs) = self.needs_you_says() {
            rest.extend((working > 0).then(|| format!("{working} working")));
            rest.push("nothing is stuck".to_owned());
            needs
        } else if let Some(working) = self.working_says(dino) {
            rest.push("nothing is stuck".to_owned());
            working
        } else if !self.waiting.is_empty() {
            rest.push(format!("{} waiting", self.waiting.len()));
            "No bot is working".to_owned()
        } else if self.resting.len() > 1 {
            "All bots are resting".to_owned()
        } else {
            format!("{dino} is resting")
        };
        if self.todo > 0 {
            rest.push(format!("{} to do", self.todo));
        }
        (first, sentence(&rest.join(", ")))
    }
}

/// With a capital at the start.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

pub(crate) fn bot_name(agent: &AgentSummary) -> String {
    split_bot_name_and_role(&agent.name, agent.team_role.as_deref(), agent.is_main()).0
}

pub(crate) fn brief(state: &AppState, now: DateTime<Utc>) -> Brief {
    let mut brief = Brief {
        asks: state.needs_you.len(),
        ..Brief::default()
    };
    if !state.agents_loaded {
        // Without the bots every task looks as if nobody were on it.
        return brief;
    }
    // What a bot asks stands under "Needs you" already.
    let asks = |agent: &AgentSummary| {
        state
            .needs_you
            .iter()
            .any(|request| agent.matches_id(request.agent_id.as_deref().unwrap_or(DINO)))
    };

    let dino = main_agent(state);
    let presence = BotPresence::of_main(state, dino);
    if presence.is_busy() || just_asked(state) {
        brief.working.push(dinos_line(state, now));
    } else if presence == BotPresence::Blocked {
        brief.stuck.push(dinos_failure(state));
    } else if dino.is_some() && !presence.needs_you() {
        brief.resting.push(DINO.to_owned());
    }

    let mut peers: Vec<&AgentSummary> = state.agents.iter().filter(|a| !a.is_main()).collect();
    // Lines do not change places while the bots work.
    peers.sort_by_key(|agent| started(state, agent).map_or((1, ""), |at| (0, at)));
    for agent in peers {
        let presence = BotPresence::of_peer(agent, false);
        if presence == BotPresence::Idle {
            brief.resting.push(agent.id.clone());
            continue;
        }
        if presence.needs_you() && asks(agent) {
            continue;
        }
        let mut line = Line {
            opens: Opens::Chat(agent.id.clone()),
            bot: Some(agent.id.clone()),
            presence,
            title: bot_name(agent),
            who: String::new(),
            says: String::new(),
            when: String::new(),
        };
        if let Some(title) = errand(agent) {
            line.who = std::mem::replace(&mut line.title, title);
        }
        if presence.is_busy() {
            line.says = presence.status_line_with_work(
                agent.current_step.as_deref(),
                Work::default(),
                Some(agent),
            );
            line.when = started(state, agent).map_or_else(String::new, |at| ago(at, now));
            brief.working.push(line);
        } else if presence == BotPresence::Blocked {
            line.says = paused_because(agent);
            brief.stuck.push(line);
        } else {
            line.says = presence.status_line(None);
            brief.reviews.push(line);
        }
    }
    brief
}

/// When the turn a bot is on began, as far as the server says.
fn started<'a>(state: &'a AppState, agent: &AgentSummary) -> Option<&'a str> {
    state
        .runs_since
        .get(&format!("agent:{}", agent.id))
        .map(String::as_str)
}

/// The first words of what set a bot to work. The server puts the bot's id before them.
fn turn_words(agent: &AgentSummary) -> Option<&str> {
    let words = agent.active_task.as_deref()?.trim();
    let words = words
        .strip_prefix(agent.id.as_str())
        .and_then(|words| words.strip_prefix(": "))
        .unwrap_or(words);
    (!words.is_empty()).then_some(words)
}

/// What a bot does right now, in the words of whoever asked. Words between brackets are the
/// server's own.
fn errand(agent: &AgentSummary) -> Option<String> {
    if agent.mood == crate::models::AgentMood::Blocked {
        return None;
    }
    clean_message_preview(turn_words(agent).filter(|words| !words.starts_with('['))?)
}

fn paused_because(agent: &AgentSummary) -> String {
    match agent.active_task.as_deref() {
        Some("auto_paused_failures") => "Paused after failing several times in a row",
        Some("auto_paused_boundary") => "Paused after the sandbox refused it three times",
        _ => "Needs you to continue",
    }
    .to_owned()
}

/// The operator's words that Dino is on, unless a bot or the app set it to work.
fn asked(state: &AppState) -> Option<&ChatMessage> {
    state
        .messages
        .iter()
        .rfind(|message| message.role == ChatRole::User)
        .filter(|message| is_operators(message))
}

/// Sent a moment ago; the server has yet to say that Dino began.
fn just_asked(state: &AppState) -> bool {
    asked(state).is_some_and(|message| message.id.starts_with("optimistic-"))
}

fn dinos(state: &AppState, presence: BotPresence) -> Line {
    let name = main_name(state);
    let words = asked(state).and_then(|message| {
        clean_message_preview(&parse_operator_message(&tags_as_text(&message.content)).text)
    });
    let (title, who) = match words {
        Some(words) => (words, name),
        None => (name, String::new()),
    };
    Line {
        opens: Opens::Chat(DINO.to_owned()),
        bot: Some(DINO.to_owned()),
        presence,
        title,
        who,
        says: String::new(),
        when: String::new(),
    }
}

fn dinos_line(state: &AppState, now: DateTime<Utc>) -> Line {
    let agent = main_agent(state);
    let presence = match BotPresence::of_main(state, agent) {
        presence if presence.is_busy() => presence,
        _ => BotPresence::Thinking,
    };
    let step = state
        .conversation_state
        .as_ref()
        .and_then(|state| state.active_run.as_ref())
        .and_then(|run| run.current_step());
    let mut line = dinos(state, presence);
    line.says = presence.status_line_with_work(step, Work::main(state), agent);
    line.when = asked(state)
        .and_then(|message| message.created_at.as_deref())
        .map_or_else(String::new, |at| ago(at, now));
    line
}

fn dinos_failure(state: &AppState) -> Line {
    let error = state
        .conversation_state
        .as_ref()
        .and_then(|state| state.active_run.as_ref())
        .and_then(|run| run.error.as_deref())
        .map(str::trim)
        .filter(|error| !error.is_empty());
    let mut line = dinos(state, BotPresence::Blocked);
    line.says = error.map_or_else(|| "The run failed".to_owned(), theme::plain_reason);
    line
}

#[cfg(test)]
#[path = "brief_tests.rs"]
mod tests;
