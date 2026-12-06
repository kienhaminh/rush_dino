//! A file window's team thread: the operator's messages and Dino's replies from the file's
//! conversation, the team posts bots sent each other, work items and open questions.

use std::collections::{BTreeMap, HashMap};

use super::spaces::TeamPost;
use super::{BotTask, ChatMessage, ChatRole, ConversationState, ConversationUpdates};

/// The dot beside a session: none while idle; blue while the team works, amber when it waits
/// on the operator, green when done, red when blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Idle,
    Running,
    Waiting,
    Done,
    Failed,
}

pub fn status_tone(status: &str) -> StatusTone {
    match status {
        "analyzing" | "planning" | "building" | "reviewing" => StatusTone::Running,
        "waiting_user" => StatusTone::Waiting,
        "done" => StatusTone::Done,
        "blocked" => StatusTone::Failed,
        _ => StatusTone::Idle,
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "intake" => "Intake",
        "analyzing" => "Analyzing",
        "planning" => "Planning",
        "building" => "Building",
        "reviewing" => "Reviewing",
        "waiting_user" => "Waiting on you",
        "done" => "Done",
        "blocked" => "Blocked",
        _ => "Idle",
    }
}


/// Whether a turn is still running: the conversation's active run, else `fallback` (the run
/// state the Space row last saw).
pub fn turn_active(state: Option<&ConversationState>, fallback: Option<&str>) -> bool {
    let live = state
        .and_then(|s| s.active_run.as_ref())
        .map(|run| run.state.clone())
        .or_else(|| fallback.map(str::to_owned));
    live.is_some_and(|state| {
        !matches!(
            state.to_ascii_lowercase().as_str(),
            "completed" | "failed" | "cancelled"
        )
    })
}


/// What the operator typed: a file message without the header the server adds for Main
/// (`[Space: … | File: …]` and a blank line).
pub fn operator_text(content: &str) -> &str {
    if let Some(rest) = content.strip_prefix("[Space: ")
        && let Some(end) = rest.find(']')
        && !rest[..end].contains('\n')
        && let Some(body) = rest[end + 1..].strip_prefix("\n\n")
    {
        return body;
    }
    content
}

/// Display name for a bot id, Dino and the operator included.
pub fn bot_name(id: &str, names: &HashMap<String, String>) -> String {
    match id {
        "main" => "Dino".to_owned(),
        "operator" | "user" => "You".to_owned(),
        _ => names.get(id).cloned().unwrap_or_else(|| id.to_owned()),
    }
}

/// The thread's chat messages, kept by id and replaced in place by each update.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadMessages {
    pub conversation_id: String,
    pub cursor: Option<String>,
    pub state: Option<ConversationState>,
    pub by_id: BTreeMap<String, ChatMessage>,
}

impl ThreadMessages {
    pub fn new(conversation_id: &str) -> Self {
        Self {
            conversation_id: conversation_id.to_owned(),
            ..Self::default()
        }
    }

    /// Applies a snapshot (replacing everything) or a delta (upserts and removals).
    pub fn apply(&mut self, updates: ConversationUpdates) {
        match updates {
            ConversationUpdates::Snapshot { cursor, messages, state, .. } => {
                self.by_id = messages
                    .into_iter()
                    .map(|m| (m.message.id.clone(), m.message))
                    .collect();
                self.cursor = Some(cursor);
                self.state = state;
            }
            ConversationUpdates::Delta {
                cursor,
                upserts,
                removed_message_ids,
                state,
                ..
            } => {
                for m in upserts {
                    self.by_id.insert(m.message.id.clone(), m.message);
                }
                for id in removed_message_ids {
                    self.by_id.remove(&id);
                }
                self.cursor = Some(cursor);
                if state.is_some() {
                    self.state = state;
                }
            }
        }
    }

    /// The operator's and Dino's visible messages (tool and system turns are steps, not outcomes).
    pub fn chat(&self) -> Vec<&ChatMessage> {
        self.by_id
            .values()
            .filter(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant))
            .filter(|m| !m.content.trim().is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimelineEntry {
    Chat(ChatMessage),
    /// A team post with its number among the thread's posts (`#1`, `#2`, …).
    Post(TeamPost, usize),
}

impl TimelineEntry {
    fn created_at(&self) -> &str {
        match self {
            Self::Chat(m) => m.created_at.as_deref().unwrap_or(""),
            Self::Post(m, _) => &m.created_at,
        }
    }
}

/// Chat and team posts in time order, posts numbered in their own order.
pub fn timeline(chat: &[&ChatMessage], posts: &[TeamPost]) -> Vec<TimelineEntry> {
    let mut sorted_posts = posts.to_vec();
    sorted_posts.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let mut entries: Vec<TimelineEntry> = chat
        .iter()
        .map(|m| TimelineEntry::Chat((*m).clone()))
        .chain(
            sorted_posts
                .into_iter()
                .enumerate()
                .map(|(i, p)| TimelineEntry::Post(p, i + 1)),
        )
        .collect();
    entries.sort_by(|a, b| a.created_at().cmp(b.created_at()));
    entries
}


pub fn work_items_done(tasks: &[BotTask]) -> usize {
    tasks.iter().filter(|t| t.status == "done").count()
}


/// "14:02" today, "26 Nov 14:02" another day, in local time; the raw value when it does not parse.
pub fn clock_time(iso: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return iso.to_owned();
    };
    let local = parsed.with_timezone(&chrono::Local);
    if local.date_naive() == now.date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%-d %b %H:%M").to_string()
    }
}

// --- Open questions ---

/// How the thread answers one of Dino's open questions.
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionShape {
    /// One choice among options; each click answers.
    Choice { name: String, multi: bool, options: Vec<(String, String)> },
    /// One typed answer for the first field.
    Text { name: String, label: String },
}

pub fn question_shape(request: &super::InputRequest) -> QuestionShape {
    use super::InputFieldType as T;
    let field = request.payload.spec.fields.first();
    match field {
        Some(f) if matches!(f.field_type, T::Select | T::Multiselect | T::Radio) && !f.options.is_empty() => {
            QuestionShape::Choice {
                name: f.name.clone(),
                multi: f.field_type == T::Multiselect,
                options: f.options.iter().map(|o| (o.label.clone(), o.value.clone())).collect(),
            }
        }
        Some(f) => QuestionShape::Text { name: f.name.clone(), label: f.label.clone() },
        None => QuestionShape::Text { name: "answer".to_owned(), label: String::new() },
    }
}

/// The values submitted for an answer, keyed by the field's name.
pub fn question_values(request: &super::InputRequest, answer: &str) -> serde_json::Value {
    match question_shape(request) {
        QuestionShape::Choice { name, multi: true, .. } => serde_json::json!({ name: [answer] }),
        QuestionShape::Choice { name, .. } | QuestionShape::Text { name, .. } => {
            serde_json::json!({ name: answer })
        }
    }
}


#[cfg(test)]
#[path = "team_thread_tests.rs"]
mod tests;
