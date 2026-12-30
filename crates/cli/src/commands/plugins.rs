use colored::Colorize;
use serde_json::json;

use rushdino_common::Result;

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct PluginsArgs {
    #[command(subcommand)]
    pub action: PluginsAction,
}

#[derive(clap::Subcommand, Debug)]
pub enum PluginsAction {
    /// List built-in catalog and installed plugins
    List {
        #[arg(long)]
        json: bool,
    },
    /// Install a plugin from the built-in catalog ID or a local directory path
    Install {
        /// Catalog plugin ID (e.g. `software-factory`) or path to a folder containing `plugin.json`
        target: String,
        #[arg(long)]
        json: bool,
    },
    /// Enable an installed plugin
    Enable {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Disable an installed plugin without removing it
    Disable {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Remove an installed plugin or disable one that is on by default
    Remove {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: PluginsArgs) -> Result<()> {
    let client = client()?;

    match args.action {
        PluginsAction::List { json } => {
            let data = client.get("/api/plugins").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            println!("{}", "Plugins".blue().bold());
            println!("{}", "========================================".dimmed());
            for item in &items {
                let id = item["id"].as_str().unwrap_or("-");
                let name = item["name"].as_str().unwrap_or(id);
                let version = item["version"].as_str().unwrap_or("");
                let desc = item["description"].as_str().unwrap_or("");
                let installed = item["installed"].as_bool().unwrap_or(false);
                let enabled = item["enabled"].as_bool().unwrap_or(false);
                let state = match (installed, enabled) {
                    (false, _) => "available".dimmed(),
                    (true, true) => "enabled".green(),
                    (true, false) => "disabled".yellow(),
                };
                let origin = if item["builtIn"] == true {
                    "built-in"
                } else {
                    "local"
                };
                println!(
                    "  {} ({}) {} {} {}",
                    name.bold(),
                    id.dimmed(),
                    version.dimmed(),
                    origin.dimmed(),
                    state
                );
                if !desc.is_empty() {
                    println!("      {}", desc.dimmed());
                }
            }
            println!("\n{} {} plugins", "✔".green(), items.len());
        }
        PluginsAction::Install { target, json } => {
            let path = std::path::Path::new(&target);
            let body = if rushdino_common::plugins::find_plugin(&target).is_some() {
                json!({ "id": target })
            } else if path.exists() || target.contains('/') || target.contains('\\') {
                json!({ "path": path.canonicalize().unwrap_or_else(|_| path.to_owned()) })
            } else {
                json!({ "id": target })
            };
            let data = client.post("/api/plugins/install", body).await?;
            if json {
                return print_json(&data);
            }
            let name = data["name"].as_str().unwrap_or(&target);
            let suffix = if data["enabled"] == false {
                " (disabled)"
            } else {
                ""
            };
            println!("{} installed plugin {}{suffix}", "✔".green(), name.bold());
        }
        PluginsAction::Enable { id, json } => {
            let data = client
                .patch(
                    &format!("/api/plugins/{}", segment(&id)),
                    json!({ "enabled": true }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} enabled plugin {}", "✔".green(), id.bold());
        }
        PluginsAction::Disable { id, json } => {
            let data = client
                .patch(
                    &format!("/api/plugins/{}", segment(&id)),
                    json!({ "enabled": false }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} disabled plugin {}", "✔".green(), id.bold());
        }
        PluginsAction::Remove { id, json } => {
            let data = client
                .delete(&format!("/api/plugins/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            let action = if rushdino_common::plugins::default_enabled(&id) {
                "disabled"
            } else {
                "removed"
            };
            println!("{} {action} plugin {}", "✔".green(), id.bold());
        }
    }

    Ok(())
}
