use super::*;
use rushdino_agent::ToolContext;

pub(super) async fn active(pool: &SqlitePool, space: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT release_id FROM knowledge_active_releases WHERE space_id=?")
            .bind(space)
            .fetch_optional(pool)
            .await?,
    )
}

pub(super) fn changes(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Value {
    let added = new
        .keys()
        .filter(|p| !old.contains_key(*p))
        .collect::<Vec<_>>();
    let updated = new
        .iter()
        .filter_map(|(p, r)| old.get(p).filter(|s| *s != r).map(|_| p))
        .collect::<Vec<_>>();
    let removed = old
        .keys()
        .filter(|p| !new.contains_key(*p))
        .collect::<Vec<_>>();
    json!({"added":added,"updated":updated,"removed":removed})
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Change {
    /// Current release seen by the operator. NULL selects or expects the working catalogue.
    expected: Option<String>,
    release: Option<String>,
}

pub async fn select(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Json(change): Json<Change>,
) -> Result<Json<Value>> {
    state.space_store().get(&space).await?;
    let pool = state.pool();
    if let Some(id) = &change.release {
        let manifest: String =
            sqlx::query_scalar("SELECT manifest FROM knowledge_releases WHERE space_id=? AND id=?")
                .bind(&space)
                .bind(id)
                .fetch_optional(pool.as_ref())
                .await?
                .ok_or_else(|| AppError::NotFound("Knowledge release".into()))?;
        authorize(
            &state,
            &space,
            &serde_json::from_str(&manifest).map_err(invalid)?,
        )
        .await?;
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Option<String> =
        sqlx::query_scalar("SELECT release_id FROM knowledge_active_releases WHERE space_id=?")
            .bind(&space)
            .fetch_optional(&mut *tx)
            .await?;
    if current != change.release {
        if current != change.expected {
            return Err(AppError::Conflict("The active release has changed".into()));
        }
        if let Some(id) = &change.release {
            sqlx::query("INSERT INTO knowledge_active_releases(space_id,release_id) VALUES (?,?) ON CONFLICT(space_id) DO UPDATE SET release_id=excluded.release_id")
                .bind(&space).bind(id).execute(&mut *tx).await?;
        } else {
            sqlx::query("DELETE FROM knowledge_active_releases WHERE space_id=?")
                .bind(&space)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(Json(json!({"active":change.release})))
}

/// Runtime admission freezes the selection for the actual wake. The inbox mapping
/// lets tools use their tracked run ID to address that same durable event.
pub(crate) async fn for_tool(
    pool: &SqlitePool,
    space: &str,
    ctx: &ToolContext,
) -> Result<Option<(String, BTreeMap<String, String>)>> {
    let frozen: Option<Option<String>>=sqlx::query_scalar("SELECT t.release_id FROM knowledge_turn_releases t
        WHERE t.space_id=?1 AND (t.event_id=?2 OR t.event_id=(SELECT event_id FROM context_handoff_run_events WHERE run_id=?2))")
        .bind(space).bind(ctx.run_id.as_deref()).fetch_optional(pool).await?;
    let release = match frozen {
        Some(id) => id,
        None => active(pool, space).await?,
    };
    let Some(id) = release else { return Ok(None) };
    let metadata: String =
        sqlx::query_scalar("SELECT manifest FROM knowledge_releases WHERE space_id=? AND id=?")
            .bind(space)
            .bind(&id)
            .fetch_one(pool)
            .await?;
    let manifest: Manifest = serde_json::from_str(&metadata).map_err(invalid)?;
    Ok(Some((id, manifest.pages)))
}
