//! The record of working-tree snapshots taken before bots' runs changed a repository (sandbox
//! plan GĐ3). The snapshots themselves are git commits in each repository; taking and restoring
//! them is `rushdino_agent::checkpoint`.
use serde::Serialize;
use sqlx::SqlitePool;

use crate::Result;

/// Snapshots kept per repository; older ones are dropped as new ones are taken.
pub const KEPT_PER_REPO: i64 = 30;

/// One row of `run_checkpoints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub id: String,
    pub run_id: String,
    pub bot_id: String,
    /// The repository's top folder.
    pub repo: String,
    /// The snapshot commit.
    pub commit_id: String,
    /// The commit `HEAD` named when the snapshot was taken (none on an unborn branch).
    pub head: Option<String>,
    /// Untracked files were too large to snapshot, so only tracked files were.
    pub untracked_left_out: bool,
    pub created_at: String,
    pub restored_at: Option<String>,
    /// The files as they were just before the restore.
    pub undo_commit: Option<String>,
}

/// A snapshot to record.
pub struct NewCheckpoint<'a> {
    pub id: &'a str,
    pub run_id: &'a str,
    pub bot_id: &'a str,
    pub repo: &'a str,
    pub commit_id: &'a str,
    pub head: Option<&'a str>,
    pub untracked_left_out: bool,
}

const COLUMNS: &str = "id, run_id, bot_id, repo, commit_id, head, untracked_left_out, created_at, \
                       restored_at, undo_commit";

/// Records a snapshot; `false` when the run already has one for this repository.
pub async fn insert(pool: &SqlitePool, new: NewCheckpoint<'_>) -> Result<bool> {
    Ok(sqlx::query(
        "INSERT INTO run_checkpoints
           (id, run_id, bot_id, repo, commit_id, head, untracked_left_out, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (run_id, repo) DO NOTHING",
    )
    .bind(new.id)
    .bind(new.run_id)
    .bind(new.bot_id)
    .bind(new.repo)
    .bind(new.commit_id)
    .bind(new.head)
    .bind(new.untracked_left_out)
    .bind(now())
    .execute(pool)
    .await?
    .rows_affected()
        > 0)
}

/// Whether `run` already has a snapshot of `repo`.
pub async fn exists(pool: &SqlitePool, run: &str, repo: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM run_checkpoints WHERE run_id = ?1 AND repo = ?2",
    )
    .bind(run)
    .bind(repo)
    .fetch_one(pool)
    .await?
        > 0)
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<Option<Checkpoint>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM run_checkpoints WHERE id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

/// Snapshots, one bot's or every bot's, newest first.
pub async fn list(pool: &SqlitePool, bot: Option<&str>, limit: u32) -> Result<Vec<Checkpoint>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM run_checkpoints WHERE (?1 IS NULL OR bot_id = ?1)
         ORDER BY created_at DESC, id LIMIT ?2"
    ))
    .bind(bot)
    .bind(i64::from(limit.clamp(1, 500)))
    .fetch_all(pool)
    .await?)
}

/// Notes that `id` was restored, keeping the files from just before in `undo_commit`.
pub async fn mark_restored(pool: &SqlitePool, id: &str, undo_commit: &str) -> Result<()> {
    sqlx::query("UPDATE run_checkpoints SET restored_at = ?2, undo_commit = ?3 WHERE id = ?1")
        .bind(id)
        .bind(now())
        .bind(undo_commit)
        .execute(pool)
        .await?;
    Ok(())
}

/// Drops the record of `repo`'s snapshots past the newest [`KEPT_PER_REPO`], returning their
/// ids so the caller can delete their refs.
pub async fn prune(pool: &SqlitePool, repo: &str) -> Result<Vec<String>> {
    let old: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM run_checkpoints WHERE repo = ?1
         ORDER BY created_at DESC, id LIMIT -1 OFFSET ?2",
    )
    .bind(repo)
    .bind(KEPT_PER_REPO)
    .fetch_all(pool)
    .await?;
    for id in &old {
        sqlx::query("DELETE FROM run_checkpoints WHERE id = ?1")
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(old)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
