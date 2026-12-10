//! Operator review of Dreaming's Space Knowledge proposals.
use rushdino_agent::dreaming::promotion::{self, Promotion};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use crate::state::AppState;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RejectRequest {
    reason: String,
}

pub(crate) async fn list(state: &AppState) -> Result<Value> {
    let pool = state.pool();
    let items = promotion::list(pool.as_ref()).await?;
    let mut views = Vec::with_capacity(items.len());
    for item in items {
        let rows = sqlx::query("SELECT o.id,o.content,o.provenance,o.kind,o.created_at FROM shareable_observations o JOIN json_each(?1) e ON e.value=o.id ORDER BY e.key")
            .bind(&item.evidence_json).fetch_all(pool.as_ref()).await?;
        let evidence: Vec<Value> = rows.into_iter().map(|r| json!({
            "id": r.get::<String,_>("id"), "content": r.get::<String,_>("content"),
            "provenance": r.get::<String,_>("provenance"), "kind": r.get::<String,_>("kind"),
            "createdAt": r.get::<String,_>("created_at")
        })).collect();
        let mut view = serde_json::to_value(item)
            .map_err(|e| rushdino_common::AppError::Agent(e.to_string()))?;
        view["evidence"] = json!(evidence);
        views.push(view);
    }
    Ok(json!({"promotions": views}))
}

pub(crate) async fn reject(
    state: &AppState,
    id: String,
    request: RejectRequest,
) -> Result<Promotion> {
    promotion::reject(state.pool().as_ref(), &id, &request.reason).await
}

pub(crate) async fn apply(state: &AppState, id: String) -> Result<Promotion> {
    let pool = state.pool();
    let item = promotion::ensure_pending(pool.as_ref(), &id).await?;
    if item.status == "applied" {
        return Ok(item);
    }
    // Stable filename and bytes allow a crash after the file write to be retried safely.
    let path = format!("knowledge-promotion-{}.md", item.id);
    let content = format!("---\ntype: note\ntitle: Promoted Memory\nstatus: active\n---\n\n{}\n\n<!-- Memory: {}; evidence: {} -->\n", item.text, item.record_id, item.evidence_json);
    let store = state.space_store();
    let (_, revision) = store
        .write_cas(&item.space_id, &path, content.clone(), None, "operator")
        .await?;
    let page =
        crate::knowledge::snapshot_staged(&store, pool.as_ref(), &item.space_id, &path).await?;
    if page.revision != revision || page.content != content {
        return Err(rushdino_common::AppError::Conflict(
            "Knowledge page changed during promotion".into(),
        ));
    }
    promotion::finalize(pool.as_ref(), &id, &path, &revision).await
}

pub(crate) async fn undo(
    state: &AppState,
    id: String,
    request: RejectRequest,
) -> Result<Promotion> {
    promotion::undo(state.pool().as_ref(), &id, &request.reason).await
}
