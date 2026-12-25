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

/// What a working run is doing right now, from the tool it is using.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivity {
    Searching,
    Reading,
    Writing,
    Running,
    Talking,
    Thinking,
}

impl AgentActivity {
    pub fn from_tool(tool: Option<&str>) -> Self {
        match tool {
            Some("glob" | "grep" | "web_search" | "skill_search") => Self::Searching,
            Some(
                "read" | "web_fetch" | "skill_load" | "view_image" | "context_source"
                | "channel_history" | "video",
            ) => Self::Reading,
            Some("write" | "edit") => Self::Writing,
            Some("bash") => Self::Running,
            Some(
                "message_bot"
                | "agent_inbox"
                | "send_user"
                | "channel_send"
                | "group_chat"
                | "context_handoff_write"
                | "channel_react",
            ) => Self::Talking,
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
