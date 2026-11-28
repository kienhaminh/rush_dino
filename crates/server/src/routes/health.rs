use axum::{extract::State, Json};
use serde_json::json;

use crate::provider_runtime::provider_kind_label;
use crate::state::AppState;

pub async fn healthz(State(state): State<AppState>) -> Json<serde_json::Value> {
    let runtime = state.runtime_status();
    let sandbox = state.runtime.sandbox();
    Json(json!({
        "status": "ok",
        "automatic_updates_supported": std::env::var("RUSHDINO_UPDATES_INSTALLABLE").is_ok_and(|v| v=="1"),
        "managed_service": std::env::var("RUSHDINO_MANAGED_SERVICE").is_ok_and(|v| v=="1"),
        "version": env!("CARGO_PKG_VERSION"),
        "maintenance": crate::update_maintenance::maintenance(&state),
        "chat_ready": runtime.chat_ready,
        "connection_required": !runtime.chat_ready,
        "uptime_secs": state.start_time.elapsed().as_secs(),
        "provider": runtime
            .effective_provider_kind
            .as_ref()
            .map(provider_kind_label)
            .map(str::to_owned)
            .unwrap_or_else(|| "unavailable".to_owned()),
        "effective_profile_id": runtime.effective_profile_id,
        "runtime_unavailable_error": runtime.unavailable_error,
        "shell_sandbox": sandbox && rushdino_agent::seatbelt::shell_fence().is_some(),
        "shell_fence": if sandbox { rushdino_agent::seatbelt::shell_fence_label() } else { "off" },
    }))
}
