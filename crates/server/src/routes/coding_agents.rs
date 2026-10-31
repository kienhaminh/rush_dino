use std::sync::Arc;

use axum::{extract::State, http::HeaderMap, Extension, Json};
use rushdino_agent::coding_sessions::{CodingSessionRequest, CodingSessionResult};
use rushdino_common::Result;

use crate::coding_agents::{CodingAgentProbe, CodingAgentStatus};
use crate::state::AppState;

/// `GET /api/coding-agents`: coding-agent CLIs found on this machine.
/// An `Extension<Arc<CodingAgentProbe>>` layer overrides where to look.
pub async fn list_coding_agents(
    State(state): State<AppState>,
    probe: Option<Extension<Arc<CodingAgentProbe>>>,
) -> Json<Vec<CodingAgentStatus>> {
    let agents = match probe {
        Some(Extension(probe)) => probe.detect().await,
        None => {
            CodingAgentProbe::from_config(&state.config().coding_agents)
                .detect()
                .await
        }
    };
    Json(agents)
}

/// `POST /api/coding-sessions`: runs one coding session as the calling agent, or as Main in the
/// desktop chat for the operator, and answers when it ends (`rushdino session code`).
pub async fn run_coding_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<CodingSessionRequest>,
) -> Result<Json<CodingSessionResult>> {
    let caller = super::caller(&headers);
    Ok(Json(
        state.engine()?.run_coding_session(request, caller).await?,
    ))
}
