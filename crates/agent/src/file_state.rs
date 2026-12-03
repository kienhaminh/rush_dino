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

use crate::runtime_context::ToolExecutionContext;

/// Files remembered across all sessions before the oldest are forgotten; a
/// forgotten file needs a fresh read.
const MAX_ENTRIES: usize = 4096;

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

/// Tracks what each agent session last read on disk, backed optionally by SQLite so read
/// records survive server restarts while writes always verify the live disk digest.
pub struct FileStateStore {
    policy: StalePolicy,
    seen: Mutex<HashMap<(String, PathBuf), Seen>>,
    tick: AtomicU64,
    writes: tokio::sync::Mutex<()>,
    pool: Option<Arc<SqlitePool>>,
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
            writes: tokio::sync::Mutex::new(()),
            pool: None,
        }
    }

    pub fn with_pool(policy: StalePolicy, pool: Arc<SqlitePool>) -> Self {
        Self {
            policy,
            seen: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
            writes: tokio::sync::Mutex::new(()),
            pool: Some(pool),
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
        self.record(session, path, bytes, modified);
        let Some(pool) = self.pool.as_ref() else {
            return;
        };
        let hash = digest(bytes);
        let (mod_secs, mod_nanos) = to_unix_parts(modified);
        let now = Utc::now().to_rfc3339();
        let path_str = path.to_string_lossy().into_owned();
        if let Err(error) = sqlx::query(
            "INSERT INTO file_read_state (session_key, path, hash, modified_secs, modified_nanos, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(session_key, path) DO UPDATE SET \
             hash=excluded.hash, modified_secs=excluded.modified_secs, \
             modified_nanos=excluded.modified_nanos, updated_at=excluded.updated_at",
        )
        .bind(session)
        .bind(&path_str)
        .bind(&hash[..])
        .bind(mod_secs)
        .bind(mod_nanos)
        .bind(&now)
        .execute(pool.as_ref())
        .await
        {
            tracing::warn!(%error, "failed to persist file_read_state");
            return;
        }
        let max_entries = i64::try_from(MAX_ENTRIES).unwrap_or(i64::MAX);
        let _ = sqlx::query(
            "DELETE FROM file_read_state \
             WHERE (SELECT COUNT(*) FROM file_read_state) > ?1 \
               AND rowid NOT IN (SELECT rowid FROM file_read_state ORDER BY updated_at DESC, rowid DESC LIMIT ?1)",
        )
        .bind(max_entries)
        .execute(pool.as_ref())
        .await;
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
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.insert(
            (session.to_owned(), path.to_path_buf()),
            Seen {
                hash: digest(bytes),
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
