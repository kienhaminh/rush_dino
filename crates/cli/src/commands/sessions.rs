use clap::Subcommand;
use colored::Colorize;

use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

#[derive(clap::Args, Debug)]
pub struct SessionsArgs {
    #[command(subcommand)]
    pub action: SessionsAction,
}

#[derive(Subcommand, Debug)]
pub enum SessionsAction {
    /// Search past conversations
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// List sessions
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get details for a session
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Removed: use `rushdino run start --conversation-id <id> --message <text>`
    #[command(hide = true)]
    Message {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Removed: use `rushdino agent assign <agent> --message <text>`
    #[command(hide = true)]
    Spawn {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// List runs for a session
    History {
        id: String,
        #[arg(long, default_value = "20")]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SessionsArgs) -> Result<()> {
    let client = ApiClient::try_new().map_err(|e| {
        eprintln!("{} Cannot connect: {e}", "✖".red());
        e
    })?;

    match args.action {
        SessionsAction::Search { query, limit, json } => {
            return super::search::history(query, limit, json).await
        }
        SessionsAction::List { json } => {
            let data = client.get("/api/sessions").await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let items = data["items"].as_array().cloned().unwrap_or_default();
                println!("{} {}", "📋".bold(), "Sessions".blue().bold());
                println!("{}", "========================================".dimmed());
                if items.is_empty() {
                    println!("{} No sessions found.", "i".yellow());
                } else {
                    for item in &items {
                        let id = item["id"].as_str().unwrap_or("-");
                        let title = item["title"].as_str().unwrap_or("-");
                        let status = item["status"].as_str().unwrap_or("-");
                        println!(
                            "  {} {} {}",
                            id.dimmed(),
                            title.bold(),
                            format!("[{status}]").yellow()
                        );
                    }
                    println!("\n{} {} sessions", "✔".green(), items.len());
                }
            }
        }
        SessionsAction::Get { id, json } => {
            let data = client.get(&format!("/api/sessions/{id}")).await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let title = data["session"]["title"].as_str().unwrap_or("-");
                let status = data["session"]["status"].as_str().unwrap_or("-");
                let msg_count = data["session"]["messageCount"].as_u64().unwrap_or(0);
                println!(
                    "{} {} {} — {} messages",
                    "📄".bold(),
                    title.bold(),
                    format!("[{status}]").yellow(),
                    msg_count
                );
            }
        }
        SessionsAction::Message { .. } => {
            return Err(removed(
                "session message",
                "rushdino run start --conversation-id <id> --message <text>",
            ));
        }
        SessionsAction::Spawn { .. } => {
            return Err(removed(
                "session spawn",
                "rushdino agent assign <agent> --message <text>",
            ));
        }
        SessionsAction::History { id, limit, json } => {
            let data = client
                .get(&format!("/api/sessions/{id}/runs?limit={limit}"))
                .await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let items = data["items"].as_array().cloned().unwrap_or_default();
                println!("{} {}", "📜".bold(), "Session History".blue().bold());
                println!("{}", "========================================".dimmed());
                if items.is_empty() {
                    println!("{} No runs found.", "i".yellow());
                } else {
                    for item in &items {
                        let run_id = item["id"].as_str().unwrap_or("-");
                        let status = item["status"].as_str().unwrap_or("-");
                        let created = item["createdAt"].as_str().unwrap_or("-");
                        println!(
                            "  {} {} {}",
                            run_id.dimmed(),
                            format!("[{status}]").yellow(),
                            created.dimmed()
                        );
                    }
                    println!("\n{} {} runs", "✔".green(), items.len());
                }
            }
        }
    }
    Ok(())
}

/// A removed action's refusal, naming the command that replaced it.
fn removed(command: &str, replacement: &str) -> AppError {
    AppError::Validation(format!(
        "`rushdino {command}` was removed; use `{replacement}`"
    ))
}
