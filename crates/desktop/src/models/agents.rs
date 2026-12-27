use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DELETED_BOT_LABEL: &str = "Deleted bot";

/// Friendly fallback when a bot ID is not present in the active roster.
/// Active bot IDs are UUIDs, so an unresolved UUID refers to a deleted bot.
pub fn fallback_bot_label(id: &str) -> &str {
    if id == "main" {
        "Dino"
    } else if uuid::Uuid::parse_str(id).is_ok() {
        DELETED_BOT_LABEL
    } else {
        id
    }
}

/// Resolve an agent's current display name while preserving its stable routing ID.
pub fn agent_display_name<'a>(id: &'a str, agents: &'a [AgentSummary]) -> &'a str {
    agents
        .iter()
        .find(|agent| agent.matches_id(id))
        .map(|agent| agent.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback_bot_label(id))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMood {
    #[default]
    Idle,
    Focused,
    Researching,
    Collaborating,
    WaitingApproval,
    Blocked,
}

/// Work activities with portrait cues. Unknown server values stay neutral.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivity {
    Searching,
    Talking,
    Reading,
    Writing,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListResponse {
    pub items: Vec<AgentSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDirectMessagePreview {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    #[serde(default)]
    pub rich_content: Option<super::RichContent>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSummary {
    pub id: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub is_main: bool,
    pub name: String,
    #[serde(default)]
    pub emoji: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub rules: Option<String>,
    #[serde(default)]
    pub inbox_enabled: bool,
    #[serde(default)]
    pub data_capable: bool,
    #[serde(default)]
    pub temperament: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub avatar: Option<Value>,
    #[serde(default)]
    pub team_role: Option<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub resolved_model: Option<String>,
    #[serde(default)]
    pub model_source: Option<String>,
    #[serde(default)]
    pub mood: AgentMood,
    #[serde(default)]
    pub active_task: Option<String>,
    #[serde(default)]
    pub activity: Option<AgentActivity>,
    /// Title of the plan step the bot's running turn is on.
    #[serde(default)]
    pub current_step: Option<String>,
    #[serde(default)]
    pub pending_inbox_count: usize,
    #[serde(default)]
    pub pending_approval_count: usize,
    #[serde(default)]
    pub last_completed_at: Option<String>,
    #[serde(default)]
    pub last_outcome_at: Option<String>,
    #[serde(default)]
    pub last_direct_message: Option<AgentDirectMessagePreview>,
}

impl AgentSummary {
    /// Main retains its symbolic Home route for older servers and conversations.
    pub fn is_main(&self) -> bool {
        self.is_main || self.id == "main"
    }

    pub fn matches_id(&self, id: &str) -> bool {
        self.id == id || (id == "main" && self.is_main())
    }

    pub fn mention_slug(&self) -> &str {
        if self.slug.is_empty() {
            &self.id
        } else {
            &self.slug
        }
    }
}

/// A bot portrait submitted when a bot is created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BotAvatarSpec {
    pub shape: String,
    pub expression: String,
    pub color: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistAgentRequest {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub system_prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<BotAvatarSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inbox_enabled: Option<bool>,
    pub data_capable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub create: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionResponse {
    #[serde(default)]
    pub items: Vec<AttentionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTelegramStatus {
    pub state: String,
    #[serde(default)]
    pub bot_username: Option<String>,
}

/// Telegram row status line (web `BotCommunication`).
pub fn telegram_summary(status: Option<&BotTelegramStatus>) -> String {
    let username = status
        .and_then(|s| s.bot_username.as_deref())
        .filter(|u| !u.is_empty());
    match (status.map(|s| s.state.as_str()), username) {
        (Some("connected"), Some(user)) => format!("Connected as @{user}"),
        (Some("pairing"), Some(user)) => format!("Waiting to pair (@{user})"),
        (Some("disconnected"), Some(user)) => format!("Off (@{user})"),
        (Some("connected"), None) => "Connected".to_owned(),
        (Some("pairing"), None) => "Waiting to pair".to_owned(),
        (Some("error"), _) => "Connection error".to_owned(),
        _ => "Chat with this bot".to_owned(),
    }
}

/// Peer bots in flat alphabetical team order (all peers sit at depth 1).
pub fn team_order<'a>(
    _agents: &'a [AgentSummary],
    peers: &[&'a AgentSummary],
) -> Vec<(&'a AgentSummary, usize)> {
    let mut out: Vec<&'a AgentSummary> = peers.to_vec();
    out.sort_by_cached_key(|a| (a.name.to_ascii_lowercase(), &a.id));
    out.into_iter().map(|bot| (bot, 1)).collect()
}
