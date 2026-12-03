use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment, with_query};

const STATUSES: &[&str] = &[
    "intake",
    "analyzing",
    "planning",
    "building",
    "reviewing",
    "waiting_user",
    "done",
    "blocked",
];

#[derive(clap::Args, Debug)]
pub struct BuildArgs {
    #[command(subcommand)]
    pub action: BuildAction,
}

/// Inspect and update Space Build projects and sessions (`/spaces/build`).
#[derive(Subcommand, Debug)]
pub enum BuildAction {
    /// List Build Sessions
    List {
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Get one Build Session with its project, tasks, and team messages
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Update a Build Session's status, title, or summary
    Update {
        id: String,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List tracked Build projects
    Repos {
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: BuildArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        BuildAction::List { status, repo, json } => {
            let mut params = Vec::new();
            if let Some(status) = status {
                params.push(("status", status));
            }
            if let Some(repo) = repo {
                params.push(("repoId", repo));
            }
            let path = with_query("/api/spaces/build/sessions", &params);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No Build sessions.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_session(item);
            }
        }
        BuildAction::Get { id, json } => {
            let data = client
                .get(&format!("/api/spaces/build/sessions/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_session(&data["session"]);
        }
        BuildAction::Update {
            id,
            status,
            title,
            summary,
            json,
        } => {
            let mut body = serde_json::Map::new();
            if let Some(status) = status {
                body.insert("status".into(), Value::String(status));
            }
            if let Some(title) = title {
                body.insert("title".into(), Value::String(title));
            }
            if let Some(summary) = summary {
                body.insert("summary".into(), Value::String(summary));
            }
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(
                    &format!("/api/spaces/build/sessions/{}", segment(&id)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_session(&data);
        }
        BuildAction::Repos { json } => {
            let data = client.get("/api/spaces/build/repos").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No tracked Build projects.", "i".yellow());
                return Ok(());
            }
            for repo in &items {
                println!(
                    "  {} {} {} {}",
                    repo["name"].as_str().unwrap_or("-").bold(),
                    repo["path"].as_str().unwrap_or("-").dimmed(),
                    repo["defaultBranch"].as_str().unwrap_or("main").cyan(),
                    repo["id"].as_str().unwrap_or("-").dimmed(),
                );
            }
        }
    }
    Ok(())
}

fn print_session(session: &Value) {
    let text = |key: &str| session[key].as_str().unwrap_or("-").to_owned();
    println!(
        "  {} {} [{}] {}",
        text("status").cyan(),
        text("title").bold(),
        text("branchName"),
        text("id").dimmed()
    );
}
