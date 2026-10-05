use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use rushdino_agent::{
    learning_review_store::list_learning_reviews, LearningReview, LearningReviewList,
};
use rushdino_common::Result;
use serde::Deserialize;

use crate::state::AppState;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeRequest {}

pub async fn list(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<LearningReviewList>> {
    Ok(Json(
        list_learning_reviews(state.pool().as_ref(), Some(&id)).await?,
    ))
}

pub async fn analyze(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(_request): Json<AnalyzeRequest>,
) -> Result<(StatusCode, Json<LearningReview>)> {
    let config = state.config();
    let identity = serde_json::to_string(&(
        state.runtime_status().effective_profile_id,
        &config.profiles,
    ))
    .map_err(|error| rushdino_common::AppError::Agent(error.to_string()))?;
    let review = state
        .engine()?
        .analyze_learning(Some(&id), &identity)
        .await?;
    Ok((StatusCode::CREATED, Json(review)))
}

pub async fn list_system(State(state): State<AppState>) -> Result<Json<LearningReviewList>> {
    Ok(Json(
        list_learning_reviews(state.pool().as_ref(), None).await?,
    ))
}

pub async fn analyze_system(
    State(state): State<AppState>,
    Json(_request): Json<AnalyzeRequest>,
) -> Result<(StatusCode, Json<LearningReview>)> {
    let config = state.config();
    let identity = serde_json::to_string(&(
        state.runtime_status().effective_profile_id,
        &config.profiles,
    ))
    .map_err(|error| rushdino_common::AppError::Agent(error.to_string()))?;
    Ok((
        StatusCode::CREATED,
        Json(state.engine()?.analyze_learning(None, &identity).await?),
    ))
}

pub async fn lessons(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    Ok(Json(
        serde_json::json!({"items": rushdino_agent::learning_lessons::list(state.pool().as_ref()).await?}),
    ))
}
pub async fn approve_lesson(
    State(state): State<AppState>,
    Json(request): Json<rushdino_agent::learning_lessons::ApproveLesson>,
) -> Result<(
    StatusCode,
    Json<rushdino_agent::learning_lessons::LearningLesson>,
)> {
    Ok((
        StatusCode::CREATED,
        Json(rushdino_agent::learning_lessons::approve(state.pool().as_ref(), request).await?),
    ))
}
pub async fn revoke_lesson(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<rushdino_agent::learning_lessons::LearningLesson>> {
    Ok(Json(
        rushdino_agent::learning_lessons::revoke(state.pool().as_ref(), &id).await?,
    ))
}
