use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{detect_default_branch, measure, now_iso, sessions::session_worktree_in};
use crate::spaces::{project_source, shared::mission_lifecycle::retire_mission};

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

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRepoRequest {
    /// An existing local folder; or
    pub path: Option<String>,
    /// a GitHub repository URL, cloned into `clone_into` (default `~/RushDino/<repo>`).
    pub url: Option<String>,
    pub clone_into: Option<String>,
    pub name: Option<String>,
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
    rows.into_iter()
        .map(|row| {
            Ok(BuildRepo {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                path: row.try_get("path")?,
                default_branch: row.try_get("default_branch")?,
                source_url: row.try_get("source_url")?,
                pinned_at: row.try_get("pinned_at")?,
                session_count: usize::try_from(row.try_get::<i64, _>("session_count")?).unwrap_or(0),
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
            })
        })
        .collect::<Result<Vec<_>>>()
}

pub(crate) async fn load_repo_by_id(pool: &sqlx::SqlitePool, id: &str) -> Result<BuildRepo> {
    load_repos_with_meta(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown build repo: {id}")))
}

pub(crate) async fn browse_folders_in(
    runtime_home: &Path,
    path: Option<String>,
    show_hidden: bool,
) -> Result<project_source::FolderBrowseResult> {
    let runtime_home = runtime_home.to_path_buf();
    let user_home = dirs::home_dir();
    tokio::task::spawn_blocking(move || {
        project_source::browse_folders(
            path.as_deref(),
            &runtime_home,
            user_home.as_deref(),
            show_hidden,
        )
    })
    .await
    .map_err(|err| AppError::Agent(format!("folder browse task failed: {err}")))?
}

pub(crate) async fn register_repo_from_request(
    pool: &sqlx::SqlitePool,
    runtime_home: &Path,
    payload: RegisterRepoRequest,
) -> Result<BuildRepo> {
    let user_home = dirs::home_dir();
    let path = payload
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let url = payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    let (canonical, source_url) = match (path, url) {
        (Some(path), None) => (
            project_source::validate_folder(path, runtime_home, user_home.as_deref())?,
            None,
        ),
        (None, Some(url)) => {
            let repo = project_source::parse_github_url(url)?;
            let dest = project_source::clone_target(
                &repo,
                payload.clone_into.as_deref(),
                runtime_home,
                user_home.as_deref(),
            )?;
            project_source::clone_into(&repo, &dest).await?;
            let folder = project_source::validate_folder(
                &dest.to_string_lossy(),
                runtime_home,
                user_home.as_deref(),
            )?;
            (folder, Some(repo.url))
        }
        _ => {
            return Err(AppError::Validation(
                "give either a project folder `path` or a GitHub `url`".into(),
            ))
        }
    };
    let path = canonical.to_string_lossy().into_owned();
    let canonical_for_branch = canonical.clone();
    let default_branch = tokio::task::spawn_blocking(move || detect_default_branch(&canonical_for_branch))
        .await
        .map_err(|err| AppError::Agent(format!("git branch detection failed: {err}")))?;
    let name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| canonical.file_name().and_then(|name| name.to_str()))
        .unwrap_or("repo");

    register_repo_row(pool, name, &path, &default_branch, source_url.as_deref()).await
}

pub(crate) async fn review_repo_by_id(pool: &sqlx::SqlitePool, id: &str) -> Result<Value> {
    let repo = load_repo_by_id(pool, id).await?;
    let folder = Path::new(&repo.path);
    if folder.canonicalize().ok().as_deref() != Some(folder) {
        return Err(AppError::Validation(format!(
            "project folder `{}` is missing or now leads elsewhere",
            repo.path
        )));
    }
    rushdino_agent::mission_folders::mark_reviewed(pool, folder).await?;
    Ok(json!({ "reviewed": true, "id": id }))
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
        retire_mission(pool, background_processes, &mission).await?;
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
