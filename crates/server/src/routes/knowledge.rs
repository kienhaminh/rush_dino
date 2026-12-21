use crate::{knowledge, state::AppState};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct ListQuery {
    pub query: Option<String>,
}
#[derive(Deserialize)]
pub struct OpenQuery {
    pub path: String,
    pub revision: Option<String>,
}

pub async fn list(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>> {
    let items = knowledge::list(
        &state.space_store(),
        &state.pool(),
        &id,
        query.query.as_deref(),
        usize::MAX,
    )
    .await?;
    Ok(Json(json!({"items": items})))
}
pub async fn open(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<OpenQuery>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        knowledge::open(
            &state.space_store(),
            &state.pool(),
            &id,
            &query.path,
            query.revision.as_deref()
        )
        .await?
    )))
}
