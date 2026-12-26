pub mod agents;
pub mod capabilities;
pub mod channels;
pub mod config;
pub mod configure;
pub mod devices;
pub mod doctor;
pub mod doctor_remote;
pub mod downgrade;
pub mod groups;
pub mod health;
pub mod images;
pub mod init;
pub mod inspect;
pub mod pair;
pub mod process;
pub mod profiles;
pub mod release_updater;
pub mod reset;
pub mod routines;
pub mod runs;
pub mod search;
pub mod security;
pub mod sessions;
pub mod skills;
pub mod spaces;
pub mod start;
pub mod state;
pub mod status;
pub mod stop;
pub mod tasks;
pub mod uninstall;
pub mod upgrade;

use std::io::IsTerminal;

use colored::Colorize;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

/// A client for the local server, or the reason it cannot be built printed to stderr.
pub(crate) fn client() -> Result<ApiClient> {
    ApiClient::try_new().inspect_err(|e| eprintln!("{} Cannot connect: {e}", "✖".red()))
}

pub(crate) fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string(value).unwrap_or_default());
    Ok(())
}

/// Requires `--yes` when non-interactive, or confirms with the user on a TTY.
pub(crate) fn confirm_destructive(prompt: &str, yes: bool) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(AppError::Validation(
            "destructive command requires `--yes` in non-interactive mode".into(),
        ));
    }
    let confirmed = dialoguer::Confirm::new()
        .with_prompt(prompt)
        .default(false)
        .interact()
        .map_err(|e| AppError::Validation(format!("failed to read confirmation: {e}")))?;
    if !confirmed {
        return Err(AppError::Validation("aborted by operator".into()));
    }
    Ok(())
}

pub(crate) fn with_query(path: &str, query: &[(&str, String)]) -> String {
    if query.is_empty() {
        return path.to_owned();
    }
    let mut url = reqwest::Url::parse("http://localhost").expect("static URL");
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
    format!("{path}?{}", url.query().unwrap_or_default())
}

pub(crate) fn segment(raw: &str) -> String {
    let mut url = reqwest::Url::parse("http://localhost/").expect("static URL");
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.push(raw);
    }
    url.path().trim_start_matches('/').to_owned()
}

pub mod updates;

#[cfg(test)]
mod tests {
    use super::{segment, with_query};

    #[test]
    fn url_helpers_encode_path_segments_and_query_pairs() {
        assert_eq!(segment("a/b?c#d"), "a%2Fb%3Fc%23d");
        assert_eq!(with_query("/api/tasks", &[]), "/api/tasks");
        assert_eq!(
            with_query(
                "/api/tasks",
                &[("q", "a b&c".into()), ("limit", "10".into())]
            ),
            "/api/tasks?q=a+b%26c&limit=10"
        );
    }
}
