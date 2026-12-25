//! Zero-token SQLite backlog gate for persistent-bot Heartbeat wakes.
//! Checks eligible Main and Peer bots; skips sleeping bots completely when nothing is pending
//! or when the backlog fingerprint has not changed inside the cooldown window.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use rushdino_common::{digest::sha256_null_delimited, Result};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{
    agent_message_store::{insert_structured, SendMessageOptions},
    bot_tasks::BotTaskStore,
};

pub const MIN_ACTED_COOLDOWN_SECS: i64 = 300;
const PEER_TODO_STALE_MINUTES: i64 = 5;
const PEER_STALE_MINUTES: i64 = 15;
const MAIN_UNASSIGNED_MINUTES: i64 = 5;
const MAIN_STALLED_HOURS: i64 = 2;
const MAX_SUMMARY_LINES: usize = 12;

pub(crate) const WAKE_PROMPT_TEXT: &str =
    "[Heartbeat wake] Check your current work and pending backlog.";
pub(crate) const PENDING_HEADER: &str = "Pending items:";

pub(crate) struct BacklogSnapshot {
    pub fingerprint: String,
    pub summary_lines: Vec<String>,
}

fn clip(text: &str, max: usize) -> String {
    let s = text.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

fn wake_message_content(lines: &[String]) -> String {
    let shown: Vec<&str> = lines
        .iter()
        .take(MAX_SUMMARY_LINES)
        .map(String::as_str)
        .collect();
    let mut body = format!(
        "{WAKE_PROMPT_TEXT}\n\n{PENDING_HEADER}\n{}",
        shown.join("\n")
    );
    if lines.len() > MAX_SUMMARY_LINES {
        body.push_str(&format!(
            "\n- ... and {} more item(s)",
            lines.len() - MAX_SUMMARY_LINES
        ));
    }
    body
}

fn noop_backoff_secs(consecutive_noops: i64) -> i64 {
    match consecutive_noops {
        0 | 1 => 30 * 60,
        2 => 2 * 3600,
        3 => 6 * 3600,
        _ => 24 * 3600,
    }
}

pub(crate) async fn backlog_snapshot(
    pool: &SqlitePool,
    bot_id: &str,
    is_main: bool,
    now: DateTime<Utc>,
) -> Result<Option<BacklogSnapshot>> {
    backlog_snapshot_with_running(pool, bot_id, is_main, now, &HashSet::new()).await
}

async fn backlog_snapshot_with_running(
    pool: &SqlitePool,
    bot_id: &str,
    is_main: bool,
    now: DateTime<Utc>,
    running_bots: &HashSet<String>,
) -> Result<Option<BacklogSnapshot>> {
    let now_str = now.to_rfc3339();
    let mut keys: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();

    if is_main {
        let unassigned: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT id, title, COALESCE(description, ''), updated_at FROM bot_tasks \
             WHERE status = 'todo' \
               AND (assigned_agent IS NULL OR assigned_agent = '') \
               AND julianday(updated_at) <= julianday(?1) - (?2 / 1440.0) \
             ORDER BY id LIMIT 25",
        )
        .bind(&now_str)
        .bind(MAIN_UNASSIGNED_MINUTES as f64)
        .fetch_all(pool)
        .await?;
        let has_unassigned = !unassigned.is_empty();
        for (id, title, desc, updated) in unassigned {
            keys.push(format!("task_unassigned:{id}:{updated}"));
            let desc_part = if desc.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", clip(&desc, 240))
            };
            lines.push(format!(
                "- unassigned todo task (>{MAIN_UNASSIGNED_MINUTES}m) {id}: \"{}\"{desc_part}",
                clip(&title, 80)
            ));
        }
        if has_unassigned {
            let teammates: Vec<(String, String)> = sqlx::query_as(
                "SELECT slug, COALESCE(description, '') FROM bots \
                 WHERE is_main = 0 AND inbox_enabled = 1 \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM auto_pause p \
                       WHERE p.item_kind = 'agent' AND p.item_id = bots.id AND p.paused_at IS NOT NULL \
                   ) \
                 ORDER BY slug LIMIT 10",
            )
            .fetch_all(pool)
            .await?;
            if !teammates.is_empty() {
                let roster = teammates
                    .into_iter()
                    .map(|(slug, desc)| {
                        let d = clip(&desc, 48);
                        if d.is_empty() {
                            format!("@{slug}")
                        } else {
                            format!("@{slug} ({d})")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("  Available teammates: {roster}"));
            }
        }

        let stalled: Vec<(String, String, String, Option<String>, String)> = sqlx::query_as(
            "SELECT id, title, COALESCE(description, ''), assigned_agent, updated_at FROM bot_tasks \
             WHERE status = 'in_progress' \
               AND julianday(updated_at) <= julianday(?1) - (?2 / 24.0) \
             ORDER BY id LIMIT 25",
        )
        .bind(&now_str)
        .bind(MAIN_STALLED_HOURS as f64)
        .fetch_all(pool)
        .await?;
        for (id, title, desc, assignee, updated) in stalled {
            if assignee
                .as_deref()
                .is_some_and(|a| running_bots.contains(a))
            {
                continue;
            }
            keys.push(format!("task_stalled:{id}:{updated}"));
            let latest_note: Option<String> = sqlx::query_scalar(
                "SELECT body FROM bot_task_notes WHERE task_id = ?1 \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(&id)
            .fetch_optional(pool)
            .await?;
            let mut detail = if desc.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", clip(&desc, 160))
            };
            if let Some(note) = latest_note {
                detail.push_str(&format!(" (latest note: {})", clip(&note, 120)));
            }
            lines.push(format!(
                "- stalled in_progress task (>{MAIN_STALLED_HOURS}h) {id}: \"{}\"{detail}",
                clip(&title, 80)
            ));
        }

        let paused: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT p.item_id, COALESCE(b.slug, p.item_id), COALESCE(p.paused_at, p.updated_at) \
             FROM auto_pause p LEFT JOIN bots b ON b.id = p.item_id \
             WHERE p.item_kind = 'agent' AND p.paused_at IS NOT NULL \
             ORDER BY p.item_id LIMIT 25",
        )
        .fetch_all(pool)
        .await?;
        for (id, slug, at) in paused {
            keys.push(format!("auto_pause:{id}:{at}"));
            lines.push(format!("- auto-paused bot @{slug} ({id})"));
        }

        let failed_routines: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, name, updated_at FROM routines \
             WHERE last_status = 'failed' AND enabled = 1 \
             ORDER BY id LIMIT 25",
        )
        .fetch_all(pool)
        .await?;
        for (id, name, updated) in failed_routines {
            keys.push(format!("routine_failed:{id}:{updated}"));
            lines.push(format!("- failed routine {id}: \"{}\"", clip(&name, 80)));
        }

        let failed_msgs: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT m.id, COALESCE(b.slug, m.to_agent), COALESCE(m.failure_reason, ''), m.created_at \
             FROM bot_messages m LEFT JOIN bots b ON b.id = m.to_agent \
             WHERE m.state = 'failed' \
               AND m.from_agent <> 'heartbeat' \
               AND julianday(m.created_at) >= julianday(?1) - 1.0 \
               AND NOT EXISTS ( \
                   SELECT 1 FROM bot_messages newer \
                   WHERE newer.to_agent = m.to_agent \
                     AND newer.state = 'processed' \
                     AND COALESCE(newer.root_chat_conversation_id, '') = COALESCE(m.root_chat_conversation_id, '') \
                     AND newer.created_at > m.created_at \
               ) \
             ORDER BY m.id LIMIT 25",
        )
        .bind(&now_str)
        .fetch_all(pool)
        .await?;
        for (id, slug, reason, at) in failed_msgs {
            keys.push(format!("msg_failed:{id}:{at}"));
            lines.push(format!(
                "- failed inbox message {id} for @{slug}: {}",
                clip(&reason, 80)
            ));
        }
    } else {
        let assigned: Vec<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT id, title, COALESCE(description, ''), status, updated_at FROM bot_tasks \
             WHERE assigned_agent = ?1 \
               AND ((status = 'todo' \
                     AND julianday(updated_at) <= julianday(?2) - (?4 / 1440.0)) \
                    OR (status = 'in_progress' \
                        AND julianday(updated_at) <= julianday(?2) - (?3 / 1440.0))) \
             ORDER BY id LIMIT 25",
        )
        .bind(bot_id)
        .bind(&now_str)
        .bind(PEER_STALE_MINUTES as f64)
        .bind(PEER_TODO_STALE_MINUTES as f64)
        .fetch_all(pool)
        .await?;
        for (id, title, desc, status, updated) in assigned {
            keys.push(format!("task:{id}:{status}:{updated}"));
            let mut detail = if desc.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", clip(&desc, 200))
            };
            if status == "todo" {
                lines.push(format!(
                    "- todo task (>{PEER_TODO_STALE_MINUTES}m) {id}: \"{}\"{detail}",
                    clip(&title, 80)
                ));
            } else {
                let latest_note: Option<String> = sqlx::query_scalar(
                    "SELECT body FROM bot_task_notes WHERE task_id = ?1 \
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                )
                .bind(&id)
                .fetch_optional(pool)
                .await?;
                if let Some(note) = latest_note {
                    detail.push_str(&format!(" (latest note: {})", clip(&note, 120)));
                }
                lines.push(format!(
                    "- stalled in_progress task (>{PEER_STALE_MINUTES}m) {id}: \"{}\"{detail}",
                    clip(&title, 80)
                ));
            }
        }
    }

    if keys.is_empty() {
        return Ok(None);
    }
    keys.sort();
    let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    Ok(Some(BacklogSnapshot {
        fingerprint: sha256_null_delimited(&refs),
        summary_lines: lines,
    }))
}

async fn bot_is_busy(pool: &SqlitePool, bot_id: &str, is_main: bool) -> Result<bool> {
    let has_pending_msg: bool = sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM bot_messages \
             WHERE to_agent = ?1 AND state IN ('pending', 'processing') \
         )",
    )
    .bind(bot_id)
    .fetch_one(pool)
    .await?;
    if has_pending_msg {
        return Ok(true);
    }
    let has_active_run: bool = sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM runtime_runs \
             WHERE state NOT IN ('completed', 'failed', 'aborted') \
               AND (source = 'agent:' || ?1 \
                    OR source = 'heartbeat:' || ?1 \
                    OR (?2 = 1 AND (source IS NULL OR source = 'recovery'))) \
         )",
    )
    .bind(bot_id)
    .bind(i64::from(is_main))
    .fetch_one(pool)
    .await?;
    Ok(has_active_run)
}

/// Dispatches an idle peer's oldest stale `todo` card directly as `system:board` instead of
/// spending a generic Heartbeat wake turn.
async fn try_direct_dispatch_stale_todo(
    pool: &SqlitePool,
    bot_id: &str,
    now_str: &str,
) -> Result<bool> {
    let tasks = BotTaskStore::new(std::sync::Arc::new(pool.clone()));
    if tasks.in_progress_count(bot_id).await? > 0 {
        return Ok(false);
    }
    let stale_id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM bot_tasks \
         WHERE assigned_agent = ?1 AND status = 'todo' \
           AND julianday(updated_at) <= julianday(?2) - (?3 / 1440.0) \
         ORDER BY created_at ASC, id ASC LIMIT 1",
    )
    .bind(bot_id)
    .bind(now_str)
    .bind(PEER_TODO_STALE_MINUTES as f64)
    .fetch_optional(pool)
    .await?;
    let Some(task_id) = stale_id else {
        return Ok(false);
    };
    let Some(task) = tasks.get(&task_id).await? else {
        return Ok(false);
    };
    let prompt = crate::team_board::task_brief(&task);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let still_todo: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bot_tasks WHERE id = ?1 AND assigned_agent = ?2 AND status = 'todo')",
    )
    .bind(&task_id)
    .bind(bot_id)
    .fetch_one(&mut *tx)
    .await?;
    let already_queued: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bot_messages WHERE to_agent = ?1 AND state IN ('pending', 'processing'))",
    )
    .bind(bot_id)
    .fetch_one(&mut *tx)
    .await?;
    if !still_todo || already_queued {
        return Ok(false);
    }
    let msg_id = Uuid::new_v4().to_string();
    insert_structured(
        &mut tx,
        SendMessageOptions {
            id: Some(msg_id.clone()),
            from: crate::team_board::BOARD_SENDER.into(),
            to: bot_id.to_owned(),
            content: prompt,
            kind: Some("request".into()),
            ..Default::default()
        },
    )
    .await?;
    BotTaskStore::mark_dispatched_in(&mut tx, &task_id, bot_id, &msg_id).await?;
    tx.commit().await?;
    Ok(true)
}

/// Checks eligible bots in SQLite and enqueues at most one coalesced `heartbeat` wake per bot
/// whose pending backlog changed or whose cooldown elapsed. Uses zero LLM tokens when idle.
#[cfg(test)]
pub async fn sweep_and_enqueue_wakes(
    pool: &SqlitePool,
    now: DateTime<Utc>,
    max_per_tick: usize,
) -> Result<usize> {
    sweep_and_enqueue_wakes_with_processes(pool, now, max_per_tick, &HashSet::new()).await
}

/// Same as [`sweep_and_enqueue_wakes`], skipping bots that currently own a running background
/// process/script and directly dispatching stale `todo` cards for idle peers as `system:board`.
pub async fn sweep_and_enqueue_wakes_with_processes(
    pool: &SqlitePool,
    now: DateTime<Utc>,
    max_per_tick: usize,
    running_bots: &HashSet<String>,
) -> Result<usize> {
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id = 1")
        .fetch_one(pool)
        .await?;
    if !enabled || max_per_tick == 0 {
        return Ok(0);
    }

    let bots = sqlx::query(
        "SELECT b.id, b.is_main \
         FROM bots b \
         WHERE (b.is_main = 1 OR b.inbox_enabled = 1) \
           AND b.autopull_paused = 0 \
           AND NOT EXISTS ( \
               SELECT 1 FROM auto_pause p \
               WHERE p.item_kind = 'agent' AND p.item_id = b.id AND p.paused_at IS NOT NULL \
           ) \
         ORDER BY b.is_main DESC, b.id ASC",
    )
    .fetch_all(pool)
    .await?;

    let now_str = now.to_rfc3339();
    let mut enqueued = 0usize;

    for row in bots {
        if enqueued >= max_per_tick {
            break;
        }
        let bot_id: String = row.get("id");
        let is_main: bool = row.get::<i64, _>("is_main") != 0;

        if running_bots.contains(&bot_id) || bot_is_busy(pool, &bot_id, is_main).await? {
            continue;
        }
        if !is_main && try_direct_dispatch_stale_todo(pool, &bot_id, &now_str).await? {
            enqueued += 1;
            continue;
        }
        let Some(snapshot) =
            backlog_snapshot_with_running(pool, &bot_id, is_main, now, running_bots).await?
        else {
            continue;
        };
        let fingerprint = snapshot.fingerprint;

        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let state: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT last_fingerprint, cooldown_until FROM bot_heartbeat_state WHERE bot_id = ?1",
        )
        .bind(&bot_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some((Some(prev_fp), Some(cooldown_until))) = state {
            let cooling_down = DateTime::parse_from_rfc3339(&cooldown_until)
                .map(|dt| dt.to_utc() > now)
                .unwrap_or(false);
            if prev_fp == fingerprint && cooling_down {
                continue;
            }
        }

        let already_queued: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM bot_messages \
                 WHERE to_agent = ?1 AND state IN ('pending', 'processing') \
             )",
        )
        .bind(&bot_id)
        .fetch_one(&mut *tx)
        .await?;
        if already_queued {
            continue;
        }

        let msg_id = Uuid::new_v4().to_string();
        let queue_key = format!("{bot_id}@heartbeat");
        let wake_content = wake_message_content(&snapshot.summary_lines);
        insert_structured(
            &mut tx,
            SendMessageOptions {
                id: Some(msg_id.clone()),
                from: super::SENDER.into(),
                to: bot_id.clone(),
                content: wake_content,
                kind: Some(super::KIND.into()),
                ..Default::default()
            },
        )
        .await?;
        sqlx::query("UPDATE bot_messages SET queue_key = ?1 WHERE id = ?2")
            .bind(&queue_key)
            .bind(&msg_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO bot_heartbeat_state (bot_id, last_fingerprint, last_wake_at, updated_at) \
             VALUES (?1, ?2, ?3, ?3) \
             ON CONFLICT(bot_id) DO UPDATE SET \
                 last_fingerprint = excluded.last_fingerprint, \
                 last_wake_at = excluded.last_wake_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(&bot_id)
        .bind(&fingerprint)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        enqueued += 1;
    }

    Ok(enqueued)
}

/// Records the outcome of a Heartbeat wake turn and sets the next cooldown window.
/// `acted == false` (`HEARTBEAT_OK` / silent) backs off exponentially to avoid burning tokens.
pub async fn record_wake_outcome(
    pool: &SqlitePool,
    bot_id: &str,
    acted: bool,
    now: DateTime<Utc>,
    base_cooldown_secs: i64,
) -> Result<()> {
    let now_str = now.to_rfc3339();
    if acted {
        let cooldown =
            (now + Duration::seconds(base_cooldown_secs.max(MIN_ACTED_COOLDOWN_SECS))).to_rfc3339();
        sqlx::query(
            "INSERT INTO bot_heartbeat_state \
                 (bot_id, last_outcome, consecutive_noops, cooldown_until, updated_at) \
             VALUES (?1, 'acted', 0, ?2, ?3) \
             ON CONFLICT(bot_id) DO UPDATE SET \
                 last_outcome = 'acted', \
                 consecutive_noops = 0, \
                 cooldown_until = excluded.cooldown_until, \
                 updated_at = excluded.updated_at",
        )
        .bind(bot_id)
        .bind(&cooldown)
        .bind(&now_str)
        .execute(pool)
        .await?;
    } else {
        let prev_noops: i64 = sqlx::query_scalar(
            "SELECT consecutive_noops FROM bot_heartbeat_state WHERE bot_id = ?1",
        )
        .bind(bot_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or(0);
        let next_noops = prev_noops + 1;
        let cooldown = (now + Duration::seconds(noop_backoff_secs(next_noops))).to_rfc3339();
        sqlx::query(
            "INSERT INTO bot_heartbeat_state \
                 (bot_id, last_outcome, consecutive_noops, cooldown_until, updated_at) \
             VALUES (?1, 'noop', ?2, ?3, ?4) \
             ON CONFLICT(bot_id) DO UPDATE SET \
                 last_outcome = 'noop', \
                 consecutive_noops = excluded.consecutive_noops, \
                 cooldown_until = excluded.cooldown_until, \
                 updated_at = excluded.updated_at",
        )
        .bind(bot_id)
        .bind(next_noops)
        .bind(&cooldown)
        .bind(&now_str)
        .execute(pool)
        .await?;
    }
    Ok(())
}
