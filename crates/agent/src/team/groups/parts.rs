//! The parts of a round: board tasks with one owner each, started by the round itself.
use std::collections::{HashMap, HashSet};

use rushdino_common::{error::RefusalKind, AppError, Result};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use super::{
    hearing,
    rounds::{self, Phase, Round, AVAILABLE},
};
use crate::{
    agent_message_store::AgentMessageStore,
    bot_tasks::{BotTaskStore, Report, UpdateBotTaskInput},
    inbox_dispatcher::OPERATOR_CANCELLED,
};

/// Bots that may fail at one part before it waits for the operator.
const MAX_TRIES: usize = 2;
/// The longest result a teammate reads beside a part.
const MAX_RESULT_CHARS: usize = 400;
/// The longest error kept on a part.
const MAX_REASON_CHARS: usize = 200;
const NOT_AVAILABLE: &str = "cannot take work now";

/// A part as the group sees it.
#[derive(Debug, Clone)]
pub(super) struct Part {
    pub id: String,
    pub title: String,
    pub status: String,
    pub owner: Option<String>,
    pub owner_slug: Option<String>,
    /// Titles of the parts it still waits for.
    pub after: Vec<String>,
    /// What its owner reported when it was done, with the links it gave.
    pub result: Option<String>,
    /// What its owner says it checked in the result.
    pub checked: Option<String>,
}

pub(super) async fn list(conn: &mut SqliteConnection, round: &str) -> Result<Vec<Part>> {
    let waits: Vec<(String, String)> = sqlx::query_as(
        "SELECT w.task_id,d.title FROM group_part_waits w JOIN group_parts p ON p.task_id=w.task_id \
         JOIN bot_tasks d ON d.id=w.after_id WHERE p.round_id=? AND d.status<>'completed'",
    )
    .bind(round)
    .fetch_all(&mut *conn)
    .await?;
    let rows = sqlx::query(
        "SELECT t.id,t.title,t.status,t.assigned_agent,b.slug,e.summary,e.checked, \
           (SELECT group_concat(value,' ') FROM json_each(e.urls_json)) AS links FROM group_parts p \
         JOIN bot_tasks t ON t.id=p.task_id LEFT JOIN bots b ON b.id=t.assigned_agent \
         LEFT JOIN task_evidence e ON e.task_id=t.id WHERE p.round_id=? ORDER BY p.position",
    )
    .bind(round)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let id: String = row.get("id");
            let summary: Option<String> = row.get("summary");
            let result = [
                summary.map(|text| hearing::clip(&text, MAX_RESULT_CHARS)),
                row.get("links"),
            ];
            let result: Vec<String> = result.into_iter().flatten().collect();
            let checked: Option<String> = row.get("checked");
            Part {
                result: (!result.is_empty()).then(|| result.join(" ")),
                checked: checked.map(|text| hearing::clip(&text, MAX_RESULT_CHARS)),
                title: row.get("title"),
                status: row.get("status"),
                owner: row.get("assigned_agent"),
                owner_slug: row.get("slug"),
                after: waits
                    .iter()
                    .filter(|(task, _)| *task == id)
                    .map(|(_, title)| title.clone())
                    .collect(),
                id,
            }
        })
        .collect())
}

/// Refuses a part someone already holds, before its card is created. Returns the round the part
/// is for: the one the turn `run` works in, which a stop and a new message may have replaced.
pub(crate) async fn check_new(
    pool: &SqlitePool,
    group: &str,
    run: Option<&str>,
    title: &str,
    after: &[String],
) -> Result<String> {
    let mut conn = pool.acquire().await?;
    let turn_of: Option<String> = sqlx::query_scalar(
        "SELECT w.root_operator_id FROM group_wakes w JOIN peer_inbox_runs r ON r.message_id=w.message_id \
         WHERE r.run_id=?",
    )
    .bind(run)
    .fetch_optional(&mut *conn)
    .await?;
    let round = rounds::live(&mut conn, group)
        .await?
        .filter(|round| turn_of.is_none_or(|own| own == round.id))
        .ok_or_else(rounds::over)?;
    let held = list(&mut conn, &round.id).await?;
    if let Some(part) = held
        .iter()
        .find(|part| part.title.trim().to_lowercase() == title.trim().to_lowercase())
    {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "task_held",
            message: format!(
                "@{} already holds \"{}\". Take a part nobody holds.",
                part.owner_slug.as_deref().unwrap_or("operator"),
                part.title
            ),
        });
    }
    if let Some(unknown) = after.iter().find(|id| !held.iter().any(|p| p.id == **id)) {
        return Err(AppError::Validation(format!(
            "after takes the IDs of parts in this chat; {unknown} is not one"
        )));
    }
    Ok(round.id)
}

/// Lists a new card as a part of this round. Once the operator has stopped it the card stays on
/// the board, not started, as the other parts do.
pub(crate) async fn add(
    pool: &SqlitePool,
    round: &str,
    task: &str,
    after: &[String],
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let round = rounds::by_id(&mut tx, round)
        .await?
        .filter(|round| matches!(round.state.as_str(), "open" | "pausing" | "paused"))
        .ok_or_else(rounds::over)?;
    sqlx::query(
        "INSERT INTO group_parts(task_id,round_id,position) \
         SELECT ?1,?2,COALESCE(MAX(position),0)+1 FROM group_parts WHERE round_id=?2",
    )
    .bind(task)
    .bind(&round.id)
    .execute(&mut *tx)
    .await?;
    for id in after {
        sqlx::query("INSERT OR IGNORE INTO group_part_waits(task_id,after_id) VALUES(?,?)")
            .bind(task)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Whether the board task belongs to a round, which then starts and closes it.
pub(crate) async fn is_part(pool: &SqlitePool, task: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM group_parts WHERE task_id=?)")
            .bind(task)
            .fetch_one(pool)
            .await?,
    )
}

/// The part `bot` has under way in this group, for a turn that finishes it.
pub(crate) async fn under_way(
    pool: &SqlitePool,
    group: &str,
    bot: &str,
    task: Option<&str>,
) -> Result<Option<String>> {
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT t.id FROM group_parts p JOIN group_rounds r ON r.id=p.round_id \
         JOIN bot_tasks t ON t.id=p.task_id LEFT JOIN agent_messages a ON a.id=t.last_message_id \
         WHERE r.group_id=? AND r.state IN ('open','pausing','paused') AND t.assigned_agent=? \
           AND t.status IN ('in_progress','needs_you') AND (? IS NULL OR t.id=?) \
         ORDER BY a.state='processing' DESC,p.position",
    )
    .bind(group)
    .bind(bot)
    .bind(task)
    .bind(task)
    .fetch_all(pool)
    .await?;
    Ok(open.into_iter().next())
}

/// Where each bot at work on a part said it works, by bot ID.
pub async fn working_areas(pool: &SqlitePool, group: &str) -> Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT t.assigned_agent,json_extract(t.areas_json,'$[0]') FROM group_parts p \
         JOIN group_rounds r ON r.id=p.round_id JOIN bot_tasks t ON t.id=p.task_id \
         WHERE r.group_id=? AND r.state IN ('open','pausing') AND t.status='in_progress' \
           AND t.assigned_agent IS NOT NULL AND json_array_length(t.areas_json)>0 \
         ORDER BY p.position",
    )
    .bind(group)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Bots holding a part that is started and not done.
pub(super) async fn owners(conn: &mut SqliteConnection, round: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT t.assigned_agent FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=? AND t.status IN ('in_progress','needs_you') AND t.assigned_agent IS NOT NULL \
         GROUP BY t.assigned_agent ORDER BY MIN(p.position)",
    )
    .bind(round)
    .fetch_all(conn)
    .await?)
}

/// [`owners`] (or `bot` alone), for a message from the operator: a part that waited for an
/// answer goes on.
pub(super) async fn resume_owners(
    conn: &mut SqliteConnection,
    round: &str,
    bot: Option<&str>,
) -> Result<Vec<String>> {
    let waiting: Vec<String> = sqlx::query_scalar(
        "SELECT t.id FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=?1 AND t.status='needs_you' AND (?2 IS NULL OR t.assigned_agent=?2)",
    )
    .bind(round)
    .bind(bot)
    .fetch_all(&mut *conn)
    .await?;
    for task in waiting {
        set_status(conn, &task, "in_progress").await?;
    }
    owners(conn, round).await
}

async fn set_status(conn: &mut SqliteConnection, task: &str, status: &str) -> Result<()> {
    BotTaskStore::update_in(
        conn,
        task,
        UpdateBotTaskInput {
            status: Some(status.to_owned()),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

async fn note(conn: &mut SqliteConnection, task: &str, body: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO bot_task_notes(id,task_id,author,body,kind,created_at) VALUES(?,?,'system',?,'system_event',?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(task)
    .bind(body)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(conn)
    .await?;
    Ok(())
}

/// Starts every part that has an owner and waits for nothing. A part another one waits for
/// counts as done when the turn that finished it is over, so what its owner says at the end
/// comes first.
pub(super) async fn start_ready(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    loop {
        let held = held_conclusion(conn, &round.id).await?;
        let next: Option<(String, String)> = sqlx::query_as(
            "SELECT t.id,t.assigned_agent FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
             WHERE p.round_id=? AND t.status='todo' AND t.assigned_agent IS NOT NULL AND p.task_id IS NOT ? \
               AND NOT EXISTS(SELECT 1 FROM group_part_waits w JOIN bot_tasks d ON d.id=w.after_id \
                 WHERE w.task_id=p.task_id AND (d.status<>'completed' OR EXISTS( \
                   SELECT 1 FROM group_wakes f JOIN agent_messages a ON a.id=f.message_id \
                   WHERE f.root_operator_id=p.round_id AND f.bot_id=d.assigned_agent \
                     AND (f.task_id IS NULL OR f.task_id=d.id) AND a.state='processing' \
                     AND julianday(f.created_at)<=julianday(d.completed_at)))) \
             ORDER BY p.position LIMIT 1",
        )
        .bind(&round.id)
        .bind(held)
        .fetch_optional(&mut *conn)
        .await?;
        let Some((task, owner)) = next else {
            return Ok(());
        };
        if !start(conn, round, &task, &owner).await? {
            if round.state != "open" {
                return Ok(());
            }
            drop_owner(conn, round, &task, &owner, NOT_AVAILABLE).await?;
        }
    }
}

/// The lead's part, when the others are done but a teammate still has a turn: the lead concludes
/// from what they settle among themselves.
async fn held_conclusion(conn: &mut SqliteConnection, round: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT p.task_id FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         JOIN group_rounds r ON r.id=p.round_id JOIN group_chats g ON g.id=r.group_id \
         WHERE p.round_id=? AND t.status='todo' AND t.assigned_agent=g.lead \
           AND EXISTS(SELECT 1 FROM group_parts WHERE round_id=r.id AND task_id<>p.task_id) \
           AND NOT EXISTS(SELECT 1 FROM group_parts q JOIN bot_tasks o ON o.id=q.task_id \
             WHERE q.round_id=r.id AND q.task_id<>p.task_id AND o.status<>'completed') \
           AND (EXISTS(SELECT 1 FROM group_speakers WHERE round_id=r.id AND bot_id<>g.lead) \
             OR EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
               WHERE w.root_operator_id=r.id AND w.bot_id<>g.lead AND w.cancelled=0 \
                 AND a.state IN ('pending','processing')))",
    )
    .bind(round)
    .fetch_optional(conn)
    .await?)
}

async fn start(
    conn: &mut SqliteConnection,
    round: &mut Round,
    task: &str,
    owner: &str,
) -> Result<bool> {
    let post: String = sqlx::query_scalar(
        "SELECT id FROM group_messages WHERE root_operator_id=? AND author=? ORDER BY seq DESC LIMIT 1",
    )
    .bind(&round.id)
    .bind(owner)
    .fetch_optional(&mut *conn)
    .await?
    .or_else(|| round.post_id.clone())
    .unwrap_or_else(|| round.id.clone());
    rounds::wake(conn, round, owner, &post, Phase::Work, Some(task)).await
}

/// What became of a part whose wait ended.
pub(crate) enum Resumed {
    /// Not a part of a round under way: the board resumes it.
    Elsewhere,
    /// Its owner was woken with this message, or goes on when the round lets it.
    Here(Option<String>),
}

/// Goes on with a part that waited for a note, a review or another card.
pub(crate) async fn resume(conn: &mut SqliteConnection, task: &str) -> Result<Resumed> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT p.round_id,t.assigned_agent FROM group_parts p JOIN group_rounds r ON r.id=p.round_id \
         JOIN bot_tasks t ON t.id=p.task_id WHERE p.task_id=? AND r.state IN ('open','pausing','paused')",
    )
    .bind(task)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((round, Some(owner))) = row else {
        return Ok(Resumed::Elsewhere);
    };
    let Some(mut round) = rounds::by_id(conn, &round).await? else {
        return Ok(Resumed::Elsewhere);
    };
    if round.state != "open" || !start(conn, &mut round, task, &owner).await? {
        return Ok(Resumed::Here(None));
    }
    Ok(Resumed::Here(
        sqlx::query_scalar("SELECT last_message_id FROM bot_tasks WHERE id=?")
            .bind(task)
            .fetch_one(conn)
            .await?,
    ))
}

/// Wakes owners whose part is open while nothing is running for it. True when one was woken.
pub(super) async fn continue_open(conn: &mut SqliteConnection, round: &mut Round) -> Result<bool> {
    let open: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT t.id,t.assigned_agent FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=? AND t.status='in_progress' \
           AND NOT EXISTS(SELECT 1 FROM task_waits w WHERE w.task_id=t.id AND w.state IN ('waiting','overdue')) \
           AND NOT EXISTS(SELECT 1 FROM agent_messages a WHERE a.id=t.last_message_id AND a.state IN ('pending','processing')) \
         ORDER BY p.position",
    )
    .bind(&round.id)
    .fetch_all(&mut *conn)
    .await?;
    let mut woken = false;
    for (task, owner) in open {
        let started = match &owner {
            Some(owner) => start(conn, round, &task, owner).await?,
            None => false,
        };
        if round.state != "open" {
            return Ok(woken);
        }
        if !started {
            drop_owner(
                conn,
                round,
                &task,
                owner.as_deref().unwrap_or_default(),
                NOT_AVAILABLE,
            )
            .await?;
        }
        woken = true;
    }
    Ok(woken)
}

pub(super) struct Status {
    pub open: i64,
    pub done: i64,
    pub workers: i64,
}

pub(super) async fn status(conn: &mut SqliteConnection, round: &str) -> Result<Status> {
    let (open, done, workers) = sqlx::query_as(
        "SELECT COALESCE(SUM(t.status<>'completed'),0),COALESCE(SUM(t.status='completed'),0), \
           COUNT(DISTINCT CASE WHEN t.status='completed' THEN t.assigned_agent END) \
         FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id WHERE p.round_id=?",
    )
    .bind(round)
    .fetch_one(conn)
    .await?;
    Ok(Status {
        open,
        done,
        workers,
    })
}

/// Parts nobody started yet, of `bot` or of anyone.
pub(super) async fn unstarted(
    conn: &mut SqliteConnection,
    round: &str,
    bot: Option<&str>,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=?1 AND t.status='todo' AND (?2 IS NULL OR t.assigned_agent=?2)",
    )
    .bind(round)
    .bind(bot)
    .fetch_one(conn)
    .await?)
}

/// Whether `bot` took parts in this round and finished them all.
pub(super) async fn is_finished(
    conn: &mut SqliteConnection,
    round: &str,
    bot: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*)>0 AND COALESCE(SUM(t.status<>'completed'),0)=0 FROM group_parts p \
         JOIN bot_tasks t ON t.id=p.task_id WHERE p.round_id=? AND t.assigned_agent=?",
    )
    .bind(round)
    .bind(bot)
    .fetch_one(conn)
    .await?)
}

/// Settles what `bot` had under way when a turn of its ends without marking it: a question to
/// the operator parks the part, a question to a teammate keeps it open, anything else is its
/// result.
pub(super) async fn settle(
    conn: &mut SqliteConnection,
    round: &str,
    bot: &str,
    message: &str,
    asked_operator: bool,
    asked_team: bool,
    result: Option<&str>,
) -> Result<()> {
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT t.id FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=?1 AND t.assigned_agent=?2 AND t.status='in_progress' \
           AND EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
             WHERE w.task_id=t.id AND w.bot_id=?2 AND (a.state='processed' OR a.id=?3)) \
           AND NOT EXISTS(SELECT 1 FROM task_waits w WHERE w.task_id=t.id AND w.state IN ('waiting','overdue')) \
           AND NOT EXISTS(SELECT 1 FROM agent_messages a WHERE a.id=t.last_message_id AND a.id<>?3 \
             AND a.state IN ('pending','processing'))",
    )
    .bind(round)
    .bind(bot)
    .bind(message)
    .fetch_all(&mut *conn)
    .await?;
    for task in open {
        if asked_operator {
            set_status(conn, &task, "needs_you").await?;
        } else if !asked_team {
            let summary = result.map(|text| hearing::clip(text, MAX_REASON_CHARS));
            let report = Report {
                summary: summary.as_deref(),
                ..Default::default()
            };
            BotTaskStore::complete_in(conn, &task, bot, report).await?;
        }
    }
    Ok(())
}

/// A turn that ended in an error, and the part it still holds.
#[derive(sqlx::FromRow)]
struct FailedTurn {
    message_id: String,
    bot_id: String,
    phase: String,
    held: Option<String>,
    reason: Option<String>,
}

/// Turns that ended in an error: the same bot tries again, and a part it cannot finish then goes
/// back on the list for another bot to take over.
pub(super) async fn release_failed(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    // A bot paused or switched off after it was woken never gets to its queue.
    sqlx::query(&format!(
        "UPDATE agent_messages SET state='failed',failure_reason='{NOT_AVAILABLE}' \
         WHERE state='pending' AND id IN (SELECT w.message_id FROM group_wakes w JOIN bots b ON b.id=w.bot_id \
           WHERE w.root_operator_id=? AND w.cancelled=0 AND NOT {AVAILABLE})"
    ))
    .bind(&round.id)
    .execute(&mut *conn)
    .await?;
    // A part that was finished or moved on the board is not tried again.
    sqlx::query(
        "UPDATE agent_messages SET state='failed',failure_reason=?2 \
         WHERE state='pending' AND not_before IS NOT NULL AND id IN ( \
           SELECT w.message_id FROM group_wakes w LEFT JOIN bot_tasks t ON t.id=w.task_id \
           WHERE w.root_operator_id=?1 AND w.phase='work' \
             AND (t.id IS NULL OR t.status<>'in_progress' OR t.last_message_id IS NOT w.message_id))",
    )
    .bind(&round.id)
    .bind(rounds::STOPPED)
    .execute(&mut *conn)
    .await?;
    let failed: Vec<FailedTurn> = sqlx::query_as(
        "SELECT w.message_id,w.bot_id,w.phase,t.id AS held,a.failure_reason AS reason FROM group_wakes w \
         JOIN agent_messages a ON a.id=w.message_id \
         LEFT JOIN bot_tasks t ON t.id=w.task_id AND t.status='in_progress' AND t.last_message_id=w.message_id \
         WHERE w.root_operator_id=? AND w.settled=0 AND a.state='failed'",
    )
    .bind(&round.id)
    .fetch_all(&mut *conn)
    .await?;
    for turn in failed {
        let (message, bot, held) = (turn.message_id, turn.bot_id, turn.held);
        let phase = Phase::parse(&turn.phase);
        let reason = turn.reason.unwrap_or_else(|| "stopped".into());
        let may_help = reason != OPERATOR_CANCELLED
            && reason != NOT_AVAILABLE
            && (phase != Phase::Work || held.is_some());
        if may_help && rounds::try_again(conn, round, &bot, &message).await? {
            if let Some(task) = held {
                let name = name_of(conn, &bot).await?;
                let reason = hearing::clip(&reason, MAX_REASON_CHARS);
                let body = format!("{name} was cut off and tries again: {reason}");
                note(conn, &task, &body).await?;
            }
            continue;
        }
        sqlx::query("UPDATE group_wakes SET settled=1 WHERE message_id=?")
            .bind(&message)
            .execute(&mut *conn)
            .await?;
        if phase == Phase::Pause {
            rounds::say_paused(conn, round).await?;
        }
        let Some(task) = held else { continue };
        if reason == OPERATOR_CANCELLED {
            note(conn, &task, "The operator stopped this part.").await?;
            set_status(conn, &task, "needs_you").await?;
        } else {
            drop_owner(conn, round, &task, &bot, &reason).await?;
        }
    }
    Ok(())
}

/// Takes a part from the bot that could not finish it, for the quick read to find another one.
/// After [`MAX_TRIES`] it waits for the operator instead.
async fn drop_owner(
    conn: &mut SqliteConnection,
    round: &Round,
    task: &str,
    from: &str,
    reason: &str,
) -> Result<()> {
    let reason = hearing::clip(reason, MAX_REASON_CHARS);
    let name = name_of(conn, from).await?;
    note(
        conn,
        task,
        &format!("{name} could not finish this: {reason}"),
    )
    .await?;
    let mut tried = tried(conn, task).await?;
    tried.insert(from.to_owned());
    let left = untried(conn, &round.group_id, task).await?;
    if tried.len() >= MAX_TRIES || !left.iter().any(|member| member.id != from) {
        return give_up(conn, round, task, &reason).await;
    }
    BotTaskStore::update_in(
        conn,
        task,
        UpdateBotTaskInput {
            status: Some("todo".into()),
            // An empty owner is nobody.
            assigned_agent: Some(String::new()),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

async fn name_of(conn: &mut SqliteConnection, bot: &str) -> Result<String> {
    let slug: Option<String> = sqlx::query_scalar("SELECT slug FROM bots WHERE id=?")
        .bind(bot)
        .fetch_optional(conn)
        .await?;
    Ok(slug.map_or_else(|| "Its owner".to_owned(), |slug| format!("@{slug}")))
}

async fn give_up(
    conn: &mut SqliteConnection,
    round: &Round,
    task: &str,
    reason: &str,
) -> Result<()> {
    let title: String = sqlx::query_scalar("SELECT title FROM bot_tasks WHERE id=?")
        .bind(task)
        .fetch_one(&mut *conn)
        .await?;
    set_status(conn, task, "needs_you").await?;
    rounds::say(
        conn,
        round,
        &format!("\"{title}\" is not finished: {reason}"),
    )
    .await
}

/// Bots whose turn on this part ended in an error.
async fn tried(conn: &mut SqliteConnection, task: &str) -> Result<HashSet<String>> {
    Ok(sqlx::query_scalar(
        "SELECT w.bot_id FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
         WHERE w.task_id=? AND a.state='failed'",
    )
    .bind(task)
    .fetch_all(conn)
    .await?
    .into_iter()
    .collect())
}

/// Members that can take a turn now and have not failed at this part.
pub(super) async fn untried(
    conn: &mut SqliteConnection,
    group: &str,
    task: &str,
) -> Result<Vec<hearing::Listener>> {
    let tried = tried(conn, task).await?;
    let mut members = hearing::members(conn, group).await?;
    members.retain(|member| !tried.contains(&member.id));
    Ok(members)
}

/// Parts of open rounds that wait for a new owner.
pub(crate) async fn ownerless(pool: &SqlitePool) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar(&format!("SELECT t.id FROM {OWNERLESS} ORDER BY p.position"))
            .fetch_all(pool)
            .await?,
    )
}

const OWNERLESS: &str = "group_parts p JOIN group_rounds r ON r.id=p.round_id AND r.state='open' \
     JOIN bot_tasks t ON t.id=p.task_id AND t.status='todo' AND t.assigned_agent IS NULL";

#[derive(sqlx::FromRow)]
pub(super) struct Dropped {
    pub round: String,
    pub group: String,
    pub title: String,
    pub description: String,
}

/// The part, while it still waits for a new owner.
pub(super) async fn dropped(conn: &mut SqliteConnection, task: &str) -> Result<Option<Dropped>> {
    Ok(sqlx::query_as(&format!(
        "SELECT r.id AS round,r.group_id AS \"group\",t.title,t.description FROM {OWNERLESS} WHERE t.id=?"
    ))
    .bind(task)
    .fetch_optional(conn)
    .await?)
}

/// Gives a part without an owner to `bot`, who starts it, or leaves it to the operator when
/// nobody can take it.
pub(super) async fn give(store: &AgentMessageStore, task: &str, bot: Option<&str>) -> Result<()> {
    let mut tx = store.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(part) = dropped(&mut tx, task).await? else {
        return Ok(());
    };
    match bot {
        Some(bot) => {
            BotTaskStore::update_in(
                &mut tx,
                task,
                UpdateBotTaskInput {
                    assigned_agent: Some(bot.to_owned()),
                    ..Default::default()
                },
            )
            .await?;
        }
        None => {
            if let Some(round) = rounds::by_id(&mut tx, &part.round).await? {
                give_up(&mut tx, &round, task, NOT_AVAILABLE).await?;
            }
        }
    }
    rounds::advance(&mut tx, &part.round).await?;
    tx.commit().await?;
    store.notify_pending();
    Ok(())
}

/// The operator stopped the chat: started parts go back to the board as not started.
pub(super) async fn put_down(conn: &mut SqliteConnection, round: &str) -> Result<()> {
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT t.id FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
         WHERE p.round_id=? AND t.status IN ('in_progress','needs_you')",
    )
    .bind(round)
    .fetch_all(&mut *conn)
    .await?;
    for task in open {
        note(conn, &task, "The operator stopped this chat.").await?;
        set_status(conn, &task, "todo").await?;
    }
    Ok(())
}

/// The lead has seen the finished round, so its cards need no separate review.
pub(super) async fn confirm(conn: &mut SqliteConnection, round: &str, lead: &str) -> Result<()> {
    sqlx::query(
        "UPDATE bot_task_confirmations SET confirmed_by=?,confirmed_at=? \
         WHERE confirmed_at IS NULL AND task_id IN (SELECT task_id FROM group_parts WHERE round_id=?)",
    )
    .bind(lead)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(round)
    .execute(conn)
    .await?;
    Ok(())
}
