use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use rushdino_common::Result;
use rushdino_security::guardrail::types::SourceTag;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellExecRequest {
    pub command: String,
    /// The workspace directory, and where the command starts when `host_cwd` is unset.
    pub workspace: PathBuf,
    /// The runtime home, passed for workspace resolution.
    pub runtime_home: PathBuf,
    /// The workspace is a Space folder pinned to the mission (`crate::mission_folders`).
    pub workspace_fenced: bool,
    pub host_cwd: Option<PathBuf>,
    pub timeout_secs: u64,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    /// The agent the command runs for; its shell gets a caller token bound to it (ADR 0061).
    pub caller: Option<crate::caller::Caller>,
    /// Run under the OS guard on bot shells (`crate::shell_runner::guarded_shell`). Only a
    /// command the operator allowed to run once without it sets this to `false`.
    pub os_guard: bool,
}

/// Resolved working directory for a `ShellExecRequest`, what the server adds to its
/// environment (for a bot's command: the egress proxy it connects through), and the fence its
/// OS guard holds it to (`crate::sandbox::fence_for`).
#[derive(Debug)]
pub struct ShellLaunch {
    pub workspace: PathBuf,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub fence: rushdino_security::fence::Fence,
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
    /// What the sandbox refused the command.
    pub blocked: crate::sandbox::Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputRequestKind {
    Question,
    Form,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldOption {
    pub label: String,
    pub value: String,
    /// One line under the label: what picking it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The choice the asker suggests; the card marks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
}

impl InputFieldOption {
    /// A choice shown as `label` that answers `value`.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldCondition {
    /// Name of the field to watch.
    pub field: String,
    /// The value of that field that shows this one.
    pub equals: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputFormSection {
    /// What fields name in `section` to sit in this group.
    pub id: String,
    /// Heading shown above the group.
    pub title: String,
    /// Text shown under the heading.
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    SandboxWiden,
    ShellGuardLift,
    Browser,
    Connector,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalMetadata {
    pub kind: ApprovalKind,
    pub bot_name: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_note: Option<String>,
    pub field_name: String,
    pub allow_value: String,
    pub allow_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_once_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_once_label: Option<String>,
    pub deny_value: String,
    pub deny_label: String,
}

/// How a paused run was going, as the check of its steps at its step limit found it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PausedVerdict {
    /// It was getting somewhere; more steps would likely finish it.
    Progressing,
    /// It has results the user can use now.
    Found,
    /// It kept doing the same thing without getting further.
    Looping,
}

/// What the card of a paused run shows: a routine run nobody was watching reached its step limit
/// and waits for the user to keep it going or stop it (`crate::engine::run_pause`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunPausedMetadata {
    pub bot_name: String,
    /// The routine the run belongs to, when it has a name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    pub verdict: PausedVerdict,
    /// One line, for the user: how far the run got.
    pub summary: String,
    /// The results so far, when `verdict` is `found`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// What the run kept doing, when `verdict` is `looping`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated: Option<String>,
    /// Tool steps the run has taken.
    pub steps: usize,
    pub field_name: String,
    pub keep_going_value: String,
    pub stop_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<crate::ClientTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<RunPausedMetadata>,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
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

#[derive(Debug, Clone)]
pub struct ImageGenerationRequest {
    pub prompt: String,
    pub resolution: String,
    pub aspect_ratio: Option<String>,
    pub run_id: Option<String>,
}

#[async_trait]
pub trait ShellExecutor: Send + Sync {
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult>;

    /// Resolves where and how `request`'s command would start, with the same refusals, directory
    /// and fence as `execute_shell`, without running it.
    async fn prepare_shell(&self, _request: &ShellExecRequest) -> Result<ShellLaunch> {
        Err(rushdino_common::AppError::Agent(
            "background processes are unavailable through this broker".to_owned(),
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
}

#[async_trait]
pub trait UserInputBroker: Send + Sync {
    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult>;

    async fn discard_run_decisions(&self, _run_id: &str) -> Result<()> {
        Ok(())
    }

    /// Withdraws input request `request_id` whose asker stopped waiting; nothing when it is no
    /// longer pending.
    async fn withdraw_user_input(&self, _request_id: &str) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
pub trait ImageGenerator: Send + Sync {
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

pub trait SystemBroker: ShellExecutor + UserInputBroker + ImageGenerator {}

impl<T: ShellExecutor + UserInputBroker + ImageGenerator> SystemBroker for T {}

pub type SharedShellExecutor = Arc<dyn ShellExecutor>;
pub type SharedUserInputBroker = Arc<dyn UserInputBroker>;
pub type SharedImageGenerator = Arc<dyn ImageGenerator>;
pub type SharedSystemBroker = Arc<dyn SystemBroker>;
