use crate::{
    context_sources::{self, Source, StartRequest},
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
    Ok(Json(context_sources::start(&state.pool(), request).await?))
}
pub async fn write_piece(
    State(state): State<AppState>,
    Path((id, offset)): Path<(String, u64)>,
    body: Bytes,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(
        context_sources::write_piece(&state.pool(), &id, offset, &body).await?,
    ))
}
pub async fn finish(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(context_sources::finish(&state.pool(), &id).await?))
}
pub async fn metadata(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> rushdino_common::Result<Json<Source>> {
    Ok(Json(context_sources::metadata(&state.pool(), &id).await?))
}
pub async fn read_piece(
    State(state): State<AppState>,
    Path((id, offset)): Path<(String, u64)>,
) -> rushdino_common::Result<([(header::HeaderName, &'static str); 1], Vec<u8>)> {
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        context_sources::read_piece(&state.pool(), &id, offset).await?,
    ))
}
