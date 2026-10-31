pub mod agent_progress;
mod agent_runtime_view;
pub mod agent_team;
pub mod agent_tools;
mod agent_view;
pub mod agents;
pub mod background_processes;
pub mod background_runs;
pub mod chat;
pub mod config;
pub mod conversations;
pub mod cron;
pub mod dictation;
pub mod dreams;
pub mod environments;
pub mod epoch_retention;
pub mod epochs;
pub mod experiments;
pub mod graph;
pub mod health;
pub mod images;
pub mod input_requests;
pub mod kill_switch;
pub mod library;
pub mod logs;
pub mod mcp;
pub mod metrics;
pub mod metrics_bottlenecks;
pub mod metrics_cache;
pub mod metrics_compare;
pub mod metrics_prompt_cache;
pub mod metrics_services;
pub mod metrics_subscriptions;
pub mod metrics_tool_activity;
pub mod metrics_tool_optimization;
pub mod metrics_tool_quality;
pub mod openrouter_oauth;
pub mod panels;
pub mod pinned_instructions;
pub mod projects;
pub mod promotions;
pub mod providers;
pub mod runs;
pub mod sessions;
pub mod skills;
pub mod soul_memory;
pub mod specs;
pub mod studios;
pub mod suites;
pub mod system;
pub mod team_activity;
pub mod traces;
pub mod trial_results;
pub mod trials;
pub mod version;

/// The agent a `rushdino` CLI call comes from, read from its caller header (ADR 0045); none for
/// the operator or a malformed header.
pub(crate) fn caller(headers: &axum::http::HeaderMap) -> Option<rushdino_agent::caller::Caller> {
    headers
        .get(rushdino_agent::caller::CALLER_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(rushdino_agent::caller::Caller::decode)
}
