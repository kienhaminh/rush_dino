//! SQLite reads and writes for team rooms (`team_rooms`, `team_room_members`, `team_room_posts`,
//! `team_room_tasks`, `team_room_wakes`).

use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::Result;

use super::{
    now, Member, Outcome, Phase, Post, PostKind, Purpose, ReviewState, Room, Wake, WakeState,
};
use crate::bot_tasks::BotTaskStore;

const ROOM_COLUMNS: &str = "id, title, lead, requester, requester_message_id, brief, \
     done_criteria, phase, round, outcome, decision, nudges, mission_id, \
     root_chat_conversation_id, root_run_id, phase_started_at, created_at, updated_at, closed_at";

fn row_to_room(row: &SqliteRow) -> Room {
    Room {
        id: row.get("id"),
        title: row.get("title"),
        lead: row.get("lead"),
        requester: row.get("requester"),
        requester_message_id: row.get("requester_message_id"),
        brief: row.get("brief"),
        done_criteria: row.get("done_criteria"),
        phase: Phase::parse(row.get::<&str, _>("phase")),
        round: row.get("round"),
        outcome: Outcome::parse(row.get::<&str, _>("outcome")),
        decision: row.get("decision"),
        nudges: row.get("nudges"),
        mission_id: row.get("mission_id"),
        root_chat_conversation_id: row.get("root_chat_conversation_id"),
        root_run_id: row.get("root_run_id"),
        phase_started_at: row.get("phase_started_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        closed_at: row.get("closed_at"),
    }
}

pub(super) async fn insert_room(pool: &SqlitePool, room: &Room) -> Result<()> {
    sqlx::query(
        "INSERT INTO team_rooms (id, title, lead, requester, requester_message_id, brief, \
         done_criteria, phase, round, outcome, decision, nudges, mission_id, \
         root_chat_conversation_id, root_run_id, phase_started_at, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13, ?14, ?15, ?15, ?15)",
    )
    .bind(&room.id)
    .bind(&room.title)
    .bind(&room.lead)
    .bind(&room.requester)
    .bind(&room.requester_message_id)
    .bind(&room.brief)
    .bind(&room.done_criteria)
    .bind(room.phase.as_str())
    .bind(room.round)
    .bind(room.outcome.as_str())
    .bind(&room.decision)
    .bind(&room.mission_id)
    .bind(&room.root_chat_conversation_id)
    .bind(&room.root_run_id)
    .bind(&room.created_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn get_room(pool: &SqlitePool, id: &str) -> Result<Option<Room>> {
    let row = sqlx::query(&format!(
        "SELECT {ROOM_COLUMNS} FROM team_rooms WHERE id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_room))
}

pub(super) async fn set_phase(pool: &SqlitePool, id: &str, phase: Phase, round: i64) -> Result<()> {
    let now = now();
    sqlx::query(
        "UPDATE team_rooms SET phase = ?2, round = ?3, phase_started_at = ?4, updated_at = ?4 \
         WHERE id = ?1 AND phase <> 'closed'",
    )
    .bind(id)
    .bind(phase.as_str())
    .bind(round)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn set_decision(pool: &SqlitePool, id: &str, decision: &str) -> Result<()> {
    sqlx::query("UPDATE team_rooms SET decision = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(decision)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn bump_nudges(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE team_rooms SET nudges = nudges + 1, updated_at = ?2 WHERE id = ?1")
        .bind(id)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn close_room(pool: &SqlitePool, id: &str, outcome: Outcome) -> Result<()> {
    let now = now();
    sqlx::query(
        "UPDATE team_rooms SET phase = 'closed', outcome = ?2, closed_at = ?3, updated_at = ?3 \
         WHERE id = ?1 AND phase <> 'closed'",
    )
    .bind(id)
    .bind(outcome.as_str())
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn open_rooms_led_by(pool: &SqlitePool, lead: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM team_rooms WHERE lead = ?1 AND phase <> 'closed'")
            .bind(lead)
            .fetch_one(pool)
            .await?,
    )
}

pub(super) async fn rooms_in_phases(pool: &SqlitePool, phases: &[Phase]) -> Result<Vec<Room>> {
    let mut out = Vec::new();
    for phase in phases {
        let rows = sqlx::query(&format!(
            "SELECT {ROOM_COLUMNS} FROM team_rooms WHERE phase = ?1 ORDER BY created_at"
        ))
        .bind(phase.as_str())
        .fetch_all(pool)
        .await?;
        out.extend(rows.iter().map(row_to_room));
    }
    Ok(out)
}

pub(super) async fn rooms_for_chat(
    pool: &SqlitePool,
    conversation_id: &str,
    limit: i64,
) -> Result<Vec<Room>> {
    let rows = sqlx::query(&format!(
        "SELECT {ROOM_COLUMNS} FROM team_rooms WHERE root_chat_conversation_id = ?1 \
         ORDER BY created_at DESC LIMIT ?2"
    ))
    .bind(conversation_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut rooms: Vec<Room> = rows.iter().map(row_to_room).collect();
    rooms.reverse();
    Ok(rooms)
}

pub(super) async fn recent_rooms(pool: &SqlitePool, limit: i64) -> Result<Vec<Room>> {
    let rows = sqlx::query(&format!(
        "SELECT {ROOM_COLUMNS} FROM team_rooms ORDER BY created_at DESC LIMIT ?1"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut rooms: Vec<Room> = rows.iter().map(row_to_room).collect();
    rooms.reverse();
    Ok(rooms)
}

pub(super) async fn open_rooms_for_bot(pool: &SqlitePool, bot: &str) -> Result<Vec<Room>> {
    let rows = sqlx::query(&format!(
        "SELECT {} FROM team_rooms r JOIN team_room_members m ON m.room_id = r.id \
         WHERE m.bot_id = ?1 AND r.phase <> 'closed' ORDER BY r.created_at",
        ROOM_COLUMNS
            .split(", ")
            .map(|c| format!("r.{}", c.trim()))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .bind(bot)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_room).collect())
}

pub(super) async fn insert_member(
    pool: &SqlitePool,
    room_id: &str,
    bot: &str,
    role: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO team_room_members (room_id, bot_id, role, seen_seq, joined_at) \
         VALUES (?1, ?2, ?3, 0, ?4) ON CONFLICT(room_id, bot_id) DO NOTHING",
    )
    .bind(room_id)
    .bind(bot)
    .bind(role)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn members(pool: &SqlitePool, room_id: &str) -> Result<Vec<Member>> {
    let rows = sqlx::query(
        "SELECT bot_id, role, seen_seq FROM team_room_members WHERE room_id = ?1 \
         ORDER BY CASE role WHEN 'lead' THEN 0 ELSE 1 END, joined_at, bot_id",
    )
    .bind(room_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| Member {
            bot_id: row.get("bot_id"),
            role: row.get("role"),
            seen_seq: row.get("seen_seq"),
        })
        .collect())
}

pub(super) async fn mark_seen(pool: &SqlitePool, room_id: &str, bot: &str, seq: i64) -> Result<()> {
    sqlx::query(
        "UPDATE team_room_members SET seen_seq = MAX(seen_seq, ?3) WHERE room_id = ?1 AND bot_id = ?2",
    )
    .bind(room_id)
    .bind(bot)
    .bind(seq)
    .execute(pool)
    .await?;
    Ok(())
}

fn row_to_post(row: &SqliteRow) -> Post {
    Post {
        id: row.get("id"),
        seq: row.get("seq"),
        author: row.get("author"),
        kind: PostKind::parse(row.get::<&str, _>("kind")),
        round: row.get("round"),
        task_id: row.get("task_id"),
        body: row.get("body"),
        created_at: row.get("created_at"),
    }
}

pub(super) async fn insert_post(
    pool: &SqlitePool,
    room_id: &str,
    author: &str,
    kind: PostKind,
    round: i64,
    task_id: Option<&str>,
    body: &str,
) -> Result<Post> {
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = now();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let seq: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM team_room_posts WHERE room_id = ?1",
    )
    .bind(room_id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO team_room_posts (id, room_id, seq, author, kind, round, task_id, body, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .bind(&id)
    .bind(room_id)
    .bind(seq)
    .bind(author)
    .bind(kind.as_str())
    .bind(round)
    .bind(task_id)
    .bind(body)
    .bind(&created_at)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE team_rooms SET updated_at = ?2 WHERE id = ?1")
        .bind(room_id)
        .bind(&created_at)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Post {
        id,
        seq,
        author: author.to_owned(),
        kind,
        round,
        task_id: task_id.map(str::to_owned),
        body: body.to_owned(),
        created_at,
    })
}

pub(super) async fn posts(pool: &SqlitePool, room_id: &str) -> Result<Vec<Post>> {
    let rows = sqlx::query(
        "SELECT id, seq, author, kind, round, task_id, body, created_at FROM team_room_posts \
         WHERE room_id = ?1 ORDER BY seq",
    )
    .bind(room_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_post).collect())
}

pub(super) async fn post_count(pool: &SqlitePool, room_id: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM team_room_posts WHERE room_id = ?1")
            .bind(room_id)
            .fetch_one(pool)
            .await?,
    )
}

pub(super) async fn insert_room_task(
    pool: &SqlitePool,
    task_id: &str,
    room_id: &str,
    key: &str,
    depends_on: &[String],
    reviewer: Option<&str>,
) -> Result<()> {
    let deps = serde_json::to_string(depends_on)
        .map_err(|e| rushdino_common::AppError::Agent(e.to_string()))?;
    sqlx::query(
        "INSERT INTO team_room_tasks (task_id, room_id, task_key, depends_on_json, reviewer, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(task_id)
    .bind(room_id)
    .bind(key)
    .bind(deps)
    .bind(reviewer)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

/// The room facts of one task: `(room_id, key, depends_on, reviewer, review_state, review_rounds,
/// blocked_notified)`.
type RoomTaskFacts = (
    String,
    String,
    Vec<String>,
    Option<String>,
    ReviewState,
    i64,
    bool,
);

fn row_to_facts(row: &SqliteRow) -> (String, RoomTaskFacts) {
    let deps: Vec<String> =
        serde_json::from_str(row.get::<&str, _>("depends_on_json")).unwrap_or_default();
    (
        row.get("task_id"),
        (
            row.get("room_id"),
            row.get("task_key"),
            deps,
            row.get("reviewer"),
            ReviewState::parse(row.get::<&str, _>("review_state")),
            row.get("review_rounds"),
            row.get::<i64, _>("blocked_notified") != 0,
        ),
    )
}

pub(super) async fn room_tasks(
    pool: &std::sync::Arc<SqlitePool>,
    room_id: &str,
) -> Result<Vec<super::RoomTask>> {
    let rows = sqlx::query(
        "SELECT task_id, room_id, task_key, depends_on_json, reviewer, review_state, review_rounds, \
         blocked_notified FROM team_room_tasks WHERE room_id = ?1 ORDER BY created_at, task_key",
    )
    .bind(room_id)
    .fetch_all(pool.as_ref())
    .await?;
    let board = BotTaskStore::new(pool.clone());
    let mut out = Vec::new();
    for row in &rows {
        let (task_id, facts) = row_to_facts(row);
        if let Some(task) = board.get(&task_id).await? {
            out.push(to_room_task(task, facts));
        }
    }
    Ok(out)
}

pub(super) async fn room_task(
    pool: &std::sync::Arc<SqlitePool>,
    task_id: &str,
) -> Result<Option<super::RoomTask>> {
    let row = sqlx::query(
        "SELECT task_id, room_id, task_key, depends_on_json, reviewer, review_state, review_rounds, \
         blocked_notified FROM team_room_tasks WHERE task_id = ?1",
    )
    .bind(task_id)
    .fetch_optional(pool.as_ref())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (task_id, facts) = row_to_facts(&row);
    Ok(BotTaskStore::new(pool.clone())
        .get(&task_id)
        .await?
        .map(|task| to_room_task(task, facts)))
}

/// The room a task belongs to, if any.
pub(super) async fn room_of_task(pool: &SqlitePool, task_id: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT room_id FROM team_room_tasks WHERE task_id = ?1")
            .bind(task_id)
            .fetch_optional(pool)
            .await?,
    )
}

fn to_room_task(task: crate::bot_tasks::BotTask, facts: RoomTaskFacts) -> super::RoomTask {
    let (_room, key, depends_on, reviewer, review_state, review_rounds, blocked_notified) = facts;
    super::RoomTask {
        task,
        key,
        depends_on,
        reviewer,
        review_state,
        review_rounds,
        blocked_notified,
    }
}

pub(super) async fn set_review_state(
    pool: &SqlitePool,
    task_id: &str,
    state: ReviewState,
) -> Result<()> {
    sqlx::query("UPDATE team_room_tasks SET review_state = ?2 WHERE task_id = ?1")
        .bind(task_id)
        .bind(state.as_str())
        .execute(pool)
        .await?;
    Ok(())
}

/// Sets `pending` only when the task is not already under review; true when this call set it.
pub(super) async fn claim_review(pool: &SqlitePool, task_id: &str) -> Result<bool> {
    let res = sqlx::query(
        "UPDATE team_room_tasks SET review_state = 'pending' \
         WHERE task_id = ?1 AND review_state IN ('none', 'failed')",
    )
    .bind(task_id)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() > 0)
}

pub(super) async fn bump_review_rounds(pool: &SqlitePool, task_id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "UPDATE team_room_tasks SET review_rounds = review_rounds + 1 WHERE task_id = ?1 \
         RETURNING review_rounds",
    )
    .bind(task_id)
    .fetch_one(pool)
    .await?)
}

pub(super) async fn set_blocked_notified(
    pool: &SqlitePool,
    task_id: &str,
    value: bool,
) -> Result<()> {
    sqlx::query("UPDATE team_room_tasks SET blocked_notified = ?2 WHERE task_id = ?1")
        .bind(task_id)
        .bind(i64::from(value))
        .execute(pool)
        .await?;
    Ok(())
}

/// Starts a backlog task the room hands out: in progress, held by `bot`, carried by `message_id`.
/// False when someone else already started it.
pub(super) async fn start_task(
    pool: &SqlitePool,
    task_id: &str,
    bot: &str,
    message_id: &str,
) -> Result<bool> {
    let now = now();
    let res = sqlx::query(
        "UPDATE bot_tasks SET status = 'in_progress', assigned_agent = ?2, last_message_id = ?3, \
         updated_at = ?4, completed_at = NULL, \
         position = (SELECT COALESCE(MAX(position), -1) + 1 FROM bot_tasks WHERE status = 'in_progress') \
         WHERE id = ?1 AND status = 'backlog'",
    )
    .bind(task_id)
    .bind(bot)
    .bind(message_id)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() > 0)
}

fn row_to_wake(row: &SqliteRow) -> Wake {
    Wake {
        message_id: row.get("message_id"),
        room_id: row.get("room_id"),
        bot_id: row.get("bot_id"),
        purpose: Purpose::parse(row.get::<&str, _>("purpose")),
        round: row.get("round"),
        task_id: row.get("task_id"),
        state: WakeState::parse(row.get::<&str, _>("state")),
    }
}

pub(super) async fn insert_wake(pool: &SqlitePool, wake: &Wake) -> Result<()> {
    sqlx::query(
        "INSERT INTO team_room_wakes (message_id, room_id, bot_id, purpose, round, task_id, state, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&wake.message_id)
    .bind(&wake.room_id)
    .bind(&wake.bot_id)
    .bind(wake.purpose.as_str())
    .bind(wake.round)
    .bind(&wake.task_id)
    .bind(wake.state.as_str())
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn get_wake(pool: &SqlitePool, message_id: &str) -> Result<Option<Wake>> {
    let row = sqlx::query(
        "SELECT message_id, room_id, bot_id, purpose, round, task_id, state FROM team_room_wakes \
         WHERE message_id = ?1",
    )
    .bind(message_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_wake))
}

pub(super) async fn finish_wake(
    pool: &SqlitePool,
    message_id: &str,
    state: WakeState,
) -> Result<()> {
    sqlx::query(
        "UPDATE team_room_wakes SET state = ?2, done_at = ?3 WHERE message_id = ?1 AND state = 'pending'",
    )
    .bind(message_id)
    .bind(state.as_str())
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn pending_wakes(
    pool: &SqlitePool,
    room_id: &str,
    purpose: Option<Purpose>,
) -> Result<Vec<Wake>> {
    let rows = sqlx::query(
        "SELECT message_id, room_id, bot_id, purpose, round, task_id, state FROM team_room_wakes \
         WHERE room_id = ?1 AND state = 'pending' AND (?2 IS NULL OR purpose = ?2) ORDER BY created_at",
    )
    .bind(room_id)
    .bind(purpose.map(Purpose::as_str))
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_wake).collect())
}

/// Member turns the room has started so far.
pub(super) async fn member_wake_count(pool: &SqlitePool, room_id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_room_wakes WHERE room_id = ?1 \
         AND purpose IN ('analyze', 'critique', 'work', 'review')",
    )
    .bind(room_id)
    .fetch_one(pool)
    .await?)
}

/// Stops the room's waiting wakes: the ones not yet claimed never run, and every pending wake
/// stops counting for its step. Returns the bots whose wakes were stopped.
pub(super) async fn skip_pending_wakes(
    pool: &SqlitePool,
    room_id: &str,
    purpose: Option<Purpose>,
    reason: &str,
) -> Result<Vec<String>> {
    let pending = pending_wakes(pool, room_id, purpose).await?;
    let now = now();
    for wake in &pending {
        sqlx::query(
            "UPDATE agent_messages SET state = 'failed', failure_reason = ?2 \
             WHERE id = ?1 AND state = 'pending'",
        )
        .bind(&wake.message_id)
        .bind(reason)
        .execute(pool)
        .await?;
        sqlx::query(
            "UPDATE team_room_wakes SET state = 'skipped', done_at = ?2 \
             WHERE message_id = ?1 AND state = 'pending'",
        )
        .bind(&wake.message_id)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    Ok(pending.into_iter().map(|w| w.bot_id).collect())
}

/// `(exists, inbox_enabled)` for a bot id.
pub(super) async fn bot_inbox(pool: &SqlitePool, bot: &str) -> Result<Option<bool>> {
    let row: Option<i64> = sqlx::query_scalar("SELECT inbox_enabled FROM bots WHERE id = ?1")
        .bind(bot)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|v| v != 0))
}

/// The inbox message `bot` is working on in the inbox conversation `conversation_id`, as
/// `(message_id, from_agent)`.
pub(super) async fn current_inbox_message(
    pool: &SqlitePool,
    bot: &str,
    conversation_id: &str,
) -> Result<Option<(String, String)>> {
    let Some(rest) = conversation_id.strip_prefix(crate::agent_message_store::INBOX_PREFIX) else {
        return Ok(None);
    };
    let queue_key = match rest.split_once('@') {
        Some((_, origin)) => format!("{bot}@{origin}"),
        None => bot.to_owned(),
    };
    let row = sqlx::query(
        "SELECT id, from_agent FROM agent_messages WHERE to_agent = ?1 AND queue_key = ?2 \
         AND state = 'processing' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(bot)
    .bind(&queue_key)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| (row.get("id"), row.get("from_agent"))))
}

/// The room wake Main is working on in chat `conversation_id`, if any.
pub(super) async fn main_room_wake_in(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT w.room_id FROM agent_messages m JOIN team_room_wakes w ON w.message_id = m.id \
         WHERE m.to_agent = (SELECT id FROM bots WHERE is_main = 1) AND m.state = 'processing' AND m.root_chat_conversation_id = ?1 \
         LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await?)
}

/// Pending wakes of open rooms whose inbox message already ended without the room hearing of it
/// (failed, finished, or gone), as `(wake, message state, failure reason)`.
pub(super) async fn stale_wakes(
    pool: &SqlitePool,
) -> Result<Vec<(Wake, Option<String>, Option<String>)>> {
    let rows = sqlx::query(
        "SELECT w.message_id, w.room_id, w.bot_id, w.purpose, w.round, w.task_id, w.state, \
         m.state AS message_state, m.failure_reason \
         FROM team_room_wakes w JOIN team_rooms r ON r.id = w.room_id \
         LEFT JOIN agent_messages m ON m.id = w.message_id \
         WHERE w.state = 'pending' AND r.phase <> 'closed' \
         AND (m.id IS NULL OR m.state IN ('failed', 'processed')) \
         ORDER BY w.created_at",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| {
            (
                row_to_wake(row),
                row.get::<Option<String>, _>("message_state"),
                row.get::<Option<String>, _>("failure_reason"),
            )
        })
        .collect())
}

/// Stops the waiting wakes that carry one task. Returns how many were stopped.
pub(super) async fn skip_task_wakes(
    pool: &SqlitePool,
    task_id: &str,
    reason: &str,
) -> Result<usize> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT message_id FROM team_room_wakes WHERE task_id = ?1 AND state = 'pending'",
    )
    .bind(task_id)
    .fetch_all(pool)
    .await?;
    let now = now();
    for id in &ids {
        sqlx::query(
            "UPDATE agent_messages SET state = 'failed', failure_reason = ?2 \
             WHERE id = ?1 AND state = 'pending'",
        )
        .bind(id)
        .bind(reason)
        .execute(pool)
        .await?;
        sqlx::query(
            "UPDATE team_room_wakes SET state = 'skipped', done_at = ?2 \
             WHERE message_id = ?1 AND state = 'pending'",
        )
        .bind(id)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    Ok(ids.len())
}
