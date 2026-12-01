pub mod agents;
pub mod build;
pub mod capabilities;
pub mod config;
pub mod configure;
pub mod doctor;
pub mod downgrade;
pub mod health;
pub mod images;
pub mod init;
pub mod inspect;
pub mod office;
pub mod open;
pub mod pair;
pub mod process;
pub mod release_updater;
pub mod research;
pub mod reset;
pub mod runs;
pub mod scoped;
pub mod search;
pub mod sessions;
pub mod skills;
pub mod spaces;
pub mod start;
pub mod status;
pub mod stop;
pub mod tasks;
pub mod uninstall;
pub mod upgrade;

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

pub mod updates;
