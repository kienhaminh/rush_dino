use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use rushdino_common::Result;
use rushdino_providers::types::ThinkingLevel;

use crate::attention_service::{self, AttentionResponse};
use crate::provider_runtime::provider_kind_label;
use crate::state::AppState;
use crate::system_diagnostics::{self, DoctorReportResponse, SystemSummaryResponse};

/// `GET /api/attention` — unified inbox of questions, paused bots, active blockers/reviews,
/// failed recurring routines, and spend-budget alerts.
pub async fn get_attention(State(state): State<AppState>) -> Result<Json<AttentionResponse>> {
    Ok(Json(attention_service::collect_attention(&state).await?))
}

/// `GET /api/mcp/status` — live connection status for all configured MCP servers.
pub async fn get_mcp_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let statuses = state.mcp_manager.status_snapshot();
    Json(serde_json::to_value(statuses).unwrap_or_default())
}

pub async fn get_host_metrics(
    State(state): State<AppState>,
) -> Result<Json<crate::host_metrics::HostMetricsResponse>> {
    Ok(Json(state.host_metrics.sample().await?))
}

pub async fn get_system_summary(
    State(state): State<AppState>,
) -> Result<Json<SystemSummaryResponse>> {
    Ok(Json(system_diagnostics::system_summary(&state).await?))
}

pub async fn get_doctor_report(
    State(state): State<AppState>,
) -> Result<Json<DoctorReportResponse>> {
    Ok(Json(system_diagnostics::doctor_report(&state)))
}

#[derive(Debug, Deserialize)]
pub struct PatchThinkingLevelRequest {
    pub level: ThinkingLevel,
}

#[derive(Debug, Serialize)]
pub struct PatchThinkingLevelResponse {
    pub level: ThinkingLevel,
}

pub async fn patch_thinking_level(
    State(state): State<crate::state::AppState>,
    axum::Json(body): axum::Json<PatchThinkingLevelRequest>,
) -> Result<axum::Json<PatchThinkingLevelResponse>> {
    let level = crate::config_service::set_thinking_level(&state, body.level).await?;
    Ok(axum::Json(PatchThinkingLevelResponse { level }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPromptResponse {
    pub content: String,
    pub token_estimate: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredToolItem {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredToolsResponse {
    pub tools: Vec<RegisteredToolItem>,
}

pub async fn get_system_prompt(
    State(state): State<AppState>,
) -> Result<Json<SystemPromptResponse>> {
    let engine = state.runtime.engine()?;
    let skills = engine
        .skill_manager()
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| rushdino_agent::system_prompt::SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect();
    let main_bot = engine.agent_manager().get_main();
    let agents = engine.list_agent_templates();
    let msg = rushdino_agent::engine_bootstrap::system_message(
        engine.config(),
        engine.home_dir(),
        skills,
        engine.session_ctx(),
        Some(&main_bot),
        &agents,
    );
    let content = msg.content.clone();
    let token_estimate = content.len() / 4;
    Ok(Json(SystemPromptResponse {
        content,
        token_estimate,
    }))
}

pub async fn get_registered_tools(
    State(state): State<AppState>,
) -> Result<Json<RegisteredToolsResponse>> {
    let engine = state.runtime.engine()?;
    let mut tools: Vec<RegisteredToolItem> = engine
        .tool_registry()
        .definitions()
        .into_iter()
        .map(|def| RegisteredToolItem {
            name: def.name,
            description: def.description,
        })
        .collect();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(RegisteredToolsResponse { tools }))
}

pub async fn get_capabilities(
    State(state): State<AppState>,
) -> Result<Json<crate::capabilities_service::SystemCapabilitiesResponse>> {
    let runtime = state.runtime_status();
    let config = state.config();
    let credentials = state.config_store().load_credentials_cached()?;
    Ok(Json(
        crate::capabilities_service::build_capabilities_response_cached(
            config.as_ref(),
            credentials.as_ref(),
            state.runtime.local_cli_cache(),
            runtime.effective_profile_id.as_deref(),
            runtime.effective_provider_kind.as_ref(),
        ),
    ))
}

pub async fn healthz(
    State(state): State<AppState>,
    anonymous_remote: Option<axum::Extension<crate::request_auth::AnonymousHealthCheck>>,
) -> Json<serde_json::Value> {
    if anonymous_remote.is_some() {
        // Another computer that has not signed learns only what a desktop checks before it
        // connects.
        return Json(serde_json::json!({
            "status": "ok",
            "service": "rushdino",
            "server_name": crate::devices::server_display_name(),
            "api_version": crate::devices::API_VERSION,
            "min_client_api_version": crate::devices::MIN_CLIENT_API_VERSION,
        }));
    }
    let runtime = state.runtime_status();
    Json(serde_json::json!({
        "status": "ok",
        "service": "rushdino",
        "server_name": crate::devices::server_display_name(),
        "api_version": crate::devices::API_VERSION,
        "min_client_api_version": crate::devices::MIN_CLIENT_API_VERSION,
        "schema_version": rushdino_common::db::latest_schema_version(),
        "state_format": crate::state_transfer::FORMAT,
        "state_fast_move": true,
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
    }))
}
