//! Fresh-install bootstrap state and default English greeting for Main (Dino).
//!
//! On a brand-new database, RushDino seeds one static English greeting bubble into
//! `desktop` via `user_notifications` (zero LLM calls). Because `user_notifications`
//! is rendered in `display_messages` and excluded from `context_messages`, the greeting
//! never enters model history as a leading assistant message. When the operator replies,
//! `TurnContext::prepare` attaches a short ephemeral bootstrap handoff until bootstrap
//! retires automatically.

use chrono::Utc;
use sqlx::SqlitePool;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, Result};

/// Stable notification ID for the static first-run greeting bubble.
pub const WELCOME_NOTIFICATION_ID: &str = "bootstrap:welcome";
/// Sentinel `run_id` stored on `user_notifications` for the static greeting.
pub const WELCOME_RUN_ID: &str = "bootstrap";
/// Maximum number of direct Main turns on `desktop` that carry bootstrap guidance.
pub const MAX_BOOTSTRAP_TURNS: i64 = 2;

/// Default English greeting shown on a fresh install before any LLM call is made.
pub const DEFAULT_WELCOME_MESSAGE: &str = "Hi! I'm Dino, your local-first AI assistant. We can jump straight into any task, or take a moment to set things up — what should I call you, how do you like me to work, or what would you like to start with?";

/// Seeds the static English greeting on a fresh database (idempotent across restarts).
/// Returns `true` when the greeting was newly seeded.
pub async fn seed_if_fresh(pool: &SqlitePool) -> Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let existing: Option<String> =
        sqlx::query_scalar("SELECT state FROM fresh_install_bootstrap WHERE singleton = 1")
            .fetch_optional(&mut *tx)
            .await?;
    if existing.is_some() {
        tx.commit().await?;
        return Ok(false);
    }

    let has_activity: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM messages LIMIT 1) \
         OR EXISTS(SELECT 1 FROM conversations WHERE id <> ?1 LIMIT 1) \
         OR EXISTS(SELECT 1 FROM bots WHERE id <> 'main' LIMIT 1)",
    )
    .bind(DESKTOP_CONVERSATION_ID)
    .fetch_one(&mut *tx)
    .await?;

    let now = Utc::now().to_rfc3339();
    if has_activity {
        sqlx::query(
            "INSERT INTO fresh_install_bootstrap (singleton, state, turns_used, updated_at) \
             VALUES (1, 'completed', 0, ?1)",
        )
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(false);
    }

    sqlx::query(
        "INSERT INTO fresh_install_bootstrap (singleton, state, turns_used, updated_at) \
         VALUES (1, 'pending', 0, ?1)",
    )
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT OR IGNORE INTO user_notifications \
         (id, conversation_id, run_id, kind, text, created_at) \
         VALUES (?1, ?2, ?3, 'progress', ?4, ?5)",
    )
    .bind(WELCOME_NOTIFICATION_ID)
    .bind(DESKTOP_CONVERSATION_ID)
    .bind(WELCOME_RUN_ID)
    .bind(DEFAULT_WELCOME_MESSAGE)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(true)
}

/// Returns `true` while fresh-install bootstrap is still active for Main's first turns.
pub async fn is_pending(pool: &SqlitePool) -> Result<bool> {
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM fresh_install_bootstrap \
         WHERE singleton = 1 AND state = 'pending' AND turns_used < ?1)",
    )
    .bind(MAX_BOOTSTRAP_TURNS)
    .fetch_one(pool)
    .await?;
    Ok(pending)
}

/// Ephemeral bootstrap guidance attached to Main's initial `desktop` turns while pending.
pub fn handoff_prompt() -> String {
    format!(
        "[Fresh-install context]\n\
         This is a newly installed workspace. You opened the chat with this default greeting:\n\
         \"{DEFAULT_WELCOME_MESSAGE}\"\n\n\
         Guidelines for this opening exchange:\n\
         - Reply in the operator's language.\n\
         - If the operator already asks for a concrete task, complete that task first and do not interrogate them with setup questions.\n\
         - If they share their name, preferences, or standing instructions, save them with the `memory` tool (`remember_instruction`).\n\
         - If they ask to rename you or adjust your personality, rules, or icon, update your profile with `manage_bots` (`action: \"update\"`, `agent_id: \"main\"`).\n\
         - Keep the exchange natural and concise."
    )
}

/// Records a completed Main operator turn on `desktop` and retires bootstrap once
/// preferences are captured or `MAX_BOOTSTRAP_TURNS` is reached.
pub async fn record_turn_completed(pool: &SqlitePool) -> Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Option<(String, i64)> =
        sqlx::query_as("SELECT state, turns_used FROM fresh_install_bootstrap WHERE singleton = 1")
            .fetch_optional(&mut *tx)
            .await?;
    let Some((state, turns_used)) = current else {
        tx.commit().await?;
        return Ok(false);
    };
    if state != "pending" {
        tx.commit().await?;
        return Ok(false);
    }

    let next_turns = turns_used + 1;
    let has_pins: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pinned_instructions \
         WHERE superseded_by IS NULL AND removed_at IS NULL LIMIT 1)",
    )
    .fetch_one(&mut *tx)
    .await?;

    let completed = next_turns >= MAX_BOOTSTRAP_TURNS || has_pins;
    let next_state = if completed { "completed" } else { "pending" };
    sqlx::query(
        "UPDATE fresh_install_bootstrap SET state = ?1, turns_used = ?2, updated_at = ?3 \
         WHERE singleton = 1",
    )
    .bind(next_state)
    .bind(next_turns)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(completed)
}

/// Marks fresh-install bootstrap as completed (e.g. after Main is edited or `desktop` is reset).
pub async fn mark_completed(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "INSERT INTO fresh_install_bootstrap (singleton, state, turns_used, updated_at) \
         VALUES (1, 'completed', 0, ?1) \
         ON CONFLICT(singleton) DO UPDATE SET state = 'completed', updated_at = excluded.updated_at",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "fresh_bootstrap_tests.rs"]
mod tests;
