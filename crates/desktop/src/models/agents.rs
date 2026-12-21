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
    pub claim_tags: Option<String>,
    #[serde(default)]
    pub temperament: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub avatar: Option<Value>,
    #[serde(default)]
    pub team_role: Option<String>,
    /// Stable ID of the bot this one reports to (legacy servers may use `main`).
    #[serde(default)]
    pub reports_to: Option<String>,
    /// Whether this bot's auto-pull of its next board task is paused.
    #[serde(default)]
    pub autopull_paused: bool,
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
    pub claim_tags: Option<String>,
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

/// The direct manager of `id` among `agents`; Main when unset or unknown.
#[cfg(test)]
fn manager_in<'a>(agents: &'a [AgentSummary], agent: &'a AgentSummary) -> &'a str {
    agent
        .reports_to
        .as_deref()
        .filter(|m| *m != agent.id && agents.iter().any(|a| a.id == *m))
        .unwrap_or("main")
}

/// Every bot below `id` in the reporting lines (not `id` itself). Main has everyone below it.
#[cfg(test)]
pub fn bots_below(agents: &[AgentSummary], id: &str) -> std::collections::HashSet<String> {
    let mut below = std::collections::HashSet::new();
    if id == "main" || agents.iter().any(|a| a.id == id && a.is_main()) {
        below.extend(agents.iter().filter(|a| !a.is_main()).map(|a| a.id.clone()));
        return below;
    }
    let mut stack = vec![id.to_owned()];
    while let Some(cur) = stack.pop() {
        for a in agents
            .iter()
            .filter(|a| !a.is_main() && manager_in(agents, a) == cur)
        {
            if a.id != id && below.insert(a.id.clone()) {
                stack.push(a.id.clone());
            }
        }
    }
    below
}

/// Peer bots in team order: each manager followed by the bots that report to it, siblings by
/// name, with how many levels each sits below Main (1 for a bot directly under Main).
pub fn team_order<'a>(
    agents: &'a [AgentSummary],
    peers: &[&'a AgentSummary],
) -> Vec<(&'a AgentSummary, usize)> {
    use std::collections::{HashMap, HashSet};
    // The roster is redrawn during animation. Index reporting lines once per
    // render so a deep team never scans the entire roster for each child.
    let ids: HashSet<&str> = peers.iter().map(|a| a.id.as_str()).collect();
    let mut reports: HashMap<&str, Vec<&AgentSummary>> = HashMap::new();
    let available: HashSet<&str> = agents.iter().map(|a| a.id.as_str()).collect();
    for &peer in peers {
        let parent = peer
            .reports_to
            .as_deref()
            .filter(|m| *m != peer.id && ids.contains(m) && available.contains(m))
            .unwrap_or("main");
        reports.entry(parent).or_default().push(peer);
    }
    for children in reports.values_mut() {
        children.sort_by_cached_key(|a| (a.name.to_ascii_lowercase(), &a.id));
    }
    let mut seen = HashSet::with_capacity(peers.len());
    let mut out = Vec::with_capacity(peers.len());
    let mut pending = Vec::new();
    if let Some(roots) = reports.remove("main") {
        pending.extend(roots.into_iter().rev().map(|bot| (bot, 1)));
    }
    while let Some((bot, depth)) = pending.pop() {
        if seen.insert(bot.id.as_str()) {
            out.push((bot, depth));
            if let Some(children) = reports.remove(bot.id.as_str()) {
                pending.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
    }
    // Anything left (a reporting cycle) still shows, at the top level.
    for peer in peers {
        if seen.insert(peer.id.as_str()) {
            out.push((peer, 1));
        }
    }
    out
}
