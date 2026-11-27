//! Server integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod actor_messaging;
mod agent_team;
#[cfg(target_os = "macos")]
mod antigravity_images;
mod auto_pause;
mod background_actions;
mod background_model_choice;
mod background_scope;
mod bash_sandbox;
mod basic_harness;
mod brain;
mod build_project_fence;
mod build_space;
mod bundled_skills;
mod caller_tokens;
mod capabilities;
mod cli_approval_restart;
#[cfg(target_os = "macos")]
mod codex_images;
mod config_concurrency;
mod conversation_updates;
mod dangerous_commands;
#[cfg(target_os = "macos")]
mod dictation;
mod dreaming_comprehension;
mod dreaming_gather;
mod dreaming_guidance;
mod dreaming_journal;
mod dreaming_maintenance;
mod dreaming_measurement;
mod dreaming_runs;
mod dreaming_skill_proposals;
mod dreaming_upgrade;
mod fresh_home;
mod host_metrics;
mod jev_memory;
mod jev_shell;
mod loop_stall;
mod manual_compaction;
mod mcp_rediscovery;
mod mcp_tool_failures;
mod memory_observations;
mod memory_teammate;
mod metrics;
mod metrics_bottlenecks;
mod metrics_compare;
mod model_choice;
mod model_switch_context;
mod model_tiers;
mod oauth_callback;
mod oauth_refresh;
mod opencode;
mod openrouter;
mod openrouter_discovery;
mod openrouter_oauth;
mod operator_auth;
mod per_run_models;
mod permission_policy_e2e;
mod pinned_instructions;
mod prompt_cache_metrics;
mod prompt_caching_e2e;
mod provider_connections;
mod provider_errors;
mod provider_routes;
mod provider_secrets;
mod reasoning_persistence;
mod reply_surface;
mod roster_and_loops;
mod run_overrides;
mod run_titles;
mod runtime_clock;
mod selected_skills;
mod service_metrics;
mod session_reset;
mod shell_approval_restart;
mod shell_unfenced;
mod spaces;
mod streamed_reply;
mod subscription_metrics;
mod system_smoke;
mod temp_write_scope;
mod tool_activity;
mod tool_call_ids;
mod tool_call_order;
mod tool_quality;
mod trace_analytics;
mod trace_autonomous;
mod trace_background;
mod trace_cache_control;
mod trace_rollups;
mod traces;
mod turn_acknowledgements;
mod typesafe_connection;
mod usage_cache_metrics;
mod vercel;
mod web_host;
mod web_search_failures;
mod worktree_scripts;

mod claimed_approval_recovery;

mod anthropic_history;
