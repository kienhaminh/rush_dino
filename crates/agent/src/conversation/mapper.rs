use rushdino_common::time::parse_rfc3339;
use sqlx::Row;

use rushdino_common::{
    models::{Conversation, ConversationKind, Message, Role, ToolCall},
    AppError, Result,
};

pub fn map_conversation(row: sqlx::sqlite::SqliteRow) -> Result<Conversation> {
    let created_at = row.try_get::<String, _>("created_at")?;
    let updated_at = row.try_get::<String, _>("updated_at")?;
    let kind = row.try_get::<String, _>("kind")?;
    let kind = match kind.as_str() {
        "user" => ConversationKind::User,
        "agent" => ConversationKind::Agent,
        value => {
            return Err(AppError::Validation(format!(
                "invalid conversation kind {value:?}"
            )));
        }
    };

    Ok(Conversation {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        created_at: parse_rfc3339(&created_at)?,
        updated_at: parse_rfc3339(&updated_at)?,
        owner_id: row.try_get("owner_id")?,
        source: row.try_get("source")?,
        kind,
        parent_id: row.try_get("parent_id").ok().flatten(),
    })
}

pub fn map_message(row: sqlx::sqlite::SqliteRow) -> Result<Message> {
    let role = row.try_get::<String, _>("role")?;
    let tool_calls_raw: Option<String> = row.try_get("tool_calls")?;
    let tool_calls = tool_calls_raw
        .as_deref()
        .map(serde_json::from_str::<Vec<ToolCall>>)
        .transpose()
        .map_err(|e| AppError::Validation(format!("invalid stored tool_calls: {e}")))?;
    let content: String = row.try_get("content")?;
    let rich_content_raw: Option<String> = row.try_get("rich_content")?;
    let encoding: String = row.try_get("rich_content_encoding")?;
    let rich_content = crate::conversation_storage::decode_rich_content(
        &content,
        rich_content_raw.as_deref(),
        &encoding,
    )?;

    let thinking: Option<String> = row.try_get("thinking").unwrap_or(None);

    Ok(Message {
        tool_image: None,
        attachments: Vec::new(),
        id: row.try_get("id")?,
        role: parse_role(&role),
        content,
        tool_calls,
        rich_content,
        thinking,
        anthropic_content: row
            .try_get::<Option<String>, _>("anthropic_content")
            .unwrap_or(None)
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| AppError::Validation(format!("invalid stored Anthropic content: {e}")))?,
        trace_id: None,
        cache_breakpoint: None,
        is_ephemeral: None,
        system_layers: None,
        created_at: parse_rfc3339(&row.try_get::<String, _>("created_at")?)?,
    })
}

pub fn role_to_str(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

pub fn parse_role(value: &str) -> Role {
    match value {
        "system" => Role::System,
        "assistant" => Role::Assistant,
        "tool" => Role::Tool,
        _ => Role::User,
    }
}
