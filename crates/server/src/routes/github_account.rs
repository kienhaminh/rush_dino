//! The GitHub account this server acts as: the one signed in on its machine (the GitHub CLI's),
//! for the pull requests of tasks and GitHub's connector. Signing in runs the CLI's own sign-in,
//! which shows a one-time code to enter on GitHub; no token reaches the desktop.
use axum::{extract::State, Json};
use rushdino_common::Result;
use serde_json::{json, Value};

use crate::{routes::common::EmptyBody, state::AppState};

pub async fn account(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.github.account().await))
}

pub async fn sign_in(
    State(state): State<AppState>,
    Json(_): Json<EmptyBody>,
) -> Result<Json<Value>> {
    let after = state.clone();
    let started = state
        .github
        .sign_in(Box::new(move || {
            Box::pin(async move {
                after.mcp_manager.restart_github_account_servers();
                after.github.refresh_soon(after.pool());
            })
        }))
        .await?;
    Ok(Json(json!(started)))
}

pub async fn cancel_sign_in(State(state): State<AppState>) -> Json<Value> {
    state.github.cancel_sign_in();
    Json(json!({ "cancelled": true }))
}
