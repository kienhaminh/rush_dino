//! Server integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod actor_messaging;
mod agent_team;
#[cfg(target_os = "macos")]
mod antigravity_images;
mod auto_pause;
mod background_model_choice;
mod basic_harness;
mod brain;
mod bundled_skills;
mod capabilities;
mod cli_providers;
mod cli_setup;
#[cfg(target_os = "macos")]
mod codex_images;
mod config_concurrency;
mod conversation_updates;
mod devices;
#[cfg(target_os = "macos")]
mod dictation;
mod dreaming_comprehension;
mod dreaming_gather;
mod dreaming_guidance;
mod dreaming_journal;
mod dreaming_maintenance;
mod dreaming_measurement;
mod dreaming_research;
mod dreaming_runs;
mod dreaming_skill_proposals;
mod dreaming_upgrade;
mod event_triggers;
mod fresh_home;
mod host_metrics;
mod jev_memory;
mod loop_stall;
mod manual_compaction;
mod mcp_connectors;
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
mod operator_only_http;
mod pairing;
mod per_run_models;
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
mod runtime_clock;
mod selected_skills;
mod service_metrics;
mod session_reset;
mod space_cursors;
mod space_file_fence;
mod state_transfer;
mod streamed_reply;
mod subscription_metrics;
mod system_smoke;
mod telegram;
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
mod uploads;
mod usage_cache_metrics;
mod vercel;
mod web_search_failures;
mod worktree_scripts;

mod anthropic_history;

mod dreaming_evaluators;
mod dreaming_model_routes;
mod dreaming_team_upgrade;
mod heartbeat;
mod routine_chat_delivery;
