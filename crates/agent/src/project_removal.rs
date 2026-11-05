//! Removing Projects and their folders from the workspace. Only RushDino's
//! records change; the folders and their files stay on disk.
use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

pub struct RemovedProject {
    pub name: String,
    /// Folders that were linked to the Project, all still on disk.
    pub kept_paths: Vec<String>,
}

/// Deletes the Project's records (Tasks, Library, Specs and folder links
/// cascade) once no work is active in it.
pub async fn remove_project(pool: &SqlitePool, id: &str) -> Result<RemovedProject> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id WHERE p.project_id=? AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT 1 FROM work_project_context p JOIN works w ON w.work_id=p.work_id WHERE p.project_id=? AND w.state NOT IN ('completed','failed','cancelled') UNION ALL SELECT 1 FROM tasks WHERE project_id=? AND deleted_at IS NULL AND state NOT IN ('completed','cancelled'))")
        .bind(id).bind(id).bind(id).fetch_one(&mut *tx).await?;
    if active {
        return Err(AppError::Conflict(
            "Stop this Project's active Tasks and executions before deleting it".into(),
        ));
    }
    let name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("project {id} not found")))?;
    let kept_paths: Vec<String> =
        sqlx::query_scalar("SELECT path FROM project_folders WHERE project_id = ? ORDER BY path")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM library_fts WHERE project_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(RemovedProject { name, kept_paths })
}

/// Unlinks one folder from its Project, drops its files from the Library
/// index so search no longer finds them, and returns its path.
pub async fn remove_project_folder(
    pool: &SqlitePool,
    project: &str,
    folder: &str,
) -> Result<String> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let path: String = sqlx::query_scalar(
        "DELETE FROM project_folders WHERE project_id = ? AND id = ? RETURNING path",
    )
    .bind(project)
    .bind(folder)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("folder {folder} not found")))?;
    sqlx::query("DELETE FROM library_fts WHERE project_id = ? AND path IN (SELECT path FROM library_files WHERE project_id = ? AND root = ?)")
        .bind(project)
        .bind(project)
        .bind(folder)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM library_files WHERE project_id = ? AND root = ?")
        .bind(project)
        .bind(folder)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(path)
}

#[cfg(test)]
#[path = "project_removal_tests.rs"]
mod tests;
