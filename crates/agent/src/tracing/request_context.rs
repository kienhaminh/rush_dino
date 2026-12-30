//! Bounded, redacted application-side model input, fetched separately from trace summaries.
use rushdino_common::{models::Role, Result};
use rushdino_providers::types::ChatRequest;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub const MAX_CONTEXT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextSection {
    pub label: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestContext {
    pub sections: Vec<ContextSection>,
}

impl RequestContext {
    pub fn capture(request: &ChatRequest, redact: impl Fn(&str, usize) -> (String, bool)) -> Self {
        let mut result = Self {
            sections: [
                "System prompt",
                "Workspace instructions",
                "Session context",
                "Tool definitions",
                "Messages",
                "Attached context",
                "Tool results",
            ]
            .into_iter()
            .map(|label| ContextSection {
                label: label.into(),
                content: String::new(),
                truncated: false,
            })
            .collect(),
        };
        let mut remaining = MAX_CONTEXT_BYTES;
        let mut add = |index: usize, text: &str| {
            let section = &mut result.sections[index];
            if remaining == 0 {
                section.truncated |= !text.is_empty();
                return;
            }
            let separator = if section.content.is_empty() {
                ""
            } else {
                "\n\n"
            };
            let (content, truncated) = redact(text, remaining.saturating_sub(separator.len()));
            if !content.is_empty() {
                section.content.push_str(separator);
                section.content.push_str(&content);
                remaining = remaining.saturating_sub(separator.len() + content.len());
            }
            section.truncated |= truncated;
        };
        if let Some(layers) = &request.system_layers {
            for (index, layer) in layers.iter().enumerate() {
                add(
                    if index == 0 {
                        0
                    } else if layer.starts_with("## User Preferences") {
                        2
                    } else {
                        1
                    },
                    layer,
                );
            }
        }
        let reads = crate::tool_orchestrator::space_reads(&request.messages);
        for message in &request.messages {
            if message.role == Role::System {
                if request.system_layers.is_none() {
                    add(0, &message.content);
                }
                continue;
            }
            let index = if message.is_ephemeral == Some(true) {
                5
            } else if message.role == Role::Tool {
                6
            } else {
                4
            };
            add(index, &format!("{:?}", message.role));
            if !reads.contains(message.id.as_str()) {
                add(index, &message.content);
            }
            for call in message.tool_calls.iter().flatten() {
                add(index, &format!("Tool call: {}", call.name));
                if matches!(
                    call.name.as_str(),
                    "space" | "artifact" | "documents" | "canvas" | "music"
                ) {
                    let mut args = call.arguments.clone();
                    crate::tool_orchestrator::strip_space_content(&call.name, &mut args);
                    add(index, &args.to_string());
                } else {
                    add(index, &call.arguments.to_string());
                }
            }
        }
        for tool in request.tools.iter().flatten() {
            add(
                3,
                &format!("{}\n{}\n{}", tool.name, tool.description, tool.parameters),
            );
        }
        result
    }
}

pub async fn get_request_context(
    pool: &SqlitePool,
    trace_id: &str,
    span_id: &str,
) -> Result<Option<RequestContext>> {
    let content: Option<String> = sqlx::query_scalar("SELECT c.content_json FROM trace_request_contexts c JOIN trace_spans s ON s.span_id = c.span_id WHERE s.trace_id = ? AND s.span_id = ?")
        .bind(trace_id).bind(span_id).fetch_optional(pool).await?;
    content
        .map(|value| {
            serde_json::from_str(&value)
                .map_err(|_| rushdino_common::AppError::Agent("Invalid recorded context".into()))
        })
        .transpose()
}

#[cfg(test)]
#[path = "request_context_tests.rs"]
mod tests;
