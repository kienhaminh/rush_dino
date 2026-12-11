//! A bot leaving and reading silent handoff notes from its own turn. A note goes to the chat,
//! mission or Space the authenticated turn works in, never one a tool argument names; a bot
//! reads only the revisions frozen for its run, and sees a note's source links only when its
//! turn may read those sources.

use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::{can_read_granted_source, replay, trusted_chat, write, WriteNote};
use crate::{agent_manager::AgentManager, runtime_context::ToolExecutionContext};

/// A note a bot asks to leave, or a new revision of one it left.
pub struct NoteRequest {
    pub operation_id: String,
    pub handoff_id: Option<String>,
    pub parent_revision: Option<String>,
    pub recipient: String,
    /// `chat`, `mission` or `space`.
    pub scope: String,
    pub content: String,
    pub source_ids: Vec<String>,
}

/// The handoff a note belongs to and its new revision.
pub struct LeftNote {
    pub handoff_id: String,
    pub revision: String,
}

/// One revision of the run's frozen handoff snapshot.
#[derive(Serialize)]
pub struct HandoffNote {
    pub handoff_id: String,
    pub revision: String,
    pub author: String,
    pub content: String,
    /// `rushdino://source/<id>` links the turn may read.
    pub sources: Vec<String>,
}

/// A page of the run's frozen handoff notes.
pub struct NotesPage {
    pub notes: Vec<HandoffNote>,
    pub next_offset: Option<u64>,
}

const PAGE: usize = 20;

/// Leaves `request` as a note in the turn's chat, mission or Space; a retry with the same
/// operation id returns the revision the first call wrote.
pub async fn leave_note(
    pool: &SqlitePool,
    agents: &AgentManager,
    ctx: &ToolExecutionContext,
    request: NoteRequest,
) -> Result<LeftNote> {
    let chat = trusted_chat(pool, ctx)
        .await?
        .ok_or_else(|| AppError::Validation("handoff requires an authorized chat".into()))?;
    if request.operation_id.trim().is_empty()
        || request.operation_id.len() > 160
        || request.content.trim().is_empty()
        || request.content.len() > 8000
        || request.source_ids.len() > 32
    {
        return Err(AppError::Validation(
            "invalid handoff operation, content, or sources".into(),
        ));
    }
    if request.recipient != "main" && agents.get(&request.recipient).is_none() {
        return Err(AppError::Validation("unknown recipient".into()));
    }
    let scope_id = match request.scope.as_str() {
        "chat" => chat.clone(),
        "space" => {
            let space: Option<String> = if let Some(mission) = ctx.mission_id.as_deref() {
                sqlx::query_scalar(
                    "SELECT MIN(space_id) FROM space_files WHERE mission_id=? HAVING count(DISTINCT space_id)=1",
                )
                .bind(mission)
                .fetch_optional(pool)
                .await?
            } else {
                sqlx::query_scalar(
                    "SELECT MIN(space_id) FROM space_files WHERE conversation_id=? HAVING count(DISTINCT space_id)=1",
                )
                .bind(&chat)
                .fetch_optional(pool)
                .await?
            };
            space.ok_or_else(|| AppError::Validation("no active Space".into()))?
        }
        "mission" => ctx
            .mission_id
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("no active mission".into()))?,
        _ => {
            return Err(AppError::Validation(
                "scope must be chat, mission, or space".into(),
            ))
        }
    };
    let input = WriteNote {
        operation_id: request.operation_id,
        handoff_id: request.handoff_id,
        parent_revision: request.parent_revision,
        recipient: request.recipient,
        scope_kind: request.scope,
        scope_id,
        content: request.content,
        source_ids: request.source_ids,
    };
    let revision = if let Some(revision) = replay(pool, ctx.actor_or_main(), &input).await? {
        revision
    } else {
        for source in &input.source_ids {
            if !owns_source(pool, source, Some(&chat)).await?
                && !can_read_granted_source(pool, ctx, source).await?
            {
                return Err(AppError::NotFound("context hub source".into()));
            }
        }
        write(pool, ctx.actor_or_main(), &input).await?
    };
    let handoff_id: String =
        sqlx::query_scalar("SELECT handoff_id FROM context_handoff_revisions WHERE id=?")
            .bind(&revision)
            .fetch_one(pool)
            .await?;
    Ok(LeftNote {
        handoff_id,
        revision,
    })
}

/// The revisions frozen for the turn's run: one `revision`, or a page of summaries (each note
/// cut to 512 characters) from `offset`.
pub async fn read_notes(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    revision: Option<String>,
    offset: u64,
) -> Result<NotesPage> {
    if ctx.delegation_depth != 0 {
        return Err(AppError::NotFound("handoff snapshot".into()));
    }
    let run = ctx
        .run_id
        .as_deref()
        .ok_or_else(|| AppError::NotFound("handoff snapshot".into()))?;
    let event: Option<String> =
        sqlx::query_scalar("SELECT event_id FROM context_handoff_run_events WHERE run_id=?")
            .bind(run)
            .fetch_optional(pool)
            .await?;
    let event = event.unwrap_or_else(|| format!("run:{run}"));
    let row = sqlx::query("SELECT scope_chat,scope_mission FROM context_handoff_snapshots WHERE event_id=? AND recipient=?").bind(&event).bind(ctx.actor_or_main()).fetch_optional(pool).await?.ok_or_else(|| AppError::NotFound("handoff snapshot".into()))?;
    let chat: Option<String> = row.get("scope_chat");
    let mission: Option<String> = row.get("scope_mission");
    if offset > i64::MAX as u64 {
        return Err(AppError::Validation("invalid handoff offset".into()));
    }
    let rows = sqlx::query("SELECT r.id,r.handoff_id,r.author,r.content,r.source_ids FROM context_handoff_snapshot_revisions s JOIN context_handoff_revisions r ON r.id=s.revision_id JOIN context_handoffs h ON h.id=r.handoff_id WHERE s.event_id=? AND (? IS NULL OR r.id=?) AND (h.scope_kind <> 'space' OR h.scope_id=(SELECT MIN(f.space_id) FROM space_files f WHERE (f.mission_id=? AND ? IS NOT NULL) OR (f.conversation_id=? AND ? IS NULL) HAVING count(DISTINCT f.space_id)=1)) ORDER BY r.rowid DESC LIMIT 21 OFFSET ?")
        .bind(&event).bind(&revision).bind(&revision).bind(&mission).bind(&mission).bind(&chat).bind(&mission).bind(if revision.is_some() { 0 } else { offset as i64 }).fetch_all(pool).await?;
    if revision.is_some() && rows.is_empty() {
        return Err(AppError::NotFound("handoff revision".into()));
    }
    let has_more = rows.len() > PAGE;
    let mut notes = Vec::new();
    for row in rows.into_iter().take(PAGE) {
        let content: String = row.get("content");
        let mut sources = Vec::new();
        let trusted = trusted_chat(pool, ctx).await?;
        let ids: Vec<String> = serde_json::from_str(&row.get::<String, _>("source_ids"))
            .map_err(|e| AppError::Agent(e.to_string()))?;
        for id in ids {
            if owns_source(pool, &id, trusted.as_deref()).await?
                || can_read_granted_source(pool, ctx, &id).await?
            {
                sources.push(format!("rushdino://source/{id}"));
            }
        }
        notes.push(HandoffNote {
            handoff_id: row.get("handoff_id"),
            revision: row.get("id"),
            author: row.get("author"),
            content: if revision.is_some() {
                content
            } else {
                content.chars().take(512).collect()
            },
            sources,
        });
    }
    Ok(NotesPage {
        notes,
        next_offset: has_more.then_some(offset + PAGE as u64),
    })
}

/// Whether `source` is a ready Context Hub source of chat `chat`.
async fn owns_source(pool: &SqlitePool, source: &str, chat: Option<&str>) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM context_hub_sources WHERE id=? AND ready=1 AND conversation_id=?)",
    )
    .bind(source)
    .bind(chat)
    .fetch_one(pool)
    .await?)
}
