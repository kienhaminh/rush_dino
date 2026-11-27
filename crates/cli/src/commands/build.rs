use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use super::{client, print_json};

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
const MODES: &[&str] = &["auto_run", "confirm_plan"];
const DISPATCH_MODES: &[&str] = &["main_coordinator", "assigned_bots"];

#[derive(clap::Args, Debug)]
pub struct BuildArgs {
    #[command(subcommand)]
    pub action: BuildAction,
}

/// Inspect and update Space Build projects, sessions, and bot assignments (`/spaces/build`).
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
    /// Update a Build Session's status, mode, dispatch mode, title, or summary
    Update {
        id: String,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(MODES))]
        mode: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(DISPATCH_MODES))]
        dispatch_mode: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List tracked Build projects, their default dispatch mode, and assigned bots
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
            mode,
            dispatch_mode,
            title,
            summary,
            json,
        } => {
            let mut body = serde_json::Map::new();
            if let Some(status) = status {
                body.insert("status".into(), Value::String(status));
            }
            if let Some(mode) = mode {
                body.insert("mode".into(), Value::String(mode));
            }
            if let Some(dispatch_mode) = dispatch_mode {
                body.insert("dispatchMode".into(), Value::String(dispatch_mode));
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
                let bots = repo["assignments"]
                    .as_array()
                    .map(|list| list.len())
                    .unwrap_or(0);
                println!(
                    "  {} {} {} [{}] ({bots} bots) {}",
                    repo["name"].as_str().unwrap_or("-").bold(),
                    repo["path"].as_str().unwrap_or("-").dimmed(),
                    repo["defaultBranch"].as_str().unwrap_or("main").cyan(),
                    repo["defaultDispatchMode"]
                        .as_str()
                        .unwrap_or("main_coordinator"),
                    repo["id"].as_str().unwrap_or("-").dimmed(),
                );
            }
        }
    }
    Ok(())
}

fn with_query(path: &str, query: &[(&str, String)]) -> String {
    if query.is_empty() {
        return path.to_owned();
    }
    let mut url = reqwest::Url::parse("http://localhost").expect("static URL");
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
    format!("{path}?{}", url.query().unwrap_or_default())
}

fn segment(raw: &str) -> String {
    let mut url = reqwest::Url::parse("http://localhost/").expect("static URL");
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.push(raw);
    }
    url.path().trim_start_matches('/').to_owned()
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
