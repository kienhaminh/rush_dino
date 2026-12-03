use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct SpaceArgs {
    #[command(subcommand)]
    pub action: SpaceAction,
}

#[derive(Subcommand, Debug)]
pub enum SpaceAction {
    /// List installed Spaces
    List {
        #[arg(long)]
        json: bool,
    },
    /// Install a standalone Space package from a local directory or git URL
    Install {
        source: String,
        #[arg(long)]
        json: bool,
    },
    /// Enable (and install tables if needed) a Space
    Enable {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Disable a Space (keeps its tables and data)
    Disable {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Uninstall a disabled Space after creating a database backup
    Uninstall {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SpaceArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        SpaceAction::List { json } => {
            let data = client.get("/api/spaces").await?;
            if json {
                return print_json(&data);
            }
            print_list(&data);
        }
        SpaceAction::Install { source, json } => {
            let data = client
                .post("/api/spaces/install", json!({ "source": source }))
                .await?;
            if json {
                return print_json(&data);
            }
            let id = data["id"].as_str().unwrap_or("-");
            if data["enabled"].as_bool() == Some(true) {
                println!("{} installed and enabled space {}", "✔".green(), id.bold());
            } else {
                let err = data["error"].as_str().unwrap_or("disabled");
                println!(
                    "{} installed space {} ({})",
                    "!".yellow(),
                    id.bold(),
                    err
                );
            }
        }
        SpaceAction::Enable { id, json } => {
            let data = client
                .post(
                    &format!("/api/spaces/{}/toggle", segment(&id)),
                    json!({ "enabled": true }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            if data["enabled"].as_bool() == Some(true) {
                println!("{} enabled space {}", "✔".green(), id.bold());
            } else {
                let err = data["error"].as_str().unwrap_or("unknown error");
                println!("{} space {} stayed off: {}", "!".yellow(), id.bold(), err);
            }
        }
        SpaceAction::Disable { id, json } => {
            let data = client
                .post(
                    &format!("/api/spaces/{}/toggle", segment(&id)),
                    json!({ "enabled": false }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} disabled space {}", "✔".green(), id.bold());
        }
        SpaceAction::Uninstall { id, json } => {
            let data = client
                .post(
                    &format!("/api/spaces/{}/uninstall", segment(&id)),
                    json!({}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            let backup = data["backup"].as_str().unwrap_or("-");
            println!(
                "{} uninstalled space {} (backup: {})",
                "✔".green(),
                id.bold(),
                backup.dimmed()
            );
        }
    }
    Ok(())
}

fn print_list(data: &Value) {
    let items = data.as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!(
            "{} No Spaces installed. Install one with `rushdino space install <path-or-git-url>`.",
            "i".yellow()
        );
        return;
    }
    for item in &items {
        let id = item["id"].as_str().unwrap_or("-");
        let version = item["version"].as_str();
        let desc = item["description"].as_str().unwrap_or("");
        let enabled = item["enabled"].as_bool() == Some(true);
        let installed = item["installed"].as_bool() == Some(true);
        let state = if enabled {
            "enabled".green()
        } else if installed {
            "installed (off)".yellow()
        } else {
            "not installed".dimmed()
        };
        let label = match version {
            Some(v) => format!("{id}@{v}"),
            None => id.to_owned(),
        };
        println!("  {} [{}] {}", label.bold(), state, desc.dimmed());
        if let Some(error) = item["error"].as_str() {
            println!("      {}: {}", "error".red(), error);
        }
    }
}
