use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{agent_message_store::AgentMessageState, runtime::RunState, safety::ItemHealth};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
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

impl AgentMood {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Focused => "focused",
            Self::Researching => "researching",
            Self::Collaborating => "collaborating",
            Self::WaitingApproval => "waiting_approval",
            Self::Blocked => "blocked",
        }
    }
}

/// What a working run is doing right now, from the tool it is using.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivity {
    Reading,
    Writing,
    Running,
    Talking,
    Thinking,
}

impl AgentActivity {
    pub fn from_tool(tool: Option<&str>) -> Self {
        match tool {
            Some(
                "read" | "glob" | "grep" | "web_search" | "web_fetch" | "skill_search"
                | "skill_load",
            ) => Self::Reading,
            Some("write" | "edit") => Self::Writing,
            Some("bash" | "background_process") => Self::Running,
            Some("message_agent" | "agent_inbox" | "send_user" | "channel_send") => {
                Self::Talking
            }
            _ => Self::Thinking,
        }
    }
}

/// How a bot's latest finished work ended.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutcome {
    Success,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLiveStatus {
    pub mood: AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<AgentActivity>,
    /// Title of the plan step the bot's running turn is on (`update_plan`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_step: Option<String>,
    pub pending_inbox_count: usize,
    pub pending_approval_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<AgentOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome_at: Option<String>,
    pub health: ItemHealth,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveRunSignal {
    pub id: String,
    pub state: RunState,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub source: Option<String>,
    pub title: String,
    pub active_tool: Option<String>,
    /// Title of the plan step in progress, from the run's `plan_json`.
    pub current_step: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveMessageSignal {
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    pub state: AgentMessageState,
    pub kind: String,
    /// A reply (deliverable) to an earlier message, not a new request.
    pub is_reply: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentProgressCardStatus {
    Now,
    Recent,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressCard {
    pub id: String,
    pub status: AgentProgressCardStatus,
    pub title: String,
    pub source_tool: String,
    pub conversation_id: String,
    pub started_at: String,
    pub completed_at: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressColumns {
    pub now: Vec<AgentProgressCard>,
    pub recent: Vec<AgentProgressCard>,
    pub blocked: Vec<AgentProgressCard>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressSummary {
    pub now_count: usize,
    pub recent_count: usize,
    pub blocked_count: usize,
    pub total_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressLane {
    pub agent_id: String,
    pub name: String,
    pub emoji: String,
    pub mood: AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    pub pending_inbox_count: usize,
    pub summary: AgentProgressSummary,
    pub columns: AgentProgressColumns,
}

#[derive(Debug, Clone)]
pub struct AgentProgressAgentIdentity {
    pub id: String,
    pub name: String,
    pub emoji: String,
}

#[derive(Debug, Clone)]
pub struct AgentProgressEvent {
    pub id: String,
    pub agent_id: String,
    pub title: String,
    pub source_tool: String,
    pub conversation_id: String,
    pub started_at: DateTime<Utc>,
    pub completed_at: DateTime<Utc>,
    pub is_error: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct AgentProgressWindow {
    pub lookback_minutes: u32,
    pub per_column: usize,
    pub active_window_seconds: u32,
    pub now: DateTime<Utc>,
}
