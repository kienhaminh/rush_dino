use crate::{
    context_hub::{self, Source, StartRequest},
    AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::header,
    Json,
};

pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartRequest>,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(context_hub::start(&state.pool(), request).await?))
}
pub async fn write_piece(
    State(state): State<AppState>,
    Path((id, offset)): Path<(String, u64)>,
    body: Bytes,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(
        context_hub::write_piece(&state.pool(), &id, offset, &body).await?,
    ))
}
pub async fn finish(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(context_hub::finish(&state.pool(), &id).await?))
}
pub async fn metadata(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(context_hub::metadata(&state.pool(), &id).await?))
}
pub async fn read_piece(
    State(state): State<AppState>,
    Path((id, offset)): Path<(String, u64)>,
) -> rushdino_common::Result<([(header::HeaderName, &'static str); 1], Vec<u8>)> {
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        context_hub::read_piece(&state.pool(), &id, offset).await?,
    ))
}

pub async fn status(
    State(state): State<AppState>,
) -> rushdino_common::Result<Json<serde_json::Value>> {
    Ok(Json(crate::context_admin::status::status(&state).await?))
}
