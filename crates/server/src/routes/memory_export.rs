//! `GET /api/memory/export`: one Memory scope as Markdown (docs/features/memory.md, One store).

use axum::{
    extract::{Query, State},
    http::header,
    response::IntoResponse,
};
use serde::Deserialize;

use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    pub scope: Option<String>,
}

pub async fn export(
    State(state): State<AppState>,
    Query(query): Query<ExportQuery>,
) -> Result<impl IntoResponse> {
    let scope = query
        .scope
        .unwrap_or_else(|| rushdino_agent::memory_scope::GENERAL.to_owned());
    let markdown =
        rushdino_agent::memory_scope::export_markdown(state.pool().as_ref(), &scope).await?;
    Ok((
        [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        markdown,
    ))
}
