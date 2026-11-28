use axum::{extract::State, Json};
use rushdino_common::Result;

use crate::{
    capabilities_service::{build_capabilities_response, SystemCapabilitiesResponse},
    state::AppState,
};

pub async fn get_capabilities(
    State(state): State<AppState>,
) -> Result<Json<SystemCapabilitiesResponse>> {
    let runtime = state.runtime_status();
    build_capabilities_response(
        &state.config_path,
        &state.credentials_path,
        runtime.effective_profile_id.as_deref(),
        runtime.effective_provider_kind.as_ref(),
    )
    .map(Json)
}
