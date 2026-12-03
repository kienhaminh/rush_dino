//! Operational tool for the Build Space (`builtin:build`).

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{
    background_processes::BackgroundProcesses, AgentRuntime, ToolContext, ToolMetadata, TypedTool,
};
use rushdino_common::Result;

use super::{require_bool, require_non_empty};
use crate::spaces::build::{BuildStore, ThreadAuthor, ThreadChange, UpdateSessionRequest};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildAction {
    ListRepos,
    ListSessions,
    GetSession,
    UpdateSession,
    DeleteSession,
    SessionGit,
    SessionDisk,
    RepoDisk,
    PinSession,
    PinRepo,
    RenameRepo,
    Overview,
    CreateThread,
    UpdateThread,
    DeleteThread,
}

#[derive(Deserialize, JsonSchema)]
pub struct BuildSpaceArgs {
    /// Build Space operation to run
    pub action: BuildAction,
    /// Build session or repo identifier
    pub id: Option<String>,
    /// Filter Build sessions by repo id
    pub repo_id: Option<String>,
    /// Filter status (`list_sessions`) or next status (`update_session`)
    pub status: Option<String>,
    /// Updated session title (`update_session`)
    pub title: Option<String>,
    /// Updated session summary (`update_session`)
    pub summary: Option<String>,
    /// Discard uncommitted worktree changes when deleting a session (`delete_session`, default false)
    pub force: Option<bool>,
    /// Whether to pin or unpin (`pin_session`, `pin_repo`)
    pub pinned: Option<bool>,
    /// New project display name (`rename_repo`) or thread name, 1-40 characters (`create_thread`, `update_thread`)
    pub name: Option<String>,
    /// Thread identifier (`update_thread`, `delete_thread`); file a task under it with the board label `build-thread:<thread_id>`
    pub thread_id: Option<String>,
    /// One-line thread description, up to 280 characters (`create_thread`, `update_thread`)
    pub description: Option<String>,
    /// New place of the thread in the session's order, from 0 (`update_thread`)
    pub position: Option<i64>,
}

pub struct BuildSpaceTool {
    store: BuildStore,
    runtime: Arc<AgentRuntime>,
    background_processes: Arc<BackgroundProcesses>,
}

impl BuildSpaceTool {
    pub(crate) fn new(
        store: BuildStore,
        runtime: Arc<AgentRuntime>,
        background_processes: Arc<BackgroundProcesses>,
    ) -> Self {
        Self {
            store,
            runtime,
            background_processes,
        }
    }

    async fn call_thread_action(&self, ctx: &ToolContext, args: BuildSpaceArgs) -> Result<Value> {
        let id = require_non_empty(args.id, "id")?;
        let session = self.store.load_session(self.runtime.as_ref(), &id).await?;
        let author = ThreadAuthor {
            actor_id: ctx.actor_id.as_str(),
            mission_id: ctx.mission_id.as_deref(),
        };
        match args.action {
            BuildAction::CreateThread => Ok(json!(
                self.store
                    .create_thread(
                        &session,
                        author,
                        &require_non_empty(args.name, "name")?,
                        args.description.as_deref().unwrap_or_default(),
                    )
                    .await?
            )),
            BuildAction::UpdateThread => {
                let thread_id = require_non_empty(args.thread_id, "thread_id")?;
                let change = ThreadChange {
                    name: args.name,
                    description: args.description,
                    position: args.position,
                };
                Ok(json!(
                    self.store
                        .update_thread(&session, author, &thread_id, change)
                        .await?
                ))
            }
            BuildAction::DeleteThread => {
                let thread_id = require_non_empty(args.thread_id, "thread_id")?;
                self.store
                    .delete_thread(&session, author, &thread_id)
                    .await?;
                Ok(json!({ "deleted": true, "threadId": thread_id }))
            }
            _ => unreachable!("non-thread action routed to call_thread_action"),
        }
    }
}

#[async_trait]
impl TypedTool for BuildSpaceTool {
    type Args = BuildSpaceArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "build_space"
    }

    fn description(&self) -> &str {
        "Inspect, update, pin, and delete Build Space sessions, manage Build repos, and (Dino only) name a session's threads."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::space("build", "build_space")
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            BuildAction::ListRepos => {
                let items = self.store.list_repos().await?;
                Ok(json!({ "items": items }))
            }
            BuildAction::ListSessions => {
                let items = self
                    .store
                    .list_sessions(
                        self.runtime.as_ref(),
                        args.status.as_deref(),
                        args.repo_id.as_deref(),
                    )
                    .await?;
                Ok(json!({ "items": items }))
            }
            BuildAction::GetSession => {
                let id = require_non_empty(args.id, "id")?;
                self.store.get_session(self.runtime.as_ref(), &id).await
            }
            BuildAction::UpdateSession => {
                let id = require_non_empty(args.id, "id")?;
                let updated = self
                    .store
                    .update_session(
                        self.runtime.as_ref(),
                        &id,
                        UpdateSessionRequest {
                            title: args.title,
                            status: args.status,
                            summary: args.summary,
                        },
                    )
                    .await?;
                Ok(json!(updated))
            }
            BuildAction::DeleteSession => {
                let id = require_non_empty(args.id, "id")?;
                let force = args.force.unwrap_or(false);
                self.store
                    .delete_session(self.background_processes.as_ref(), &id, force)
                    .await?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            BuildAction::SessionGit => {
                let id = require_non_empty(args.id, "id")?;
                let status = self.store.session_git(self.runtime.as_ref(), &id).await?;
                Ok(json!(status))
            }
            BuildAction::SessionDisk => {
                let id = require_non_empty(args.id, "id")?;
                self.store.session_disk(self.runtime.as_ref(), &id).await
            }
            BuildAction::RepoDisk => {
                let id = require_non_empty(args.id, "id")?;
                self.store.repo_disk(&id).await
            }
            BuildAction::PinSession => {
                let id = require_non_empty(args.id, "id")?;
                let pinned = require_bool(args.pinned, "pinned")?;
                Ok(json!(
                    self.store
                        .pin_session(self.runtime.as_ref(), &id, pinned)
                        .await?
                ))
            }
            BuildAction::PinRepo => {
                let id = require_non_empty(args.id, "id")?;
                let pinned = require_bool(args.pinned, "pinned")?;
                Ok(json!(self.store.pin_repo(&id, pinned).await?))
            }
            BuildAction::RenameRepo => {
                let id = require_non_empty(args.id, "id")?;
                let name = require_non_empty(args.name, "name")?;
                Ok(json!(self.store.rename_repo(&id, &name).await?))
            }
            BuildAction::Overview => {
                let id = require_non_empty(args.id, "id")?;
                Ok(json!(self.store.overview(self.runtime.as_ref(), &id).await?))
            }
            BuildAction::CreateThread | BuildAction::UpdateThread | BuildAction::DeleteThread => {
                self.call_thread_action(ctx, args).await
            }
        }
    }
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
