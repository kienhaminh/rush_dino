use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_common::Result;

use crate::{
    metrics_service::prompt_cache::{self, PromptCacheQuery, PromptCacheReport},
    state::AppState,
};

pub async fn get_prompt_cache(
    State(state): State<AppState>,
    Query(query): Query<PromptCacheQuery>,
) -> Result<Json<PromptCacheReport>> {
    Ok(Json(prompt_cache::collect_prompt_cache(&state, query).await?))
}
