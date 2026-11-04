pub mod agents;
pub mod config;
pub mod configure;
pub mod cron;
pub mod doctor;
pub mod downgrade;
pub mod env;
pub mod health;
pub mod images;
pub mod init;
pub mod kill_switch;
pub mod open;
pub mod process;
pub mod project_library;
pub mod projects;
pub mod release_updater;
pub mod repo;
pub mod reset;
pub mod runs;
pub mod scoped;
pub mod search;
pub mod sessions;
pub mod skill_proposals;
pub mod skills;
pub mod specs;
pub mod start;
pub mod status;
pub mod stop;
pub mod tasks;
pub mod trial_cli;
pub mod uninstall;
pub mod upgrade;
pub mod workflow;
pub mod workflow_definitions;

use colored::Colorize;
use serde_json::Value;

use crate::api_client::ApiClient;

/// A client for the local server, or the reason it cannot be built printed to stderr.
pub(crate) fn client() -> rushdino_common::Result<ApiClient> {
    ApiClient::try_new().inspect_err(|e| eprintln!("{} Cannot connect: {e}", "✖".red()))
}

pub(crate) fn print_json(value: &Value) -> rushdino_common::Result<()> {
    println!("{}", serde_json::to_string(value).unwrap_or_default());
    Ok(())
}
pub mod worktrees;

pub mod updates;
