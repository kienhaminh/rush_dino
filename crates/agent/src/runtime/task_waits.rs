//! Durable, opt-in board dependencies. The normal inbox owns execution.
use crate::{
    agent_message_store::{insert_structured, AgentMessageStore, SendMessageOptions},
    bot_tasks::{BotTaskNote, BotTaskStore},
    team_board::task_brief_for_card,
};
use chrono::{DateTime, Utc};
use rushdino_common::{chat_prompt, AppError, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

pub(crate) enum Signal {
    Task(String),
    Note(String),
    Review(String),
}

async fn note(conn: &mut SqliteConnection, id: &str, body: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO bot_task_notes(id,task_id,author,body,created_at) VALUES(?,?,'system',?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(id)
    .bind(body)
    .bind(Utc::now().to_rfc3339())
    .execute(conn)
    .await?;
    Ok(())
}

pub(crate) async fn arm(
    pool: &SqlitePool,
    owner: &str,
    id: &str,
    signal: Signal,
    reason: &str,
    due: Option<String>,
) -> Result<Value> {
    let invalid = |s: &str| AppError::Validation(s.into());
    let due = due
        .map(|s| {
            DateTime::parse_from_rfc3339(&s)
                .map(|d| d.to_utc().to_rfc3339())
                .map_err(|_| invalid("due_at must be RFC3339"))
        })
        .transpose()?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let owned:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bot_tasks WHERE id=? AND assigned_agent=? AND status IN ('in_progress','needs_you'))")
        .bind(id).bind(owner).fetch_one(&mut *tx).await?;
    if !owned {
        return Err(invalid("wait_for requires your own active card"));
    }
    let mut dependency = None;
    let mut review = None;
    let peer: String = match signal {
        Signal::Task(other) => {
            let cycle:bool=sqlx::query_scalar("WITH RECURSIVE chain(id) AS (VALUES(?) UNION SELECT w.dependency_id FROM task_waits w JOIN chain ON w.task_id=chain.id WHERE w.state IN ('waiting','overdue')) SELECT EXISTS(SELECT 1 FROM chain WHERE id=?)")
                .bind(&other).bind(id).fetch_one(&mut *tx).await?;
            if cycle {
                return Err(invalid("circular task dependency"));
            }
            let assignee:Option<String>=sqlx::query_scalar("SELECT assigned_agent FROM bot_tasks WHERE id=? AND status<>'completed' AND assigned_agent IS NOT NULL")
                .bind(&other).fetch_optional(&mut *tx).await?;
            dependency = Some(other);
            assignee
                .ok_or_else(|| invalid("dependency needs an assignee and must still be open"))?
        }
        Signal::Review(key) => {
            let reviewer:Option<String>=sqlx::query_scalar("SELECT reviewer FROM document_reviews WHERE id=? AND task_id=? AND requested_by=? AND status='pending'")
              .bind(&key).bind(id).bind(owner).fetch_optional(&mut *tx).await?;
            review = Some(key);
            reviewer
                .ok_or_else(|| invalid("expected a pending review you requested on this card"))?
        }
        Signal::Note(peer) => {
            if peer == owner {
                return Err(invalid("choose another note author"));
            }
            peer
        }
    };
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT reason FROM task_waits WHERE task_id=? AND state IN ('waiting','overdue')",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(reason) = existing {
        return Err(AppError::Validation(format!(
            "this card already waits ({reason}), and a card waits for one thing at a time: \
             end your turn, and wait for the next thing when this one wakes you, or use \
             cancel_wait first"
        )));
    }
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE bot_tasks SET status=CASE WHEN ?='operator' THEN 'needs_you' ELSE status END,updated_at=? WHERE id=?")
        .bind(&peer)
        .bind(&now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT OR REPLACE INTO task_waits(task_id,owner,waiting_for,dependency_id,review_id,reason,due_at,state,created_at) VALUES(?,?,?,?,?,?,?,'waiting',?)")
        .bind(id).bind(owner).bind(&peer).bind(&dependency).bind(&review).bind(reason).bind(&due).bind(&now).execute(&mut *tx).await?;
    note(&mut tx, id, &format!("Waiting for {peer}: {reason}")).await?;
    rushdino_context::sync_task_wait_in(
        &mut tx,
        &rushdino_context::TaskWaitGraphRecord {
            task_id: id.to_owned(),
            owner: owner.to_owned(),
            waiting_for: peer.clone(),
            dependency_id: dependency.clone(),
            review_id: review.clone(),
            reason: reason.to_owned(),
            state: "waiting".to_owned(),
            created_at: now,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(
        json!({"state":"waiting","waiting_for":peer,"dependency_id":dependency,"review_id":review,"due_at":due}),
    )
}

pub(crate) async fn cancel(pool: &SqlitePool, owner: &str, id: &str) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let changed=sqlx::query("UPDATE task_waits SET state='cancelled',outcome='Cancelled by assignee' WHERE task_id=? AND owner=? AND state IN ('waiting','overdue')")
        .bind(id).bind(owner).execute(&mut *tx).await?;
    if changed.rows_affected() == 0 {
        return Err(AppError::Validation("no active wait on your card".into()));
    }
    sqlx::query(
        "UPDATE bot_tasks SET status='in_progress',updated_at=?
         WHERE id=? AND status='needs_you'
           AND EXISTS (SELECT 1 FROM task_waits WHERE task_id=bot_tasks.id AND waiting_for='operator')
           AND NOT EXISTS (
             SELECT 1 FROM bot_task_notes n WHERE n.task_id=bot_tasks.id AND n.kind='comment'
               AND EXISTS (SELECT 1 FROM json_each(n.mentions_json) WHERE value='operator')
               AND NOT EXISTS (SELECT 1 FROM bot_task_notes a WHERE a.task_id=n.task_id AND a.kind='comment'
                 AND a.author IN ('user','operator') AND (a.created_at,a.rowid) > (n.created_at,n.rowid)))",
    )
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE agent_messages SET state='failed',read=1,failure_reason='Wait cancelled' WHERE state='pending' AND id=(SELECT reminder_id FROM task_waits WHERE task_id=?)")
        .bind(id).execute(&mut *tx).await?;
    note(
        &mut tx,
        id,
        "Wait cancelled. No automatic resume is scheduled.",
    )
    .await?;
    rushdino_context::sync_task_wait_in(
        &mut tx,
        &rushdino_context::TaskWaitGraphRecord {
            task_id: id.to_owned(),
            owner: owner.to_owned(),
            waiting_for: String::new(),
            dependency_id: None,
            review_id: None,
            reason: "Cancelled by assignee".to_owned(),
            state: "cancelled".to_owned(),
            created_at: Utc::now().to_rfc3339(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A durable wait owns the assignee wake. An unrelated comment must not override
/// it, and reconciliation may already have dispatched the matching note.
pub async fn note_resume_owner(pool: &SqlitePool, note: &BotTaskNote) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT owner FROM task_waits WHERE task_id = ? AND
         (state IN ('waiting','overdue') OR (state = 'resumed' AND note_id = ?))",
    )
    .bind(&note.task_id)
    .bind(&note.id)
    .fetch_optional(pool)
    .await?)
}

/// Only decorate cards already visible to the caller.
pub async fn decorate(pool: &SqlitePool, cards: &mut [Value]) -> Result<()> {
    if cards.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = cards.iter().filter_map(|v| v["id"].as_str()).collect();
    let rows =
        sqlx::query("SELECT * FROM task_waits WHERE task_id IN (SELECT value FROM json_each(?))")
            .bind(json!(ids).to_string())
            .fetch_all(pool)
            .await?;
    let mut index: std::collections::HashMap<String, Value> = rows
        .into_iter()
        .map(|row| {
            let read = |key: &str| row.get::<Option<String>, _>(key);
            let wait = json!({
                "state": read("state"),
                "waitingFor": read("waiting_for"),
                "dependencyId": read("dependency_id"),
                "reviewId": read("review_id"),
                "reason": read("reason"),
                "dueAt": read("due_at"),
                "outcome": read("outcome"),
                "answered": read("note_id").is_some(),
            });
            (row.get("task_id"), wait)
        })
        .collect();
    for card in cards {
        if let Some(wait) = card["id"].as_str().and_then(|id| index.remove(id)) {
            card["wait"] = wait;
        }
    }
    Ok(())
}

// No model call or write lock while all conditions are still pending.
const DUE:&str="SELECT w.task_id FROM task_waits w
 JOIN bot_tasks t ON t.id=w.task_id AND t.assigned_agent=w.owner AND (t.status='in_progress' OR (t.status='needs_you' AND w.waiting_for='operator'))
 LEFT JOIN bot_tasks d ON d.id=w.dependency_id
 LEFT JOIN document_reviews r ON r.id=w.review_id
 LEFT JOIN agent_messages last ON last.id=t.last_message_id
 WHERE w.state IN ('waiting','overdue') AND (last.state IS NULL OR last.state NOT IN ('processing','pending'))
 AND (w.note_id IS NOT NULL OR d.status='completed' OR r.status IN ('approved','changes_requested')
 OR (w.state='waiting' AND julianday(w.due_at)<=julianday('now'))
 OR NOT EXISTS(SELECT 1 FROM bots WHERE id=w.owner)
 OR (w.waiting_for<>'operator' AND NOT EXISTS(SELECT 1 FROM bots WHERE id=w.waiting_for))
 OR (w.review_id IS NOT NULL AND r.id IS NULL)
 OR (t.origin_group_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM group_members WHERE group_id=t.origin_group_id AND bot_id=w.owner)))
 ORDER BY w.created_at";

pub(crate) async fn tick(store: &AgentMessageStore) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar(DUE)
        .fetch_all(store.pool().as_ref())
        .await?;
    for id in ids {
        if let Err(error) = reconcile(store, &id).await {
            tracing::warn!(%error,task=%id,"could not reconcile task wait");
        }
    }
    Ok(())
}

async fn reconcile(store: &AgentMessageStore, id: &str) -> Result<()> {
    let pool = store.pool();
    let Some(task) = BotTaskStore::new(pool.clone()).get(id).await? else {
        return Ok(());
    };
    let previous = match task.last_message_id.as_deref() {
        Some(key) => store.get(key).await?,
        None => None,
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row=sqlx::query("SELECT w.*,d.status AS dependency_status,r.status AS decision,
      t.origin_group_id, b.reports_to, b.is_main, b.inbox_enabled, t.created_by,
      (SELECT id FROM bots WHERE is_main=1) AS main,
      (b.id IS NULL OR (w.waiting_for<>'operator' AND NOT EXISTS(SELECT 1 FROM bots WHERE id=w.waiting_for))
       OR (w.review_id IS NOT NULL AND r.id IS NULL)
       OR (t.origin_group_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM group_members WHERE group_id=t.origin_group_id AND bot_id=w.owner))) AS invalid,
      julianday(w.due_at)<=julianday('now') AS expired
      FROM task_waits w JOIN bot_tasks t ON t.id=w.task_id AND (t.status='in_progress' OR (t.status='needs_you' AND w.waiting_for='operator')) AND t.assigned_agent=w.owner
      LEFT JOIN bots b ON b.id=w.owner LEFT JOIN document_reviews r ON r.id=w.review_id LEFT JOIN bot_tasks d ON d.id=w.dependency_id
      WHERE w.task_id=? AND t.updated_at=? AND w.state IN ('waiting','overdue')
      AND NOT EXISTS(SELECT 1 FROM agent_messages WHERE id=t.last_message_id AND state IN ('pending','processing'))")
      .bind(id).bind(&task.updated_at).fetch_optional(&mut *tx).await?;
    let Some(row) = row else { return Ok(()) };
    let read = |key: &str| row.get::<Option<String>, _>(key);
    let owner: String = row.get("owner");
    if row.get::<bool, _>("invalid") {
        sqlx::query("UPDATE task_waits SET state='cancelled',outcome='Participant or review unavailable' WHERE task_id=?").bind(id).execute(&mut *tx).await?;
        note(
            &mut tx,
            id,
            "Wait cancelled. Check membership and review availability before resuming.",
        )
        .await?;
        rushdino_context::sync_task_wait_in(
            &mut tx,
            &rushdino_context::TaskWaitGraphRecord {
                task_id: id.to_owned(),
                owner: owner.clone(),
                waiting_for: String::new(),
                dependency_id: None,
                review_id: None,
                reason: "Participant or review unavailable".to_owned(),
                state: "cancelled".to_owned(),
                created_at: Utc::now().to_rfc3339(),
            },
        )
        .await?;
    } else if let Some(outcome) = read("decision")
        .filter(|s| s != "pending")
        .map(|s| format!("Review {s}. Check the current revision before acting."))
        .or_else(|| read("note_id").map(|_| "New note from the expected participant.".into()))
        .or_else(|| {
            (read("dependency_status").as_deref() == Some("completed"))
                .then(|| "Dependency completed.".into())
        })
    {
        let paused:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM auto_pause WHERE item_kind='agent' AND item_id=? AND paused_at IS NOT NULL)")
            .bind(&owner).fetch_one(&mut *tx).await?;
        if paused || !(row.get::<bool, _>("is_main") || row.get::<bool, _>("inbox_enabled")) {
            return Ok(());
        }
        let wake_id = match crate::groups::parts::resume(&mut tx, id).await? {
            crate::groups::parts::Resumed::Here(wake) => wake,
            crate::groups::parts::Resumed::Elsewhere => {
                let old = previous.as_ref().filter(|msg| msg.to_agent == owner);
                let is_group = read("origin_group_id").is_some();
                let root = read("origin_group_id")
                    .map(|g| crate::groups::wakes::conversation_id(&g, &owner))
                    .or_else(|| old.and_then(|m| m.root_chat_conversation_id.clone()));
                let wake = insert_structured(&mut tx,SendMessageOptions {
            from:crate::team_board::BOARD_SENDER.into(),
            to:owner.clone(),
            kind:Some("handoff".into()),
            root_chat_conversation_id:root,
            mission_id:old.and_then(|m|m.mission_id.clone()),
            root_run_id:old.and_then(|m|m.root_run_id.clone()),
            outside_sources:old.map(|m|m.outside_sources.clone()).unwrap_or_default(),
            artifact_refs:old.map(|m|m.artifact_refs.clone()).unwrap_or_default(),
            content:format!("{}\n{outcome} Inspect this card's wait details and notes with team_tasks get before continuing. Verify evidence and handle only the remaining work.",task_brief_for_card(&task, is_group)),
            ..Default::default()
        }).await?;
                BotTaskStore::mark_dispatched_in(&mut tx, id, &owner, &wake.id).await?;
                Some(wake.id)
            }
        };
        sqlx::query("UPDATE task_waits SET state='resumed',outcome=?,wake_id=? WHERE task_id=?")
            .bind(&outcome)
            .bind(&wake_id)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        note(&mut tx, id, &outcome).await?;
        let now_ts = Utc::now().to_rfc3339();
        if let (Some(rev_id), Some(decision)) = (
            read("review_id"),
            read("decision").filter(|s| s != "pending"),
        ) {
            if let Some((space_id, path, reviewer, comment)) =
                sqlx::query_as::<_, (String, String, String, Option<String>)>(
                    "SELECT space_id, path, reviewer, comment FROM document_reviews WHERE id = ?1",
                )
                .bind(&rev_id)
                .fetch_optional(&mut *tx)
                .await?
            {
                rushdino_context::sync_document_review_in(
                    &mut tx,
                    &rushdino_context::DocumentReviewGraphRecord {
                        id: rev_id,
                        space_id,
                        path,
                        task_id: id.to_owned(),
                        reviewer,
                        status: decision,
                        comment,
                        event_at: now_ts.clone(),
                    },
                )
                .await?;
            }
        }
        rushdino_context::sync_task_wait_in(
            &mut tx,
            &rushdino_context::TaskWaitGraphRecord {
                task_id: id.to_owned(),
                owner: owner.clone(),
                waiting_for: String::new(),
                dependency_id: None,
                review_id: None,
                reason: outcome,
                state: "resumed".to_owned(),
                created_at: now_ts,
            },
        )
        .await?;
    } else if read("state").as_deref() == Some("waiting")
        && row.get::<Option<bool>, _>("expired") == Some(true)
    {
        let reason: String = row.get("reason");
        let manager = read("reports_to").or_else(|| read("main"));
        let reminder = if let Some(to) = manager {
            Some(
                insert_structured(
                    &mut tx,
                    SendMessageOptions {
                        from: crate::team_board::BOARD_SENDER.into(),
                        to,
                        kind: Some("blocker".into()),
                        content: format!(
                            chat_prompt!(teamwork.overdue),
                            id = id,
                            owner = owner,
                            reason = reason
                        ),
                        ..Default::default()
                    },
                )
                .await?
                .id,
            )
        } else {
            None
        };
        sqlx::query("UPDATE task_waits SET state='overdue',reminder_id=? WHERE task_id=?")
            .bind(reminder)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        note(&mut tx, id, "Wait overdue. Input is still required.").await?;
    }
    tx.commit().await?;
    store.notify_pending();
    Ok(())
}
