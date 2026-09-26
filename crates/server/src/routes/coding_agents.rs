use std::sync::Arc;

use axum::{extract::State, Extension, Json};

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
