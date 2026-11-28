//! Operational tool for the Build Space (`builtin:build`).

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{tool_registry::Tool, AgentRuntime};
use rushdino_common::{AppError, Result};

use super::{opt_str, required_str, to_pretty_json};
use crate::build_space_domain::{
    get_session_detail, list_sessions_rows, load_repos_with_meta, measure_repo_disk,
    measure_session_disk, update_session_row, UpdateSessionRequest,
};

pub struct BuildSpaceTool {
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
}

impl BuildSpaceTool {
    pub fn new(pool: Arc<SqlitePool>, runtime: Arc<AgentRuntime>) -> Self {
        Self { pool, runtime }
    }
}

#[async_trait]
impl Tool for BuildSpaceTool {
    fn name(&self) -> &str {
        "build_space"
    }

    fn description(&self) -> &str {
        "Inspect and update Build Space repositories and sessions."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "list_repos",
                        "list_sessions",
                        "get_session",
                        "update_session",
                        "session_disk",
                        "repo_disk"
                    ],
                    "description": "Build Space operation to run"
                },
                "id": { "type": "string", "description": "Build session or repo identifier" },
                "repo_id": { "type": "string", "description": "Filter Build sessions by repo id" },
                "status": { "type": "string", "description": "Filter status (list_sessions) or next status (update_session)" },
                "title": { "type": "string", "description": "Updated session title (update_session)" },
                "summary": { "type": "string", "description": "Updated session summary (update_session)" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = required_str(&args, "action")?;
        let out = match action.as_str() {
            "list_repos" => {
                let items = load_repos_with_meta(self.pool.as_ref(), None).await?;
                json!({ "items": items })
            }
            "list_sessions" => {
                let items = list_sessions_rows(
                    &self.pool,
                    self.runtime.as_ref(),
                    args.get("status").and_then(Value::as_str),
                    args.get("repo_id").and_then(Value::as_str),
                )
                .await?;
                json!({ "items": items })
            }
            "get_session" => {
                let id = required_str(&args, "id")?;
                get_session_detail(&self.pool, self.runtime.as_ref(), &id).await?
            }
            "update_session" => {
                let id = required_str(&args, "id")?;
                let updated = update_session_row(
                    &self.pool,
                    self.runtime.as_ref(),
                    &id,
                    UpdateSessionRequest {
                        title: opt_str(&args, "title"),
                        status: opt_str(&args, "status"),
                        summary: opt_str(&args, "summary"),
                    },
                )
                .await?;
                json!(updated)
            }
            "session_disk" => {
                let id = required_str(&args, "id")?;
                measure_session_disk(&self.pool, self.runtime.as_ref(), &id).await?
            }
            "repo_disk" => {
                let id = required_str(&args, "id")?;
                measure_repo_disk(self.pool.as_ref(), &id).await?
            }
            other => {
                return Err(AppError::Validation(format!(
                    "unknown build action: {other}"
                )));
            }
        };
        to_pretty_json(&out)
    }
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
