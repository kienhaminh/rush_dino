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
    /// Search past conversations, optionally within one project
    Search {
        query: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// List sessions, each marked as a Project's or general
    List {
        /// Only this Project's sessions
        #[arg(long, conflicts_with = "global")]
        project: Option<String>,
        /// Only general sessions, outside any Project
        #[arg(long)]
        global: bool,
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
        SessionsAction::Search {
            query,
            project,
            limit,
            json,
        } => return super::search::history(query, project, limit, json).await,
        SessionsAction::List {
            project,
            global,
            json,
        } => {
            let path = match (project, global) {
                (Some(project), _) => format!("/api/sessions?project={project}"),
                (None, true) => "/api/sessions?global=true".to_owned(),
                (None, false) => "/api/sessions".to_owned(),
            };
            let data = client.get(&path).await?;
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
                            "  {} {} {} {}",
                            id.dimmed(),
                            layer_label(item).cyan(),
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
                    "{} {} {} {} — {} messages",
                    "📄".bold(),
                    layer_label(&data["session"]).cyan(),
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

/// `[Project: <name>]` for a Project's session, `[General]` for one outside any Project.
fn layer_label(session: &serde_json::Value) -> String {
    match session["layer"].as_str() {
        Some("project") => format!(
            "[Project: {}]",
            session["projectName"]
                .as_str()
                .or(session["projectId"].as_str())
                .unwrap_or("-")
        ),
        _ => "[General]".to_owned(),
    }
}
