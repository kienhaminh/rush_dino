use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct ProcessesArgs {
    #[command(subcommand)]
    pub action: ProcessesAction,
}

/// Workflow definitions. Drafts need the operator's approval before use.
#[derive(Subcommand, Debug)]
pub enum ProcessesAction {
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
    /// Create a draft Workflow from a JSON file. mode must be fixed.
    /// Both require a validator; fixed also requires a graph.
    Create {
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// Replace a Workflow draft from a JSON file. mode must be fixed.
    /// Both require a validator; fixed also requires a graph. expectedVersion defaults to the current version.
    Update {
        id: String,
        #[arg(long)]
        file: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ProcessesArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ProcessesAction::List { json } => {
            let data = client.get("/api/processes").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No Workflow definitions.", "i".yellow());
            }
            for item in &items {
                print_process(item);
            }
        }
        ProcessesAction::Get { id, json } => {
            let data = client.get("/api/processes").await?;
            let item = data["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["id"] == id.as_str())
                .ok_or_else(|| AppError::NotFound(format!("Workflow {id} not found")))?;
            if json {
                return print_json(item);
            }
            print_process(item);
        }
        ProcessesAction::Delete { id, json } => {
            let data = client.get("/api/processes").await?;
            let current = data["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["id"] == id.as_str())
                .ok_or_else(|| AppError::NotFound(format!("Workflow {id} not found")))?;
            let version = current["version"].as_u64().ok_or_else(|| {
                AppError::Validation("Workflow response has no valid version".to_owned())
            })?;
            client
                .delete_with_body(
                    &format!("/api/processes/{id}"),
                    serde_json::json!({ "expectedVersion": version }),
                )
                .await?;
            if json {
                return print_json(&serde_json::json!({ "id": id, "deleted": true }));
            }
            println!("{} deleted Workflow definition {}", "✔".green(), id.bold());
        }
        ProcessesAction::Create { file, json } => {
            let mut body = read_body(&file)?;
            body.as_object_mut()
                .expect("object")
                .entry("expectedVersion")
                .or_insert(Value::from(0));
            let saved = client.post("/api/processes", body).await?;
            if json {
                return print_json(&saved);
            }
            print_process(&saved);
        }
        ProcessesAction::Update { id, file, json } => {
            let mut body = read_body(&file)?;
            if body.get("expectedVersion").is_none() {
                let data = client.get("/api/processes").await?;
                let current = data["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| item["id"] == id.as_str())
                    .ok_or_else(|| AppError::NotFound(format!("Workflow {id} not found")))?;
                body["expectedVersion"] = current["version"].clone();
            }
            let saved = client.put(&format!("/api/processes/{id}"), body).await?;
            if json {
                return print_json(&saved);
            }
            print_process(&saved);
        }
    }
    Ok(())
}

fn read_body(file: &str) -> Result<Value> {
    let text = std::fs::read_to_string(file)?;
    let body: Value = serde_json::from_str(&text)
        .map_err(|error| AppError::Validation(format!("{file} is not valid JSON: {error}")))?;
    if !body.is_object() {
        return Err(AppError::Validation(format!(
            "{file} must hold a JSON object"
        )));
    }
    Ok(body)
}

fn print_process(process: &Value) {
    println!(
        "  {} v{} {} {}",
        process["mode"].as_str().unwrap_or("legacy").cyan(),
        process["version"],
        process["name"].as_str().unwrap_or("-").bold(),
        process["id"].as_str().unwrap_or("-").dimmed()
    );
}
