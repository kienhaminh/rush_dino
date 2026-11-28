use axum::{extract::State, Json};
use rushdino_common::Result;

use crate::{
    metrics_service::subscriptions::{self, SubscriptionMetrics},
    state::AppState,
};

pub async fn get_usage(State(state): State<AppState>) -> Result<Json<Vec<SubscriptionMetrics>>> {
    Ok(Json(subscriptions::collect(&state).await?))
}
