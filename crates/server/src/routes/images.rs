//! `POST /api/images`: generates one image as the calling agent, or for the operator
//! (`rushdino image generate`).
use axum::{extract::State, Json};
use rushdino_agent::images::{GeneratedImage, ImageRequest};
use rushdino_common::Result;

use crate::state::AppState;

pub async fn generate_image(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<ImageRequest>,
) -> Result<Json<GeneratedImage>> {
    let caller = agent.caller();
    Ok(Json(state.engine()?.generate_image(request, caller).await?))
}
