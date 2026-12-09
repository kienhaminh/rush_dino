use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Assistant,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assistant => "assistant",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "assistant" => Ok(Self::Assistant),
            other => Err(AppError::Validation(format!("invalid run kind: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    AwaitingApproval,
    AwaitingInput,
    Blocked,
    Completed,
    Failed,
    Aborted,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::AwaitingApproval => "awaiting_approval",
            Self::AwaitingInput => "awaiting_input",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Aborted => "aborted",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "awaiting_approval" => Ok(Self::AwaitingApproval),
            "awaiting_input" => Ok(Self::AwaitingInput),
            "blocked" => Ok(Self::Blocked),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "aborted" => Ok(Self::Aborted),
            other => Err(AppError::Validation(format!("invalid run state: {other}"))),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Aborted)
    }

    pub fn is_wait_target(self) -> bool {
        self.is_terminal()
            || matches!(
                self,
                Self::AwaitingApproval | Self::AwaitingInput | Self::Blocked
            )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunPolicySnapshot {
    pub decision: String,
    pub approval_state: String,
    pub sandbox_state: String,
    pub effective_scope: String,
    pub reason: Option<String>,
}

impl Default for RunPolicySnapshot {
    fn default() -> Self {
        Self {
            decision: "allow".to_owned(),
            approval_state: "not_required".to_owned(),
            sandbox_state: "unknown".to_owned(),
            effective_scope: "workspace".to_owned(),
            reason: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSnapshot {
    pub id: String,
    pub kind: RunKind,
    pub state: RunState,
    pub source: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub title: String,
    pub input_text: Option<String>,
    pub output_text: Option<String>,
    pub provider: String,
    pub model: String,
    pub fallback_profile_id: Option<String>,
    pub queue_position: Option<i64>,
    pub active_tool: Option<String>,
    pub abort_requested: bool,
    pub policy: RunPolicySnapshot,
    pub error: Option<String>,
    pub trace_id: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub parent_run_id: Option<String>,
    #[serde(default)]
    pub parent_title: Option<String>,
    /// A few words on what the run did, written after it completes.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub selected_skills: Vec<SelectedSkillProvenance>,
    /// The bot's own step plan for this run (`update_plan`), oldest step first.
    #[serde(default)]
    pub plan: Vec<RunPlanStep>,
}

/// One step of a run's plan: a short title and how far along it is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunPlanStep {
    pub title: String,
    pub status: RunPlanStepStatus,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunPlanStepStatus {
    Pending,
    InProgress,
    Done,
}

/// Title of the step a plan is on: the one in progress, else the first not yet done.
pub fn current_plan_step(plan: &[RunPlanStep]) -> Option<&str> {
    plan.iter()
        .find(|step| step.status == RunPlanStepStatus::InProgress)
        .or_else(|| {
            plan.iter()
                .find(|step| step.status == RunPlanStepStatus::Pending)
        })
        .map(|step| step.title.as_str())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SelectedSkillProvenance {
    pub name: String,
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEventRecord {
    pub id: String,
    pub run_id: String,
    pub event_type: String,
    pub state: Option<RunState>,
    pub tool_name: Option<String>,
    pub message: Option<String>,
    pub policy: RunPolicySnapshot,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDetail {
    pub snapshot: RunSnapshot,
    pub events: Vec<RunEventRecord>,
}

#[derive(Debug, Clone)]
pub struct RunListFilter {
    pub kind: Option<RunKind>,
    pub state: Option<RunState>,
    pub source: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    /// Only runs of a session in this reach (`None`: every run): the run's conversation, or its
    /// session when the conversation is not stored.
    pub reach: Option<crate::caller::SessionReach>,
    pub limit: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RunOriginMetadata {
    pub source: Option<String>,
}

impl Default for RunListFilter {
    fn default() -> Self {
        Self {
            kind: None,
            state: None,
            source: None,
            session_id: None,
            conversation_id: None,
            reach: None,
            limit: 50,
        }
    }
}
