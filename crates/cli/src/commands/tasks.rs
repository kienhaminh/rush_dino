use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

const SELECTIONS: &[&str] = &["auto", "pinned", "adaptive"];
const ACTIONS: &[&str] = &["start", "resume", "cancel"];

/// The Task definition bounds an agent's `task create` must keep
/// (workflow-orchestration skill, ADR 0086).
fn check_definition(title: &str, request: &str, criteria: &[String]) -> Result<()> {
    let chars = |value: &str| value.trim().chars().count();
    let rule = if chars(title) > 80 {
        "the title names the deliverable in at most 80 characters"
    } else if chars(request) > 500 {
        "the request is 1 to 3 sentences in at most 500 characters: what to deliver, for whom, from which sources; how the work runs belongs to the Workflow"
    } else if criteria.is_empty() || criteria.len() > 5 {
        "a Task has 1 to 5 criteria"
    } else if criteria
        .iter()
        .any(|item| chars(item) > 160 || item.trim().contains('\n'))
    {
        "each criterion is one line of at most 160 characters"
    } else {
        return Ok(());
    };
    Err(AppError::Validation(format!("Task definition: {rule}.")))
}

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
    /// Delete a task
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a draft task; start it with `rushdino task command <id> start`
    Create {
        #[arg(long)]
        project: String,
        #[arg(long)]
        title: String,
        /// What to deliver, for whom, from which sources: at most 500 characters
        #[arg(long)]
        request: String,
        /// A one-line completion criterion; repeat for each, 1 to 5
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
    /// Start, resume or cancel a task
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
        TasksAction::Delete { id, json } => {
            let path = format!("/api/tasks/{id}");
            let task = client.get(&path).await?;
            let version = task["version"].as_u64().ok_or_else(|| {
                AppError::Agent(format!("task {id} has no version in its response"))
            })?;
            client
                .delete_with_body(&path, json!({"expectedVersion": version}))
                .await?;
            if json {
                return print_json(&json!({"id": id, "deleted": true}));
            }
            println!("{} deleted task {}", "✔".green(), id.bold());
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
            check_definition(&title, &request, &criteria)?;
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

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
