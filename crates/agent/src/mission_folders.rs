//! Missions pinned to one folder (docs/features/safety.md, Write fence).
//!
//! A Build Session's or Research experiment's mission is pinned to its project folder when its
//! first turn starts. Every turn
//! on that mission (Main's and each teammate's) then uses the folder as its workspace, and its
//! shell and file tools may write only there, in the temp directories and in package caches, even
//! under Full Access. Only the server pins a mission, from a folder the operator registered; no
//! request or tool argument names the folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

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
    // A retired mission keeps an empty folder; pinning it again would revive a removed session.
    ensure_live(Some(mission_id))?;
    let pinned = sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, ?2)
         ON CONFLICT(mission_id) DO UPDATE SET folder = excluded.folder
         WHERE mission_folders.folder <> ''",
    )
    .bind(mission_id)
    .bind(folder.to_string_lossy().as_ref())
    .execute(pool)
    .await?;
    if pinned.rows_affected() == 0 {
        return Err(AppError::Validation(
            "this Build Session or its project was removed; its work stops here".into(),
        ));
    }
    Ok(())
}

/// Missions retired since the server started. A turn checks its folder once, when it starts; its
/// shell commands and file writes check this set too, so removing a session stops a turn that is
/// already running at its next command.
static RETIRED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Timestamps compared by text; milliseconds keep a review and a later retirement apart.
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Retires `mission_id`'s folder when its session or project is removed. The row stays with an
/// empty folder, so a message still queued on the mission fails instead of running unfenced, and
/// keeps the folder it had, so [`untrusted`] can ask for the operator's review of it. The caller
/// also stops the mission's background processes.
pub async fn retire(pool: &SqlitePool, mission_id: &str) -> Result<()> {
    RETIRED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(mission_id.to_owned());
    sqlx::query(&format!(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, '')
         ON CONFLICT(mission_id) DO UPDATE SET
           retired_folder = CASE WHEN folder <> '' THEN folder ELSE retired_folder END,
           retired_at = CASE WHEN folder <> '' THEN {NOW} ELSE retired_at END,
           folder = ''"
    ))
    .bind(mission_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Retires `mission_id` and stops its background processes; returns how many it stopped. A
/// command already running finishes or meets its own time limit.
pub async fn retire_and_stop(
    pool: &SqlitePool,
    processes: &crate::background_processes::BackgroundProcesses,
    mission_id: &str,
) -> Result<usize> {
    retire(pool, mission_id).await?;
    Ok(processes.stop_mission(mission_id).await)
}

/// Refuses work for a mission retired while its turn was running.
pub fn ensure_live(mission_id: Option<&str>) -> Result<()> {
    let retired = mission_id.is_some_and(|mission| {
        RETIRED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(mission)
    });
    if retired {
        return Err(AppError::Validation(
            "this Build Session or its project was removed; its work stops here".into(),
        ));
    }
    Ok(())
}

/// Loads the missions retired before this start into the set [`ensure_live`] checks.
pub async fn load_retired(pool: &SqlitePool) -> Result<()> {
    let retired: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM mission_folders WHERE folder = ''")
            .fetch_all(pool)
            .await?;
    RETIRED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extend(retired);
    Ok(())
}

/// Whether `mission_id` was retired, read from the database: for a shell worker that runs in its
/// own process, outside this server's memory.
pub async fn is_retired_in(pool: &SqlitePool, mission_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id = ?1 AND folder = '')",
    )
    .bind(mission_id)
    .fetch_one(pool)
    .await?)
}

/// Runs `work` until it finishes or `mission_id` is retired, checking every 250 ms. Dropping the
/// work kills a shell's process group, so a command already running stops with its session.
pub async fn until_retired<T>(
    mission_id: Option<&str>,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let Some(mission) = mission_id else {
        return work.await;
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done,
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                ensure_live(Some(mission))?;
            }
        }
    }
}

/// Why the server must not run git in a Build project's `.git` for a session's working copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    /// A live mission is pinned to the folder or a folder above it, so its turns can write the
    /// folder's `.git`.
    PinnedInPlace,
    /// A mission that was pinned there was retired after the folder's last review; what its turns
    /// left in `.git` stays until the operator has looked.
    NeedsReview,
}

/// Whether `folder` (canonical) is unsafe for the server's own git commands, and why.
pub async fn untrusted(pool: &SqlitePool, folder: &Path) -> Result<Option<Untrusted>> {
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT folder, retired_folder, retired_at FROM mission_folders")
            .fetch_all(pool)
            .await?;
    let over = |pinned: &str| !pinned.is_empty() && folder.starts_with(Path::new(pinned));
    if rows.iter().any(|(pinned, _, _)| over(pinned)) {
        return Ok(Some(Untrusted::PinnedInPlace));
    }
    let reviewed: Option<String> =
        sqlx::query_scalar("SELECT reviewed_at FROM reviewed_folders WHERE folder = ?1")
            .bind(folder.to_string_lossy().as_ref())
            .fetch_optional(pool)
            .await?;
    let reviewed = reviewed.unwrap_or_default();
    let tainted = rows.iter().any(|(_, retired, at)| {
        retired.as_deref().is_some_and(over)
            && at.as_deref().unwrap_or_default() > reviewed.as_str()
    });
    Ok(tainted.then_some(Untrusted::NeedsReview))
}

/// Records the operator's review of `folder` (canonical): missions retired over it until now no
/// longer hold it back. Refused while a live mission is still pinned over it.
pub async fn mark_reviewed(pool: &SqlitePool, folder: &Path) -> Result<()> {
    if untrusted(pool, folder).await? == Some(Untrusted::PinnedInPlace) {
        return Err(AppError::Validation(
            "a live session still works in this folder itself; delete it before reviewing".into(),
        ));
    }
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT mission_id, retired_folder FROM mission_folders
         WHERE folder = '' AND retired_folder IS NOT NULL AND retired_folder <> ''",
    )
    .fetch_all(pool)
    .await?;
    for (mission, retired) in rows {
        if !folder.starts_with(Path::new(&retired)) {
            continue;
        }
        let running: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM durable_shells WHERE state IN ('starting', 'running')
             AND json_extract(caller_json, '$.missionId') = ?1)",
        )
        .bind(&mission)
        .fetch_one(pool)
        .await?;
        if running {
            return Err(AppError::Validation(
                "a removed session's command is still stopping in this folder; review it again in a moment".into(),
            ));
        }
    }
    sqlx::query(&format!(
        "INSERT INTO reviewed_folders (folder, reviewed_at) VALUES (?1, {NOW})
         ON CONFLICT(folder) DO UPDATE SET reviewed_at = excluded.reviewed_at"
    ))
    .bind(folder.to_string_lossy().as_ref())
    .execute(pool)
    .await?;
    Ok(())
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
            "this mission's session or project was removed; its work stops here".into(),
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
