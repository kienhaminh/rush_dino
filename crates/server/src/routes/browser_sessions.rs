//! Launch tokens for the web workspace (ADR 0063); the rules live in `request_auth`.
use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

/// `POST /api/web/launch-tokens`: a one-time token `rushdino open` puts in the workspace URL.
pub async fn issue(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(json!({
        "token": state.browser_sessions.issue_launch_token(),
        "expiresInSecs": rushdino_security::browser_session::LAUNCH_TOKEN_TTL.as_secs(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedeemRequest {
    token: String,
}

/// `POST /api/web/launch-tokens/redeem`: spends a token for the loopback dev gateway, which then
/// keeps a browser session of its own.
pub async fn redeem(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<RedeemRequest>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    if !state.browser_sessions.redeem_launch_token(&request.token) {
        return Err(PilotApiError::new(
            StatusCode::UNAUTHORIZED,
            "launch_token_invalid",
            "The launch token is unknown, already used or expired.",
        ));
    }
    Ok(Json(json!({"redeemed": true})))
}
