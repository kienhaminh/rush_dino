//! Read-only `session_read` tool allowing the nightly dreamer to inspect original conversations
//! (either around a memory's `source_seq` or across a session window) to verify real user feedback.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rushdino_common::models::Role;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    constants::{
        DREAM_AROUND_SEQ_AFTER, DREAM_AROUND_SEQ_BEFORE, DREAM_MESSAGE_PREVIEW_CHARS,
        DREAM_SESSION_READ_DEFAULT_LIMIT, DREAM_SESSION_READ_MAX_LIMIT,
    },
    react_loop::ToolOutput,
    session::{SessionStore, StoredMessage},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SessionReadAction {
    ListSessions,
    ReadSession,
    SearchMessages,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionReadArgs {
    action: SessionReadAction,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    around_seq: Option<i64>,
    #[serde(default)]
    after_seq: Option<i64>,
    #[serde(default)]
    include_older: Option<bool>,
    #[serde(default)]
    limit: Option<i64>,
}

/// Strictly read-only transcript inspector scoped to the dreaming agent.
pub struct SessionsTool {
    sessions: SessionStore,
    default_since: Option<DateTime<Utc>>,
}

impl SessionsTool {
    pub fn new(sessions: SessionStore, default_since: Option<DateTime<Utc>>) -> Self {
        Self {
            sessions,
            default_since,
        }
    }

    fn effective_since(&self, include_older: Option<bool>) -> Option<DateTime<Utc>> {
        if include_older.unwrap_or(false) {
            None
        } else {
            self.default_since
        }
    }
}

#[async_trait]
impl Tool for SessionsTool {
    fn name(&self) -> &str {
        "session_read"
    }

    fn description(&self) -> &str {
        "Read-only access to bot conversation timelines and messages to verify context and user feedback."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list_sessions", "read_session", "search_messages"],
                    "description": "Operation to perform."
                },
                "session_id": {
                    "type": "string",
                    "description": "Session ID to inspect (required for action='read_session')."
                },
                "query": {
                    "type": "string",
                    "description": "Substring query (required for action='search_messages')."
                },
                "around_seq": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Read a focused context window around a memory's source_seq (ignores date filter)."
                },
                "after_seq": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Optional sequence cursor to paginate forward in read_session."
                },
                "include_older": {
                    "type": "boolean",
                    "description": "Set true to search/read messages older than the previous dream timestamp."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": DREAM_SESSION_READ_MAX_LIMIT,
                    "description": format!("Maximum rows to return (default {DREAM_SESSION_READ_DEFAULT_LIMIT}).")
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: SessionReadArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let limit = parsed
            .limit
            .unwrap_or(DREAM_SESSION_READ_DEFAULT_LIMIT)
            .clamp(1, DREAM_SESSION_READ_MAX_LIMIT);
        let since = self.effective_since(parsed.include_older);

        match parsed.action {
            SessionReadAction::ListSessions => {
                match self
                    .sessions
                    .list_sessions_updated_since(since, limit)
                    .await
                {
                    Ok(items) if items.is_empty() => ToolOutput::ok("No matching sessions found."),
                    Ok(items) => {
                        let lines: Vec<String> = items
                            .into_iter()
                            .map(|s| {
                                let title = if s.title.trim().is_empty() {
                                    "(untitled)"
                                } else {
                                    s.title.trim()
                                };
                                format!(
                                    "- {} | bot={} | title={} | updated={}",
                                    s.id,
                                    s.bot_id,
                                    title,
                                    s.updated_at.to_rfc3339()
                                )
                            })
                            .collect();
                        ToolOutput::ok(lines.join("\n"))
                    }
                    Err(e) => ToolOutput::err(e.to_string()),
                }
            }
            SessionReadAction::ReadSession => {
                let Some(session_id) = parsed
                    .session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return ToolOutput::err("missing required field 'session_id' for read_session");
                };
                let msgs = if let Some(center) = parsed.around_seq {
                    self.sessions
                        .load_messages_around(
                            session_id,
                            center,
                            DREAM_AROUND_SEQ_BEFORE,
                            DREAM_AROUND_SEQ_AFTER,
                        )
                        .await
                } else {
                    self.sessions
                        .load_messages_window(session_id, since, parsed.after_seq, limit)
                        .await
                };
                match msgs {
                    Ok(items) if items.is_empty() => ToolOutput::ok(format!(
                        "No messages found in session '{session_id}' for the requested window."
                    )),
                    Ok(items) => {
                        let lines: Vec<String> = items.iter().map(format_message).collect();
                        ToolOutput::ok(lines.join("\n"))
                    }
                    Err(e) => ToolOutput::err(e.to_string()),
                }
            }
            SessionReadAction::SearchMessages => {
                let Some(query) = parsed
                    .query
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return ToolOutput::err("missing required field 'query' for search_messages");
                };
                match self.sessions.search_messages(query, since, limit).await {
                    Ok(hits) if hits.is_empty() => ToolOutput::ok("No matching messages found."),
                    Ok(hits) => {
                        let lines: Vec<String> = hits
                            .iter()
                            .map(|(sid, msg)| format!("[session={sid}] {}", format_message(msg)))
                            .collect();
                        ToolOutput::ok(lines.join("\n"))
                    }
                    Err(e) => ToolOutput::err(e.to_string()),
                }
            }
        }
    }
}

fn format_message(stored: &StoredMessage) -> String {
    let role = match stored.message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    };
    let preview = truncate_chars(stored.message.content.trim(), DREAM_MESSAGE_PREVIEW_CHARS);
    format!(
        "seq={} [{}] ({}): {}",
        stored.seq,
        role,
        stored.message.created_at.to_rfc3339(),
        preview
    )
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("...");
    out
}
