use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use rushdino_common::Result;
use rushdino_security::guardrail::types::SourceTag;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellExecRequest {
    pub command: String,
    /// The directory the command may write in, and where it starts when `host_cwd` is unset.
    pub workspace: PathBuf,
    /// The runtime home, whose credentials and database the command cannot touch.
    pub runtime_home: PathBuf,
    /// Further directories the command may write in: the folders linked to the Project the
    /// agent works for. The server drops any that is not a project directory.
    pub writable: Vec<PathBuf>,
    pub host_cwd: Option<PathBuf>,
    pub timeout_secs: u64,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    /// The agent's run context for `rushdino` CLI calls, set as `RUSHDINO_CALLER`.
    pub caller: Option<crate::caller::Caller>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellExecResult {
    pub exit_status: String,
    pub stdout: String,
    pub stderr: String,
    pub cwd: PathBuf,
    /// Indicates where the command output originated, used by the guardrail
    /// pipeline to determine whether PromptShield scanning is warranted.
    pub source_tag: SourceTag,
}

/// Trusted provenance for a command issued by the main agent's `work` tool.
/// These values come from the persisted chat/run and provider tool call, never
/// from model supplied tool arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowToolContext {
    pub conversation_id: String,
    pub run_id: String,
    pub tool_call_id: String,
}

/// Trusted caller identity for a `command` tool call, taken from the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandCallContext {
    pub run_id: String,
    pub conversation_id: Option<String>,
    pub tool_call_id: String,
    pub delegated: bool,
    /// The trace and span the tool call runs under.
    pub trace: Option<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputRequestKind {
    Question,
    Form,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputFieldType {
    Text,
    Textarea,
    Select,
    Radio,
    Multiselect,
    Boolean,
    Checkbox,
    Number,
    Date,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldOption {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldCondition {
    pub field: String,
    pub equals: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputFormSection {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldSpec {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub field_type: InputFieldType,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<InputFieldOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<InputFieldCondition>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestSpec {
    #[serde(default = "default_input_schema_version")]
    pub version: u32,
    #[serde(default = "default_input_columns")]
    pub columns: u8,
    pub kind: InputRequestKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_label: Option<String>,
    pub fields: Vec<InputFieldSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<InputFormSection>,
}

fn default_input_schema_version() -> u32 {
    1
}

fn default_input_columns() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestPayload {
    pub spec: InputRequestSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputRequest {
    pub request_id: String,
    pub session_id: String,
    pub conversation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub payload: InputRequestPayload,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputRequestStatus {
    Submitted,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestResult {
    pub status: InputRequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Value>,
}

impl InputRequestResult {
    pub fn submitted(values: Value) -> Self {
        Self {
            status: InputRequestStatus::Submitted,
            values: Some(values),
        }
    }

    pub fn cancelled() -> Self {
        Self {
            status: InputRequestStatus::Cancelled,
            values: None,
        }
    }
}

/// Decides whether a coding agent may use a tool it asked permission for.
/// `Err` carries the denial reason shown to the agent.
#[async_trait]
pub trait ToolPermission: Send + Sync {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String>;
}

/// A task handed to a local coding-agent CLI such as Claude Code.
#[derive(Clone)]
pub struct CodingAgentTask {
    pub agent: String,
    pub prompt: String,
    pub cwd: PathBuf,
    /// The agent's own session id from an earlier outcome, to continue it.
    pub resume_session_id: Option<String>,
    pub timeout_secs: u64,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    /// When set, the agent asks it before each tool call it is not already allowed to make.
    pub permission: Option<Arc<dyn ToolPermission>>,
    /// Observation only; the adapter retains permission and process ownership.
    pub events: Option<Arc<dyn crate::coding_events::CodingAgentEventSink>>,
    /// Variables added to the agent process, such as an environment's `RUSHDINO_ENV_*`.
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodingAgentOutcome {
    pub agent_session_id: Option<String>,
    pub is_error: bool,
    pub result: String,
    /// One line per tool the agent used, e.g. `Bash: cargo test`.
    pub activity: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImageGenerationRequest {
    pub prompt: String,
    pub resolution: String,
    pub aspect_ratio: Option<String>,
    pub run_id: Option<String>,
}

#[async_trait]
pub trait SystemBroker: Send + Sync {
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult>;
    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult>;
    async fn discard_run_decisions(&self, _run_id: &str) -> Result<()> {
        Ok(())
    }
    /// Withdraws input request `request_id` whose asker stopped waiting; nothing when it is no
    /// longer pending.
    async fn withdraw_user_input(&self, _request_id: &str) -> Result<()> {
        Ok(())
    }
    /// Execute a Workflow command through the orchestration authority.
    ///
    /// The default keeps broker mocks and non-server embeddings source
    /// compatible while ensuring an unwired broker fails explicitly.
    async fn workflow(&self, _context: WorkflowToolContext, _args: Value) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "work commands are unavailable through this broker".to_owned(),
        ))
    }
    /// Manage a request and its dynamically planned processing phases.
    async fn task(&self, _context: WorkflowToolContext, _args: Value) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "task processing is unavailable through this broker".to_owned(),
        ))
    }
    /// Read a durable Workflow record through the orchestration authority.
    ///
    /// Cron jobs use this to inspect their referenced Workflow without depending
    /// on the retired workflow runner.
    async fn inspect_workflow(&self, _workflow_id: &str) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "work inspection is unavailable through this broker".to_owned(),
        ))
    }
    /// Start a scheduled Workflow run through the orchestration authority.
    async fn start_scheduled_workflow(
        &self,
        _workflow_id: &str,
        _cron_run_id: &str,
        _input: Option<&str>,
    ) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "scheduled work is unavailable through this broker".to_owned(),
        ))
    }
    /// Admit a documented command envelope; failures are envelopes too.
    async fn command(&self, _context: CommandCallContext, _request: Value) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "commands are unavailable through this broker".to_owned(),
        ))
    }
    /// Whether `run_id` executes under a command task, whose file access
    /// goes through the `files` commands only.
    async fn runs_command_task(&self, _run_id: &str) -> Result<bool> {
        Ok(false)
    }
    async fn run_coding_agent(&self, _task: CodingAgentTask) -> Result<CodingAgentOutcome> {
        Err(rushdino_common::AppError::Agent(
            "coding agents are unavailable through this broker".to_owned(),
        ))
    }

    async fn run_workflow_coding_agent(
        &self,
        _task: CodingAgentTask,
        _workflow_id: String,
        _attempt_id: String,
    ) -> Result<CodingAgentOutcome> {
        Err(rushdino_common::AppError::Validation(
            "Workflow coding-agent execution is unavailable.".into(),
        ))
    }
    /// The coding agents a Workflow script can run here: installed and signed in.
    async fn workflow_coding_agents(&self) -> Vec<String> {
        Vec::new()
    }
    async fn codex_image_available(&self) -> Result<bool> {
        Ok(false)
    }
    async fn generate_codex_image(&self, _request: ImageGenerationRequest) -> Result<Vec<u8>> {
        Err(rushdino_common::AppError::ProviderFailed(
            rushdino_common::provider_failure::ProviderFailure {
                kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
                http_status: None,
                message: "Codex image generation is unavailable through this broker".to_owned(),
            },
        ))
    }
    async fn generate_antigravity_image(
        &self,
        _request: ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        Err(rushdino_common::AppError::ProviderFailed(
            rushdino_common::provider_failure::ProviderFailure {
                kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
                http_status: None,
                message: "Antigravity image generation is unavailable through this broker"
                    .to_owned(),
            },
        ))
    }
}

pub type SharedSystemBroker = Arc<dyn SystemBroker>;
