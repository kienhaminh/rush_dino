pub mod ag_ui;
pub mod agent_progress;
pub mod agent_team;
pub mod agents;
pub mod approval;
pub mod channel_pairing;
pub mod chat;
pub mod config;
pub mod conversations;
pub mod cron;
pub mod dashboard_auth;
pub mod documents;
pub mod files;
pub mod gateway;
pub mod graph;
pub mod guardrail;
pub mod health;
pub mod input_requests;
pub mod kanban;
pub mod logs;
pub mod mcp;
pub mod messages;
pub mod mobile_gateway;
pub mod providers;
pub mod runs;
pub mod sessions;
pub mod skills;
pub mod soul_memory;
pub mod system;
pub mod usage_metrics;
pub mod version;
pub mod workflows;

/// Deny server control-plane paths that could start legacy work while the
/// immutable startup policy reserves execution for the exclusive pilot.
pub(crate) fn ensure_legacy_execution_allowed(
    state: &crate::state::AppState,
) -> rushdino_common::Result<()> {
    rushdino_agent::ensure_legacy_execution_allowed(state.runtime.legacy_execution_blocked())
}
