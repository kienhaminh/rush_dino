//! Health, host metadata, capabilities, version, and dictation status endpoints.
use axum::{Json, extract::State};
use serde_json::{Value, json};

use crate::state::AppState;

pub(crate) use crate::constants::{API_LEVEL, API_VERSION, MIN_CLIENT_API_VERSION};

pub(crate) async fn healthz(State(state): State<AppState>) -> Json<Value> {
    let status = state.providers.status();
    Json(json!({
        "status": "ok",
        "service": "rushdino",
        "server_name": host_name(),
        "api_version": API_VERSION,
        "min_client_api_version": MIN_CLIENT_API_VERSION,
        "api_level": API_LEVEL,
        "version": env!("CARGO_PKG_VERSION"),
        "chat_ready": status.chat_ready,
        "connection_required": !status.chat_ready,
        "uptime_secs": state.start_time.elapsed().as_secs(),
        "provider": status.provider_label.as_deref().unwrap_or("unavailable"),
        "effective_profile_id": status.profile_id,
        "runtime_unavailable_error": status.runtime_error,
    }))
}

pub(crate) async fn summary() -> Json<Value> {
    Json(json!({
        "host": {
            "name": host_name(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "version": env!("CARGO_PKG_VERSION"),
            "platform": null,
        }
    }))
}

pub(crate) async fn capabilities(State(state): State<AppState>) -> Json<Value> {
    let status = state.providers.status();
    Json(json!({
        "activeProvider": status.provider_label,
        "effectiveProfileId": status.profile_id,
        "localClis": [],
    }))
}

pub(crate) async fn version() -> Json<Value> {
    Json(json!({
        "currentVersion": env!("CARGO_PKG_VERSION"),
        "installSupported": false,
        "managedService": false,
        "mode": "off",
        "effectiveMode": "off",
        "applyRequested": false,
    }))
}

pub(crate) async fn dictation() -> Json<Value> {
    Json(json!({
        "available": false,
        "realtime": false,
        "record": false,
        "reason": "disabled in minimal server",
    }))
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "local".to_owned())
}
