//! Handing the work over: the source of a move stops what must not run on two servers at once
//! (Telegram polling, routines, event triggers, scheduled Dreaming) before its snapshot, so the
//! bundle carries them switched on for the target. Once the target took the state, the source
//! gives up its OpenAI and Anthropic sign-ins, whose refresh tokens now belong to the target.
//! "Resume here" turns back on what the pause turned off.

use std::path::{Path, PathBuf};

use rushdino_common::{AppError, CredentialsConfig, Result};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use super::{transfer_dir, DIR};
use crate::state::AppState;

const FILE: &str = "hand-over.json";

/// The tables whose `enabled` switch a pause turns off, and their key column.
const SWITCHED: [(&str, &str); 3] = [
    ("bot_telegram_connections", "agent_id"),
    ("agent_loops", "id"),
    ("event_triggers", "id"),
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HandOverState {
    /// The work stopped for a move that has not finished.
    Paused,
    /// Another server took the state and the work.
    Moved,
}

/// What a pause turned off, kept in `state-transfer/hand-over.json` until the work resumes here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HandOver {
    pub state: HandOverState,
    pub since: String,
    /// The server that took the state, once it did.
    pub target: Option<String>,
    /// Bots whose Telegram connection was on.
    pub telegram: Vec<String>,
    pub routines: Vec<String>,
    pub triggers: Vec<String>,
    #[serde(default)]
    pub heartbeat_enabled: bool,
    /// Whether Dreaming ran on its schedule.
    pub dreaming_scheduled: bool,
}

impl HandOver {
    fn ids(&self, table: &str) -> &[String] {
        match table {
            "bot_telegram_connections" => &self.telegram,
            "agent_loops" => &self.routines,
            _ => &self.triggers,
        }
    }
}

/// Where the hand-over of `home`'s state is recorded.
pub(super) fn record_path(home: &Path) -> PathBuf {
    home.join(DIR).join(FILE)
}

/// The hand-over in progress or done on this server, if any.
pub fn current(home: &Path) -> Option<HandOver> {
    let raw = std::fs::read(record_path(home)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save(home: &Path, hand_over: &HandOver) -> Result<()> {
    let dir = transfer_dir(home)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    let json =
        serde_json::to_vec_pretty(hand_over).map_err(|error| AppError::Agent(error.to_string()))?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, dir.join(FILE))?;
    Ok(())
}

/// Turns off Telegram connections, routines and event triggers that are on, and records them
/// with `dreaming_scheduled` (the caller stops Dreaming's schedule and the Telegram workers).
/// Pausing again returns the pause in progress; a server that already handed its work over
/// must resume first.
pub(crate) async fn pause(
    home: &Path,
    pool: &SqlitePool,
    dreaming_scheduled: bool,
) -> Result<HandOver> {
    if let Some(existing) = current(home) {
        return match existing.state {
            HandOverState::Paused => Ok(existing),
            HandOverState::Moved => Err(AppError::Conflict(format!(
                "this server already handed its work to {}; resume it here first",
                existing.target.as_deref().unwrap_or("another server")
            ))),
        };
    }
    let mut lists: Vec<Vec<String>> = Vec::new();
    let mut tx = pool.begin().await?;
    for (table, key) in SWITCHED {
        let ids: Vec<String> =
            sqlx::query_scalar(&format!("SELECT {key} FROM {table} WHERE enabled = 1"))
                .fetch_all(&mut *tx)
                .await?;
        sqlx::query(&format!("UPDATE {table} SET enabled = 0 WHERE enabled = 1"))
            .execute(&mut *tx)
            .await?;
        lists.push(ids);
    }
    let heartbeat_enabled = sqlx::query("UPDATE heartbeat_settings SET enabled=0 WHERE enabled=1")
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0;
    let hand_over = HandOver {
        state: HandOverState::Paused,
        since: now(),
        target: None,
        triggers: lists.pop().unwrap_or_default(),
        routines: lists.pop().unwrap_or_default(),
        telegram: lists.pop().unwrap_or_default(),
        dreaming_scheduled,
        heartbeat_enabled,
    };
    // Recorded before the switches change for good: a crash between the two leaves a record
    // that resumes nothing more than was on.
    save(home, &hand_over)?;
    tx.commit().await?;
    Ok(hand_over)
}

/// Marks the paused work as taken by `target`.
pub(crate) fn complete(home: &Path, target: String) -> Result<HandOver> {
    let mut hand_over = current(home)
        .ok_or_else(|| AppError::Conflict("no move is paused on this server".into()))?;
    hand_over.state = HandOverState::Moved;
    hand_over.target = Some(target);
    save(home, &hand_over)?;
    Ok(hand_over)
}

/// Turns back on what the pause turned off (rows deleted since stay gone) and forgets the
/// hand-over. Returns it, so the caller restores Dreaming's schedule.
pub(crate) async fn resume(home: &Path, pool: &SqlitePool) -> Result<Option<HandOver>> {
    let Some(hand_over) = current(home) else {
        return Ok(None);
    };
    let mut tx = pool.begin().await?;
    restore_in_copy(&mut tx, &hand_over).await?;
    tx.commit().await?;
    std::fs::remove_file(record_path(home))?;
    Ok(Some(hand_over))
}

/// In a snapshot taken during a pause: switches back on what the pause turned off, so the
/// target runs it.
pub(super) async fn restore_in_copy(
    conn: &mut sqlx::SqliteConnection,
    hand_over: &HandOver,
) -> Result<()> {
    if hand_over.heartbeat_enabled {
        sqlx::query("UPDATE heartbeat_settings SET enabled=1")
            .execute(&mut *conn)
            .await?;
    }
    for (table, key) in SWITCHED {
        for id in hand_over.ids(table) {
            sqlx::query(&format!("UPDATE {table} SET enabled = 1 WHERE {key} = ?1"))
                .bind(id)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

/// Drops the OpenAI and Anthropic sign-ins, which the target now holds; a profile left with
/// nothing to sign in with is removed. Returns whether anything changed.
pub(crate) fn drop_sign_ins(credentials: &mut CredentialsConfig) -> bool {
    let mut changed = false;
    for secrets in credentials.profiles.values_mut() {
        if secrets.access_token.is_some() || secrets.refresh_token.is_some() {
            secrets.access_token = None;
            secrets.refresh_token = None;
            secrets.token_expires_at = None;
            changed = true;
        }
    }
    let before = credentials.profiles.len();
    credentials.profiles.retain(|_, secrets| {
        secrets
            .api_key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty())
    });
    changed || credentials.profiles.len() != before
}

/// Pauses this server's work for a move: the switches above, Dreaming's schedule, and the
/// Telegram workers now polling.
pub(crate) async fn pause_hand_over(state: &AppState, home: &Path) -> Result<HandOver> {
    let scheduled = state.config().dreaming.scheduled;
    let paused = pause(home, state.pool().as_ref(), scheduled).await?;
    state.telegram.shutdown().await;
    if state.config().dreaming.scheduled {
        crate::config_service::patch_config(
            state,
            serde_json::json!({ "dreaming": { "scheduled": false } }),
        )
        .await?;
    }
    Ok(paused)
}

/// After `target` took the state: records the move and gives up the OpenAI and Anthropic
/// sign-ins the target now holds.
pub(crate) async fn complete_hand_over(
    state: &AppState,
    home: &Path,
    target: String,
) -> Result<HandOver> {
    let moved = complete(home, target)?;
    let guard = state.config_store().lock_write().await?;
    let mut credentials = guard.load_credentials()?;
    let changed = drop_sign_ins(&mut credentials);
    if changed {
        guard.save_credentials(&credentials)?;
    }
    drop(guard);
    if changed {
        crate::refresh_engine_provider(state).await?;
    }
    Ok(moved)
}

/// "Resume here": turns the paused or handed-over work back on.
pub(crate) async fn resume_hand_over(state: &AppState, home: &Path) -> Result<Option<HandOver>> {
    let Some(resumed) = resume(home, state.pool().as_ref()).await? else {
        return Ok(None);
    };
    if resumed.dreaming_scheduled && !state.config().dreaming.scheduled {
        crate::config_service::patch_config(
            state,
            serde_json::json!({ "dreaming": { "scheduled": true } }),
        )
        .await?;
    }
    state.telegram.start_all_workers(state).await?;
    Ok(Some(resumed))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
