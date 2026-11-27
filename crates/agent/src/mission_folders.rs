//! Missions pinned to one folder (docs/features/safety.md, Write fence).
//!
//! A Build Session's mission is pinned to its project folder when the session starts. Every turn
//! on that mission (Main's and each teammate's) then uses the folder as its workspace, and its
//! shell and file tools may write only there, in the temp directories and in package caches, even
//! under Full Access. Only the server pins a mission, from a folder the operator registered; no
//! request or tool argument names the folder.

use std::path::{Path, PathBuf};

use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

/// Tool rounds a turn on a Build Session's mission may take: a coding task reads, edits and checks
/// far more than a chat reply. A higher `agent.max_iterations` still wins.
pub const BUILD_MAX_ITERATIONS: usize = 150;

/// The tool-round limit for a turn: Build's when the turn is pinned to a project folder.
pub fn iteration_limit(pinned: bool, configured: usize) -> usize {
    if pinned {
        configured.max(BUILD_MAX_ITERATIONS)
    } else {
        configured
    }
}

/// Pins `mission_id` to `folder`. The folder must exist; it is stored canonical.
pub async fn pin(pool: &SqlitePool, mission_id: &str, folder: &Path) -> Result<()> {
    let folder = folder.canonicalize().map_err(|error| {
        AppError::Validation(format!(
            "project folder `{}` is not available: {error}",
            folder.display()
        ))
    })?;
    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, ?2)
         ON CONFLICT(mission_id) DO UPDATE SET folder = excluded.folder",
    )
    .bind(mission_id)
    .bind(folder.to_string_lossy().as_ref())
    .execute(pool)
    .await?;
    Ok(())
}

/// Retires `mission_id`'s folder when its session or project is removed. The row stays with an
/// empty folder, so a message still queued on the mission fails instead of running unfenced.
pub async fn retire(pool: &SqlitePool, mission_id: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, '')
         ON CONFLICT(mission_id) DO UPDATE SET folder = ''",
    )
    .bind(mission_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether a live mission is pinned to `folder` (canonical) or to a folder above it, so its turns
/// may write `folder`'s files and its `.git`. A Build working copy inside such a folder is not
/// safe for the server to fetch from or remove.
pub async fn pinned_over(pool: &SqlitePool, folder: &Path) -> Result<bool> {
    let pinned: Vec<String> =
        sqlx::query_scalar("SELECT folder FROM mission_folders WHERE folder <> ''")
            .fetch_all(pool)
            .await?;
    Ok(pinned
        .iter()
        .any(|pinned| folder.starts_with(Path::new(pinned))))
}

/// The folder `mission_id` is pinned to, if any. A pinned folder that no longer exists fails, so
/// the turn stops instead of running unfenced.
pub async fn folder_for(pool: &SqlitePool, mission_id: Option<&str>) -> Result<Option<PathBuf>> {
    let Some(mission_id) = mission_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let folder: Option<String> =
        sqlx::query_scalar("SELECT folder FROM mission_folders WHERE mission_id = ?1")
            .bind(mission_id)
            .fetch_optional(pool)
            .await?;
    let Some(folder) = folder else {
        return Ok(None);
    };
    if folder.is_empty() {
        return Err(AppError::Validation(
            "this Build Session or its project was removed; its work stops here".into(),
        ));
    }
    let canonical = Path::new(&folder).canonicalize().map_err(|error| {
        AppError::Validation(format!(
            "this session's project folder `{folder}` is not available: {error}"
        ))
    })?;
    // The folder was stored canonical. A turn can replace it, or a folder above it that it may
    // write, with a link elsewhere; following that link would move the fence there.
    if canonical != Path::new(&folder) {
        return Err(AppError::Validation(format!(
            "this session's project folder `{folder}` now leads to `{}`; its work stops here",
            canonical.display()
        )));
    }
    Ok(Some(canonical))
}

/// Refuses a write to `target` (already resolved) outside a pinned `folder` and the temp
/// directories. Used by the in-process file tools, which do not run under the shell fence.
pub fn check_write(folder: &Path, target: &Path) -> Result<()> {
    let resolved = resolve_existing_prefix(target);
    let inside = std::iter::once(folder.to_path_buf())
        .chain(crate::seatbelt::temp_roots())
        .any(|root| resolved.starts_with(root));
    if inside {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "`{}` is outside this session's project folder `{}`; write inside it",
            target.display(),
            folder.display()
        )))
    }
}

/// `path` with its longest existing ancestor canonicalized, so a symlink inside the folder that
/// points elsewhere, or a `/tmp` alias, is judged by where it really leads.
fn resolve_existing_prefix(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(canonical) = current.canonicalize() {
            return rest
                .into_iter()
                .rev()
                .fold(canonical, |acc, part| acc.join(part));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                current = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
#[path = "mission_folders_tests.rs"]
mod tests;
