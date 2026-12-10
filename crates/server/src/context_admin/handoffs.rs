//! Operator-authorized silent handoffs. Routes are protected by the server's operator auth.
use crate::AppState;
use rushdino_agent::context_handoff::{self, WriteNote};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HandoffRequest {
    #[serde(flatten)]
    pub note: WriteNote,
    /// Destination chat used to verify scope and source grants.
    pub target_conversation: String,
}

pub(crate) async fn write(state: &AppState, request: HandoffRequest) -> Result<Value> {
    let pool = state.pool();
    let note = request.note;
    if note.operation_id.trim().is_empty()
        || note.operation_id.len() > 160
        || note.content.trim().is_empty()
        || note.content.len() > 8000
        || note.source_ids.len() > 32
    {
        return Err(AppError::Validation(
            "invalid handoff operation, content, or sources".into(),
        ));
    }
    if state
        .engine()?
        .get_agent_template(&note.recipient)
        .is_none()
    {
        return Err(AppError::Validation("unknown recipient".into()));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?)")
        .bind(&request.target_conversation)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound("target conversation".into()));
    }
    let valid_scope =
        match note.scope_kind.as_str() {
            "chat" => note.scope_id == request.target_conversation,
            "mission" => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_files WHERE conversation_id=? AND mission_id=?)",
            )
            .bind(&request.target_conversation)
            .bind(&note.scope_id)
            .fetch_one(pool.as_ref())
            .await?,
            "space" => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_files WHERE conversation_id=? AND space_id=?)",
            )
            .bind(&request.target_conversation)
            .bind(&note.scope_id)
            .fetch_one(pool.as_ref())
            .await?,
            _ => false,
        };
    if !valid_scope {
        return Err(AppError::Validation(
            "target conversation is outside handoff scope".into(),
        ));
    }
    let revision = if let Some(revision) =
        context_handoff::replay(pool.as_ref(), "operator", &note).await?
    {
        revision
    } else {
        for source in &note.source_ids {
            let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_hub_sources s WHERE s.id=? AND s.ready=1 AND (s.conversation_id=? OR EXISTS(SELECT 1 FROM context_handoff_source_grants g WHERE g.source_id=s.id AND g.recipient_agent=? AND g.target_conversation=? AND g.revoked_at IS NULL)))")
            .bind(source).bind(&request.target_conversation).bind(&note.recipient).bind(&request.target_conversation).fetch_one(pool.as_ref()).await?;
            if !allowed {
                return Err(AppError::NotFound("context hub source".into()));
            }
        }
        context_handoff::write(pool.as_ref(), "operator", &note).await?
    };
    let id: String =
        sqlx::query_scalar("SELECT handoff_id FROM context_handoff_revisions WHERE id=?")
            .bind(&revision)
            .fetch_one(pool.as_ref())
            .await?;
    Ok(json!({"handoff_id":id,"revision":revision}))
}

pub(crate) async fn history(state: &AppState, id: String) -> Result<Value> {
    let pool = state.pool();
    let rows = sqlx::query("SELECT h.recipient,h.scope_kind,h.scope_id,h.head_revision,r.id,r.parent_revision,r.author,r.content,r.source_ids,r.created_at FROM context_handoffs h JOIN context_handoff_revisions r ON r.handoff_id=h.id WHERE h.id=? ORDER BY r.rowid")
        .bind(&id).fetch_all(pool.as_ref()).await?;
    if rows.is_empty() {
        return Err(AppError::NotFound("handoff".into()));
    }
    let history: Vec<Value> = rows.iter().map(|row| json!({"revision":row.get::<String,_>("id"),"parent_revision":row.get::<Option<String>,_>("parent_revision"),"author":row.get::<String,_>("author"),"content":row.get::<String,_>("content"),"source_ids":serde_json::from_str::<Value>(&row.get::<String,_>("source_ids")).unwrap_or_default(),"created_at":row.get::<String,_>("created_at")})).collect();
    let first = &rows[0];
    Ok(
        json!({"handoff_id":id,"recipient":first.get::<String,_>("recipient"),"scope_kind":first.get::<String,_>("scope_kind"),"scope_id":first.get::<String,_>("scope_id"),"head_revision":first.get::<String,_>("head_revision"),"history":history}),
    )
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListHandoffsQuery {
    space_id: String,
}

/// Operator view of notes scoped to this Space or one of its file conversations/missions.
pub(crate) async fn list(state: &AppState, query: ListHandoffsQuery) -> Result<Value> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spaces WHERE id=?)")
        .bind(&query.space_id)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound("Space".into()));
    }
    let rows = sqlx::query("SELECT h.id,h.recipient,h.scope_kind,h.scope_id,r.id AS revision,r.author,r.content FROM context_handoffs h JOIN context_handoff_revisions r ON r.id=h.head_revision WHERE (h.scope_kind='space' AND h.scope_id=?) OR (h.scope_kind='mission' AND h.scope_id IN (SELECT mission_id FROM space_files WHERE space_id=?)) OR (h.scope_kind='chat' AND h.scope_id IN (SELECT conversation_id FROM space_files WHERE space_id=?)) ORDER BY h.id")
        .bind(&query.space_id).bind(&query.space_id).bind(&query.space_id).fetch_all(pool.as_ref()).await?;
    let items: Vec<Value> = rows.iter().map(|row| json!({"id":row.get::<String,_>("id"),"recipient":row.get::<String,_>("recipient"),"author":row.get::<String,_>("author"),"content":row.get::<String,_>("content"),"revision":row.get::<String,_>("revision"),"scopeKind":row.get::<String,_>("scope_kind"),"scopeId":row.get::<String,_>("scope_id")})).collect();
    Ok(json!({"items":items}))
}
