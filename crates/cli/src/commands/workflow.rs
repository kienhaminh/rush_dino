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
    /// List the Workflow catalog a task phase can run
    Catalog {
        #[arg(long)]
        json: bool,
    },
    /// Draft a Workflow from a JSON file (name, purpose, instructions, completionCriteria,
    /// enabled, maxNodes, mode, validator, graph); the operator approves it in the app
    Create {
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// Replace a Workflow draft from a JSON file
    Update {
        id: String,
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// List durable plan graphs
    List {
        #[arg(long)]
        json: bool,
    },
    /// Inspect a durable plan graph and its attempts
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Pause a running plan graph
    Pause {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Resume a paused plan graph
    Resume {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Cancel a plan graph
    Cancel {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Retry a failed plan graph within its saved limits
    Retry {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: WorkflowArgs) -> Result<()> {
    let client = ApiClient::try_new().map_err(|e| {
        eprintln!("{} Cannot connect: {e}", "✖".red());
        e
    })?;

    match args.action {
        WorkflowAction::Catalog { json } => {
            let action = super::workflow_catalog::ProcessesAction::List { json };
            return super::workflow_catalog::run(super::workflow_catalog::ProcessesArgs { action })
                .await;
        }
        WorkflowAction::Create { file, json } => {
            let action = super::workflow_catalog::ProcessesAction::Create { file, json };
            return super::workflow_catalog::run(super::workflow_catalog::ProcessesArgs { action })
                .await;
        }
        WorkflowAction::Update { id, file, json } => {
            let action = super::workflow_catalog::ProcessesAction::Update { id, file, json };
            return super::workflow_catalog::run(super::workflow_catalog::ProcessesArgs { action })
                .await;
        }
        WorkflowAction::List { json: as_json } => {
            let data = client.get("/api/workflows").await?;
            if as_json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
                return Ok(());
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            println!("{} {}", "⚙️".bold(), "Workflows".blue().bold());
            println!("{}", "========================================".dimmed());
            if items.is_empty() {
                println!("{} No workflows found.", "i".yellow());
            } else {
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
                println!("\n{} {} workflows", "✔".green(), items.len());
            }
        }
        WorkflowAction::Get { id, json: as_json } => {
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
        WorkflowAction::Pause { id, json: as_json } => {
            apply_transition(&client, &id, "pause", as_json).await?;
        }
        WorkflowAction::Resume { id, json: as_json } => {
            apply_transition(&client, &id, "resume", as_json).await?;
        }
        WorkflowAction::Cancel { id, json: as_json } => {
            apply_transition(&client, &id, "cancel", as_json).await?;
        }
        WorkflowAction::Retry { id, json: as_json } => {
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
    let expected_version = current["workflowVersion"].as_u64().ok_or_else(|| {
        AppError::Validation("plan response has no valid workflowVersion".to_owned())
    })?;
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
