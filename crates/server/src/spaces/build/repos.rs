use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{measure, now_iso, sessions::session_worktree_in, worktrees};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub source_url: Option<String>,
    /// When the operator pinned it to the sidebar; absent when not pinned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    pub session_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn load_repos_with_meta(
    pool: &sqlx::SqlitePool,
    repo_id: Option<&str>,
) -> Result<Vec<BuildRepo>> {
    let rows = sqlx::query(
        "SELECT id, name, path, default_branch, source_url, pinned_at, created_at, updated_at, \
         (SELECT COUNT(*) FROM build_sessions WHERE repo_id = build_repos.id) AS session_count \
         FROM build_repos WHERE (?1 IS NULL OR id = ?1) ORDER BY updated_at DESC, id ASC",
    )
    .bind(repo_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| BuildRepo {
            id: row.get("id"),
            name: row.get("name"),
            path: row.get("path"),
            default_branch: row.get("default_branch"),
            source_url: row.get("source_url"),
            pinned_at: row.get("pinned_at"),
            session_count: row.get::<i64, _>("session_count") as usize,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

pub(crate) async fn load_repo_by_id(pool: &sqlx::SqlitePool, id: &str) -> Result<BuildRepo> {
    load_repos_with_meta(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown build repo: {id}")))
}

pub(crate) async fn project_name_map(pool: &sqlx::SqlitePool) -> Result<HashMap<String, String>> {
    let rows = sqlx::query("SELECT id, name FROM build_repos")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get::<String, _>("id"), row.get::<String, _>("name")))
        .collect())
}

pub(crate) fn detect_default_branch(repo: &Path) -> String {
    let Ok(output) = worktrees::git(repo)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
    else {
        return "main".to_owned();
    };
    if !output.status.success() {
        return "main".to_owned();
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() || text == "HEAD" {
        "main".to_owned()
    } else {
        text
    }
}

pub(crate) async fn register_repo_row(
    pool: &sqlx::SqlitePool,
    name: &str,
    path: &str,
    default_branch: &str,
    source_url: Option<&str>,
) -> Result<BuildRepo> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO build_repos (id, name, path, default_branch, source_url, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, \
         default_branch = excluded.default_branch, \
         source_url = COALESCE(excluded.source_url, build_repos.source_url), \
         updated_at = excluded.updated_at RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(name)
    .bind(path)
    .bind(default_branch)
    .bind(source_url)
    .bind(now_iso())
    .fetch_one(pool)
    .await?;
    load_repo_by_id(pool, &id).await
}

pub(crate) async fn update_repo_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    name: &str,
) -> Result<BuildRepo> {
    let result = sqlx::query("UPDATE build_repos SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    load_repo_by_id(pool, id).await
}

/// Keeps an existing pin's time, so re-pinning does not reorder the Pinned list.
pub(crate) async fn set_pin_row(
    pool: &sqlx::SqlitePool,
    table: &'static str,
    id: &str,
    pinned: bool,
) -> Result<()> {
    let result = if pinned {
        let sql = format!("UPDATE {table} SET pinned_at = COALESCE(pinned_at, ?1) WHERE id = ?2");
        sqlx::query(&sql)
            .bind(now_iso())
            .bind(id)
            .execute(pool)
            .await?
    } else {
        let sql = format!("UPDATE {table} SET pinned_at = NULL WHERE id = ?1");
        sqlx::query(&sql).bind(id).execute(pool).await?
    };
    if result.rows_affected() == 0 {
        let kind = if table == "build_repos" {
            "repo"
        } else {
            "session"
        };
        return Err(AppError::NotFound(format!("unknown build {kind}: {id}")));
    }
    Ok(())
}

pub(crate) async fn delete_repo_row(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<()> {
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM build_sessions WHERE repo_id = ?1")
            .bind(id)
            .fetch_all(pool)
            .await?;
    for mission in missions {
        rushdino_agent::mission_folders::retire_and_stop(pool, background_processes, &mission)
            .await?;
    }
    let res = sqlx::query("DELETE FROM build_repos WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(())
}

pub(crate) async fn find_repo_id_by_path(
    pool: &sqlx::SqlitePool,
    path: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM build_repos WHERE path = ?1")
            .bind(path)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn measure_repo_disk(pool: &sqlx::SqlitePool, id: &str) -> Result<Value> {
    load_repo_by_id(pool, id).await?;
    let sessions: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM build_sessions WHERE repo_id = ?1 AND worktree_path IS NOT NULL",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut paths = Vec::new();
    for session in &sessions {
        if let Some((_, worktree, _)) = session_worktree_in(pool, session).await? {
            paths.push(worktree.path);
        }
    }
    let worktrees = paths.len();
    let bytes = measure(paths).await?;
    Ok(json!({ "repoId": id, "worktrees": worktrees, "bytes": bytes }))
}
