//! Rules of the Channels page: labels, what each channel and its review sections show, and the
//! request bodies for the operator-only channel routes (docs/features/channels.md#review).

use serde::Deserialize;
use serde_json::{Value, json};

use crate::models::board::{BoardDotTone, board_status_tone, task_status_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelState {
    Pending,
    Active,
    Paused,
    Blocked,
}

impl ChannelState {
    pub const ALL: [Self; 4] = [Self::Pending, Self::Active, Self::Paused, Self::Blocked];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Active => "Active",
            Self::Paused => "Paused",
            Self::Blocked => "Blocked",
        }
    }

    pub fn tone(self) -> Tone {
        match self {
            Self::Active => Tone::Positive,
            Self::Pending => Tone::Attention,
            Self::Blocked => Tone::Danger,
            Self::Paused => Tone::Neutral,
        }
    }

    /// Whether a list row names its state: the "To Review" stack already says a chat is
    /// pending, and active is the usual state.
    pub fn named_on_row(self) -> bool {
        matches!(self, Self::Paused | Self::Blocked)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatRole {
    Lead,
    Member,
    Observer,
}

impl SeatRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lead => "Lead",
            Self::Member => "Member",
            Self::Observer => "Observer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Positive,
    Attention,
    Danger,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSeat {
    pub bot_id: String,
    pub bot_name: String,
    pub role: SeatRole,
    #[serde(default)]
    pub account_username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub platform: String,
    pub kind: String,
    #[serde(default)]
    pub title: String,
    pub state: ChannelState,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub seats: Vec<ChannelSeat>,
    /// The one-line headline the chat's bots keep, `""` when none has written it.
    #[serde(default)]
    pub headline: String,
    /// Incoming messages held while the chat is not active.
    #[serde(default)]
    pub held_count: u64,
}

/// An incoming or outgoing message; the page shows only a pending chat's held ones.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessage {
    pub id: String,
    pub direction: String,
    #[serde(default)]
    pub sender_user_id: Option<String>,
    #[serde(default)]
    pub sender_name: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub state: String,
    pub created_at: String,
}

pub const NOTES_MAX_CHARS: usize = 4000;
pub const NOTES_PLACEHOLDER: &str = "Tell the bots how to work in this chat";
pub const EMPTY_TITLE: &str = "No outside chats yet";
pub const EMPTY_BODY: &str = "Connect a bot to Telegram from its card on Home, then add the bot to a group or send it a message. New chats wait here until you review them.";

pub fn kind_label(kind: &str) -> &str {
    match kind {
        "dm" => "Private chat",
        "group" => "Group",
        "topic" => "Topic",
        other => other,
    }
}

pub fn platform_label(platform: &str) -> &str {
    match platform {
        "telegram" => "Telegram",
        other => other,
    }
}

/// The uppercase first letter or digit of a name, `"?"` when it has none.
pub fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_owned())
}

/// What a list row's avatar shows: people for a group, `#` for a topic, the initial of a DM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindMark {
    Group,
    Topic,
    Initial(String),
}

/// A list row's second line; `waiting` lines are in the attention colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListMeta {
    pub text: String,
    pub waiting: bool,
}

impl Channel {
    /// The chat's title, or its kind when the platform gave none.
    pub fn display_title(&self) -> String {
        let title = self.title.trim();
        if title.is_empty() {
            kind_label(&self.kind).to_owned()
        } else {
            title.to_owned()
        }
    }

    /// "N new messages" while pending with held messages, else the lead's headline, else the
    /// platform name if the avatar has no platform badge.
    pub fn list_meta(&self) -> ListMeta {
        if self.state == ChannelState::Pending && self.held_count > 0 {
            let n = self.held_count;
            return ListMeta {
                text: format!("{n} new {}", if n == 1 { "message" } else { "messages" }),
                waiting: true,
            };
        }
        let headline = self.headline.trim();
        ListMeta {
            text: if headline.is_empty() && self.platform != "telegram" {
                platform_label(&self.platform).to_owned()
            } else {
                headline.to_owned()
            },
            waiting: false,
        }
    }

    pub fn kind_mark(&self) -> KindMark {
        match self.kind.as_str() {
            "group" => KindMark::Group,
            "topic" => KindMark::Topic,
            _ => KindMark::Initial(initial(&self.display_title())),
        }
    }
}

pub const REVIEW_LABEL: &str = "To Review";
pub const CHATS_LABEL: &str = "Chats";

/// A stack of the channel list under its label; `None` when the list needs no labels.
#[derive(Debug, Clone, PartialEq)]
pub struct ListSection<'a> {
    pub label: Option<&'static str>,
    pub channels: Vec<&'a Channel>,
}

/// Pending chats stack under "To Review" above the other chats, each in the server's order;
/// one unlabelled stack when nothing waits.
pub fn list_sections(channels: &[Channel]) -> Vec<ListSection<'_>> {
    let (pending, rest): (Vec<&Channel>, Vec<&Channel>) = channels
        .iter()
        .partition(|c| c.state == ChannelState::Pending);
    if pending.is_empty() {
        return vec![ListSection {
            label: None,
            channels: rest,
        }];
    }
    let mut sections = vec![ListSection {
        label: Some(REVIEW_LABEL),
        channels: pending,
    }];
    if !rest.is_empty() {
        sections.push(ListSection {
            label: Some(CHATS_LABEL),
            channels: rest,
        });
    }
    sections
}

/// The channel ids in the order the list shows them, which the arrow keys walk.
pub fn shown_order(channels: &[Channel]) -> Vec<String> {
    list_sections(channels)
        .into_iter()
        .flat_map(|section| section.channels)
        .map(|c| c.id.clone())
        .collect()
}

/// The chosen channel: the one picked if it still exists, else the first.
pub fn selected_channel<'a>(channels: &'a [Channel], picked: Option<&str>) -> Option<&'a Channel> {
    picked
        .and_then(|id| channels.iter().find(|c| c.id == id))
        .or_else(|| channels.first())
}

/// The pick after a list refresh: the channel shown before, while it still exists, else the
/// new first. Pinning it keeps a reorder (a new message, a new pending chat) from swapping
/// the open chat under the operator.
pub fn kept_pick(channels: &[Channel], shown: Option<&str>) -> Option<String> {
    selected_channel(channels, shown).map(|c| c.id.clone())
}

/// A pending chat's waiting messages: incoming and held, in the order they came.
pub fn held_messages(messages: &[ChannelMessage]) -> Vec<&ChannelMessage> {
    messages
        .iter()
        .filter(|m| m.direction == "in" && m.state == "held")
        .collect()
}

impl ChannelMessage {
    pub fn sender(&self) -> &str {
        self.sender_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Someone")
    }

    /// Whether `other` came from the same person: their user id when both carry one, else
    /// the same shown name.
    fn same_sender(&self, other: &Self) -> bool {
        let id = |m: &Self| m.sender_user_id.clone().filter(|id| !id.is_empty());
        match (id(self), id(other)) {
            (Some(a), Some(b)) => a == b,
            _ => self.sender() == other.sender(),
        }
    }
}

/// Waiting messages one person sent in a row, under their name and the first one's time.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldGroup<'a> {
    pub sender: &'a str,
    pub created_at: &'a str,
    pub texts: Vec<&'a str>,
}

/// Held messages stacked by sender: consecutive messages from one person share one header.
pub fn held_groups<'a>(messages: &[&'a ChannelMessage]) -> Vec<HeldGroup<'a>> {
    let mut groups: Vec<(&'a ChannelMessage, HeldGroup<'a>)> = Vec::new();
    for message in messages {
        match groups.last_mut() {
            Some((first, group)) if first.same_sender(message) => {
                group.texts.push(message.text.as_str());
            }
            _ => groups.push((
                message,
                HeldGroup {
                    sender: message.sender(),
                    created_at: message.created_at.as_str(),
                    texts: vec![message.text.as_str()],
                },
            )),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

// ---- What the bots remember

/// What a memory item records; the page shows one section per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    About,
    Decided,
    Open,
    Instruction,
    Lesson,
    /// A kind a newer server added.
    #[serde(other)]
    Other,
}

impl MemoryKind {
    /// The page's order: what the chat is about, then what holds, then how to work there.
    pub const SHOWN: [Self; 6] = [
        Self::About,
        Self::Decided,
        Self::Open,
        Self::Instruction,
        Self::Lesson,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::About => "About This Chat",
            Self::Decided => "Decided",
            Self::Open => "Still Open",
            Self::Instruction => "Instructions",
            Self::Lesson => "Lessons",
            Self::Other => "Other Notes",
        }
    }
}

/// One thing the chat's bots keep in mind (`GET /api/channels/:id/memory`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryItem {
    pub id: String,
    pub kind: MemoryKind,
    pub text: String,
    #[serde(default)]
    pub written_by: Option<String>,
    #[serde(default)]
    pub written_by_name: Option<String>,
    pub updated_at: String,
}

/// The chat's shared memory, kept by its speaking bots during the conversation.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemory {
    #[serde(default)]
    pub items: Vec<MemoryItem>,
}

/// The memory's items by kind, in the page's order, skipping kinds with none.
pub fn memory_sections(items: &[MemoryItem]) -> Vec<(MemoryKind, Vec<&MemoryItem>)> {
    MemoryKind::SHOWN
        .into_iter()
        .map(|kind| {
            let shown: Vec<&MemoryItem> = items.iter().filter(|item| item.kind == kind).collect();
            (kind, shown)
        })
        .filter(|(_, shown)| !shown.is_empty())
        .collect()
}

// ---- Started from this chat

/// A board task started from the chat, or something from it that needs the operator
/// (`GET /api/channels/:id/tasks`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelWork {
    pub id: String,
    /// `task`, `question`, `blocker` or `review_request`.
    #[serde(default)]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub bot_name: Option<String>,
    /// The task's board status, or `needs_you`.
    #[serde(default, deserialize_with = "crate::models::board::read_task_status")]
    pub status: String,
    #[serde(default)]
    pub needs_you: bool,
    #[serde(default)]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipTone {
    NeedsYou,
    Board(BoardDotTone),
}

/// Where a row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkLink {
    /// The task's Board drawer.
    Task(String),
    /// Where the Attention List sends what waits on the operator.
    Attention,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkIcon {
    Task,
    Question,
    Blocker,
    Review,
}

impl ChannelWork {
    /// The status chip: "Needs you", or the task's Board column label and dot.
    pub fn chip(&self) -> (&'static str, ChipTone) {
        if self.needs_you {
            ("Needs you", ChipTone::NeedsYou)
        } else {
            (
                task_status_label(&self.status),
                ChipTone::Board(board_status_tone(&self.status)),
            )
        }
    }

    pub fn link(&self) -> Option<WorkLink> {
        self.task_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(|id| WorkLink::Task(id.to_owned()))
            .or_else(|| self.needs_you.then_some(WorkLink::Attention))
    }

    pub fn icon(&self) -> WorkIcon {
        match self.kind.as_str() {
            "question" => WorkIcon::Question,
            "blocker" => WorkIcon::Blocker,
            "review_request" => WorkIcon::Review,
            _ => WorkIcon::Task,
        }
    }

    /// The assignee, or the bot asking.
    pub fn byline(&self) -> &str {
        self.bot_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(if self.needs_you {
                "A bot"
            } else {
                "Unassigned"
            })
    }
}

/// What needs the operator first, then the tasks, each in the server's order.
pub fn work_rows(items: &[ChannelWork]) -> Vec<&ChannelWork> {
    let mut rows: Vec<&ChannelWork> = items.iter().collect();
    rows.sort_by_key(|w| !w.needs_you);
    rows
}

// ---- People

/// Someone who wrote in the chat, or the operator (`GET /api/channels/:id/people`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPerson {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub username: Option<String>,
    /// `operator`, `staff`, `customer` or `blocked`; platform-wide.
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub is_operator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonRow {
    pub name: String,
    pub role: String,
    pub initial: String,
}

fn person_role_label(role: &str) -> String {
    match role {
        "operator" => "Operator".to_owned(),
        "staff" => "Staff".to_owned(),
        "customer" | "" => "Customer".to_owned(),
        "blocked" => "Blocked".to_owned(),
        other => other.to_owned(),
    }
}

/// The operator first, shown as "You", then everyone else; roles are read-only text.
pub fn people_rows(people: &[ChannelPerson]) -> Vec<PersonRow> {
    let mut sorted: Vec<&ChannelPerson> = people.iter().collect();
    sorted.sort_by_key(|p| !p.is_operator);
    sorted
        .into_iter()
        .map(|p| {
            let name = if p.is_operator {
                "You".to_owned()
            } else if !p.display_name.trim().is_empty() {
                p.display_name.trim().to_owned()
            } else if let Some(user) = p
                .username
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                format!("@{user}")
            } else {
                "Someone".to_owned()
            };
            PersonRow {
                initial: initial(&name),
                role: person_role_label(if p.is_operator { "operator" } else { &p.role }),
                name,
            }
        })
        .collect()
}

// ---- Changes

/// Blocking a channel asks first; other changes save at once.
pub fn state_needs_confirmation(current: ChannelState, next: ChannelState) -> bool {
    next == ChannelState::Blocked && current != ChannelState::Blocked
}

pub fn state_body(state: ChannelState) -> Value {
    json!({ "state": state.as_str() })
}

/// The notes to send, or why they cannot be saved.
pub fn notes_body(notes: &str) -> Result<Value, String> {
    let count = notes.chars().count();
    if count > NOTES_MAX_CHARS {
        return Err(format!(
            "Notes can be at most {NOTES_MAX_CHARS} characters ({count} now)."
        ));
    }
    Ok(json!({ "notes": notes }))
}

pub fn channel_path(id: &str) -> String {
    format!(
        "/api/channels/{}",
        crate::client::ApiClient::path_segment(id)
    )
}

pub fn messages_path(id: &str) -> String {
    format!("{}/messages", channel_path(id))
}

/// The page shows only the newest lesson.
pub fn memory_path(id: &str) -> String {
    format!("{}/memory", channel_path(id))
}

pub fn tasks_path(id: &str) -> String {
    format!("{}/tasks", channel_path(id))
}

pub fn people_path(id: &str) -> String {
    format!("{}/people", channel_path(id))
}

/// Which change a channel request makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelChange {
    State,
    Notes,
}

impl ChannelChange {
    /// Only a notes save refills the notes field from the server; a state change keeps notes
    /// the operator is still typing.
    pub fn refills_notes(self) -> bool {
        self == Self::Notes
    }
}

/// Puts the channel the server returned after a change in place of the shown one.
pub fn replace_channel(list: &mut [Channel], updated: Channel) {
    if let Some(slot) = list.iter_mut().find(|c| c.id == updated.id) {
        *slot = updated;
    }
}

/// A read's answer applies only if no newer read (or change) started after it and it is
/// still about the channel on screen.
pub fn read_applies(sent: u64, now: u64, about: &str, shown: Option<&str>) -> bool {
    sent == now && shown == Some(about)
}

/// The notes counter shows once the draft nears the limit.
pub fn notes_count_shown(count: usize) -> bool {
    count * 10 >= NOTES_MAX_CHARS * 9
}

/// The server trims notes, so trailing spaces alone are not an unsaved change.
pub fn notes_dirty(draft: &str, saved: &str) -> bool {
    draft.trim() != saved.trim()
}

/// The channel the arrow keys move to in the list, or `None` when they do not move.
pub fn step_selection(ids: &[&str], current: Option<&str>, key: &str) -> Option<usize> {
    let at = current.and_then(|c| ids.iter().position(|id| *id == c));
    let key = match key {
        "up" => "left",
        "down" => "right",
        other => other,
    };
    crate::theme::segment_key_target(ids.len(), at.or(Some(0)), key)
}
