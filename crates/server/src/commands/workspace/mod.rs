//! Workspace ids a task may name: a folder of its project, or a workspace
//! the task itself isolated under the runtime's state.
pub(super) mod commands;
pub(super) mod git;
pub(super) mod integrate;
pub(super) mod isolate;
pub(super) mod journal;
pub(super) mod state;

use std::path::PathBuf;

use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{FsResult, WorkspaceRoot};
use serde_json::json;
use sqlx::Row;

use super::{task::TaskBinding, Invocation};

pub(super) const ISOLATED_PREFIX: &str = "iws_";

#[derive(Clone)]
pub(super) struct RootSpec {
    pub path: PathBuf,
    owned: bool,
}

impl RootSpec {
    pub fn open(&self, protected: &[PathBuf]) -> FsResult<WorkspaceRoot> {
        if self.owned {
            WorkspaceRoot::open_owned(&self.path, protected)
        } else {
            WorkspaceRoot::open(&self.path, protected)
        }
    }
}

#[derive(Clone)]
pub(super) enum Kind {
    Folder,
    Isolated {
        base_snapshot_id: String,
        source_workspace_id: String,
    },
}

#[derive(Clone)]
pub(super) struct Target {
    pub task: TaskBinding,
    pub id: String,
    pub root: RootSpec,
    pub kind: Kind,
}

pub(super) fn not_found(id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::NotFound,
        "no workspace with this id belongs to the task's project",
    )
    .with_details(json!({"workspaceId": id}))
}

pub(super) fn task_of<'a>(call: &Invocation<'a>) -> Result<&'a TaskBinding, CommandError> {
    call.task.ok_or_else(|| {
        CommandError::new(
            ErrorCode::TaskNotFound,
            "workspace and file commands run inside a task; pass --task-id or use a task credential",
        )
    })
}

pub(super) fn lookup_failed(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "workspace lookup failed");
    CommandError::new(ErrorCode::ExecutionFailed, "workspace lookup failed")
}

/// Looked up on every call, so removing a folder from the project or the
/// task ending its authority ends access.
pub(super) async fn resolve(call: &Invocation<'_>, id: &str) -> Result<Target, CommandError> {
    let task = task_of(call)?.clone();
    if id.starts_with(ISOLATED_PREFIX) {
        let row = sqlx::query(
            "SELECT root, base_snapshot_id, source_workspace_id FROM command_isolated_workspaces \
             WHERE id = ? AND task_id = ?",
        )
        .bind(id)
        .bind(&task.task_id)
        .fetch_optional(call.tasks.pool())
        .await
        .map_err(lookup_failed)?
        .ok_or_else(|| not_found(id))?;
        return Ok(Target {
            task,
            id: id.to_owned(),
            root: RootSpec {
                path: PathBuf::from(row.get::<String, _>("root")),
                owned: true,
            },
            kind: Kind::Isolated {
                base_snapshot_id: row.get("base_snapshot_id"),
                source_workspace_id: row.get("source_workspace_id"),
            },
        });
    }
    let path: String =
        sqlx::query_scalar("SELECT path FROM project_folders WHERE id = ? AND project_id = ?")
            .bind(id)
            .bind(&task.project_id)
            .fetch_optional(call.tasks.pool())
            .await
            .map_err(lookup_failed)?
            .ok_or_else(|| not_found(id))?;
    Ok(Target {
        task,
        id: id.to_owned(),
        root: RootSpec {
            path: PathBuf::from(path),
            owned: false,
        },
        kind: Kind::Folder,
    })
}
