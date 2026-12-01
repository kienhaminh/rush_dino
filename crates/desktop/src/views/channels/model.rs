//! Rules of the Channels page (web `ChannelsPage`): labels, what each channel shows and the
//! request bodies for the operator-only channel routes.

use serde::Deserialize;
use serde_json::{Value, json};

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatRole {
    Lead,
    Member,
    Observer,
}

impl SeatRole {
    pub const ALL: [Self; 3] = [Self::Lead, Self::Member, Self::Observer];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Member => "member",
            Self::Observer => "observer",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lead => "Lead",
            Self::Member => "Member",
            Self::Observer => "Observer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SenderRole {
    Operator,
    Staff,
    Customer,
    Blocked,
}

/// The roles the operator can give a person (never `operator`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantRole {
    Customer,
    Staff,
    Blocked,
}

impl ParticipantRole {
    pub const ALL: [Self; 3] = [Self::Customer, Self::Staff, Self::Blocked];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Customer => "customer",
            Self::Staff => "staff",
            Self::Blocked => "blocked",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Customer => "Customer",
            Self::Staff => "Staff",
            Self::Blocked => "Blocked",
        }
    }

    fn from_sender(role: Option<SenderRole>) -> Self {
        match role {
            Some(SenderRole::Staff) => Self::Staff,
            Some(SenderRole::Blocked) => Self::Blocked,
            _ => Self::Customer,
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
    #[serde(default)]
    pub last_message_at: Option<String>,
    #[serde(default)]
    pub message_count: u64,
}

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
    pub sender_role: Option<SenderRole>,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
    pub created_at: String,
}

pub const NOTES_MAX_CHARS: usize = 4000;
pub const NOTES_PLACEHOLDER: &str =
    "For example: reply in English, keep it short, never quote prices.";
pub const PENDING_BANNER: &str = "Nobody answers here yet. Set the channel to Active to let its lead bot reply, or Blocked to ignore it.";
pub const PRIVACY_HINT: &str = "In a Telegram group a bot sees every message only with privacy mode off in BotFather or as a group admin; otherwise it sees commands, mentions and replies to it.";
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

    /// "Telegram · Group".
    pub fn place_line(&self) -> String {
        format!(
            "{} · {}",
            platform_label(&self.platform),
            kind_label(&self.kind)
        )
    }

    /// "Telegram · Group · Dino, Builder" (or "no bots").
    pub fn list_line(&self) -> String {
        let bots: Vec<&str> = self.seats.iter().map(|s| s.bot_name.as_str()).collect();
        let bots = if bots.is_empty() {
            "no bots".to_owned()
        } else {
            bots.join(", ")
        };
        format!("{} · {bots}", self.place_line())
    }

    pub fn shows_privacy_hint(&self) -> bool {
        self.platform == "telegram" && self.kind != "dm"
    }

    pub fn bot_name<'a>(&'a self, bot_id: Option<&'a str>) -> &'a str {
        self.seats
            .iter()
            .find(|s| Some(s.bot_id.as_str()) == bot_id)
            .map(|s| s.bot_name.as_str())
            .or(bot_id)
            .unwrap_or("bot")
    }
}

/// The chosen channel: the one picked if it still exists, else the first.
pub fn selected_channel<'a>(channels: &'a [Channel], picked: Option<&str>) -> Option<&'a Channel> {
    picked
        .and_then(|id| channels.iter().find(|c| c.id == id))
        .or_else(|| channels.first())
}

/// Messages the transcript shows: skipped ones are hidden.
pub fn visible_messages(messages: &[ChannelMessage]) -> Vec<&ChannelMessage> {
    messages.iter().filter(|m| m.state != "skipped").collect()
}

impl ChannelMessage {
    pub fn incoming(&self) -> bool {
        self.direction == "in"
    }

    pub fn author<'a>(&'a self, channel: &'a Channel) -> &'a str {
        if self.incoming() {
            self.sender_name.as_deref().unwrap_or("Someone")
        } else {
            channel.bot_name(self.bot_id.as_deref())
        }
    }

    /// "operator" / "staff" / "customer" / "blocked" for a person, "bot" for the bots.
    pub fn role_badge(&self) -> &'static str {
        if !self.incoming() {
            return "bot";
        }
        match self.sender_role {
            Some(SenderRole::Operator) => "operator",
            Some(SenderRole::Staff) => "staff",
            Some(SenderRole::Blocked) => "blocked",
            Some(SenderRole::Customer) | None => "customer",
        }
    }

    /// `held` and `failed` are marked; other states are not.
    pub fn state_badge(&self) -> Option<(&'static str, Tone)> {
        match self.state.as_str() {
            "held" => Some(("held", Tone::Attention)),
            "failed" => Some(("failed", Tone::Danger)),
            _ => None,
        }
    }

    /// The person whose role the operator may set here: never a bot or the operator.
    pub fn settable_sender(&self) -> Option<(&str, ParticipantRole)> {
        if !self.incoming() || self.sender_role == Some(SenderRole::Operator) {
            return None;
        }
        let user = self.sender_user_id.as_deref().filter(|u| !u.is_empty())?;
        Some((user, ParticipantRole::from_sender(self.sender_role)))
    }
}

/// Blocking a channel or a person asks first; other changes save at once.
pub fn state_needs_confirmation(current: ChannelState, next: ChannelState) -> bool {
    next == ChannelState::Blocked && current != ChannelState::Blocked
}

pub fn participant_needs_confirmation(current: ParticipantRole, next: ParticipantRole) -> bool {
    next == ParticipantRole::Blocked && current != ParticipantRole::Blocked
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

pub fn role_body(role: &str) -> Value {
    json!({ "role": role })
}

pub fn channel_path(id: &str) -> String {
    format!("/api/channels/{}", crate::client::ApiClient::path_segment(id))
}

pub fn messages_path(id: &str) -> String {
    format!("{}/messages", channel_path(id))
}

pub fn seat_path(id: &str, bot_id: &str) -> String {
    format!(
        "{}/seats/{}",
        channel_path(id),
        crate::client::ApiClient::path_segment(bot_id)
    )
}

pub fn participant_path(platform: &str, user_id: &str) -> String {
    format!(
        "/api/channel-participants/{}/{}",
        crate::client::ApiClient::path_segment(platform),
        crate::client::ApiClient::path_segment(user_id)
    )
}

/// Which change a channel request makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelChange {
    State,
    Seat,
    Notes,
}

impl ChannelChange {
    /// Only a notes save refills the notes field from the server; a state or seat change
    /// keeps notes the operator is still typing.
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
