//! How the work goes, for the panel and the icon: what is stuck, what waits for the operator, what
//! every bot is on, what was done a moment ago, and the whole of it in one sentence.

use std::cmp::Reverse;

use chrono::{DateTime, TimeDelta, Utc};

use super::model::{is_operators, main_agent, main_name};
use crate::models::spaces::{ago, tags_as_text};
use crate::models::{AgentSummary, BotTask, ChatMessage, ChatRole, board_agent_name};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::parse_operator_message;
use crate::views::chat::presence::{BotPresence, Work};
use crate::views::chat::roster::{clean_message_preview, split_bot_name_and_role};

/// Dino's id for faces and chats, whichever id the server gave it.
pub(crate) const DINO: &str = "main";
/// A task in progress whose bot rests this long was left; before that the bot may only be between
/// two turns.
const LEFT: TimeDelta = TimeDelta::hours(1);
/// Tasks done within this time are still news.
const NEWS: TimeDelta = TimeDelta::hours(8);
/// How the server hands a bot its task (`team_board::task_brief`).
const BOARD_TASK: &str = "[Board task: ";

/// Where a line leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opens {
    Task(String),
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

fn face(agent: &AgentSummary) -> String {
    if agent.is_main() {
        DINO.to_owned()
    } else {
        agent.id.clone()
    }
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
    // Tasks that have their line in the one of their bot.
    let mut told: Vec<&str> = Vec::new();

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
        let task = task_of(state, agent);
        told.extend(task.map(|task| task.id.as_str()));
        let mut line = Line {
            opens: Opens::Chat(agent.id.clone()),
            bot: Some(agent.id.clone()),
            presence,
            title: bot_name(agent),
            who: String::new(),
            says: String::new(),
            when: String::new(),
        };
        if let Some(title) = task
            .map(|task| task.title.clone())
            .or_else(|| errand(agent))
        {
            line.who = std::mem::replace(&mut line.title, title);
        }
        if presence.is_busy() {
            if let Some(task) = task {
                line.opens = Opens::Task(task.id.clone());
            }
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

    let mut tasks: Vec<&BotTask> = state
        .bot_tasks
        .iter()
        .filter(|task| task.archived_at.is_none() && !told.contains(&task.id.as_str()))
        .collect();
    tasks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut done: Vec<(DateTime<Utc>, Line)> = Vec::new();
    for task in tasks {
        match task.board_stage() {
            "todo" => brief.todo += 1,
            "needs_you" => brief.reviews.push(review(state, task, now)),
            "in_progress" => {
                let (line, stuck) = begun(state, task, now);
                if stuck {
                    brief.stuck.push(line);
                } else {
                    brief.waiting.push(line);
                }
            }
            "completed" => {
                let at = task.completed_at.as_deref().unwrap_or(&task.updated_at);
                if let Some(when) = time(at).filter(|when| now - *when < NEWS) {
                    done.push((when, task_line(state, task, String::new(), ago(at, now))));
                }
            }
            _ => {}
        }
    }
    done.sort_by_key(|(at, _)| Reverse(*at));
    brief.done = done.into_iter().map(|(_, line)| line).collect();
    let begun: Vec<&Line> = brief.stuck.iter().chain(&brief.waiting).collect();
    brief
        .resting
        .retain(|bot| !begun.iter().any(|line| line.bot.as_ref() == Some(bot)));
    brief
}

fn time(at: &str) -> Option<DateTime<Utc>> {
    Some(DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc))
}

fn agent_of<'a>(state: &'a AppState, id: &str) -> Option<&'a AgentSummary> {
    state.agents.iter().find(|agent| agent.matches_id(id))
}

fn assignee<'a>(state: &'a AppState, task: &BotTask) -> Option<&'a AgentSummary> {
    agent_of(state, crate::models::board_assignee(task)?)
}

/// When the turn a bot is on began, as far as the server says.
fn started<'a>(state: &'a AppState, agent: &AgentSummary) -> Option<&'a str> {
    state
        .runs_since
        .get(&format!("agent:{}", agent.id))
        .map(String::as_str)
}

/// The Board task a bot is on: the one it was handed for this turn, else the one it touched last.
fn task_of<'a>(state: &'a AppState, agent: &AgentSummary) -> Option<&'a BotTask> {
    let mut begun: Vec<&BotTask> = state
        .bot_tasks
        .iter()
        .filter(|task| {
            task.board_stage() == "in_progress"
                && task.archived_at.is_none()
                && task.active_wait().is_none()
                && assignee(state, task).is_some_and(|owner| owner.id == agent.id)
        })
        .collect();
    begun.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let handed = turn_words(agent).and_then(|words| words.strip_prefix(BOARD_TASK));
    handed
        .map(|title| title.trim_end_matches(['.', ']']))
        .filter(|title| !title.is_empty())
        .and_then(|title| begun.iter().find(|task| task.title.starts_with(title)))
        .or_else(|| begun.first())
        .copied()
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

/// What a bot does without a task on the Board, in the words of whoever asked. Words between
/// brackets are the server's own.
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

fn short_name(state: &AppState, id: &str) -> String {
    match agent_of(state, id) {
        Some(agent) => bot_name(agent),
        None if id == "operator" => "you".to_owned(),
        None => board_agent_name(id, &state.agents),
    }
}

fn task_line(state: &AppState, task: &BotTask, says: String, when: String) -> Line {
    let agent = assignee(state, task);
    Line {
        opens: Opens::Task(task.id.clone()),
        bot: agent.map(face),
        presence: BotPresence::Idle,
        title: task.title.trim().to_owned(),
        who: agent.map(bot_name).unwrap_or_default(),
        says,
        when,
    }
}

fn review(state: &AppState, task: &BotTask, now: DateTime<Utc>) -> Line {
    let reason = task.active_wait().map_or("", |wait| wait.reason.trim());
    let says = match reason {
        "" if task.needs_operator_reply => "Waiting for your reply",
        "" => "Waiting for you to check it",
        reason => reason,
    };
    task_line(state, task, says.to_owned(), ago(&task.updated_at, now))
}

/// A task in progress that no bot is on right now, and whether it is stuck.
fn begun(state: &AppState, task: &BotTask, now: DateTime<Utc>) -> (Line, bool) {
    if let Some(wait) = task.active_wait() {
        let mut says = format!("Waiting for {}", short_name(state, &wait.waiting_for));
        if !wait.reason.trim().is_empty() {
            says = format!("{says}: {}", wait.reason.trim());
        }
        let overdue = wait.state == "overdue";
        let when = if overdue {
            let due = wait.due_at.as_deref().and_then(time);
            due.map_or_else(|| "Late".to_owned(), |due| late(now - due))
        } else {
            ago(&task.updated_at, now)
        };
        return (task_line(state, task, says, when), overdue);
    }
    let parts = state
        .bot_tasks
        .iter()
        .filter(|part| part.parent_id.as_deref() == Some(&task.id) && part.status != "completed")
        .count();
    if parts > 0 {
        let says = match parts {
            1 => "Waiting for 1 part of it".to_owned(),
            n => format!("Waiting for {n} parts of it"),
        };
        return (
            task_line(state, task, says, ago(&task.updated_at, now)),
            false,
        );
    }
    let Some(agent) = assignee(state, task) else {
        let says = "No bot is on it".to_owned();
        return (
            task_line(state, task, says, ago(&task.updated_at, now)),
            true,
        );
    };
    // The bot's last turn ended later than the task's last change when the bot forgot to say how
    // it went.
    let quiet = [
        Some(task.updated_at.as_str()),
        agent.last_completed_at.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter_map(time)
    .max();
    let occupied = agent.pending_inbox_count > 0
        || if agent.is_main() {
            BotPresence::of_main(state, Some(agent)) != BotPresence::Idle
        } else {
            BotPresence::of_peer(agent, false) != BotPresence::Idle
        };
    let left = !occupied && quiet.is_some_and(|quiet| now - quiet >= LEFT);
    let says = if left {
        "Stopped before it was done"
    } else {
        "Not on it right now"
    };
    let when = quiet.map_or_else(String::new, |at| ago(&at.to_rfc3339(), now));
    (task_line(state, task, says.to_owned(), when), left)
}

fn late(by: TimeDelta) -> String {
    match by.num_minutes() {
        ..=0 => "Late".to_owned(),
        minutes @ 1..60 => format!("{minutes}m late"),
        minutes @ 60..1_440 => format!("{}h late", minutes / 60),
        minutes => format!("{}d late", minutes / 1_440),
    }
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
