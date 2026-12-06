//! What each agent session last saw of each file, so `edit` and `write` refuse
//! to overwrite a change made on disk since that read (ADR 0057).
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::Utc;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use tokio::sync::{mpsc, oneshot};

use crate::runtime_context::ToolExecutionContext;

/// Files remembered across all sessions before the oldest are forgotten; a
/// forgotten file needs a fresh read.
const MAX_ENTRIES: usize = 4096;
/// Prune SQLite `file_read_state` once every 256 inserts instead of on every file read.
const PRUNE_INTERVAL: u64 = 256;

/// Which writes need the session to have read the file first. A changed file
/// is refused whenever the session has a record of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StalePolicy {
    pub edit_requires_read: bool,
    pub overwrite_requires_read: bool,
}

impl Default for StalePolicy {
    fn default() -> Self {
        Self {
            edit_requires_read: true,
            overwrite_requires_read: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Edit,
    Overwrite,
}

struct Seen {
    hash: [u8; 32],
    modified: Option<SystemTime>,
    tick: u64,
}

enum FileStateOp {
    Upsert {
        session: String,
        path: String,
        hash: [u8; 32],
        mod_secs: Option<i64>,
        mod_nanos: Option<i64>,
        updated_at: String,
        prune: bool,
    },
    Flush(oneshot::Sender<()>),
}

/// Tracks what each agent session last read on disk, backed optionally by SQLite so read
/// records survive server restarts while writes always verify the live disk digest.
pub struct FileStateStore {
    policy: StalePolicy,
    seen: Mutex<HashMap<(String, PathBuf), Seen>>,
    tick: AtomicU64,
    persist_count: AtomicU64,
    writes: tokio::sync::Mutex<()>,
    pool: Option<Arc<SqlitePool>>,
    writer_tx: Option<mpsc::Sender<FileStateOp>>,
}

impl Default for FileStateStore {
    fn default() -> Self {
        Self::new(StalePolicy::default())
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn to_unix_parts(modified: Option<SystemTime>) -> (Option<i64>, Option<i64>) {
    let Some(duration) = modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) else {
        return (None, None);
    };
    match i64::try_from(duration.as_secs()) {
        Ok(secs) => (Some(secs), Some(i64::from(duration.subsec_nanos()))),
        Err(_) => (None, None),
    }
}

fn from_unix_parts(secs: Option<i64>, nanos: Option<i64>) -> Option<SystemTime> {
    let secs = u64::try_from(secs?).ok()?;
    let nanos = u32::try_from(nanos?).ok()?;
    UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
}

impl FileStateStore {
    pub fn new(policy: StalePolicy) -> Self {
        Self {
            policy,
            seen: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
            persist_count: AtomicU64::new(0),
            writes: tokio::sync::Mutex::new(()),
            pool: None,
            writer_tx: None,
        }
    }

    pub fn with_pool(policy: StalePolicy, pool: Arc<SqlitePool>) -> Self {
        let writer_tx = if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let (tx, rx) = mpsc::channel(1024);
            let writer_pool = pool.clone();
            handle.spawn(async move {
                drain_file_state_ops(writer_pool, rx).await;
            });
            Some(tx)
        } else {
            None
        };
        Self {
            policy,
            seen: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
            persist_count: AtomicU64::new(0),
            writes: tokio::sync::Mutex::new(()),
            pool: Some(pool),
            writer_tx,
        }
    }

    /// Waits for all queued `file_read_state` writes to commit to SQLite.
    pub async fn flush(&self) {
        let Some(tx) = &self.writer_tx else {
            return;
        };
        let (done_tx, done_rx) = oneshot::channel();
        if tx.send(FileStateOp::Flush(done_tx)).await.is_ok() {
            let _ = done_rx.await;
        }
    }

    /// Records that `session` now knows `path` holds `bytes`, in memory and in SQLite when backed.
    pub async fn record_async(
        &self,
        session: &str,
        path: &Path,
        bytes: &[u8],
        modified: Option<SystemTime>,
    ) {
        let hash = self.record_with_hash(session, path, bytes, modified);
        let Some(pool) = self.pool.as_ref() else {
            return;
        };
        let (mod_secs, mod_nanos) = to_unix_parts(modified);
        let updated_at = Utc::now().to_rfc3339();
        let path_str = path.to_string_lossy().into_owned();
        let count = self.persist_count.fetch_add(1, Ordering::Relaxed) + 1;
        let prune = count.is_multiple_of(PRUNE_INTERVAL);
        if let Some(tx) = &self.writer_tx {
            let op = FileStateOp::Upsert {
                session: session.to_owned(),
                path: path_str,
                hash,
                mod_secs,
                mod_nanos,
                updated_at,
                prune,
            };
            if let Err(mpsc::error::TrySendError::Full(op)) = tx.try_send(op) {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(op).await;
                });
            }
            return;
        }
        if let Err(error) =
            upsert_file_state(pool.as_ref(), session, &path_str, &hash, mod_secs, mod_nanos, &updated_at)
                .await
        {
            tracing::warn!(%error, "failed to persist file_read_state");
            return;
        }
        if prune {
            prune_file_state(pool.as_ref()).await;
        }
    }

    /// Refuses when `current` differs from what `session` last saw of `path`, or when the policy
    /// needs a read the session never made (checking SQLite on an in-memory miss).
    pub async fn check_async(
        &self,
        session: &str,
        path: &Path,
        current: &[u8],
        purpose: Purpose,
    ) -> std::result::Result<(), String> {
        let in_memory = self
            .seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&(session.to_owned(), path.to_path_buf()));
        if !in_memory {
            if let Some(pool) = self.pool.as_ref() {
                let path_str = path.to_string_lossy().into_owned();
                if let Ok(Some(row)) = sqlx::query(
                    "SELECT hash, modified_secs, modified_nanos FROM file_read_state WHERE session_key=?1 AND path=?2",
                )
                .bind(session)
                .bind(&path_str)
                .fetch_optional(pool.as_ref())
                .await
                {
                    if let Ok(raw_hash) = row.try_get::<Vec<u8>, _>("hash") {
                        if let Ok(hash) = <[u8; 32]>::try_from(raw_hash.as_slice()) {
                            let mod_secs: Option<i64> = row.try_get("modified_secs").unwrap_or(None);
                            let mod_nanos: Option<i64> = row.try_get("modified_nanos").unwrap_or(None);
                            let modified = from_unix_parts(mod_secs, mod_nanos);
                            let tick = self.tick.fetch_add(1, Ordering::Relaxed);
                            self.seen
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .entry((session.to_owned(), path.to_path_buf()))
                                .or_insert(Seen {
                                    hash,
                                    modified,
                                    tick,
                                });
                        }
                    }
                }
            }
        }
        self.check(session, path, current, purpose)
    }

    /// Records that `session` now knows `path` holds `bytes`.
    pub fn record(&self, session: &str, path: &Path, bytes: &[u8], modified: Option<SystemTime>) {
        let _ = self.record_with_hash(session, path, bytes, modified);
    }

    fn record_with_hash(
        &self,
        session: &str,
        path: &Path,
        bytes: &[u8],
        modified: Option<SystemTime>,
    ) -> [u8; 32] {
        let hash = digest(bytes);
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.insert(
            (session.to_owned(), path.to_path_buf()),
            Seen {
                hash,
                modified,
                tick,
            },
        );
        if seen.len() > MAX_ENTRIES {
            let mut ticks: Vec<u64> = seen.values().map(|entry| entry.tick).collect();
            ticks.sort_unstable();
            let cutoff = ticks[MAX_ENTRIES / 4];
            seen.retain(|_, entry| entry.tick >= cutoff);
        }
        hash
    }

    /// Refuses when `current` differs from what `session` last saw of `path`,
    /// or when the policy needs a read the session never made.
    pub fn check(
        &self,
        session: &str,
        path: &Path,
        current: &[u8],
        purpose: Purpose,
    ) -> std::result::Result<(), String> {
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = seen.get(&(session.to_owned(), path.to_path_buf())) else {
            let required = match purpose {
                Purpose::Edit => self.policy.edit_requires_read,
                Purpose::Overwrite => self.policy.overwrite_requires_read,
            };
            if !required {
                return Ok(());
            }
            let action = match purpose {
                Purpose::Edit => "editing it",
                Purpose::Overwrite => "overwriting it (or write to a new path)",
            };
            return Err(format!(
                "{} has not been read in this session; read it before {action}",
                path.display()
            ));
        };
        if entry.hash == digest(current) {
            return Ok(());
        }
        let when = entry
            .modified
            .map(|at| {
                let at: chrono::DateTime<chrono::Utc> = at.into();
                format!(
                    " (you read the version modified at {})",
                    at.format("%H:%M:%S UTC")
                )
            })
            .unwrap_or_default();
        Err(format!(
            "{} changed on disk since you last read it{when}; read it again and redo the change \
             against its current content",
            path.display()
        ))
    }

    /// Serializes check-then-write so two sessions cannot both pass the check
    /// for the same version and overwrite each other.
    pub async fn lock_writes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.writes.lock().await
    }
}

async fn upsert_file_state<'e, E>(
    executor: E,
    session: &str,
    path: &str,
    hash: &[u8; 32],
    mod_secs: Option<i64>,
    mod_nanos: Option<i64>,
    updated_at: &str,
) -> std::result::Result<(), sqlx::Error>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO file_read_state (session_key, path, hash, modified_secs, modified_nanos, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(session_key, path) DO UPDATE SET \
         hash=excluded.hash, modified_secs=excluded.modified_secs, \
         modified_nanos=excluded.modified_nanos, updated_at=excluded.updated_at",
    )
    .bind(session)
    .bind(path)
    .bind(&hash[..])
    .bind(mod_secs)
    .bind(mod_nanos)
    .bind(updated_at)
    .execute(executor)
    .await?;
    Ok(())
}

async fn prune_file_state<'e, E>(executor: E)
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let max_entries = i64::try_from(MAX_ENTRIES).unwrap_or(i64::MAX);
    let _ = sqlx::query(
        "DELETE FROM file_read_state \
         WHERE (SELECT COUNT(*) FROM file_read_state) > ?1 \
           AND rowid NOT IN (SELECT rowid FROM file_read_state ORDER BY updated_at DESC, rowid DESC LIMIT ?1)",
    )
    .bind(max_entries)
    .execute(executor)
    .await;
}

async fn drain_file_state_ops(pool: Arc<SqlitePool>, mut rx: mpsc::Receiver<FileStateOp>) {
    const MAX_BATCH: usize = 64;
    while let Some(first) = rx.recv().await {
        let mut batch = Vec::with_capacity(MAX_BATCH);
        batch.push(first);
        while batch.len() < MAX_BATCH {
            match rx.try_recv() {
                Ok(op) => batch.push(op),
                Err(_) => break,
            }
        }
        let mut upserts = Vec::new();
        let mut should_prune = false;
        let mut flushes = Vec::new();
        for op in batch {
            match op {
                FileStateOp::Upsert {
                    session,
                    path,
                    hash,
                    mod_secs,
                    mod_nanos,
                    updated_at,
                    prune,
                } => {
                    should_prune |= prune;
                    upserts.push((session, path, hash, mod_secs, mod_nanos, updated_at));
                }
                FileStateOp::Flush(done) => flushes.push(done),
            }
        }
        if !upserts.is_empty() {
            let result: std::result::Result<(), sqlx::Error> = async {
                let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
                for (session, path, hash, mod_secs, mod_nanos, updated_at) in &upserts {
                    upsert_file_state(
                        &mut *tx,
                        session,
                        path,
                        hash,
                        *mod_secs,
                        *mod_nanos,
                        updated_at,
                    )
                    .await?;
                }
                if should_prune {
                    prune_file_state(&mut *tx).await;
                }
                tx.commit().await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                tracing::warn!(%error, "failed to persist file_read_state batch");
            }
        }
        for done in flushes {
            let _ = done.send(());
        }
    }
}

/// The session a tool call belongs to: its conversation, kept across turns, and
/// the agent and depth within it, so delegates sharing a conversation keep
/// separate records.
pub fn session_key(context: Option<&ToolExecutionContext>) -> String {
    let Some(context) = context else {
        return String::new();
    };
    let scope = context
        .conversation_id
        .as_deref()
        .or(context.session_id.as_deref())
        .or(context.run_id.as_deref())
        .unwrap_or_default();
    format!("{}|{}|{scope}", context.actor_id, context.delegation_depth)
}
