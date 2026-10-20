use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct EnvArgs {
    #[command(subcommand)]
    pub action: EnvAction,
}

#[derive(Subcommand, Debug)]
pub enum EnvAction {
    /// Create a worktree environment for a project and start its services
    ///
    /// Reads `.rushdino/environment.toml` committed at the base commit.
    Create {
        /// Project ID
        #[arg(long)]
        project: String,
        /// Project folder ID; defaults to the project's first folder
        #[arg(long)]
        folder: Option<String>,
        /// Commit, branch or tag to start from; defaults to HEAD
        #[arg(long)]
        base: Option<String>,
        /// Serve the URL on the web listener (`shared`) or the environment proxy
        /// (`dedicated`); overrides the declaration's `[access] proxy`
        #[arg(long, value_parser = ["auto", "shared", "dedicated"])]
        proxy: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List environments
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show an environment
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Start a stopped environment's services
    Start {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Stop an environment's services
    Stop {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Show the end of a service log, or `setup`
    Logs {
        id: String,
        #[arg(long)]
        service: Option<String>,
        #[arg(long, default_value_t = 100)]
        lines: usize,
    },
    /// Stop an environment and remove its worktree; its branch stays
    Rm {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: EnvArgs) -> Result<()> {
    let client = client()?;
    let (data, json) = match args.action {
        EnvAction::Create {
            project,
            folder,
            base,
            proxy,
            json,
        } => {
            if !json {
                println!(
                    "{} creating environment; setup may take a while…",
                    "…".dimmed()
                );
            }
            let body = json!({
                "project_id": project,
                "folder_id": folder,
                "base": base,
                "proxy": proxy,
            });
            (client.post("/api/environments", body).await?, json)
        }
        EnvAction::List { json } => {
            let data = client.get("/api/environments").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No environments.", "i".yellow());
            }
            for item in &items {
                print_summary(item);
            }
            return Ok(());
        }
        EnvAction::Get { id, json } => {
            (client.get(&format!("/api/environments/{id}")).await?, json)
        }
        EnvAction::Start { id, json } => (
            client
                .post(&format!("/api/environments/{id}/start"), Value::Null)
                .await?,
            json,
        ),
        EnvAction::Stop { id, json } => (
            client
                .post(&format!("/api/environments/{id}/stop"), Value::Null)
                .await?,
            json,
        ),
        EnvAction::Logs { id, service, lines } => {
            let mut path = format!("/api/environments/{id}/logs?lines={lines}");
            if let Some(service) = service {
                path.push_str(&format!("&service={service}"));
            }
            let data = client.get(&path).await?;
            println!("{}", data["text"].as_str().unwrap_or_default());
            return Ok(());
        }
        EnvAction::Rm { id, json } => {
            let data = client.delete(&format!("/api/environments/{id}")).await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} removed environment {}; branch {} kept",
                "✔".green(),
                id.bold(),
                data["branch"].as_str().unwrap_or("-")
            );
            return Ok(());
        }
    };
    if json {
        return print_json(&data);
    }
    print_detail(&data);
    Ok(())
}

fn print_summary(item: &Value) {
    let state = item["state"].as_str().unwrap_or("-");
    let state = match state {
        "ready" => state.green(),
        "failed" => state.red(),
        _ => state.yellow(),
    };
    println!(
        "{}  {}  {}  {}",
        item["id"].as_str().unwrap_or("-").bold(),
        state,
        item["branch"].as_str().unwrap_or("-"),
        item["url"].as_str().unwrap_or("").cyan()
    );
}

fn print_detail(item: &Value) {
    print_summary(item);
    println!(
        "      worktree  {}",
        item["worktree"].as_str().unwrap_or("-")
    );
    println!(
        "      base      {}",
        item["base_commit"].as_str().unwrap_or("-")
    );
    println!("      proxy     {}", item["proxy"].as_str().unwrap_or("-"));
    if let Some(url) = item["direct_url"].as_str() {
        println!("      direct    {url}");
    }
    for service in item["services"].as_array().into_iter().flatten() {
        println!(
            "      service   {} port {} {}",
            service["name"].as_str().unwrap_or("-"),
            service["port"]
                .as_u64()
                .map_or("-".to_owned(), |p| p.to_string()),
            if service["running"].as_bool() == Some(true) {
                "running".green()
            } else {
                "stopped".dimmed()
            }
        );
    }
    if let Some(error) = item["error"].as_str() {
        println!("      {} {error}", "error".red());
    }
}
