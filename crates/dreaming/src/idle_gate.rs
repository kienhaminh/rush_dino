//! Silent idle-gating for Dreaming commits.
//!
//! Dreaming never wakes a bot, sends no inbox message, and starts no bot run. Changes
//! targeting a bot stage when that bot is active or within its hot prompt-cache cooldown
//! and commit silently once the bot sleeps past the cooldown.

use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use super::{checks, records};

const TEAM_SCOPE: &str = "\0team";

pub(crate) const STAGED_GATE_REASON: &str = "staged_bot_idle_wait";

/// Returns the bot ID responsible for prompt delivery of `target` (`main` or `<bot_id>`).
pub(crate) fn target_bot_id(target: Option<&str>) -> &str {
    if target == Some("team") {
        TEAM_SCOPE
    } else {
        checks::guidance_agent_id(target).unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG)
    }
}

/// Resolve a symbolic guidance target to its actual prompt recipient.
pub(crate) fn target_bot_id_for<'a>(target: Option<&'a str>, main_id: &'a str) -> &'a str {
    let bot = target_bot_id(target);
    if bot == rushdino_agent::agent_manager::MAIN_BOT_SLUG {
        main_id
    } else {
        bot
    }
}

/// Extracts `<bot_id>` from a peer-bot inbox conversation ID, ignoring outside channels.
pub(crate) fn inbox_bot_id(conversation_id: &str) -> Option<&str> {
    if conversation_id.contains("@channel-") {
        return None;
    }
    let rest = conversation_id.strip_prefix("inbox-")?;
    let bot_id = rest.split('@').next()?;
    (!bot_id.is_empty()).then_some(bot_id)
}

/// Direct Home runs and older inbox turns belong to the same peer.
pub(crate) fn peer_bot_id(conversation_id: &str) -> Option<&str> {
    conversation_id
        .strip_prefix("desktop-peer:")
        .filter(|id| !id.is_empty())
        .or_else(|| inbox_bot_id(conversation_id))
}

/// Marks a proposed `dream_changes` row as staged until its target bot is idle past cooldown.
pub(crate) async fn stage_change(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE dream_changes \
         SET gate = 'auto', gate_reason = ?2 \
         WHERE id = ?1 AND status = 'proposed'",
    )
    .bind(id)
    .bind(STAGED_GATE_REASON)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Resolves the target bot ID of a `dream_changes` row (defaults to `main`).
pub(crate) async fn change_target_bot(pool: &SqlitePool, change_id: &str) -> Result<String> {
    let target: Option<Option<String>> = sqlx::query_scalar(
        "SELECT r.target \
         FROM dream_changes c \
         LEFT JOIN derived_records r ON r.id = c.record_id \
         WHERE c.id = ?1",
    )
    .bind(change_id)
    .fetch_optional(pool)
    .await?;
    let target = target.flatten();
    if target_bot_id(target.as_deref()) == rushdino_agent::agent_manager::MAIN_BOT_SLUG {
        rushdino_common::bot_identity::main_id(pool).await
    } else {
        Ok(target_bot_id(target.as_deref()).to_owned())
    }
}

/// Returns true when `bot_id` has no active run, no queued/processing inbox work, and
/// no recorded activity within `cooldown` before `now`.
pub(crate) async fn bot_ready_for_silent_commit(
    pool: &SqlitePool,
    bot_id: &str,
    cooldown: Duration,
    now: DateTime<Utc>,
) -> Result<bool> {
    if bot_id == TEAM_SCOPE {
        // Work turns freeze their prompt, so publishing only affects future turns.
        return Ok(true);
    }
    let is_main = bot_id == rushdino_common::bot_identity::main_id(pool).await?;
    let active_runs = sqlx::query(
        "SELECT conversation_id, session_id, source \
         FROM runtime_runs \
         WHERE state NOT IN ('completed', 'failed', 'aborted')",
    )
    .fetch_all(pool)
    .await?;
    for row in active_runs {
        let conv: Option<String> = row.try_get("conversation_id")?;
        let sess: Option<String> = row.try_get("session_id")?;
        let src: Option<String> = row.try_get("source")?;
        if run_matches_agent(
            conv.as_deref(),
            sess.as_deref(),
            src.as_deref(),
            bot_id,
            is_main,
        ) {
            return Ok(false);
        }
    }

    let inbox_busy: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bot_messages WHERE to_agent = ?1 AND state IN ('pending', 'processing'))",
    )
    .bind(bot_id)
    .fetch_one(pool)
    .await?;
    if inbox_busy != 0 {
        return Ok(false);
    }

    if cooldown <= Duration::zero() {
        return Ok(true);
    }

    if let Some(last_active) = last_bot_activity(pool, bot_id).await? {
        if now - last_active < cooldown {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Silently applies all staged changes whose target bots are now sleeping past `cooldown`.
pub(crate) async fn flush_staged_for_idle_bots(
    pool: &SqlitePool,
    cooldown: Duration,
    now: DateTime<Utc>,
) -> Result<usize> {
    let staged_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM dream_changes \
         WHERE status = 'proposed' AND gate = 'auto' AND gate_reason = ?1 \
         ORDER BY created_at ASC, rowid ASC",
    )
    .bind(STAGED_GATE_REASON)
    .fetch_all(pool)
    .await?;

    let mut flushed = 0usize;
    for id in staged_ids {
        let bot_id = change_target_bot(pool, &id).await?;
        if !bot_ready_for_silent_commit(pool, &bot_id, cooldown, now).await? {
            continue;
        }
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        match records::apply_auto(&mut tx, &id).await {
            Ok(()) => {
                flushed += 1;
            }
            Err(AppError::Conflict(reason)) => {
                records::drop_change(&mut tx, &id, &reason).await?;
            }
            Err(error) => return Err(error),
        }
        tx.commit().await?;
    }
    Ok(flushed)
}

async fn last_bot_activity(pool: &SqlitePool, bot_id: &str) -> Result<Option<DateTime<Utc>>> {
    let mut latest: Option<DateTime<Utc>> = None;
    let is_main = bot_id == rushdino_common::bot_identity::main_id(pool).await?;

    let run_rows = sqlx::query(
        "SELECT conversation_id, session_id, source, COALESCE(completed_at, updated_at) AS at \
         FROM runtime_runs \
         ORDER BY at DESC LIMIT 200",
    )
    .fetch_all(pool)
    .await?;
    for row in run_rows {
        let conv: Option<String> = row.try_get("conversation_id")?;
        let sess: Option<String> = row.try_get("session_id")?;
        let src: Option<String> = row.try_get("source")?;
        if !run_matches_agent(
            conv.as_deref(),
            sess.as_deref(),
            src.as_deref(),
            bot_id,
            is_main,
        ) {
            continue;
        }
        let at: String = row.try_get("at")?;
        if let Some(parsed) = parse_rfc3339(&at) {
            latest = Some(latest.map_or(parsed, |cur| cur.max(parsed)));
            break;
        }
    }

    let message_at: Option<String> = if is_main {
        sqlx::query_scalar(
            "SELECT MAX(m.created_at) \
             FROM messages m \
             JOIN conversations c ON c.id = m.conversation_id \
             WHERE c.kind = 'user' AND (c.source IN ('desktop', 'session')
               OR (c.source='telegram_dm' AND c.id LIKE 'telegram-dm:' || ?1 || ':%'))",
        )
        .bind(bot_id)
        .fetch_one(pool)
        .await?
    } else {
        let exact = format!("inbox-{bot_id}");
        let prefix = format!("inbox-{bot_id}@%");
        sqlx::query_scalar(
            "SELECT MAX(created_at) \
             FROM messages \
             WHERE conversation_id = ?1 OR conversation_id LIKE ?2 OR conversation_id = ?3",
        )
        .bind(exact)
        .bind(prefix)
        .bind(rushdino_agent::operator_chat::home_id(bot_id))
        .fetch_one(pool)
        .await?
    };
    if let Some(parsed) = message_at.as_deref().and_then(parse_rfc3339) {
        latest = Some(latest.map_or(parsed, |cur| cur.max(parsed)));
    }
    Ok(latest)
}

fn parse_rfc3339(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn matches_agent_key(value: &str, agent_id: &str) -> bool {
    value == agent_id
        || value.strip_prefix("desktop-peer:") == Some(agent_id)
        || value == format!("inbox-{agent_id}")
        || value.starts_with(&format!("inbox-{agent_id}@"))
        || value == format!("agent:{agent_id}")
}

fn run_matches_agent(
    conversation_id: Option<&str>,
    session_id: Option<&str>,
    source: Option<&str>,
    agent_id: &str,
    is_main: bool,
) -> bool {
    if is_main {
        let is_main_conv = conversation_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || rushdino_agent::operator_chat::is_dm(agent_id, val)
                || matches_agent_key(val, agent_id)
        });
        let is_main_src = source.is_some_and(|val| {
            matches!(val, "desktop" | "session" | "main") || matches_agent_key(val, agent_id)
        });
        let is_main_sess = session_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || matches_agent_key(val, agent_id)
        });
        return is_main_conv || is_main_src || is_main_sess;
    }
    conversation_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || session_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || source.is_some_and(|val| matches_agent_key(val, agent_id))
}

#[cfg(test)]
#[path = "idle_gate_tests.rs"]
mod tests;
