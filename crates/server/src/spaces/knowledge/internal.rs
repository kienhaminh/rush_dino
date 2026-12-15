use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;

// These entries are intentionally not exposed through the file, sharing, or release APIs.
// Each query joins the live eligibility view, so edits, scope changes, private evidence and
// rejections revoke access without deleting history.
pub(crate) async fn search(
    pool: &SqlitePool,
    space: &str,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<Value>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT e.promotion_id,e.text,e.base_version FROM dream_internal_knowledge i \
         JOIN dream_eligible_internal_knowledge e ON e.promotion_id=i.promotion_id \
         WHERE e.space_id=?1 AND instr(lower(e.text),lower(?2))>0 ORDER BY i.indexed_at DESC,e.promotion_id LIMIT ?3")
        .bind(space).bind(query.unwrap_or("").trim()).bind(limit as i64).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|(id, text, version)| {
            json!({
                "spaceId":space,"path":format!("@dream-memory/{id}"),"title":"Space Memory",
                "type":"memory","status":"active","revision":version.to_string(),
                "snippet":text.chars().take(240).collect::<String>(),"content":"","internal":true
            })
        })
        .collect())
}

pub(crate) async fn open(
    pool: &SqlitePool,
    space: &str,
    id: &str,
    revision: Option<&str>,
) -> Result<Value> {
    let row: Option<(String, i64, String, String)> = sqlx::query_as(
        "SELECT e.text,e.base_version,e.record_id,e.evidence_json FROM dream_internal_knowledge i \
         JOIN dream_eligible_internal_knowledge e ON e.promotion_id=i.promotion_id \
         WHERE e.space_id=?1 AND e.promotion_id=?2",
    )
    .bind(space)
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let (text, version, record, evidence) =
        row.ok_or_else(|| AppError::NotFound("Knowledge page".into()))?;
    if revision.is_some_and(|requested| requested != version.to_string()) {
        return Err(AppError::NotFound("Knowledge revision".into()));
    }
    let evidence: Value =
        serde_json::from_str(&evidence).map_err(|error| AppError::Agent(error.to_string()))?;
    Ok(
        json!({"spaceId":space,"path":format!("@dream-memory/{id}"),"title":"Space Memory",
        "type":"memory","status":"active","revision":version.to_string(),"content":text,
        "memoryId":record,"evidence":evidence,"internal":true}),
    )
}
