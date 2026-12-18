use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextFormat {
    PlainText,
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTarget {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RichContentBlock {
    FormattedText {
        text: String,
        format: TextFormat,
    },
    CodeBlock {
        code: String,
        #[serde(default)]
        language: Option<String>,
    },
    LinkList {
        items: Vec<LinkTarget>,
    },
    Image {
        url: String,
        #[serde(default)]
        alt: Option<String>,
    },
    LinkButtons {
        items: Vec<LinkTarget>,
    },
    UiWidget {
        id: String,
        title: String,
        spec: Value,
        summary: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiWidgetData {
    pub id: String,
    pub title: String,
    pub spec: Value,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RichContent {
    #[serde(default)]
    pub fallback_text: String,
    #[serde(default)]
    pub blocks: Vec<RichContentBlock>,
}

impl RichContent {
    pub fn markdown(&self) -> Option<String> {
        if self.blocks.is_empty() {
            return (!self.fallback_text.is_empty()).then(|| self.fallback_text.clone());
        }
        let mut out = Vec::new();
        for block in &self.blocks {
            match block {
                RichContentBlock::FormattedText { text, .. } => {
                    if !text.is_empty() {
                        out.push(text.clone());
                    }
                }
                RichContentBlock::CodeBlock { code, language } => {
                    let lang = language.as_deref().unwrap_or("");
                    out.push(format!("```{lang}\n{code}\n```"));
                }
                RichContentBlock::LinkList { items } | RichContentBlock::LinkButtons { items } => {
                    for item in items {
                        out.push(format!("[{}]({})", item.label, item.url));
                    }
                }
                RichContentBlock::Image { url, alt } => {
                    let alt = alt.as_deref().unwrap_or("image");
                    out.push(format!("![{alt}]({url})"));
                }
                RichContentBlock::UiWidget { .. } => {}
            }
        }
        if !out.is_empty() {
            return Some(out.join("\n\n"));
        }
        let has_widgets = self
            .blocks
            .iter()
            .any(|b| matches!(b, RichContentBlock::UiWidget { .. }));
        if has_widgets {
            None
        } else {
            (!self.fallback_text.is_empty()).then(|| self.fallback_text.clone())
        }
    }

    pub fn ui_widgets(&self) -> Vec<UiWidgetData> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                RichContentBlock::UiWidget {
                    id,
                    title,
                    spec,
                    summary,
                } => Some(UiWidgetData {
                    id: id.clone(),
                    title: title.clone(),
                    spec: spec.clone(),
                    summary: summary.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    #[serde(default)]
    pub id: String,
    pub role: ChatRole,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default)]
    pub rich_content: Option<RichContent>,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default, rename = "traceId", alias = "trace_id")]
    pub trace_id: Option<String>,
}

impl ChatMessage {
    pub fn display_content(&self) -> String {
        if let Some(rich) = &self.rich_content
            && let Some(markdown) = rich.markdown()
        {
            return markdown;
        }
        self.content.clone()
    }
}

/// How the agent runtime marks the input of a turn of Dino's that something other than the
/// operator started (its `caller::turn_input`): this line, then a blank line, then the body.
const AGENT_TURN_MARK: &str = "[Started by agent ";
const AGENT_TURN_END: &str = ", not the user]\n\n";
/// How a batch of team updates (actor `team`) names each sender in its body.
const BATCH_SENDER_MARK: &str = "### Message from `";
/// Actors that are the app itself, not a bot: a retry after a failure and a routine.
const APP_ACTORS: [&str; 2] = ["recovery", "loop"];
/// How the server names an outside chat as a sender or recipient: `channel:<id>`.
pub const OUTSIDE_CHAT_PREFIX: &str = "channel:";
/// Prefixes of app-generated turns, including legacy room steps in saved conversations.
const APP_SENDER_PREFIXES: [&str; 3] = [OUTSIDE_CHAT_PREFIX, "trigger:", "system:room"];

/// The bots whose message started a turn of Dino's, or `None` when `content` is the
/// operator's own words. A batch names each sender once, in order; a turn the app itself
/// started names none.
pub fn turn_senders(content: &str) -> Option<Vec<String>> {
    let (actor, body) = content
        .strip_prefix(AGENT_TURN_MARK)?
        .split_once(AGENT_TURN_END)?;
    if APP_ACTORS.contains(&actor) || APP_SENDER_PREFIXES.iter().any(|p| actor.starts_with(p)) {
        return Some(Vec::new());
    }
    if actor != "team" {
        return Some(vec![actor.to_owned()]);
    }
    let mut senders: Vec<String> = Vec::new();
    for line in body.lines() {
        let Some(sender) = line
            .strip_prefix(BATCH_SENDER_MARK)
            .and_then(|rest| rest.split_once('`'))
            .map(|(sender, _)| sender)
            .filter(|sender| !sender.is_empty())
        else {
            continue;
        };
        if !senders.iter().any(|known| known == sender) {
            senders.push(sender.to_owned());
        }
    }
    Some(senders)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, alias = "owner_id")]
    pub owner_id: Option<String>,
    pub source: String,
    pub kind: String,
    #[serde(default, alias = "created_at")]
    pub created_at: Option<String>,
    #[serde(default, alias = "updated_at")]
    pub updated_at: Option<String>,
    #[serde(default, alias = "parent_id")]
    pub parent_id: Option<String>,
}

impl ConversationSummary {
    pub fn display_title(&self) -> String {
        if let Some(title) = &self.title
            && !title.trim().is_empty()
        {
            return title.clone();
        }
        let mut chars = self.source.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => self.id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ConversationListResponse {
    pub items: Vec<ConversationSummary>,
}

pub struct ConversationSelection;

impl ConversationSelection {
    pub const DESKTOP_DEFAULT_ID: &'static str = "desktop";

    pub fn resolve(persisted_id: Option<&str>, available: &[ConversationSummary]) -> String {
        if let Some(id) = persisted_id
            && available.iter().any(|c| c.id == id)
        {
            return id.to_owned();
        }
        if let Some(desktop) = available.iter().find(|c| c.id == Self::DESKTOP_DEFAULT_ID) {
            return desktop.id.clone();
        }
        if let Some(first) = available.first() {
            return first.id.clone();
        }
        Self::DESKTOP_DEFAULT_ID.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default, alias = "chat_ready")]
    pub chat_ready: Option<bool>,
    #[serde(default, alias = "connection_required")]
    pub connection_required: Option<bool>,
    #[serde(default, alias = "uptime_secs")]
    pub uptime_secs: Option<u64>,
    #[serde(default, alias = "effective_profile_id")]
    pub effective_profile_id: Option<String>,
    #[serde(default, alias = "runtime_unavailable_error")]
    pub runtime_unavailable_error: Option<String>,
    /// `rushdino` on RushDino servers; finding servers on the tailnet looks for it.
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default, alias = "server_name")]
    pub server_name: Option<String>,
    /// The API generation the server speaks; servers from before device keys send none (1).
    #[serde(default, alias = "api_version")]
    pub api_version: Option<u32>,
    /// The oldest desktop API generation the server still accepts.
    #[serde(default, alias = "min_client_api_version")]
    pub min_client_api_version: Option<u32>,
}

/// The machine a server runs on (`host` of `GET /api/system/summary`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHost {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub version: String,
    #[serde(default)]
    pub platform: Option<String>,
}

impl ServerHost {
    /// `vps-1 · Linux x86_64 · Railway`.
    pub fn describe(&self) -> String {
        let os = match self.os.as_str() {
            "linux" => "Linux",
            "macos" => "macOS",
            "windows" => "Windows",
            other => other,
        };
        let mut parts = vec![self.name.clone(), format!("{os} {}", self.arch)];
        parts.extend(self.platform.clone());
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationRun {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub active_tool: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub abort_requested: Option<bool>,
    /// The run's trace, written span by span while it works.
    #[serde(default, rename = "traceId", alias = "trace_id")]
    pub trace_id: Option<String>,
    /// The bot's own step plan for this run. Only the current step's title is shown.
    #[serde(default)]
    pub plan: Vec<RunPlanStep>,
}

/// One step of a run's plan, as the bot wrote it with `update_plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPlanStep {
    pub title: String,
    /// `pending`, `in_progress` or `done`.
    #[serde(default)]
    pub status: String,
}

impl ConversationRun {
    /// Title of the step the bot is on: the one in progress, else the first not yet done.
    pub fn current_step(&self) -> Option<&str> {
        let open = |status: &str| self.plan.iter().find(|step| step.status == status);
        open("in_progress")
            .or_else(|| open("pending"))
            .map(|step| step.title.trim())
            .filter(|title| !title.is_empty())
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "failed" | "aborted")
    }

    pub fn is_failed(&self) -> bool {
        self.state == "failed"
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.state.as_str(),
            "queued" | "running" | "awaiting_approval" | "awaiting_input"
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputFieldType {
    Text,
    Textarea,
    Select,
    Multiselect,
    Boolean,
    Number,
    Radio,
    Checkbox,
    Date,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputFieldOption {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputFieldCondition {
    pub field: String,
    pub equals: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputFormSection {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputFieldSpec {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub field_type: InputFieldType,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub default_value: Option<Value>,
    #[serde(default)]
    pub options: Vec<InputFieldOption>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub visible_when: Option<InputFieldCondition>,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    #[serde(default)]
    pub min_length: Option<usize>,
    #[serde(default)]
    pub max_length: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestSpec {
    #[serde(default = "default_spec_kind")]
    pub kind: String,
    #[serde(default = "default_spec_version")]
    pub version: u32,
    #[serde(default = "default_spec_columns")]
    pub columns: u8,
    #[serde(default)]
    pub sections: Vec<InputFormSection>,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub submit_label: Option<String>,
    #[serde(default)]
    pub cancel_label: Option<String>,
    pub fields: Vec<InputFieldSpec>,
}

fn default_spec_kind() -> String {
    "form".to_owned()
}

fn default_spec_version() -> u32 {
    1
}

fn default_spec_columns() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestPayload {
    pub spec: InputRequestSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    SandboxWiden,
    ShellGuardLift,
    Browser,
    Connector,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalMetadata {
    pub kind: ApprovalKind,
    pub bot_name: String,
    pub summary: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub scope_note: Option<String>,
    pub field_name: String,
    pub allow_value: String,
    pub allow_label: String,
    #[serde(default)]
    pub allow_once_value: Option<String>,
    #[serde(default)]
    pub allow_once_label: Option<String>,
    pub deny_value: String,
    pub deny_label: String,
    /// Answers that allow more than this one call (this chat, always for this bot). Only a
    /// click picks one; a typed "allow" is the plain allow.
    #[serde(default)]
    pub wider: Vec<ApprovalChoice>,
}

/// One extra answer on an approval card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalChoice {
    pub value: String,
    pub label: String,
}

/// How a paused run was going, as the server's check of its steps found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausedVerdict {
    Progressing,
    Found,
    Looping,
}

/// A routine run nobody watched reached its step limit and waits for Keep going or Stop here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPausedMetadata {
    pub bot_name: String,
    #[serde(default)]
    pub routine: Option<String>,
    pub verdict: PausedVerdict,
    pub summary: String,
    #[serde(default)]
    pub found: Option<String>,
    #[serde(default)]
    pub repeated: Option<String>,
    pub steps: usize,
    pub field_name: String,
    pub keep_going_value: String,
    pub stop_value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequest {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<crate::client::computer::ClientTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<RunPausedMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    pub payload: InputRequestPayload,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputRequestStatus {
    Submitted,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestDecision {
    pub status: InputRequestStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestResponse {
    pub request_id: String,
    pub status: InputRequestStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationState {
    #[serde(default)]
    pub active_run: Option<ConversationRun>,
    #[serde(default)]
    pub pending_input_requests: Vec<InputRequest>,
    #[serde(default)]
    pub epoch_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayOrder {
    pub created_at_text: String,
    pub stream: i32,
    pub position: String,
}

impl DisplayOrder {
    pub fn row_id(&self) -> i64 {
        self.position.parse::<i64>().unwrap_or(0)
    }

    pub fn cmp_order(&self, other: &Self) -> std::cmp::Ordering {
        self.created_at_text
            .cmp(&other.created_at_text)
            .then_with(|| self.stream.cmp(&other.stream))
            .then_with(|| self.row_id().cmp(&other.row_id()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayMessage {
    pub message: ChatMessage,
    pub order: DisplayOrder,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConversationUpdates {
    #[serde(rename_all = "camelCase")]
    Snapshot {
        #[serde(default)]
        id: Option<String>,
        cursor: String,
        messages: Vec<DisplayMessage>,
        #[serde(default)]
        older_cursor: Option<String>,
        #[serde(default)]
        state: Option<ConversationState>,
    },
    #[serde(rename_all = "camelCase")]
    Delta {
        #[serde(default)]
        id: Option<String>,
        cursor: String,
        #[serde(default)]
        upserts: Vec<DisplayMessage>,
        #[serde(default)]
        removed_message_ids: Vec<String>,
        #[serde(default)]
        run_upserts: Vec<ConversationRun>,
        #[serde(default)]
        removed_run_ids: Vec<String>,
        #[serde(default)]
        state: Option<ConversationState>,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationHistory {
    #[serde(default)]
    pub id: Option<String>,
    pub messages: Vec<DisplayMessage>,
    #[serde(default)]
    pub older_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSteering {
    pub run_id: String,
    pub request_id: String,
}

impl ChatSteering {
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            request_id: uuid::Uuid::new_v4().to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateConversationRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDetailResponse {
    pub snapshot: ConversationRun,
    #[serde(default)]
    pub events: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMessage {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reply_to_message_id: Option<String>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub mission_id: Option<String>,
    #[serde(default)]
    pub loop_id: Option<String>,
    #[serde(default)]
    pub rich_content: Option<RichContent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamActivityPage {
    #[serde(default)]
    pub items: Vec<TeamMessage>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictationCapabilities {
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Off,
    Download,
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StagedUpdateInfo {
    pub version: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckReceipt {
    pub at: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastUpdateReceipt {
    pub version: String,
    pub status: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFailureReceipt {
    pub version: String,
    pub message: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedInstallInfo {
    pub version: String,
    pub phase: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostedUpdateInfo {
    pub deployment_id: String,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusSnapshot {
    #[serde(default)]
    pub hosted_update: Option<HostedUpdateInfo>,
    pub current_version: String,
    pub install_supported: bool,
    pub managed_service: bool,
    #[serde(default)]
    pub mode: Option<UpdateMode>,
    pub effective_mode: UpdateMode,
    #[serde(default)]
    pub held_version: Option<String>,
    #[serde(default)]
    pub staged: Option<StagedUpdateInfo>,
    #[serde(default)]
    pub last_check: Option<UpdateCheckReceipt>,
    #[serde(default)]
    pub last_update: Option<LastUpdateReceipt>,
    #[serde(default)]
    pub failure: Option<UpdateFailureReceipt>,
    #[serde(default)]
    pub interrupted_install: Option<InterruptedInstallInfo>,
    #[serde(default)]
    pub apply_requested: bool,
}
