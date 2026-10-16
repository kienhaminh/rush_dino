use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct ProjectsArgs {
    #[command(subcommand)]
    pub action: ProjectsAction,
}

#[derive(Subcommand, Debug)]
pub enum ProjectsAction {
    /// List projects
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show a project
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a project
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        /// Folder the project works in
        #[arg(long)]
        path: Option<String>,
        /// Daily spend cap in USD
        #[arg(long)]
        daily_usd_cap: Option<f64>,
        #[arg(long)]
        json: bool,
    },
    /// Change a project's name, description, folder or daily cap
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        path: Option<String>,
        /// Daily spend cap in USD
        #[arg(long, conflicts_with = "no_daily_usd_cap")]
        daily_usd_cap: Option<f64>,
        /// Remove the daily spend cap
        #[arg(long)]
        no_daily_usd_cap: bool,
        #[arg(long)]
        json: bool,
    },
    /// Delete a project
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ProjectsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ProjectsAction::List { json } => {
            let data = client.get("/api/projects").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No projects.", "i".yellow());
            }
            for item in &items {
                print_summary(item);
            }
        }
        ProjectsAction::Get { id, json } => {
            let data = client.get(&format!("/api/projects/{id}")).await?;
            if json {
                return print_json(&data);
            }
            print_summary(&data["project"]);
            for (key, label) in [
                ("workflows", "workflows"),
                ("conversations", "conversations"),
            ] {
                let count = data[key].as_array().map_or(0, Vec::len);
                println!("      {count} {label}");
            }
        }
        ProjectsAction::Create {
            name,
            description,
            path,
            daily_usd_cap,
            json,
        } => {
            let mut body = json!({ "name": name });
            set(&mut body, "description", description);
            set(&mut body, "path", path);
            set(&mut body, "dailyUsdCap", daily_usd_cap);
            let data = client.post("/api/projects", body).await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} created project {} {}",
                "✔".green(),
                data["name"].as_str().unwrap_or(&name).bold(),
                data["id"].as_str().unwrap_or("-").dimmed()
            );
        }
        ProjectsAction::Update {
            id,
            name,
            description,
            path,
            daily_usd_cap,
            no_daily_usd_cap,
            json,
        } => {
            let mut body = Value::Object(Map::new());
            set(&mut body, "name", name);
            set(&mut body, "description", description);
            set(&mut body, "path", path);
            set(&mut body, "dailyUsdCap", daily_usd_cap);
            if no_daily_usd_cap {
                body["dailyUsdCap"] = Value::Null;
            }
            if body.as_object().is_some_and(Map::is_empty) {
                return Err(AppError::Validation(
                    "nothing to update; pass --name, --description, --path or a cap flag".into(),
                ));
            }
            let data = client.patch(&format!("/api/projects/{id}"), body).await?;
            if json {
                return print_json(&data);
            }
            println!("{} updated project {}", "✔".green(), id.bold());
        }
        ProjectsAction::Delete { id, json } => {
            let data = client.delete(&format!("/api/projects/{id}")).await?;
            if json {
                return print_json(&data);
            }
            println!("{} deleted project {}", "✔".green(), id.bold());
        }
    }
    Ok(())
}

fn set<T: Into<Value>>(body: &mut Value, key: &str, value: Option<T>) {
    if let Some(value) = value {
        body[key] = value.into();
    }
}

fn print_summary(project: &Value) {
    let text = |key: &str| project[key].as_str().unwrap_or("").to_owned();
    println!("  {} {}", text("name").bold(), text("id").dimmed());
    if !text("description").is_empty() {
        println!("      {}", text("description").dimmed());
    }
    if !text("path").is_empty() {
        println!("      path: {}", text("path"));
    }
    if let Some(cap) = project["dailyUsdCap"].as_f64() {
        println!("      daily cap: ${cap:.2}");
    }
}
