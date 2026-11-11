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
    /// Confine writes strictly to the assigned workspace, regardless of permission policy.
    pub workspace_only: bool,
    /// Operator policy captured once for this launch, independent of the caller token.
    pub permission_policy: crate::caller::PermissionPolicy,
    pub host_cwd: Option<PathBuf>,
    pub timeout_secs: u64,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    /// The agent the command runs for; its shell gets a caller token bound to it (ADR 0061).
    pub caller: Option<crate::caller::Caller>,
}

/// How a shell command of a `ShellExecRequest` starts: its resolved directory, the fence it runs
/// in (none where the fence is unavailable) and the environment it adds.
#[derive(Debug)]
pub struct ShellLaunch {
    pub workspace: PathBuf,
    pub cwd: PathBuf,
    pub fence: Option<crate::seatbelt::Fence>,
    pub env: Vec<(String, String)>,
    /// The caller token in `env`, for an agent's command; whoever runs the command holds it until
    /// the command ends, which revokes it (ADR 0061).
    pub caller_token: Option<crate::caller_tokens::CallerToken>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ShellApprovalDetails>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShellApprovalDetails {
    pub command: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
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
    /// Server-owned receipt for the displayed shell action on durable recovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_view_receipt: Option<String>,
}

impl InputRequestResult {
    pub fn submitted(values: Value) -> Self {
        Self {
            status: InputRequestStatus::Submitted,
            values: Some(values),
            approval_view_receipt: None,
        }
    }

    pub fn cancelled() -> Self {
        Self {
            status: InputRequestStatus::Cancelled,
            values: None,
            approval_view_receipt: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageGenerationRequest {
    pub prompt: String,
    pub resolution: String,
    pub aspect_ratio: Option<String>,
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMessageRequest {
    pub conversation_id: String,
    pub run_id: String,
    pub text: String,
}

#[async_trait]
pub trait SystemBroker: Send + Sync {
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult>;
    /// Trusted CLI operations that do not start a host shell: command-task catalog calls and
    /// runtime waits. Returning None leaves ordinary shell admission unchanged.
    async fn execute_cli(&self, _request: &ShellExecRequest) -> Result<Option<ShellExecResult>> {
        Ok(None)
    }

    async fn send_user_message(&self, _request: UserMessageRequest) -> Result<String> {
        Err(rushdino_common::AppError::Agent(
            "sending a user message is unavailable through this broker".into(),
        ))
    }
    /// Resolves where and how `request`'s command would start, with the same refusals, directory
    /// and fence as `execute_shell`, without running it.
    async fn prepare_shell(&self, _request: &ShellExecRequest) -> Result<ShellLaunch> {
        Err(rushdino_common::AppError::Agent(
            "background processes are unavailable through this broker".to_owned(),
        ))
    }
    /// Issues execution credentials after the launch has been authorized.
    async fn activate_shell(
        &self,
        _request: &ShellExecRequest,
        _launch: ShellLaunch,
    ) -> Result<ShellLaunch> {
        Err(rushdino_common::AppError::Agent(
            "shell activation is unavailable through this broker".into(),
        ))
    }
    /// Executes the exact launch prepared and authorized by the caller.
    async fn execute_prepared_shell(
        &self,
        _request: ShellExecRequest,
        _launch: ShellLaunch,
    ) -> Result<ShellExecResult> {
        Err(rushdino_common::AppError::Agent(
            "prepared shell execution is unavailable through this broker".into(),
        ))
    }
    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult>;
    async fn resume_shell(&self, _id: &str) -> Result<ShellExecResult> {
        Err(rushdino_common::AppError::Agent(
            "durable shell execution is unavailable".into(),
        ))
    }
    /// Waits for a shell approval; implementations may retain it longer than ordinary questions.
    async fn request_shell_approval(&self, request: InputRequest) -> Result<InputRequestResult> {
        self.request_user_input(request).await
    }
    async fn discard_run_decisions(&self, _run_id: &str) -> Result<()> {
        Ok(())
    }
    /// Withdraws input request `request_id` whose asker stopped waiting; nothing when it is no
    /// longer pending.
    async fn withdraw_user_input(&self, _request_id: &str) -> Result<()> {
        Ok(())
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
    async fn validate_scheduled_task(&self, _target: &Value) -> Result<()> {
        Err(rushdino_common::AppError::Agent(
            "scheduled Tasks are unavailable through this broker".into(),
        ))
    }
    async fn start_scheduled_task(&self, _target: &Value, _cron_run_id: &str) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "scheduled Tasks are unavailable through this broker".into(),
        ))
    }
    async fn inspect_scheduled_task(&self, _task_id: &str) -> Result<Value> {
        Err(rushdino_common::AppError::Agent(
            "scheduled Tasks are unavailable through this broker".into(),
        ))
    }
    /// Whether `run_id` executes under a command task, whose file access
    /// goes through the `files` commands only.
    async fn runs_command_task(&self, _run_id: &str) -> Result<bool> {
        Ok(false)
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
