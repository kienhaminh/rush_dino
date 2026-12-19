use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate};
use gpui::SharedString;
use serde_json::Value;

use crate::models::{
    AgentSummary, ChatMessage, ChatRole, ConversationSummary, InputFieldSpec, InputFieldType,
    InputRequest, InputRequestSpec, OUTSIDE_CHAT_PREFIX, TeamMessage,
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
            let has_widgets = message
                .rich_content
                .as_ref()
                .is_some_and(|rich| !rich.ui_widgets().is_empty());
            let markdown = renderable_message_markdown(message);
            if !markdown.is_empty() || has_widgets {
                if !markdown.is_empty() {
                    if !turn.reply_markdowns.is_empty() {
                        turn.combined_text_len += 2; // "\n\n"
                    }
                    turn.combined_text_len += markdown.len();
                }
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
        if !rich.ui_widgets().is_empty() {
            return true;
        }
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
    if let Some(rich) = &message.rich_content
        && !rich.ui_widgets().is_empty()
    {
        return rich.markdown().unwrap_or_default().trim().to_owned();
    }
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
            .unwrap_or("Main")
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

#[derive(Debug, Clone, PartialEq)]
pub enum InputRequestCategory<'a> {
    Question(&'a InputFieldSpec),
    Form,
}

pub fn choice_field_for_request(spec: &InputRequestSpec) -> Option<&InputFieldSpec> {
    if spec.kind != "question" || spec.version != 1 || !spec.sections.is_empty() {
        return None;
    }
    if spec.fields.len() != 1 {
        return None;
    }
    let field = &spec.fields[0];
    if field.visible_when.is_some()
        || !matches!(
            field.field_type,
            InputFieldType::Select | InputFieldType::Radio | InputFieldType::Multiselect
        )
        || field.options.len() < 2
    {
        return None;
    }
    Some(field)
}

pub fn classify_input_request(request: &InputRequest) -> InputRequestCategory<'_> {
    if let Some(field) = choice_field_for_request(&request.payload.spec) {
        InputRequestCategory::Question(field)
    } else {
        InputRequestCategory::Form
    }
}

pub fn question_answer_value(
    field: &InputFieldSpec,
    selected: &HashSet<String>,
    other_text: Option<&str>,
) -> Value {
    let chosen: Vec<Value> = field
        .options
        .iter()
        .filter(|opt| selected.contains(&opt.value))
        .map(|opt| Value::String(opt.value.clone()))
        .collect();
    if field.field_type == InputFieldType::Multiselect {
        let mut all = chosen;
        if let Some(other) = other_text.map(str::trim).filter(|s| !s.is_empty()) {
            all.push(Value::String(other.to_owned()));
        }
        Value::Array(all)
    } else if let Some(other) = other_text.map(str::trim).filter(|s| !s.is_empty()) {
        Value::String(other.to_owned())
    } else {
        chosen
            .into_iter()
            .next()
            .unwrap_or_else(|| Value::String(String::new()))
    }
}

pub fn visible_form_fields<'a>(
    spec: &'a InputRequestSpec,
    raw_values: &HashMap<String, Value>,
) -> Vec<&'a InputFieldSpec> {
    let mut active: HashMap<&str, &Value> = HashMap::new();
    let mut visible = Vec::new();
    for field in &spec.fields {
        if let Some(cond) = &field.visible_when
            && active.get(cond.field.as_str()).copied() != Some(&cond.equals)
        {
            continue;
        }
        visible.push(field);
        if let Some(val) = raw_values.get(&field.name) {
            active.insert(&field.name, val);
        }
    }
    visible
}

pub fn validate_form_values(spec: &InputRequestSpec, raw_values: &HashMap<String, Value>) -> bool {
    if spec.version != 1 {
        return false;
    }
    visible_form_fields(spec, raw_values)
        .into_iter()
        .all(|field| {
            let val = raw_values.get(&field.name);
            let missing = match val {
                None => true,
                Some(Value::Null) => true,
                Some(Value::String(s)) => s.trim().is_empty(),
                Some(Value::Array(arr)) => arr.is_empty(),
                Some(Value::Bool(false)) if field.field_type == InputFieldType::Checkbox => true,
                _ => false,
            };
            if field.required && missing {
                return false;
            }
            let Some(val) = val else {
                return true;
            };
            match field.field_type {
                InputFieldType::Number => {
                    let Some(num) = val.as_f64() else {
                        return false;
                    };
                    if !num.is_finite() {
                        return false;
                    }
                    field.min.is_none_or(|m| num >= m as f64)
                        && field.max.is_none_or(|m| num <= m as f64)
                }
                InputFieldType::Date => val
                    .as_str()
                    .is_some_and(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok()),
                InputFieldType::Text | InputFieldType::Textarea => {
                    let len = val.as_str().map_or(0, |s| s.chars().count());
                    field.min_length.is_none_or(|min| len >= min)
                        && field.max_length.is_none_or(|max| len <= max)
                }
                _ => true,
            }
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNoteGroup {
    pub id: String,
    pub created_at: String,
    pub target_agent_ids: Vec<String>,
    /// The dispatches themselves, oldest first.
    pub messages: Vec<TeamMessage>,
}

pub fn is_human(actor: &str) -> bool {
    matches!(actor, "operator" | "user")
}

pub fn is_main_actor(actor: &str, main_id: Option<&str>) -> bool {
    actor == "main" || main_id == Some(actor)
}

pub fn is_human_or_main(actor: &str, main_id: Option<&str>) -> bool {
    is_human(actor) || is_main_actor(actor, main_id)
}

/// A wake the system queued for a bot (`system:greeting`, `system:process`, `system:board`), or
/// a deliverable sent back to a system wake: direct chats show user-facing messages, never
/// system wakes.
pub fn is_system_wake(item: &TeamMessage) -> bool {
    item.from_agent.starts_with("system:") || item.to_agent.starts_with("system:")
}

/// A board-task dispatch wake (`[Board task: ...]`), kept on the Board rather than in
/// a bot's direct chat.
pub fn is_board_task_wake(item: &TeamMessage) -> bool {
    item.content.trim_start().starts_with("[Board task:")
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
    !is_system_wake(item) && !is_board_task_wake(item) && !involves_outside_chat(item)
}

/// Collects IDs of legacy operator-attributed `[Board task: ...]` dispatches so both the wake
/// and the peer bot's direct reply to it stay hidden in direct chat.
pub fn legacy_operator_board_wake_ids<'a>(
    messages: impl IntoIterator<Item = &'a TeamMessage>,
) -> HashSet<&'a str> {
    messages
        .into_iter()
        .filter(|item| is_human(&item.from_agent) && is_board_task_wake(item))
        .map(|item| item.id.as_str())
        .collect()
}

pub fn is_visible_peer_chat_item(
    item: &TeamMessage,
    legacy_operator_board_ids: &HashSet<&str>,
) -> bool {
    shows_in_peer_chat(item)
        && !(is_human(&item.to_agent)
            && item
                .reply_to_message_id
                .as_deref()
                .is_some_and(|rid| legacy_operator_board_ids.contains(rid)))
}

pub fn visible_peer_chat_messages(messages: &[TeamMessage]) -> Vec<&TeamMessage> {
    let legacy_ids = legacy_operator_board_wake_ids(messages);
    messages
        .iter()
        .filter(|item| is_visible_peer_chat_item(item, &legacy_ids))
        .collect()
}

pub fn is_agent_to_agent_dispatch(item: &TeamMessage, main_id: Option<&str>) -> bool {
    !is_system_wake(item)
        && !involves_outside_chat(item)
        && !matches!(item.from_agent.as_str(), "operator" | "user" | "loop")
        && !is_human_or_main(&item.to_agent, main_id)
}

pub(crate) fn parse_timestamp_ms(timestamp: Option<&str>) -> Option<i64> {
    let ts = timestamp?.trim();
    if ts.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// Groups bot-to-bot dispatches after the latest visible transcript turn whose timestamp precedes
/// the dispatch, matching `groupAgentNotesByMessageIndex` in Web.
pub fn group_agent_notes_by_turn_index(
    turns: &[TranscriptTurn],
    team_messages: &[TeamMessage],
    main_id: Option<&str>,
) -> HashMap<usize, Vec<AgentNoteGroup>> {
    let mut result = HashMap::new();
    if turns.is_empty() || team_messages.is_empty() {
        return result;
    }

    let parsed_turns: Vec<(usize, Option<i64>)> = turns
        .iter()
        .enumerate()
        .map(|(index, turn)| {
            let ts = match turn {
                TranscriptTurn::User(msg) => msg.created_at.as_deref(),
                TranscriptTurn::Agent(agent_turn) => agent_turn
                    .replied_at
                    .as_deref()
                    .or(agent_turn.created_at.as_deref()),
            };
            (index, parse_timestamp_ms(ts))
        })
        .collect();

    let Some(earliest_ms) = parsed_turns.iter().find_map(|(_, ts)| *ts) else {
        return result;
    };

    let mut dispatches: Vec<(&TeamMessage, i64)> = team_messages
        .iter()
        .filter(|item| is_agent_to_agent_dispatch(item, main_id))
        .filter_map(|item| {
            let ms = parse_timestamp_ms(Some(item.created_at.as_str()))?;
            (ms >= earliest_ms).then_some((item, ms))
        })
        .collect();

    if dispatches.is_empty() {
        return result;
    }
    dispatches.sort_by_key(|(_, ms)| *ms);

    let is_monotonic = {
        let mut prev: Option<i64> = None;
        let mut ok = true;
        for &(_, turn_ms) in &parsed_turns {
            if let Some(ms) = turn_ms {
                if let Some(p) = prev
                    && ms < p
                {
                    ok = false;
                    break;
                }
                prev = Some(ms);
            }
        }
        ok
    };

    let mut buckets: HashMap<usize, Vec<&TeamMessage>> = HashMap::new();
    if is_monotonic {
        let mut cursor = 0usize;
        let mut current_target = 0usize;
        for (item, time_ms) in dispatches {
            while cursor < parsed_turns.len() {
                let (index, turn_ms) = parsed_turns[cursor];
                match turn_ms {
                    Some(t_ms) if t_ms <= time_ms => {
                        current_target = index;
                        cursor += 1;
                    }
                    Some(_) => break,
                    None => cursor += 1,
                }
            }
            buckets.entry(current_target).or_default().push(item);
        }
    } else {
        for (item, time_ms) in dispatches {
            let mut target_index = 0usize;
            for &(index, turn_ms) in &parsed_turns {
                if let Some(t_ms) = turn_ms
                    && t_ms <= time_ms
                {
                    target_index = index;
                }
            }
            buckets.entry(target_index).or_default().push(item);
        }
    }

    for (index, items) in buckets {
        let Some(first) = items.first() else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut target_agent_ids = Vec::new();
        for item in &items {
            if seen.insert(item.to_agent.clone()) {
                target_agent_ids.push(item.to_agent.clone());
            }
        }
        result.insert(
            index,
            vec![AgentNoteGroup {
                id: format!("agent-note-{index}-{}", first.id),
                created_at: first.created_at.clone(),
                target_agent_ids,
                messages: items.iter().map(|item| (*item).clone()).collect(),
            }],
        );
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InputFieldOption, InputRequestPayload};

    #[test]
    fn choice_field_for_request_classifies_radio_as_question() {
        let req = InputRequest {
            request_id: "req-radio".to_owned(),
            computer: None,
            approval: None,
            paused: None,
            agent_id: None,
            session_id: None,
            conversation_id: Some("desktop".to_owned()),
            run_id: None,
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    kind: "question".to_owned(),
                    version: 1,
                    columns: 1,
                    sections: Vec::new(),
                    title: "Pick one".to_owned(),
                    description: None,
                    submit_label: None,
                    cancel_label: None,
                    fields: vec![InputFieldSpec {
                        name: "mode".to_owned(),
                        label: "Mode".to_owned(),
                        description: None,
                        field_type: InputFieldType::Radio,
                        required: true,
                        placeholder: None,
                        default_value: None,
                        options: vec![
                            InputFieldOption {
                                label: "Fast".to_owned(),
                                value: "fast".to_owned(),
                            },
                            InputFieldOption {
                                label: "Safe".to_owned(),
                                value: "safe".to_owned(),
                            },
                        ],
                        section: None,
                        visible_when: None,
                        min: None,
                        max: None,
                        min_length: None,
                        max_length: None,
                    }],
                },
            },
            created_at: None,
        };

        assert!(matches!(
            classify_input_request(&req),
            InputRequestCategory::Question(field) if field.field_type == InputFieldType::Radio
        ));
    }
}
