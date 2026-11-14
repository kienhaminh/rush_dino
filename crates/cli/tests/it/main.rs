//! CLI integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod agent_cli_skill;
mod automatic_updates;
mod background_processes;
mod cli_routes;
mod command_discovery;
mod domain_cli;
mod headless_setup;
mod legacy_config;
mod machine_health;
mod operator_auth_cli;
mod schema_baseline;
mod session_cli;
mod skill_proposals;
mod unified_management;
