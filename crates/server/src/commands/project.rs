//! `project.*`: Project records and the folders linked to them. A caller
//! bound to a Project reaches only that Project; folder changes need the
//! `project.folder.*` capabilities, which no task grant carries.
use async_trait::async_trait;
use rushdino_common::{
    commands::{CommandError, ErrorCode},
    AppError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    errors::{not_found, store_error},
    parse_arguments, Caller, CommandHandler, Invocation,
};
use crate::project_store::{self, ProjectFolder};

pub(super) struct List;
pub(super) struct Get;
pub(super) struct FolderList;
pub(super) struct FolderLink;
pub(super) struct FolderUnlink;

/// The Project the caller is bound to, if any.
fn bound_project<'a>(call: &'a Invocation<'_>) -> Option<&'a str> {
    if let Some(task) = call.task {
        return Some(&task.project_id);
    }
    match call.caller {
        Caller::AgentRun { project_id, .. } => project_id.as_deref(),
        _ => None,
    }
}

/// Refuses a Project other than the one the caller is bound to.
fn authorize(call: &Invocation<'_>, project_id: &str) -> Result<(), CommandError> {
    match bound_project(call) {
        Some(bound) if bound != project_id => Err(CommandError::new(
            ErrorCode::ProjectMismatch,
            "this caller is bound to another Project",
        )
        .with_details(json!({"projectId": project_id, "boundProjectId": bound}))),
        _ => Ok(()),
    }
}

fn app_error(error: AppError, project_id: &str) -> CommandError {
    match error {
        AppError::Validation(message) => CommandError::invalid(message),
        AppError::NotFound(_) => not_found("project not found", "projectId", project_id),
        other => store_error(other, "project command failed", "project store unavailable"),
    }
}

async fn ensure_project(call: &Invocation<'_>, project_id: &str) -> Result<(), CommandError> {
    authorize(call, project_id)?;
    project_store::ensure_project(call.tasks.pool(), project_id)
        .await
        .map_err(|error| app_error(error, project_id))
}

fn folder_json(folder: &ProjectFolder) -> Value {
    json!({
        "folderId": folder.id,
        "projectId": folder.project_id,
        "path": folder.path,
        "name": folder.name,
        "createdAt": folder.created_at,
    })
}

async fn folders(call: &Invocation<'_>, project_id: &str) -> Result<Vec<Value>, CommandError> {
    let folders = project_store::list_folders(call.tasks.pool(), project_id)
        .await
        .map_err(|error| app_error(error, project_id))?;
    Ok(folders.iter().map(folder_json).collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectArgs {
    project_id: String,
}

#[async_trait]
impl CommandHandler for List {
    fn command_id(&self) -> &'static str {
        "project.list"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        if arguments.as_object().is_none_or(|a| !a.is_empty()) {
            return Err(CommandError::invalid("project.list takes no arguments"));
        }
        let rows = sqlx::query(
            "SELECT p.id, p.name, p.description, p.updated_at,
                    (SELECT COUNT(*) FROM project_folders f WHERE f.project_id = p.id) AS folder_count
             FROM projects p
             WHERE ?1 IS NULL OR p.id = ?1
             ORDER BY p.updated_at DESC, p.created_at DESC",
        )
        .bind(bound_project(call))
        .fetch_all(call.tasks.pool())
        .await
        .map_err(|error| {
            store_error(error, "project list failed", "project store unavailable")
        })?;
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "projectId": row.get::<String, _>("id"),
                    "name": row.get::<String, _>("name"),
                    "description": row.get::<String, _>("description"),
                    "folderCount": row.get::<i64, _>("folder_count"),
                    "updatedAt": row.get::<String, _>("updated_at"),
                })
            })
            .collect();
        Ok(json!({ "items": items }))
    }
}

#[async_trait]
impl CommandHandler for Get {
    fn command_id(&self) -> &'static str {
        "project.get"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: ProjectArgs = parse_arguments(arguments)?;
        authorize(call, &args.project_id)?;
        let row = sqlx::query(
            "SELECT id, name, description, created_at, updated_at FROM projects WHERE id = ?",
        )
        .bind(&args.project_id)
        .fetch_optional(call.tasks.pool())
        .await
        .map_err(|error| store_error(error, "project read failed", "project store unavailable"))?
        .ok_or_else(|| not_found("project not found", "projectId", &args.project_id))?;
        Ok(json!({
            "projectId": row.get::<String, _>("id"),
            "name": row.get::<String, _>("name"),
            "description": row.get::<String, _>("description"),
            "folders": folders(call, &args.project_id).await?,
            "createdAt": row.get::<String, _>("created_at"),
            "updatedAt": row.get::<String, _>("updated_at"),
        }))
    }
}

#[async_trait]
impl CommandHandler for FolderList {
    fn command_id(&self) -> &'static str {
        "project.folder.list"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: ProjectArgs = parse_arguments(arguments)?;
        ensure_project(call, &args.project_id).await?;
        Ok(json!({
            "projectId": args.project_id,
            "items": folders(call, &args.project_id).await?,
        }))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LinkArgs {
    project_id: String,
    path: String,
    name: Option<String>,
}

#[async_trait]
impl CommandHandler for FolderLink {
    fn command_id(&self) -> &'static str {
        "project.folder.link"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: LinkArgs = parse_arguments(arguments)?;
        authorize(call, &args.project_id)?;
        let (folder, created) = project_store::link_folder(
            call.tasks.pool(),
            &call.runtime.data_dir,
            &args.project_id,
            &args.path,
            args.name,
        )
        .await
        .map_err(|error| app_error(error, &args.project_id))?;
        Ok(json!({ "folder": folder_json(&folder), "created": created }))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnlinkArgs {
    project_id: String,
    folder_id: Option<String>,
    path: Option<String>,
}

#[async_trait]
impl CommandHandler for FolderUnlink {
    fn command_id(&self) -> &'static str {
        "project.folder.unlink"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: UnlinkArgs = parse_arguments(arguments)?;
        ensure_project(call, &args.project_id).await?;
        let pool = call.tasks.pool();
        let folder_id = match (args.folder_id, args.path) {
            (Some(id), None) => id,
            (None, Some(path)) => sqlx::query_scalar(
                "SELECT id FROM project_folders WHERE project_id = ? AND path = ?",
            )
            .bind(&args.project_id)
            .bind(path.trim())
            .fetch_optional(pool)
            .await
            .map_err(|error| {
                store_error(
                    error,
                    "project folder read failed",
                    "project store unavailable",
                )
            })?
            .ok_or_else(|| not_found("folder is not linked to this project", "path", &path))?,
            _ => {
                return Err(CommandError::invalid(
                    "give exactly one of folderId or path",
                ))
            }
        };
        let path = rushdino_agent::project_removal::remove_project_folder(
            pool,
            &args.project_id,
            &folder_id,
        )
        .await
        .map_err(|error| match error {
            AppError::NotFound(_) => not_found("folder not found", "folderId", &folder_id),
            other => app_error(other, &args.project_id),
        })?;
        Ok(json!({
            "projectId": args.project_id,
            "folderId": folder_id,
            "path": path,
            "keptOnDisk": true,
        }))
    }
}
