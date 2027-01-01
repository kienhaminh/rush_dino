use std::collections::HashSet;

use chrono::{DateTime, Local, NaiveDate};
use gpui::SharedString;
use serde_json::Value;

use crate::models::{
    AgentSummary, ChatMessage, ChatRole, ConversationSummary, InputFieldSpec, InputRequestSpec,
    OUTSIDE_CHAT_PREFIX, TeamMessage,
};

pub const INITIAL_VISIBLE_TURNS: usize = 60;
pub const OLDER_TURNS_PAGE_SIZE: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolActivityItem {
    pub name: String,
    pub detail: String,
    pub is_result: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentTurn {
    pub id: String,
    pub created_at: Option<String>,
    pub replied_at: Option<String>,
    pub message_ids: Vec<String>,
    pub replies: Vec<ChatMessage>,
    pub reply_markdowns: Vec<SharedString>,
    pub combined_text_len: usize,
    pub thinking: Vec<String>,
    pub tool_activities: Vec<ToolActivityItem>,
    pub step_count: usize,
    pub trace_id: Option<String>,
}

impl AgentTurn {
    pub fn has_reply_text(&self) -> bool {
        !self.replies.is_empty()
    }

    pub fn combined_text_len(&self) -> usize {
        self.combined_text_len
    }

    #[cfg(test)]
    pub fn combined_text(&self) -> String {
        if !self.reply_markdowns.is_empty() {
            return self
                .reply_markdowns
                .iter()
                .map(|s| s.as_ref())
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        self.replies
            .iter()
            .map(renderable_message_markdown)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptTurn {
    User(ChatMessage),
    Agent(AgentTurn),
}

impl TranscriptTurn {
    pub fn id(&self) -> &str {
        match self {
            Self::User(msg) => &msg.id,
            Self::Agent(turn) => &turn.id,
        }
    }

    pub fn created_at(&self) -> Option<&str> {
        match self {
            Self::User(msg) => msg.created_at.as_deref(),
            Self::Agent(turn) => turn.created_at.as_deref(),
        }
    }
}

/// Groups consecutive non-user messages between operator messages into one `AgentTurn`.
pub fn group_messages_into_turns(messages: &[ChatMessage]) -> Vec<TranscriptTurn> {
    let mut result = Vec::new();
    let mut current_agent: Option<AgentTurn> = None;

    for (index, message) in messages.iter().enumerate() {
        if message.role == ChatRole::User {
            if let Some(turn) = current_agent.take() {
                result.push(TranscriptTurn::Agent(turn));
            }
            result.push(TranscriptTurn::User(message.clone()));
            continue;
        }

        let fallback_id = if message.id.is_empty() {
            format!("turn-{index}")
        } else {
            message.id.clone()
        };

        let turn = current_agent.get_or_insert_with(|| AgentTurn {
            id: fallback_id,
            created_at: message.created_at.clone(),
            replied_at: None,
            message_ids: Vec::new(),
            replies: Vec::new(),
            reply_markdowns: Vec::new(),
            combined_text_len: 0,
            thinking: Vec::new(),
            tool_activities: Vec::new(),
            step_count: 0,
            trace_id: None,
        });

        if !message.id.is_empty() {
            turn.message_ids.push(message.id.clone());
        }
        if message.created_at.is_some() {
            turn.replied_at = message.created_at.clone();
        }
        if turn.trace_id.is_none() {
            turn.trace_id = message.trace_id.clone();
        }

        if let Some(thinking) = message.thinking.as_deref() {
            let trimmed = thinking.trim();
            if !trimmed.is_empty() {
                turn.thinking.push(trimmed.to_owned());
            }
        }

        if let Some(calls) = &message.tool_calls {
            for call in calls {
                turn.tool_activities.push(ToolActivityItem {
                    name: call.name.clone(),
                    detail: String::new(),
                    is_result: false,
                });
            }
        }

        if message.role == ChatRole::Tool {
            turn.step_count += 1;
            if has_renderable_content(message) {
                turn.tool_activities.push(ToolActivityItem {
                    name: "Tool output".to_owned(),
                    detail: String::new(),
                    is_result: true,
                });
            }
        } else {
            let markdown = renderable_message_markdown(message);
            if !markdown.is_empty() {
                if !turn.reply_markdowns.is_empty() {
                    turn.combined_text_len += 2; // "\n\n"
                }
                turn.combined_text_len += markdown.len();
                turn.reply_markdowns.push(SharedString::from(markdown));
                turn.replies.push(message.clone());
            }
        }
    }

    if let Some(turn) = current_agent {
        result.push(TranscriptTurn::Agent(turn));
    }

    result
}

/// Returns `(hidden_count, visible_slice)` for transcript windowing.
pub fn paginate_turns(
    turns: &[TranscriptTurn],
    visible_limit: usize,
) -> (usize, &[TranscriptTurn]) {
    if turns.len() <= visible_limit {
        (0, turns)
    } else {
        let start = turns.len() - visible_limit;
        (start, &turns[start..])
    }
}

fn has_renderable_content(message: &ChatMessage) -> bool {
    if !message.content.trim().is_empty() {
        return true;
    }
    if let Some(rich) = &message.rich_content {
        if !rich.fallback_text.trim().is_empty() {
            return true;
        }
        if !rich.blocks.is_empty() {
            return !renderable_message_markdown(message).is_empty();
        }
    }
    false
}

/// Resolves Markdown/text content for a chat message, falling back cleanly when rich content or
/// plain content is empty.
pub fn renderable_message_markdown(message: &ChatMessage) -> String {
    let raw = message.display_content();
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    if let Some(rich) = &message.rich_content {
        let fallback = rich.fallback_text.trim();
        if !fallback.is_empty() {
            return fallback.to_owned();
        }
    }
    message.content.trim().to_owned()
}

pub fn filter_conversations<'a>(
    conversations: &'a [ConversationSummary],
    query: &str,
) -> Vec<&'a ConversationSummary> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return conversations.iter().collect();
    }
    conversations
        .iter()
        .filter(|conv| {
            conv.display_title().to_ascii_lowercase().contains(&needle)
                || conv.id.to_ascii_lowercase().contains(&needle)
                || conv.source.to_ascii_lowercase().contains(&needle)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotOption {
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_main: bool,
}

pub fn build_bot_options(agents: &[AgentSummary]) -> Vec<BotOption> {
    let main_agent = agents.iter().find(|a| a.is_main());
    let mut options = vec![BotOption {
        id: "main".to_owned(),
        name: main_agent
            .map(|a| a.name.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or("Dino")
            .to_owned(),
        description: main_agent
            .map(|a| a.description.trim())
            .filter(|d| !d.is_empty())
            .unwrap_or("Primary RushDino assistant")
            .to_owned(),
        is_main: true,
    }];

    let mut peers: Vec<&AgentSummary> = agents.iter().filter(|a| !a.is_main()).collect();
    peers.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    for agent in peers {
        let name = if agent.name.trim().is_empty() {
            agent.id.clone()
        } else {
            agent.name.clone()
        };
        options.push(BotOption {
            id: agent.id.clone(),
            name,
            description: agent.description.clone(),
            is_main: false,
        });
    }

    options
}

pub fn active_bot_option(options: &[BotOption], active_bot_id: Option<&str>) -> BotOption {
    let id = active_bot_id.unwrap_or("main");
    options
        .iter()
        .find(|bot| bot.id == id)
        .cloned()
        .unwrap_or_else(|| BotOption {
            // The selected chat survives a cold offline start, before its roster arrives.
            id: id.to_owned(),
            name: id.to_owned(),
            description: String::new(),
            is_main: id == "main",
        })
}

pub fn format_day_label_with_today(timestamp: Option<&str>, today: NaiveDate) -> Option<String> {
    let ts = timestamp?.trim();
    if ts.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_rfc3339(ts).ok()?;
    let local_date = dt.with_timezone(&Local).date_naive();
    if local_date == today {
        Some("Today".to_owned())
    } else if local_date.succ_opt() == Some(today) {
        Some("Yesterday".to_owned())
    } else {
        Some(local_date.format("%-d %b").to_string())
    }
}

/// The one field a question asks: its choices, or none when the person answers in the chat.
/// `None` for a spec of several fields, which only an older server sends.
pub fn question_field(spec: &InputRequestSpec) -> Option<&InputFieldSpec> {
    match spec.fields.as_slice() {
        [field] => Some(field),
        _ => None,
    }
}

/// The answer for the choices ticked on a pick-any question, in the order the question lists
/// them.
pub fn ticked_answer(field: &InputFieldSpec, ticked: &HashSet<String>) -> Value {
    Value::Array(
        field
            .options
            .iter()
            .filter(|option| ticked.contains(&option.value))
            .map(|option| Value::String(option.value.clone()))
            .collect(),
    )
}

pub fn is_human(actor: &str) -> bool {
    matches!(actor, "operator" | "user")
}

/// A wake the system queued for a bot (`system:greeting`, `system:process`), or
/// a deliverable sent back to a system wake: direct chats show user-facing messages, never
/// system wakes.
pub fn is_system_wake(item: &TeamMessage) -> bool {
    item.from_agent.starts_with("system:") || item.to_agent.starts_with("system:")
}

/// Whether a message went to or came from an outside chat (`channel:<id>`, a Telegram group or
/// topic): a bot's answer there or a message from there. The Channels page covers those chats, so
/// a bot's own conversation shows neither, and an outside chat is never named as a bot.
pub fn involves_outside_chat(item: &TeamMessage) -> bool {
    is_outside_chat(&item.from_agent) || is_outside_chat(&item.to_agent)
}

fn is_outside_chat(actor: &str) -> bool {
    actor.starts_with(OUTSIDE_CHAT_PREFIX)
}

/// Whether a message shows in a peer bot's own conversation.
pub fn shows_in_peer_chat(item: &TeamMessage) -> bool {
    !is_system_wake(item) && !involves_outside_chat(item)
}

pub fn visible_peer_chat_messages(messages: &[TeamMessage]) -> Vec<&TeamMessage> {
    messages
        .iter()
        .filter(|item| shows_in_peer_chat(item))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InputFieldOption, InputFieldType};

    fn spec(fields: Vec<InputFieldSpec>) -> InputRequestSpec {
        InputRequestSpec {
            kind: "question".to_owned(),
            version: 1,
            columns: 1,
            sections: Vec::new(),
            title: "Pick one".to_owned(),
            description: None,
            submit_label: None,
            cancel_label: None,
            fields,
        }
    }

    fn field(name: &str, field_type: InputFieldType) -> InputFieldSpec {
        InputFieldSpec {
            name: name.to_owned(),
            label: "Mode".to_owned(),
            description: None,
            field_type,
            required: true,
            placeholder: None,
            default_value: None,
            options: ["fast", "safe", "slow"]
                .into_iter()
                .map(|value| InputFieldOption {
                    label: value.to_uppercase(),
                    value: value.to_owned(),
                    ..Default::default()
                })
                .collect(),
            section: None,
            visible_when: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
        }
    }

    #[test]
    fn question_field_requires_single_field_and_ticked_answer_preserves_option_order() {
        let pick = field("mode", InputFieldType::Multiselect);
        let one = spec(vec![pick.clone()]);
        assert_eq!(question_field(&one), Some(&pick));
        assert_eq!(
            question_field(&spec(vec![pick.clone(), field("b", InputFieldType::Text)])),
            None
        );
        let ticked = HashSet::from(["slow".to_owned(), "fast".to_owned()]);
        assert_eq!(
            ticked_answer(&pick, &ticked),
            serde_json::json!(["fast", "slow"])
        );
    }
}
