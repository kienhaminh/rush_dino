use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Request,
    PlanRun,
    NodeAttempt,
    Delegation,
    CodingAgentRun,
    LlmCall,
    ToolCall,
    Control,
    Command,
    Script,
    Process,
    Verification,
}

impl SpanKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::PlanRun => "plan_run",
            Self::NodeAttempt => "node_attempt",
            Self::Delegation => "delegation",
            Self::CodingAgentRun => "coding_agent_run",
            Self::LlmCall => "llm_call",
            Self::ToolCall => "tool_call",
            Self::Control => "control",
            Self::Command => "command",
            Self::Script => "script",
            Self::Process => "process",
            Self::Verification => "verification",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "plan_run" => Self::PlanRun,
            "node_attempt" => Self::NodeAttempt,
            "delegation" => Self::Delegation,
            "coding_agent_run" => Self::CodingAgentRun,
            "llm_call" => Self::LlmCall,
            "tool_call" => Self::ToolCall,
            "control" => Self::Control,
            "command" => Self::Command,
            "script" => Self::Script,
            "process" => Self::Process,
            "verification" => Self::Verification,
            _ => Self::Request,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpanStatus {
    Running,
    Ok,
    Error,
}

impl SpanStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Error => "error",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "ok" => Self::Ok,
            "error" => Self::Error,
            _ => Self::Running,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    ToolError,
    Timeout,
    ProviderError,
    BudgetExceeded,
    LoopStall,
    RetriesExhausted,
    Cancelled,
    Killed,
}

impl FailureClass {
    pub const ALL: [Self; 8] = [
        Self::ToolError,
        Self::Timeout,
        Self::ProviderError,
        Self::BudgetExceeded,
        Self::LoopStall,
        Self::RetriesExhausted,
        Self::Cancelled,
        Self::Killed,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ToolError => "tool_error",
            Self::Timeout => "timeout",
            Self::ProviderError => "provider_error",
            Self::BudgetExceeded => "budget_exceeded",
            Self::LoopStall => "loop_stall",
            Self::RetriesExhausted => "retries_exhausted",
            Self::Cancelled => "cancelled",
            Self::Killed => "killed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpanRecord {
    pub span_id: String,
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub kind: SpanKind,
    pub name: String,
    pub status: SpanStatus,
    pub conversation_id: Option<String>,
    pub plan_id: Option<String>,
    pub node_attempt_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
    pub failure_class: Option<String>,
    pub attributes_json: Option<String>,
    pub retention_pin: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub auth_method: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub cost_micro_usd: Option<i64>,
    pub duration_ms: Option<i64>,
    pub input_excerpt: Option<String>,
    pub output_excerpt: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

impl SpanRecord {
    pub fn strip_excerpts(&mut self) {
        self.input_excerpt = None;
        self.output_excerpt = None;
    }
}
