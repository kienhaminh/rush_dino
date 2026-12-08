use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Resolve an agent's current display name while preserving its stable routing ID.
pub fn agent_display_name<'a>(id: &'a str, agents: &'a [AgentSummary]) -> &'a str {
    agents
        .iter()
        .find(|agent| agent.id == id)
        .map(|agent| agent.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(if id == "main" { "Dino" } else { id })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListResponse {
    pub items: Vec<AgentSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSummary {
    pub id: String,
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
    pub tools: Option<String>,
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
    /// The bot this one reports to (`main` for the top level).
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
    pub tools: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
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
fn manager_in<'a>(agents: &'a [AgentSummary], agent: &'a AgentSummary) -> &'a str {
    agent
        .reports_to
        .as_deref()
        .filter(|m| *m != agent.id && agents.iter().any(|a| a.id == *m))
        .unwrap_or("main")
}

/// Every bot below `id` in the reporting lines (not `id` itself). Main has everyone below it.
pub fn bots_below(agents: &[AgentSummary], id: &str) -> std::collections::HashSet<String> {
    let mut below = std::collections::HashSet::new();
    if id == "main" {
        below.extend(
            agents
                .iter()
                .filter(|a| a.id != "main")
                .map(|a| a.id.clone()),
        );
        return below;
    }
    let mut stack = vec![id.to_owned()];
    while let Some(cur) = stack.pop() {
        for a in agents
            .iter()
            .filter(|a| a.id != "main" && manager_in(agents, a) == cur)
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
    let ids: std::collections::HashSet<&str> = peers.iter().map(|a| a.id.as_str()).collect();
    let mut out: Vec<(&AgentSummary, usize)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    fn visit<'a>(
        agents: &'a [AgentSummary],
        peers: &[&'a AgentSummary],
        ids: &std::collections::HashSet<&str>,
        parent: &str,
        depth: usize,
        seen: &mut std::collections::HashSet<String>,
        out: &mut Vec<(&'a AgentSummary, usize)>,
    ) {
        let mut kids: Vec<&'a AgentSummary> = peers
            .iter()
            .copied()
            .filter(|a| {
                let m = manager_in(agents, a);
                // A bot whose manager is filtered out of `peers` shows at the top level.
                m == parent || (parent == "main" && !ids.contains(m))
            })
            .collect();
        kids.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        for kid in kids {
            if seen.insert(kid.id.clone()) {
                out.push((kid, depth));
                visit(agents, peers, ids, &kid.id, depth + 1, seen, out);
            }
        }
    }
    visit(agents, peers, &ids, "main", 1, &mut seen, &mut out);
    // Anything left (a reporting cycle) still shows, at the top level.
    for peer in peers {
        if seen.insert(peer.id.clone()) {
            out.push((peer, 1));
        }
    }
    out
}
