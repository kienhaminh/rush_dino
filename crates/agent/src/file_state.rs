//! What each agent session last saw of each file, so `edit` and `write` refuse
//! to overwrite a change made on disk since that read (ADR 0057).
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::SystemTime,
};

use sha2::{Digest, Sha256};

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

/// In-memory, per session and canonical path. It is not cleared at compaction
/// and is lost on restart, after which the agent reads the file again.
pub struct FileStateStore {
    policy: StalePolicy,
    seen: Mutex<HashMap<(String, PathBuf), Seen>>,
    tick: AtomicU64,
    writes: tokio::sync::Mutex<()>,
}

impl Default for FileStateStore {
    fn default() -> Self {
        Self::new(StalePolicy::default())
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl FileStateStore {
    pub fn new(policy: StalePolicy) -> Self {
        Self {
            policy,
            seen: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
            writes: tokio::sync::Mutex::new(()),
        }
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
