use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

/// A decoded, bounded tool result for the model. Never store the payload in
/// transcripts or traces. The text result remains useful when replayed alone.
#[derive(Clone)]
pub struct ToolImage {
    pub mime_type: &'static str,
    pub data: std::sync::Arc<[u8]>,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for ToolImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolImage")
            .field("mime_type", &self.mime_type)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// Transient multimodal input. User messages can carry any attachment, and
/// tool results can carry audio for the next model call. Never persisted.
#[derive(Clone)]
pub enum UserAttachment {
    Image(ToolImage),
    File {
        filename: String,
        mime_type: &'static str,
        data: std::sync::Arc<[u8]>,
    },
    Audio {
        filename: String,
        format: &'static str,
        mime_type: &'static str,
        data: std::sync::Arc<[u8]>,
    },
}

impl std::fmt::Debug for UserAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Image(img) => f.debug_tuple("Image").field(img).finish(),
            Self::File {
                filename,
                mime_type,
                data,
            } => f
                .debug_struct("File")
                .field("filename", filename)
                .field("mime_type", mime_type)
                .field("bytes", &data.len())
                .finish(),
            Self::Audio {
                filename,
                format,
                mime_type,
                data,
            } => f
                .debug_struct("Audio")
                .field("filename", filename)
                .field("format", format)
                .field("mime_type", mime_type)
                .field("bytes", &data.len())
                .finish(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub content: String,
    #[serde(skip)]
    pub tool_image: Option<ToolImage>,
    #[serde(skip)]
    pub attachments: Vec<UserAttachment>,
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<RichContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// Opaque Messages API blocks, in provider order, for exact tool-round replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_content: Option<Vec<Value>>,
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
            tool_image: None,
            attachments: Vec::new(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            anthropic_content: None,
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

/// Source for a private Telegram conversation paired by the operator.
pub const TELEGRAM_DM_SOURCE: &str = "telegram_dm";

pub const LOCAL_CONVERSATION_OWNER_ID: &str = "local";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    User,
    Agent,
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
    pub parent_id: Option<String>,
}
