use crate::{knowledge, AppState};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};
/// Capture a batch of pre-existing documents. A restart resumes at the last committed path.
/// Repeating a completed scan also finds external edits or insertions before the previous cursor.
pub(crate) async fn reindex(state: &AppState, space: String) -> Result<Value> {
    let pool = state.pool();
    let store = state.space_store();
    let tree = store.tree(&space).await?;
    if tree["truncated"] == true {
        return Err(rushdino_common::AppError::Validation(
            "Index exceeds the Space tree limit".into(),
        ));
    }
    sqlx::query("INSERT OR IGNORE INTO knowledge_index_progress(space_id) VALUES (?)")
        .bind(&space)
        .execute(pool.as_ref())
        .await?;
    let (after, generation): (String, i64) = sqlx::query_as(
        "SELECT after_path,generation FROM knowledge_index_progress WHERE space_id=?",
    )
    .bind(&space)
    .fetch_one(pool.as_ref())
    .await?;
    let mut paths: Vec<_> = tree["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["path"].as_str())
        .filter(|p| p.ends_with(".md") && *p > after.as_str())
        .collect();
    paths.sort_unstable();
    let complete = paths.len() <= 64;
    paths.truncate(64);
    let mut captured = 0;
    for path in &paths {
        match knowledge::open(&store, &pool, &space, path, None).await {
            Ok(_) => captured += 1,
            Err(
                rushdino_common::AppError::Validation(_) | rushdino_common::AppError::NotFound(_),
            ) => {}
            Err(e) => return Err(e),
        }
    }
    let cursor = if complete {
        ""
    } else {
        paths.last().copied().unwrap_or_default()
    };
    let changed=sqlx::query("UPDATE knowledge_index_progress SET after_path=?,generation=generation+? WHERE space_id=? AND after_path=? AND generation=?")
        .bind(cursor).bind(i64::from(complete)).bind(&space).bind(&after).bind(generation).execute(pool.as_ref()).await?.rows_affected();
    if changed == 0 {
        return Err(rushdino_common::AppError::Conflict(
            "Another index batch advanced the checkpoint".into(),
        ));
    }
    Ok(
        json!({"complete":complete,"captured":captured,"examined":paths.len(),"afterPath":cursor,"generation":generation+i64::from(complete)}),
    )
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    path: String,
    revision: String,
}
pub(crate) async fn verify(state: &AppState, space: String, req: ReviewRequest) -> Result<Value> {
    let pool = state.pool();
    let store = state.space_store();
    let page = knowledge::open(&store, &pool, &space, &req.path, Some(&req.revision)).await?;
    sqlx::query("INSERT OR IGNORE INTO knowledge_reviews(space_id,path,revision,verified_by) VALUES(?,?,?,(SELECT operator_id FROM operator WHERE singleton=1))")
        .bind(&space).bind(&page.path).bind(&page.revision).execute(pool.as_ref()).await?;
    Ok(json!(
        knowledge::open(&store, &pool, &space, &page.path, Some(&page.revision)).await?
    ))
}
