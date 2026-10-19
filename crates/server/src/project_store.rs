//! Project records and folder links shared by the HTTP routes and the
//! `project.*` commands.
use std::path::Path;

use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFolder {
    pub id: String,
    pub project_id: String,
    pub path: String,
    pub name: String,
    pub created_at: String,
}

pub(crate) async fn project_exists(pool: &SqlitePool, id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

/// Fails with `NotFound` unless project `id` exists.
pub(crate) async fn ensure_project(pool: &SqlitePool, id: &str) -> Result<()> {
    if project_exists(pool, id).await? {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("project {id} not found")))
    }
}

/// The folders linked to project `id`, oldest first.
pub(crate) async fn list_folders(pool: &SqlitePool, id: &str) -> Result<Vec<ProjectFolder>> {
    let rows = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ?
         ORDER BY created_at ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(folder).collect())
}

fn folder(row: sqlx::sqlite::SqliteRow) -> ProjectFolder {
    ProjectFolder {
        id: row.get("id"),
        project_id: row.get("project_id"),
        path: row.get("path"),
        name: row.get("name"),
        created_at: row.get("created_at"),
    }
}

/// An absolute path to a folder the server can read.
pub(crate) async fn validate_project_folder(path: &str) -> Result<()> {
    if !Path::new(path).is_absolute() {
        return Err(AppError::Validation(
            "Workspace path must be an absolute folder path on the server.".into(),
        ));
    }
    let metadata = tokio::fs::metadata(path).await.map_err(|_| {
        AppError::Validation(
            "Workspace folder is unavailable. Check that it exists and the server can access it."
                .into(),
        )
    })?;
    if !metadata.is_dir() {
        return Err(AppError::Validation(
            "Workspace path must point to a folder, not a file.".into(),
        ));
    }
    let _ = tokio::fs::read_dir(path).await.map_err(|_| {
        AppError::Validation("Workspace folder cannot be read by the server.".into())
    })?;
    Ok(())
}

/// Links `path` to project `id` and indexes it in the Library. Linking a
/// path that is already linked returns the existing link and `false`.
pub(crate) async fn link_folder(
    pool: &SqlitePool,
    data_dir: &Path,
    id: &str,
    path: &str,
    name: Option<String>,
) -> Result<(ProjectFolder, bool)> {
    ensure_project(pool, id).await?;
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err(AppError::Validation("folder path cannot be empty".into()));
    }
    validate_project_folder(&path).await?;
    if let Some(existing) = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ? AND path = ?",
    )
    .bind(id)
    .bind(&path)
    .fetch_optional(pool)
    .await?
    {
        return Ok((folder(existing), false));
    }
    let name = match name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        Some(custom) => custom,
        None => Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("folder")
            .to_string(),
    };
    let folder_id = format!(
        "fld_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO project_folders (id, project_id, path, name, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&folder_id)
    .bind(id)
    .bind(&path)
    .bind(&name)
    .bind(&now)
    .execute(pool)
    .await?;
    refresh_library(pool, data_dir, id).await;
    Ok((
        ProjectFolder {
            id: folder_id,
            project_id: id.to_owned(),
            path,
            name,
            created_at: now,
        },
        true,
    ))
}

/// Re-indexes the project's Library after its folders changed; a failure
/// is logged and leaves the link in place.
pub(crate) async fn refresh_library(pool: &SqlitePool, data_dir: &Path, id: &str) {
    let library = rushdino_agent::library::Library::new(pool.clone(), data_dir.to_path_buf(), None);
    if let Err(error) = library.refresh_documents(id).await {
        tracing::warn!(project_id = id, %error, "could not refresh Project Library after folder change");
    }
}
