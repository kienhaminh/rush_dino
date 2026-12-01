//! Operational tool for the Build Space (`builtin:build`).

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{
    background_processes::BackgroundProcesses, current_tool_execution_context, tool_registry::Tool,
    AgentRuntime,
};
use rushdino_common::{AppError, Result};

use super::{opt_str, required_str, to_pretty_json};
use crate::spaces::build::{
    create_thread, delete_session_and_worktree, delete_thread, get_session_detail,
    list_sessions_rows, load_overview, load_repo_by_id, load_repos_with_meta, load_session_by_id,
    measure_repo_disk, measure_session_disk, read_session_git_status, set_pin_row, update_repo_row,
    update_session_row, update_thread, ThreadAuthor, ThreadChange, UpdateSessionRequest,
};

pub struct BuildSpaceTool {
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    background_processes: Arc<BackgroundProcesses>,
}

impl BuildSpaceTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        runtime: Arc<AgentRuntime>,
        background_processes: Arc<BackgroundProcesses>,
    ) -> Self {
        Self {
            pool,
            runtime,
            background_processes,
        }
    }
}

#[async_trait]
impl Tool for BuildSpaceTool {
    fn name(&self) -> &str {
        "build_space"
    }

    fn description(&self) -> &str {
        "Inspect, update, pin, and delete Build Space sessions, manage Build repos, and (Dino only) name a session's threads."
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
                        "delete_session",
                        "session_git",
                        "session_disk",
                        "repo_disk",
                        "pin_session",
                        "pin_repo",
                        "rename_repo",
                        "overview",
                        "create_thread",
                        "update_thread",
                        "delete_thread"
                    ],
                    "description": "Build Space operation to run"
                },
                "id": { "type": "string", "description": "Build session or repo identifier" },
                "repo_id": { "type": "string", "description": "Filter Build sessions by repo id" },
                "status": { "type": "string", "description": "Filter status (list_sessions) or next status (update_session)" },
                "title": { "type": "string", "description": "Updated session title (update_session)" },
                "summary": { "type": "string", "description": "Updated session summary (update_session)" },
                "force": { "type": "boolean", "description": "Discard uncommitted worktree changes when deleting a session (delete_session, default false)" },
                "pinned": { "type": "boolean", "description": "Whether to pin or unpin (pin_session, pin_repo)" },
                "name": { "type": "string", "description": "New project display name (rename_repo) or thread name, 1-40 characters (create_thread, update_thread)" },
                "thread_id": { "type": "string", "description": "Thread identifier (update_thread, delete_thread); file a task under it with the board label `build-thread:<thread_id>`" },
                "description": { "type": "string", "description": "One-line thread description, up to 280 characters (create_thread, update_thread)" },
                "position": { "type": "integer", "description": "New place of the thread in the session's order, from 0 (update_thread)" }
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
            "delete_session" => {
                let id = required_str(&args, "id")?;
                let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
                delete_session_and_worktree(
                    self.pool.as_ref(),
                    self.background_processes.as_ref(),
                    &id,
                    force,
                )
                .await?;
                json!({ "deleted": true, "id": id })
            }
            "session_git" => {
                let id = required_str(&args, "id")?;
                let status =
                    read_session_git_status(&self.pool, self.runtime.as_ref(), &id).await?;
                json!(status)
            }
            "session_disk" => {
                let id = required_str(&args, "id")?;
                measure_session_disk(&self.pool, self.runtime.as_ref(), &id).await?
            }
            "repo_disk" => {
                let id = required_str(&args, "id")?;
                measure_repo_disk(self.pool.as_ref(), &id).await?
            }
            "pin_session" => {
                let id = required_str(&args, "id")?;
                let pinned = required_bool(&args, "pinned")?;
                set_pin_row(self.pool.as_ref(), "build_sessions", &id, pinned).await?;
                json!(load_session_by_id(&self.pool, self.runtime.as_ref(), &id).await?)
            }
            "pin_repo" => {
                let id = required_str(&args, "id")?;
                let pinned = required_bool(&args, "pinned")?;
                set_pin_row(self.pool.as_ref(), "build_repos", &id, pinned).await?;
                json!(load_repo_by_id(self.pool.as_ref(), &id).await?)
            }
            "rename_repo" => {
                let id = required_str(&args, "id")?;
                let name = required_str(&args, "name")?;
                json!(update_repo_row(self.pool.as_ref(), &id, &name).await?)
            }
            "overview" => {
                let id = required_str(&args, "id")?;
                json!(load_overview(&self.pool, self.runtime.as_ref(), &id).await?)
            }
            "create_thread" | "update_thread" | "delete_thread" => {
                let id = required_str(&args, "id")?;
                let session = load_session_by_id(&self.pool, self.runtime.as_ref(), &id).await?;
                let context = current_tool_execution_context();
                let author = ThreadAuthor {
                    actor_id: context.as_ref().map_or("", |ctx| ctx.actor_id.as_str()),
                    mission_id: context.as_ref().and_then(|ctx| ctx.mission_id.as_deref()),
                };
                match action.as_str() {
                    "create_thread" => json!(
                        create_thread(
                            self.pool.as_ref(),
                            &session,
                            author,
                            &required_str(&args, "name")?,
                            &opt_str(&args, "description").unwrap_or_default(),
                        )
                        .await?
                    ),
                    "update_thread" => {
                        let thread_id = required_str(&args, "thread_id")?;
                        let change = ThreadChange {
                            name: opt_str(&args, "name"),
                            description: opt_str(&args, "description"),
                            position: args.get("position").and_then(Value::as_i64),
                        };
                        json!(
                            update_thread(self.pool.as_ref(), &session, author, &thread_id, change)
                                .await?
                        )
                    }
                    _ => {
                        let thread_id = required_str(&args, "thread_id")?;
                        delete_thread(self.pool.as_ref(), &session, author, &thread_id).await?;
                        json!({ "deleted": true, "threadId": thread_id })
                    }
                }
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

fn required_bool(args: &Value, key: &str) -> Result<bool> {
    args.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| AppError::Validation(format!("{key} must be a boolean")))
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
