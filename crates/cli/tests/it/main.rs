//! CLI integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod agent_cli_skill;
mod artifacts;
mod automatic_updates;
mod background_processes;
mod cli_routes;
mod command_discovery;
mod contained_process;
mod desktop_traces;
mod domain_cli;
mod execution_recovery;
mod headless_setup;
mod kill_switch_cli;
mod legacy_config;
mod machine_health;
mod operator_auth_cli;
mod process_sessions;
mod project_checks;
mod project_files;
mod project_folders;
mod project_library_spec;
mod project_management;
mod repo_context;
mod schema_baseline;
mod script_worker;
mod session_cli;
mod skill_proposals;
mod task_admission;
mod trial_cli;
mod unified_management;
mod verification_settle;
mod verified_checks;
mod workspace_integrate;
mod workspace_snapshots;
mod workflow_deletion;
