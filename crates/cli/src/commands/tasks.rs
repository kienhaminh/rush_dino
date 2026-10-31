use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

const SELECTIONS: &[&str] = &["auto", "pinned", "adaptive"];
const ACTIONS: &[&str] = &["start", "pause", "resume", "cancel"];

#[derive(clap::Args, Debug)]
pub struct TasksArgs {
    #[command(subcommand)]
    pub action: TasksAction,
}

#[derive(Subcommand, Debug)]
pub enum TasksAction {
    /// List tasks, optionally for one project
    List {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show a task with its phases
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a draft task; start it with `rushdino tasks command <id> start`
    Create {
        #[arg(long)]
        project: String,
        #[arg(long)]
        title: String,
        /// The user's request, in their words
        #[arg(long)]
        request: String,
        /// A completion criterion; repeat for each
        #[arg(long = "criterion", required = true)]
        criteria: Vec<String>,
        /// Workflow (process) id to prefer for the first phase
        #[arg(long)]
        process: Option<String>,
        #[arg(long, default_value = "auto", value_parser = clap::builder::PossibleValuesParser::new(SELECTIONS))]
        selection: String,
        #[arg(long)]
        json: bool,
    },
    /// Start, pause, resume or cancel a task
    Command {
        id: String,
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(ACTIONS))]
        action: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: TasksArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        TasksAction::List { project, json } => {
            let path = match project {
                Some(project) => format!("/api/tasks?projectId={project}"),
                None => "/api/tasks".to_owned(),
            };
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = items(&data);
            if items.is_empty() {
                println!("{} No tasks.", "i".yellow());
            }
            for task in &items {
                print_task(task);
            }
        }
        TasksAction::Get { id, json } => {
            let task = client.get(&format!("/api/tasks/{id}")).await?;
            if json {
                return print_json(&task);
            }
            print_task(&task);
            println!("      {}", task["request"].as_str().unwrap_or_default());
            for phase in task["phases"].as_array().into_iter().flatten() {
                println!(
                    "      phase {}: {}",
                    phase["process"]["name"].as_str().unwrap_or("-"),
                    phase["state"].as_str().unwrap_or("-")
                );
            }
        }
        TasksAction::Create {
            project,
            title,
            request,
            criteria,
            process,
            selection,
            json,
        } => {
            let body = json!({
                "commandId": uuid::Uuid::new_v4().to_string(),
                "expectedVersion": 0,
                "title": title,
                "request": request,
                "criteria": criteria,
                "projectId": project,
                "preferredProcessId": process,
                "workflowSelection": selection,
            });
            let task = client.post("/api/tasks", body).await?;
            if json {
                return print_json(&task);
            }
            println!(
                "{} created draft task {}",
                "✔".green(),
                task["id"].as_str().unwrap_or("-").bold()
            );
        }
        TasksAction::Command { id, action, json } => {
            let task = client.get(&format!("/api/tasks/{id}")).await?;
            let version = task["version"].as_u64().ok_or_else(|| {
                AppError::Agent(format!("task {id} has no version in its response"))
            })?;
            let body = json!({
                "commandId": uuid::Uuid::new_v4().to_string(),
                "expectedVersion": version,
                "action": action,
            });
            let task = client
                .post(&format!("/api/tasks/{id}/commands"), body)
                .await?;
            if json {
                return print_json(&task);
            }
            print_task(&task);
        }
    }
    Ok(())
}

fn items(data: &Value) -> Vec<Value> {
    data.as_array()
        .or_else(|| data["items"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn print_task(task: &Value) {
    println!(
        "  {} {} {}",
        task["state"].as_str().unwrap_or("-").cyan(),
        task["title"].as_str().unwrap_or("-").bold(),
        task["id"].as_str().unwrap_or("-").dimmed()
    );
}
