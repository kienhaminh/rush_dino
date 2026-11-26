use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

const STATUSES: &[&str] = &["backlog", "in_progress", "review", "blocked", "done"];
const PRIORITIES: &[&str] = &["low", "medium", "high", "urgent"];
const TIERS: &[&str] = &["fast", "balanced", "deep"];

#[derive(clap::Args, Debug)]
pub struct TaskArgs {
    #[command(subcommand)]
    pub action: TaskAction,
}

/// Manage Kanban tasks on the shared Bot Board (`/board`).
#[derive(Subcommand, Debug)]
pub enum TaskAction {
    /// List board tasks
    List {
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Get one task by id
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a task on the board
    Create {
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(PRIORITIES))]
        priority: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        proof: Option<String>,
        /// Comma-separated labels
        #[arg(long)]
        labels: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Update a task's status, assignee, priority, or details
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATUSES))]
        status: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(PRIORITIES))]
        priority: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        proof: Option<String>,
        /// Comma-separated labels
        #[arg(long)]
        labels: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Dispatch a board task to a bot's inbox
    Dispatch {
        id: String,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(TIERS))]
        model_tier: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Delete a task from the board
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: TaskArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        TaskAction::List {
            status,
            agent,
            q,
            json,
        } => {
            let mut query = Vec::new();
            if let Some(status) = status {
                query.push(("status", status));
            }
            if let Some(agent) = agent {
                query.push(("agent", agent));
            }
            if let Some(q) = q {
                query.push(("q", q));
            }
            let data = client.get(&with_query("/api/tasks", &query)).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No board tasks.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_task(item);
            }
        }
        TaskAction::Get { id, json } => {
            let data = client.get(&format!("/api/tasks/{}", segment(&id))).await?;
            if json {
                return print_json(&data);
            }
            print_task(&data);
        }
        TaskAction::Create {
            title,
            description,
            status,
            priority,
            agent,
            proof,
            labels,
            json,
        } => {
            let mut body = serde_json::Map::new();
            body.insert("title".into(), json!(title));
            if let Some(description) = description {
                body.insert("description".into(), json!(description));
            }
            if let Some(status) = status {
                body.insert("status".into(), json!(status));
            }
            if let Some(priority) = priority {
                body.insert("priority".into(), json!(priority));
            }
            if let Some(agent) = agent {
                body.insert("assignedAgent".into(), json!(agent));
            }
            if let Some(proof) = proof {
                body.insert("expectedProof".into(), json!(proof));
            }
            if let Some(labels) = labels {
                body.insert("labels".into(), json!(parse_labels(&labels)));
            }
            let data = client.post("/api/tasks", Value::Object(body)).await?;
            if json {
                return print_json(&data);
            }
            print_task(&data);
        }
        TaskAction::Update {
            id,
            title,
            description,
            status,
            priority,
            agent,
            proof,
            labels,
            json,
        } => {
            let mut body = serde_json::Map::new();
            if let Some(title) = title {
                body.insert("title".into(), json!(title));
            }
            if let Some(description) = description {
                body.insert("description".into(), json!(description));
            }
            if let Some(status) = status {
                body.insert("status".into(), json!(status));
            }
            if let Some(priority) = priority {
                body.insert("priority".into(), json!(priority));
            }
            if let Some(agent) = agent {
                body.insert("assignedAgent".into(), json!(agent));
            }
            if let Some(proof) = proof {
                body.insert("expectedProof".into(), json!(proof));
            }
            if let Some(labels) = labels {
                body.insert("labels".into(), json!(parse_labels(&labels)));
            }
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(&format!("/api/tasks/{}", segment(&id)), Value::Object(body))
                .await?;
            if json {
                return print_json(&data);
            }
            print_task(&data);
        }
        TaskAction::Dispatch {
            id,
            agent,
            model_tier,
            json,
        } => {
            let mut body = serde_json::Map::new();
            if let Some(agent) = agent {
                body.insert("agentId".into(), json!(agent));
            }
            if let Some(model_tier) = model_tier {
                body.insert("modelTier".into(), json!(model_tier));
            }
            let data = client
                .post(
                    &format!("/api/tasks/{}/dispatch", segment(&id)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_task(&data["task"]);
            if let Some(msg) = data["messageId"].as_str() {
                println!("      dispatched message {}", msg.dimmed());
            }
        }
        TaskAction::Delete { id, json } => {
            let data = client
                .delete(&format!("/api/tasks/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} deleted task {}",
                "✔".green(),
                data["id"].as_str().unwrap_or(&id).bold()
            );
        }
    }
    Ok(())
}

fn parse_labels(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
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

fn print_task(task: &Value) {
    let text = |key: &str| task[key].as_str().unwrap_or("-").to_owned();
    let assignee = task["assignedAgent"].as_str().unwrap_or("unassigned");
    println!(
        "  {} {} [{}] @{} {}",
        text("status").cyan(),
        text("title").bold(),
        text("priority"),
        assignee,
        text("id").dimmed()
    );
}
