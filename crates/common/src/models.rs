use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;

use crate::rich_content::RichContent;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub content: String,
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<RichContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "traceId")]
    pub trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_breakpoint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_ephemeral: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_layers: Option<Vec<String>>,
    pub created_at: DateTime<Utc>,
}

impl Message {
    /// Construct a minimal message. Optional fields (`tool_calls`, `rich_content`,
    /// `thinking`) default to `None`; `created_at` defaults to now.
    /// Use struct update syntax for non-default values:
    /// ```rust,no_run
    /// # use rushdino_common::models::{Message, Role};
    /// # let (id, calls) = ("id".to_owned(), vec![]);
    /// Message { tool_calls: Some(calls), ..Message::new(id, Role::Assistant, "content") };
    /// ```
    pub fn new(id: impl Into<String>, role: Role, content: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role,
            content: content.into(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        }
    }
}

/// The operator's conversation in the macOS app. The schema seeds it.
pub const DESKTOP_CONVERSATION_ID: &str = "desktop";

pub const LOCAL_CONVERSATION_OWNER_ID: &str = "local";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    User,
    Agent,
}

impl Conversation {
    /// Rejects Activity that claims a project other than the persisted binding.
    pub fn admit_project(&self, claimed: Option<&str>) -> crate::Result<()> {
        match claimed {
            Some(project) if self.project_id.as_deref() != Some(project) => {
                Err(crate::AppError::Conflict(format!(
                    "conversation {} is not bound to project {project}",
                    self.id
                )))
            }
            _ => Ok(()),
        }
    }
}

impl ConversationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub owner_id: String,
    pub source: String,
    pub kind: ConversationKind,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct StoredMessage {
    pub id: String,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub tool_calls: Option<String>,
    pub rich_content: Option<String>,
    pub thinking: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Job {
    pub id: String,
    pub instructions: String,
    pub status: String,
    pub result: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}
