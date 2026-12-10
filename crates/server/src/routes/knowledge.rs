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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShareRequest {
    pub space_id: String,
    pub path: String,
    pub revision: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnshareQuery {
    pub space_id: String,
    pub path: String,
}

pub async fn list_shared(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>> {
    let items = knowledge::shared(
        &state.space_store(),
        &state.pool(),
        query.query.as_deref(),
        usize::MAX,
    )
    .await?;
    Ok(Json(json!({"items": items})))
}
pub async fn share(
    State(state): State<AppState>,
    Json(payload): Json<ShareRequest>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        knowledge::share(
            &state.space_store(),
            &state.pool(),
            &payload.space_id,
            &payload.path,
            &payload.revision
        )
        .await?
    )))
}
pub async fn unshare(
    State(state): State<AppState>,
    Query(query): Query<UnshareQuery>,
) -> Result<Json<Value>> {
    state.space_store().get(&query.space_id).await?;
    knowledge::unshare(&state.pool(), &query.space_id, &query.path).await?;
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveRequest {
    pub path: String,
    pub content: String,
    pub expected_revision: Option<String>,
}

pub async fn save(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SaveRequest>,
) -> Result<Json<Value>> {
    let store = state.space_store();
    let pool = state.pool();
    let page = knowledge::save(
        &store,
        &pool,
        &id,
        &payload.path,
        payload.content,
        payload.expected_revision.as_deref(),
    )
    .await?;
    Ok(Json(json!(page)))
}

pub use crate::context_admin::index::ReviewRequest;

pub async fn reindex(
    State(state): State<AppState>,
    Path(space): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::index::reindex(&state, space).await?,
    ))
}

pub async fn verify(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Json(req): Json<ReviewRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        crate::context_admin::index::verify(&state, space, req).await?,
    ))
}
