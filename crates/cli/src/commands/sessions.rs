use clap::Subcommand;
use colored::Colorize;
use serde_json::json;

use rushdino_common::Result;

use super::{client, print_json, segment, with_query};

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
    /// List runs for a session
    History {
        id: String,
        #[arg(long, default_value = "20")]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Reset (clear) a session's history
    Reset {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SessionsArgs) -> Result<()> {
    match args.action {
        SessionsAction::Search { query, limit, json } => {
            super::search::history(query, limit, json).await
        }
        SessionsAction::List { json } => {
            let data = client()?.get("/api/sessions").await?;
            if json {
                return print_json(&data);
            }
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
            Ok(())
        }
        SessionsAction::Get { id, json } => {
            let data = client()?
                .get(&format!("/api/sessions/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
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
            Ok(())
        }
        SessionsAction::History { id, limit, json } => {
            let path = with_query(
                &format!("/api/sessions/{}/runs", segment(&id)),
                &[("limit", limit.to_string())],
            );
            let data = client()?.get(&path).await?;
            if json {
                return print_json(&data);
            }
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
            Ok(())
        }
        SessionsAction::Reset { id, json } => {
            let data = client()?
                .post(&format!("/api/sessions/{}/reset", segment(&id)), json!({}))
                .await?;
            if json {
                return print_json(&data);
            }
            let session_id = data["id"].as_str().unwrap_or(&id);
            println!("{} reset session {}", "✔".green(), session_id.bold());
            Ok(())
        }
    }
}
