//! Fixture-only control of Dreaming; never mounted by the production executable.
use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::AppError;
use rushdino_server::AppState;
use serde_json::{json, Value};

pub fn mount(app: Router, state: AppState) -> Router {
    app.merge(
        Router::new()
            .route("/__test/dreams", post(run))
            .with_state(state),
    )
}

async fn run(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    let run = rushdino_server::run_dream_for_tests(&state).await?;
    Ok(Json(json!({ "run": run })))
}
