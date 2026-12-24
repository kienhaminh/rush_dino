//! What a group does with one message, from the post to the closing summary.
//!
//! A round starts when a post reaches a group with nothing under way. The bots whose role it
//! touches ([`super::hearing`]) speak one at a time, so each reads what the others took before
//! it takes its own part. A part starts as soon as its owner has spoken, or when the parts it
//! waits for are done. Once nothing is left the lead closes a round several bots worked on.
//!
//! Everything is read back from the database: [`advance`] looks at where the round stands and
//! starts what comes next, so a restart or a failure outside a turn is picked up by the next tick.
use rushdino_common::{error::RefusalKind, AppError, Result};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use super::{parts, wakes};
use crate::agent_message_store::{
    insert_structured, AgentMessageState, AgentMessageStore, SendMessageOptions,
};

/// Bot turns one message may start before the group stops and asks the operator.
pub const MAX_TURNS: i64 = 24;
/// How long a bot whose turn failed waits before it tries again. The calls to its model were
/// already repeated over the first seconds, so this outlasts a longer hiccup.
#[cfg(not(feature = "test-support"))]
const RETRY_AFTER: chrono::Duration = chrono::Duration::seconds(30);
#[cfg(feature = "test-support")]
const RETRY_AFTER: chrono::Duration = chrono::Duration::milliseconds(300);
/// Bots one message may wake to speak.
pub const MAX_SPEAKERS: usize = 4;
/// Why a delivery ended when the operator stopped the chat.
pub(crate) const STOPPED: &str = "stopped by the operator";

/// A bot that can take a turn now, as a condition on `bots b`.
pub(super) const AVAILABLE: &str = "(b.is_main=1 OR (b.inbox_enabled=1 AND NOT EXISTS(\
    SELECT 1 FROM auto_pause ap WHERE ap.item_kind='agent' AND ap.item_id=b.id AND ap.paused_at IS NOT NULL)))";

/// Why a bot is woken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// Its turn to speak about the message.
    Take,
    /// Someone named it, or answered it.
    Reply,
    /// The operator wrote while it holds a part.
    Note,
    /// Its part starts or goes on.
    Work,
    /// Nobody else took the message.
    Lead,
    /// Every part is done.
    Close,
    /// The round used its turns.
    Pause,
}

impl Phase {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Take => "take",
            Self::Reply => "reply",
            Self::Note => "note",
            Self::Work => "work",
            Self::Lead => "lead",
            Self::Close => "close",
            Self::Pause => "pause",
        }
    }

    pub(super) fn parse(value: &str) -> Self {
        match value {
            "take" => Self::Take,
            "note" => Self::Note,
            "work" => Self::Work,
            "lead" => Self::Lead,
            "close" => Self::Close,
            "pause" => Self::Pause,
            _ => Self::Reply,
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct Round {
    pub id: String,
    pub group_id: String,
    pub state: String,
    pub turns: i64,
    pub post_id: Option<String>,
    pub hearing_id: Option<String>,
}

const COLUMNS: &str = "id,group_id,state,turns,post_id,hearing_id";

pub(super) async fn live(conn: &mut SqliteConnection, group: &str) -> Result<Option<Round>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM group_rounds WHERE group_id=? AND state IN ('open','pausing','paused')"
    ))
    .bind(group)
    .fetch_optional(conn)
    .await?)
}

pub(super) async fn by_id(conn: &mut SqliteConnection, id: &str) -> Result<Option<Round>> {
    Ok(
        sqlx::query_as(&format!("SELECT {COLUMNS} FROM group_rounds WHERE id=?"))
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

async fn set_state(conn: &mut SqliteConnection, round: &mut Round, state: &str) -> Result<()> {
    sqlx::query("UPDATE group_rounds SET state=?,updated_at=? WHERE id=?")
        .bind(state)
        .bind(now())
        .bind(&round.id)
        .execute(conn)
        .await?;
    state.clone_into(&mut round.state);
    Ok(())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// What a turn hears when the round it works in is no longer there.
pub(super) fn over() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "group_round_over",
        message: "The operator stopped this work. End your turn.".into(),
    }
}

/// The round a new post belongs to: the one under way, else one of its own. A message from the
/// operator gives the round its full number of turns again.
pub(super) async fn join(
    conn: &mut SqliteConnection,
    group: &str,
    post: &str,
    operator: bool,
) -> Result<Round> {
    if let Some(mut round) = live(conn, group).await? {
        if operator {
            sqlx::query("UPDATE group_rounds SET turns=0,state='open',updated_at=? WHERE id=?")
                .bind(now())
                .bind(&round.id)
                .execute(conn)
                .await?;
            round.turns = 0;
            "open".clone_into(&mut round.state);
        }
        return Ok(round);
    }
    sqlx::query(
        "INSERT INTO group_rounds(id,group_id,created_at,updated_at) VALUES(?1,?2,?3,?3) \
         ON CONFLICT(id) DO UPDATE SET state='open',updated_at=?3",
    )
    .bind(post)
    .bind(group)
    .bind(now())
    .execute(&mut *conn)
    .await?;
    by_id(conn, post)
        .await?
        .ok_or_else(|| AppError::Agent("group round was not stored".into()))
}

/// Puts a stored post in front of the group. `addressed` holds the bots it names; without any
/// it goes to the bots holding a part, and to whoever the quick read picks.
pub(super) async fn deliver(
    conn: &mut SqliteConnection,
    round: &mut Round,
    post: &str,
    operator: bool,
    addressed: Option<Vec<String>>,
) -> Result<()> {
    // A question for the operator alone asks nothing of the bots.
    if addressed.as_ref().is_some_and(Vec::is_empty) {
        return advance_round(conn, round).await;
    }
    sqlx::query("UPDATE group_rounds SET post_id=? WHERE id=?")
        .bind(post)
        .bind(&round.id)
        .execute(&mut *conn)
        .await?;
    round.post_id = Some(post.to_owned());
    let Some(addressed) = addressed else {
        if operator {
            for owner in parts::resume_owners(conn, &round.id, None).await? {
                wake(conn, round, &owner, post, Phase::Note, None).await?;
            }
        }
        sqlx::query("UPDATE group_rounds SET hearing_id=? WHERE id=?")
            .bind(post)
            .bind(&round.id)
            .execute(&mut *conn)
            .await?;
        round.hearing_id = Some(post.to_owned());
        return Ok(());
    };
    for bot in addressed {
        if operator {
            parts::resume_owners(conn, &round.id, Some(&bot)).await?;
        }
        wake(conn, round, &bot, post, Phase::Reply, None).await?;
    }
    advance_round(conn, round).await
}

/// Lines the picked bots up to speak, best fit first.
pub(crate) async fn heard(
    store: &AgentMessageStore,
    round: &str,
    post: &str,
    picked: &[String],
) -> Result<()> {
    let mut tx = store.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(mut round) = by_id(&mut tx, round).await? else {
        return Ok(());
    };
    // A newer post is read instead, with this one in view.
    if round.hearing_id.as_deref() != Some(post) {
        return Ok(());
    }
    sqlx::query("UPDATE group_rounds SET hearing_id=NULL WHERE id=?")
        .bind(&round.id)
        .execute(&mut *tx)
        .await?;
    round.hearing_id = None;
    if round.state == "open" {
        let owners = parts::owners(&mut tx, &round.id).await?;
        for bot in picked
            .iter()
            .filter(|bot| !owners.contains(bot))
            .take(MAX_SPEAKERS)
        {
            sqlx::query(
                "INSERT INTO group_speakers(round_id,bot_id,group_message_id,position) \
                 SELECT ?1,?2,?3,COALESCE(MAX(position),0)+1 FROM group_speakers WHERE round_id=?1 \
                 ON CONFLICT(round_id,bot_id) DO UPDATE SET group_message_id=excluded.group_message_id",
            )
            .bind(&round.id)
            .bind(bot)
            .bind(post)
            .execute(&mut *tx)
            .await?;
        }
    }
    advance_round(&mut tx, &mut round).await?;
    tx.commit().await?;
    store.notify_pending();
    Ok(())
}

/// Queues one bot turn. False when the bot cannot take it or the round is out of turns.
pub(super) async fn wake(
    conn: &mut SqliteConnection,
    round: &mut Round,
    bot: &str,
    post: &str,
    phase: Phase,
    task: Option<&str>,
) -> Result<bool> {
    // The turns after the last one: closing finished work, and saying that it stopped.
    let allowance = i64::from(phase == Phase::Close);
    if phase != Phase::Pause && round.turns >= MAX_TURNS + allowance {
        if round.state == "open" {
            set_state(conn, round, "pausing").await?;
        }
        return Ok(false);
    }
    // Talk leaves the last turns to the parts that still have to start.
    if phase == Phase::Reply {
        let unstarted = parts::unstarted(conn, &round.id, None).await?;
        if unstarted > 0 && round.turns + unstarted >= MAX_TURNS {
            return Ok(false);
        }
    }
    if !is_available(conn, round, bot).await? {
        return Ok(false);
    }
    let id = Uuid::new_v4().to_string();
    let mission_id = super::mission(conn, &round.group_id).await?;
    insert_structured(
        conn,
        SendMessageOptions {
            id: Some(id.clone()),
            from: wakes::GROUP_SENDER.into(),
            to: bot.to_owned(),
            content: "A group has a new message for you.".into(),
            state: AgentMessageState::Pending,
            kind: Some("group".into()),
            source_conversation_id: Some(format!("group:{}", round.group_id)),
            mission_id,
            ..Default::default()
        },
    )
    .await?;
    let created = now();
    sqlx::query(
        "INSERT INTO group_wakes(message_id,group_id,group_message_id,bot_id,root_operator_id,phase,task_id,created_at) \
         VALUES(?,?,?,?,?,?,?,?)",
    )
    .bind(&id)
    .bind(&round.group_id)
    .bind(post)
    .bind(bot)
    .bind(&round.id)
    .bind(phase.as_str())
    .bind(task)
    .bind(&created)
    .execute(&mut *conn)
    .await?;
    rushdino_context::link_wake_origin_in(
        conn,
        &rushdino_context::msg_node_id(&id),
        "woke_from",
        &rushdino_context::gmsg_node_id(post),
        &created,
    )
    .await?;
    if let Some(task) = task {
        crate::bot_tasks::BotTaskStore::mark_dispatched_in(conn, task, bot, &id).await?;
    }
    sqlx::query("UPDATE group_rounds SET turns=turns+1,updated_at=? WHERE id=?")
        .bind(&created)
        .bind(&round.id)
        .execute(conn)
        .await?;
    round.turns += 1;
    Ok(true)
}

async fn is_available(conn: &mut SqliteConnection, round: &Round, bot: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM group_members m JOIN bots b ON b.id=m.bot_id \
         WHERE m.group_id=? AND m.bot_id=? AND {AVAILABLE})"
    ))
    .bind(&round.group_id)
    .bind(bot)
    .fetch_one(conn)
    .await?)
}

/// Gives a failed turn back to the same bot once, after a pause. False when that is used up,
/// cannot help, or the bot or the round cannot take another turn.
pub(super) async fn try_again(
    conn: &mut SqliteConnection,
    round: &mut Round,
    bot: &str,
    message: &str,
) -> Result<bool> {
    // The lead's question whether to go on comes after the last turn.
    let turns_left = round.state == "paused" || round.turns < MAX_TURNS;
    if !turns_left || !is_available(conn, round, bot).await? {
        return Ok(false);
    }
    let again = sqlx::query("UPDATE group_wakes SET last_try=1 WHERE message_id=? AND last_try=0")
        .bind(message)
        .execute(&mut *conn)
        .await?;
    if again.rows_affected() == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE agent_messages SET state='pending',failure_reason=NULL,not_before=? WHERE id=?",
    )
    .bind((chrono::Utc::now() + RETRY_AFTER).to_rfc3339())
    .bind(message)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE group_rounds SET turns=turns+1,updated_at=? WHERE id=?")
        .bind(now())
        .bind(&round.id)
        .execute(conn)
        .await?;
    round.turns += 1;
    Ok(true)
}

/// Wakes the teammates that `author`'s post is for. One whose turn is still ahead reads it
/// there, and so does one with a part to start, once the author's own work no longer waits for
/// an answer.
pub(super) async fn call_on(
    conn: &mut SqliteConnection,
    round: &mut Round,
    post: &str,
    author: &str,
    mates: &[String],
) -> Result<()> {
    let handed_over = parts::is_finished(conn, &round.id, author).await?;
    for mate in mates {
        if has_turn_ahead(conn, &round.id, mate).await?
            || handed_over && parts::unstarted(conn, &round.id, Some(mate)).await? > 0
        {
            continue;
        }
        wake(conn, round, mate, post, Phase::Reply, None).await?;
    }
    Ok(())
}

/// A turn of `bot` is already queued and will read whatever is said until it starts.
async fn has_turn_ahead(conn: &mut SqliteConnection, round: &str, bot: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
           WHERE w.root_operator_id=?1 AND w.bot_id=?2 AND w.cancelled=0 AND a.state='pending') \
         OR EXISTS(SELECT 1 FROM group_speakers WHERE round_id=?1 AND bot_id=?2)",
    )
    .bind(round)
    .bind(bot)
    .fetch_one(conn)
    .await?)
}

/// Starts whatever the round is ready for, or ends it.
pub(super) async fn advance(conn: &mut SqliteConnection, round: &str) -> Result<()> {
    match by_id(conn, round).await? {
        Some(mut round) => advance_round(conn, &mut round).await,
        None => Ok(()),
    }
}

async fn advance_round(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    if !matches!(round.state.as_str(), "open" | "pausing" | "paused") {
        return Ok(());
    }
    parts::release_failed(conn, round).await?;
    if round.state == "paused" {
        return Ok(());
    }
    if round.state == "open" {
        parts::start_ready(conn, round).await?;
    }
    if round.state == "open" {
        speak_next(conn, round).await?;
    }
    if is_busy(conn, round).await? {
        return Ok(());
    }
    if round.state == "open" {
        finish(conn, round).await?;
    }
    if round.state == "pausing" && !is_busy(conn, round).await? {
        pause(conn, round).await?;
    }
    Ok(())
}

async fn is_busy(conn: &mut SqliteConnection, round: &Round) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
           WHERE w.root_operator_id=?1 AND w.cancelled=0 AND a.state IN ('pending','processing')) \
         OR (?2 AND EXISTS(SELECT 1 FROM group_rounds WHERE id=?1 AND hearing_id IS NOT NULL)) \
         OR (?2 AND EXISTS(SELECT 1 FROM group_speakers WHERE round_id=?1))",
    )
    .bind(&round.id)
    .bind(round.state == "open")
    .fetch_one(conn)
    .await?)
}

/// One bot speaks at a time, so the next one reads what it took. One that waits to try again
/// holds nobody up.
async fn speak_next(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    let speaking: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
         WHERE w.root_operator_id=? AND w.phase='take' AND w.cancelled=0 \
           AND (a.state='processing' OR a.state='pending' AND a.not_before IS NULL))",
    )
    .bind(&round.id)
    .fetch_one(&mut *conn)
    .await?;
    if speaking {
        return Ok(());
    }
    while round.state == "open" {
        let next: Option<(String, String)> = sqlx::query_as(
            "SELECT bot_id,group_message_id FROM group_speakers WHERE round_id=? ORDER BY position LIMIT 1",
        )
        .bind(&round.id)
        .fetch_optional(&mut *conn)
        .await?;
        let Some((bot, post)) = next else {
            return Ok(());
        };
        let woken = wake(conn, round, &bot, &post, Phase::Take, None).await?;
        sqlx::query("DELETE FROM group_speakers WHERE round_id=? AND bot_id=?")
            .bind(&round.id)
            .bind(&bot)
            .execute(&mut *conn)
            .await?;
        if woken {
            return Ok(());
        }
    }
    Ok(())
}

/// No turn is left: go on with a part its owner left open, hand an unanswered message to the
/// lead, or close.
async fn finish(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    if parts::continue_open(conn, round).await? || round.state != "open" {
        return Ok(());
    }
    let status = parts::status(conn, &round.id).await?;
    if status.open > 0 {
        return Ok(());
    }
    let lead = lead(conn, &round.group_id).await?;
    if status.done == 0 {
        if let Some(post) = round.post_id.clone() {
            // A bot that was named and stayed silent has read it; one that failed has not. The
            // lead is not asked about its own message.
            let answered: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM group_messages p WHERE p.root_operator_id=?1 AND p.wake_message_id IS NOT NULL \
                   AND p.seq>(SELECT seq FROM group_messages WHERE id=?2)) \
                 OR EXISTS(SELECT 1 FROM group_messages WHERE id=?2 AND author=?3) \
                 OR EXISTS(SELECT 1 FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
                   WHERE w.group_message_id=?2 AND (w.phase='lead' OR a.state='processed' AND (w.phase<>'take' OR w.bot_id=?3)))",
            )
            .bind(&round.id)
            .bind(&post)
            .bind(&lead)
            .fetch_one(&mut *conn)
            .await?;
            if !answered && wake(conn, round, &lead, &post, Phase::Lead, None).await? {
                return Ok(());
            }
        }
    } else if status.workers > 1 {
        // A teammate that answers the lead's last word, such as with a fix, is looked at again.
        let closed: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT 1 FROM group_wakes w WHERE w.root_operator_id=?1 AND {CLOSES} \
               AND (w.phase='close' OR EXISTS(SELECT 1 FROM group_messages WHERE wake_message_id=w.message_id)) \
               AND NOT EXISTS(SELECT 1 FROM group_messages p WHERE p.root_operator_id=?1 \
                 AND p.wake_message_id IS NOT NULL AND p.author<>w.bot_id \
                 AND p.seq>(SELECT seq FROM group_messages WHERE wake_message_id=w.message_id)))"
        ))
        .bind(&round.id)
        .fetch_one(&mut *conn)
        .await?;
        let post = round.post_id.clone().unwrap_or_else(|| round.id.clone());
        if !closed && wake(conn, round, &lead, &post, Phase::Close, None).await? {
            return Ok(());
        }
    }
    if round.state == "open" {
        parts::confirm(conn, &round.id, &lead).await?;
        set_state(conn, round, "done").await?;
    }
    Ok(())
}

/// Whether the answer to this wake is the last word on the round: every part but the one it
/// works on was done when it started.
pub(super) async fn closes(conn: &mut SqliteConnection, message: &str) -> Result<bool> {
    let closes: Option<bool> = sqlx::query_scalar(&format!(
        "SELECT {CLOSES} AND EXISTS(SELECT 1 FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
           WHERE p.round_id=w.root_operator_id AND t.assigned_agent<>w.bot_id) \
         FROM group_wakes w WHERE w.message_id=?"
    ))
    .bind(message)
    .fetch_optional(conn)
    .await?;
    Ok(closes.unwrap_or_default())
}

/// Whether the lead wrote this post after every other part was done.
pub(super) async fn was_last_word(conn: &mut SqliteConnection, post: &str) -> Result<bool> {
    let wake: Option<String> =
        sqlx::query_scalar("SELECT wake_message_id FROM group_messages WHERE id=?")
            .bind(post)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    match wake {
        Some(wake) => closes(conn, &wake).await,
        None => Ok(false),
    }
}

/// A turn of the lead, `group_wakes w`, that every other part was done for.
const CLOSES: &str = "w.phase IN ('close','work') \
     AND w.bot_id=(SELECT lead FROM group_chats WHERE id=w.group_id) \
     AND NOT EXISTS(SELECT 1 FROM group_parts q JOIN bot_tasks o ON o.id=q.task_id \
       WHERE q.round_id=w.root_operator_id AND q.task_id IS NOT w.task_id \
         AND (o.status<>'completed' OR julianday(o.completed_at)>julianday(w.created_at)))";

async fn lead(conn: &mut SqliteConnection, group: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT lead FROM group_chats WHERE id=?")
            .bind(group)
            .fetch_one(conn)
            .await?,
    )
}

/// Out of turns: the lead says what is unfinished and asks whether to go on.
async fn pause(conn: &mut SqliteConnection, round: &mut Round) -> Result<()> {
    sqlx::query("DELETE FROM group_speakers WHERE round_id=?")
        .bind(&round.id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE group_rounds SET hearing_id=NULL WHERE id=?")
        .bind(&round.id)
        .execute(&mut *conn)
        .await?;
    let lead = lead(conn, &round.group_id).await?;
    let post = round.post_id.clone().unwrap_or_else(|| round.id.clone());
    set_state(conn, round, "paused").await?;
    if !wake(conn, round, &lead, &post, Phase::Pause, None).await? {
        say_paused(conn, round).await?;
    }
    Ok(())
}

/// What the lead would have asked, when it cannot.
pub(super) async fn say_paused(conn: &mut SqliteConnection, round: &Round) -> Result<()> {
    let body = format!("Stopped after {MAX_TURNS} turns. Send a message to go on.");
    say(conn, round, &body).await
}

/// A line from the group itself, for what no bot can say.
pub(super) async fn say(conn: &mut SqliteConnection, round: &Round, body: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO group_messages(id,group_id,seq,author,body,root_operator_id,silent,created_at) \
         SELECT ?1,?2,COALESCE(MAX(seq),0)+1,?3,?4,?5,1,?6 FROM group_messages WHERE group_id=?2",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&round.group_id)
    .bind(wakes::GROUP_SENDER)
    .bind(body)
    .bind(&round.id)
    .bind(now())
    .execute(conn)
    .await?;
    Ok(())
}

/// Picks up a delivery that ended in an error: the same bot tries once more where `again` says
/// that can help, else what it held moves on. Other wakes are left alone.
pub(crate) async fn after_failure(
    store: &AgentMessageStore,
    message: &str,
    again: bool,
) -> Result<()> {
    if !again {
        sqlx::query("UPDATE group_wakes SET last_try=1 WHERE message_id=?")
            .bind(message)
            .execute(store.pool().as_ref())
            .await?;
    }
    let round: Option<String> =
        sqlx::query_scalar("SELECT root_operator_id FROM group_wakes WHERE message_id=?")
            .bind(message)
            .fetch_optional(store.pool().as_ref())
            .await?;
    match round {
        Some(round) => advance_in_tx(store, &round).await,
        None => Ok(()),
    }
}

async fn advance_in_tx(store: &AgentMessageStore, round: &str) -> Result<()> {
    let mut tx = store.pool().begin_with("BEGIN IMMEDIATE").await?;
    advance(&mut tx, round).await?;
    tx.commit().await?;
    store.notify_pending();
    Ok(())
}

/// Moves every open round on, for changes made outside its turns: a card edited on the board,
/// a bot paused or removed, a server restart.
pub(crate) async fn tick(store: &AgentMessageStore) -> Result<()> {
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM group_rounds r WHERE r.state IN ('open','pausing','paused') AND r.hearing_id IS NULL",
    )
    .fetch_all(store.pool().as_ref())
    .await?;
    for round in open {
        if let Err(error) = advance_in_tx(store, &round).await {
            tracing::warn!(%error, %round, "could not move a group round on");
        }
    }
    Ok(())
}

/// Ends the round under way. Returns the runs still working for this chat, for the caller to
/// abort.
pub(super) async fn stop(store: &AgentMessageStore, group: &str) -> Result<Vec<String>> {
    let mut tx = store.pool().begin_with("BEGIN IMMEDIATE").await?;
    // Cards handed over from the board work in the same chat.
    let deliveries = "SELECT message_id FROM group_wakes WHERE group_id=?1 AND cancelled=0 \
                      UNION SELECT id FROM agent_messages WHERE root_chat_conversation_id LIKE 'group:'||?1||':%'";
    let runs = sqlx::query(&format!(
        "SELECT r.run_id FROM peer_inbox_runs r JOIN agent_messages a ON a.id=r.message_id \
         WHERE a.state='processing' AND a.id IN ({deliveries})"
    ))
    .bind(group)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| row.get("run_id"))
    .collect();
    sqlx::query(&format!(
        "UPDATE agent_messages SET state='failed',read=1,failure_reason=?2 \
         WHERE state IN ('pending','processing') AND id IN ({deliveries})"
    ))
    .bind(group)
    .bind(STOPPED)
    .execute(&mut *tx)
    .await?;
    if let Some(mut round) = live(&mut tx, group).await? {
        sqlx::query(
            "UPDATE group_wakes SET cancelled=1 WHERE root_operator_id=? AND message_id IN \
                     (SELECT id FROM agent_messages WHERE state='failed')",
        )
        .bind(&round.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM group_speakers WHERE round_id=?")
            .bind(&round.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE group_rounds SET hearing_id=NULL WHERE id=?")
            .bind(&round.id)
            .execute(&mut *tx)
            .await?;
        parts::put_down(&mut tx, &round.id).await?;
        set_state(&mut tx, &mut round, "stopped").await?;
    }
    tx.commit().await?;
    Ok(runs)
}

#[cfg(test)]
#[path = "rounds_tests.rs"]
mod tests;
