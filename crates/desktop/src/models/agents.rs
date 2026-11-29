use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemHealth {
    pub consecutive_failures: u32,
    pub failing_run_ids: Vec<String>,
    pub paused_reason: Option<String>,
    pub paused_at: Option<String>,
}

impl ItemHealth {
    pub fn is_paused(&self) -> bool {
        self.paused_reason.is_some()
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivity {
    Reading,
    Writing,
    Running,
    Talking,
    Thinking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutcome {
    Success,
    Failed,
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
    pub owns: Option<String>,
    #[serde(default)]
    pub anti_jobs: Option<String>,
    #[serde(default)]
    pub oversight: Option<String>,
    #[serde(default)]
    pub proof_requirements: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub avatar: Option<Value>,
    #[serde(default)]
    pub space_owner: Option<String>,
    #[serde(default, alias = "space_id")]
    pub space_id: Option<String>,
    #[serde(default, alias = "is_space_lead", alias = "space_lead")]
    pub space_lead: bool,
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
    #[serde(default)]
    pub pending_inbox_count: usize,
    #[serde(default)]
    pub pending_approval_count: usize,
    #[serde(default)]
    pub last_completed_at: Option<String>,
    #[serde(default)]
    pub last_outcome: Option<AgentOutcome>,
    #[serde(default)]
    pub last_outcome_at: Option<String>,
    #[serde(flatten, default)]
    pub health: ItemHealth,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oversight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_lead: Option<bool>,
    pub create: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFile {
    pub name: String,
    pub path: String,
    pub size: String,
    pub updated_at: String,
    pub missing: bool,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTool {
    pub id: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolSection {
    pub id: String,
    pub label: String,
    pub tools: Vec<AgentTool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkill {
    pub name: String,
    pub description: String,
    pub group: String,
    pub source: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntime {
    pub files: Vec<AgentFile>,
    pub tools_profile: String,
    pub tool_sections: Vec<AgentToolSection>,
    pub skills: Vec<AgentSkill>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAgentResponse {
    pub deleted: bool,
    pub id: String,
}
