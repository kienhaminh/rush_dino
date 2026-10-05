//! Server integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod agent_conversation_epochs;
mod agent_team;
#[cfg(target_os = "macos")]
mod antigravity_images;
mod avatar_anatomy;
mod background_actions;
mod background_learning;
mod background_scope;
mod bash_sandbox;
mod benchmark_suites;
mod brain;
mod bundled_skills;
mod channel_metrics;
#[cfg(target_os = "macos")]
mod codex_images;
mod coding_agent_runs;
mod coding_agents;
mod compaction_e2e;
mod cron_reconcile;
mod dangerous_commands;
mod delegate_failures;
mod delegation_epochs;
#[cfg(target_os = "macos")]
mod dictation;
mod epoch_diff;
mod epoch_retention;
mod experiment_stop;
mod experiment_trials;
mod experiment_variants;
mod jev_memory;
mod jev_shell;
mod kill_switch;
mod loop_stall;
mod mcp_rediscovery;
mod mcp_tool_failures;
mod mcp_tools_epoch;
mod metrics;
mod metrics_bottlenecks;
mod metrics_compare;
mod model_routing;
mod model_switch_context;
mod model_tiers;
mod openrouter;
mod pause_deadline;
mod per_run_models;
mod plan_run_admission_epoch;
mod project_caps;
mod project_discovery;
mod project_learning;
mod project_library;
mod project_library_uploads;
mod project_pins;
mod project_plan_specs;
mod project_pm;
mod project_spec_retirement;
mod project_specs;
mod projects;
mod prompt_cache_metrics;
mod prompt_caching_e2e;
mod prompt_epochs;
mod provider_errors;
mod provider_routes;
mod runtime_clock;
mod service_metrics;
mod shell_unfenced;
mod spend_cap;
mod starter_team;
mod subscription_metrics;
mod system_smoke;
mod team_management;
mod telegram_gateway;
mod telegram_groups;
mod telegram_pairing;
mod tool_call_ids;
mod tool_call_order;
mod tool_discovery;
mod tool_quality;
mod trace_analytics;
mod trace_autonomous;
mod trace_background;
mod trace_cache_control;
mod trace_rollups;
mod traces;
mod trial_results;
mod trial_workspace;
mod usage_cache_metrics;
mod variant_promotion;
mod web_search_failures;
mod ws_chat_overrides;

mod system_learning;
mod telegram_feedback;
