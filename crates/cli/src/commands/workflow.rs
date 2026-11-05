use clap::Subcommand;
use colored::Colorize;
use rushdino_common::{AppError, Result};
use serde_json::json;

use crate::api_client::ApiClient;

#[derive(clap::Args, Debug)]
pub struct WorkflowArgs {
    #[command(subcommand)]
    pub action: WorkflowAction,
}

#[derive(Subcommand, Debug)]
pub enum WorkflowAction {
    /// Create a Workflow definition draft from a JSON file; mode must be fixed
    Create {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// Replace a Workflow definition draft from a JSON file; mode must be fixed
    Update {
        id: String,
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// List Workflow definitions
    List {
        #[arg(long)]
        json: bool,
    },
    /// Inspect a Workflow definition
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Delete a Workflow definition
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List, inspect, or control Workflow runs
    Run {
        #[command(subcommand)]
        action: WorkflowRunAction,
    },
    /// Pause a running Workflow run
    Pause {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Resume a paused Workflow run
    Resume {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Cancel a Workflow run
    Cancel {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Retry a failed Workflow run within its saved limits
    Retry {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum WorkflowRunAction {
    /// List Workflow runs
    List {
        #[arg(long)]
        json: bool,
    },
    /// Inspect a Workflow run and its attempts
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Pause a running Workflow run
    Pause {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Resume a paused Workflow run
    Resume {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Cancel a Workflow run
    Cancel {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Retry a failed Workflow run within its saved limits
    Retry {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: WorkflowArgs) -> Result<()> {
    let action = match args.action {
        WorkflowAction::Create {
            project,
            file,
            json,
        } => {
            if project.is_some() {
                return Err(AppError::Validation(
                    "--project is no longer supported for Workflow definitions; select the Workflow when creating a Task".to_owned(),
                ));
            }
            super::workflow_definitions::ProcessesAction::Create { file, json }
        }
        WorkflowAction::Update { id, file, json } => {
            super::workflow_definitions::ProcessesAction::Update { id, file, json }
        }
        WorkflowAction::List { json } => {
            super::workflow_definitions::ProcessesAction::List { json }
        }
        WorkflowAction::Get { id, json } => {
            super::workflow_definitions::ProcessesAction::Get { id, json }
        }
        WorkflowAction::Delete { id, json } => {
            super::workflow_definitions::ProcessesAction::Delete { id, json }
        }
        WorkflowAction::Run { action } => return run_history(action).await,
        WorkflowAction::Pause { id, json } => {
            return run_history(WorkflowRunAction::Pause { id, json }).await
        }
        WorkflowAction::Resume { id, json } => {
            return run_history(WorkflowRunAction::Resume { id, json }).await
        }
        WorkflowAction::Cancel { id, json } => {
            return run_history(WorkflowRunAction::Cancel { id, json }).await
        }
        WorkflowAction::Retry { id, json } => {
            return run_history(WorkflowRunAction::Retry { id, json }).await
        }
    };
    super::workflow_definitions::run(super::workflow_definitions::ProcessesArgs { action }).await
}

async fn run_history(action: WorkflowRunAction) -> Result<()> {
    let client = ApiClient::try_new().map_err(|e| {
        eprintln!("{} Cannot connect: {e}", "✖".red());
        e
    })?;
    match action {
        WorkflowRunAction::List { json: as_json } => {
            let data = client.get("/api/workflows").await?;
            if as_json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let items = data["items"].as_array().cloned().unwrap_or_default();
                println!("{} {}", "⚙️".bold(), "Workflow runs".blue().bold());
                if items.is_empty() {
                    println!("{} No Workflow runs found.", "i".yellow());
                }
                for item in &items {
                    let id = item["workflowId"].as_str().unwrap_or("-");
                    let objective = item["objective"].as_str().unwrap_or("-");
                    let state = item["state"].as_str().unwrap_or("-");
                    println!(
                        "  {} {} {}",
                        id.dimmed(),
                        objective,
                        format!("[{state}]").yellow()
                    );
                }
            }
        }
        WorkflowRunAction::Get { id, json: as_json } => {
            let data = client.get(&format!("/api/workflows/{id}")).await?;
            if as_json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let objective = data["objective"].as_str().unwrap_or("-");
                let state = data["state"].as_str().unwrap_or("-");
                let nodes = data["graph"]["nodes"].as_array().map(Vec::len).unwrap_or(0);
                let attempts = data["attempts"].as_array().map(Vec::len).unwrap_or(0);
                println!(
                    "{} {} [{}] — {nodes} nodes, {attempts} attempts",
                    "⚙️".bold(),
                    objective.bold(),
                    state.yellow()
                );
            }
        }
        WorkflowRunAction::Pause { id, json: as_json } => {
            apply_transition(&client, &id, "pause", as_json).await?;
        }
        WorkflowRunAction::Resume { id, json: as_json } => {
            apply_transition(&client, &id, "resume", as_json).await?;
        }
        WorkflowRunAction::Cancel { id, json: as_json } => {
            apply_transition(&client, &id, "cancel", as_json).await?;
        }
        WorkflowRunAction::Retry { id, json: as_json } => {
            apply_transition(&client, &id, "retry", as_json).await?;
        }
    }
    Ok(())
}

async fn apply_transition(
    client: &ApiClient,
    workflow_id: &str,
    action: &str,
    as_json: bool,
) -> Result<()> {
    let current = client.get(&format!("/api/workflows/{workflow_id}")).await?;
    let expected_version = workflow_version(&current)?;
    let result = client
        .post(
            &format!("/api/workflows/{workflow_id}/commands"),
            json!({
                "action": action,
                "commandId": format!("cli:{}", uuid::Uuid::new_v4()),
                "expectedVersion": expected_version,
            }),
        )
        .await?;
    if as_json {
        println!("{}", serde_json::to_string(&result).unwrap_or_default());
    } else {
        let state = result["state"].as_str().unwrap_or("updated");
        println!(
            "{} Workflow {}: {} [{}]",
            "✔".green(),
            action,
            workflow_id.bold(),
            state.yellow()
        );
    }
    Ok(())
}

fn workflow_version(current: &serde_json::Value) -> Result<u64> {
    current["workflowVersion"].as_u64().ok_or_else(|| {
        AppError::Validation("Workflow response has no valid workflowVersion".to_owned())
    })
}
