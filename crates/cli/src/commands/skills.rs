use std::io::Read;

use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct SkillsArgs {
    #[command(subcommand)]
    pub action: SkillsAction,
}

#[derive(Subcommand, Debug)]
pub enum SkillsAction {
    /// List installed skills
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show an installed skill and its instructions
    Get {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// List skills that can be installed
    Catalog {
        #[arg(long)]
        json: bool,
    },
    /// Install or replace a skill
    Install {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: String,
        /// File holding the instructions; reads stdin when omitted
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        /// Comma-separated tools the skill may use
        #[arg(long, value_delimiter = ',')]
        tools: Option<Vec<String>>,
        #[arg(long)]
        json: bool,
    },
    /// Remove a skill
    Remove {
        name: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SkillsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        SkillsAction::List { json } => {
            let data = client.get("/api/skills").await?;
            if json {
                return print_json(&data);
            }
            print_list(&data, "No skills installed.");
        }
        SkillsAction::Get { name, json } => {
            let data = client.get("/api/skills").await?;
            let skill = data["items"]
                .as_array()
                .and_then(|items| items.iter().find(|s| s["name"] == name.as_str()))
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("skill {name} is not installed")))?;
            if json {
                return print_json(&skill);
            }
            println!("{} {}", skill["name"].as_str().unwrap_or("-").bold(), {
                skill["path"].as_str().unwrap_or("").dimmed()
            });
            println!("{}", skill["description"].as_str().unwrap_or(""));
            println!("\n{}", skill["instructions"].as_str().unwrap_or(""));
        }
        SkillsAction::Catalog { json } => {
            let data = client.get("/api/skill-catalog").await?;
            if json {
                return print_json(&data);
            }
            print_list(&data, "No skills to install.");
        }
        SkillsAction::Install {
            name,
            description,
            file,
            tools,
            json,
        } => {
            let instructions = match file {
                Some(path) => std::fs::read_to_string(path)?,
                None => {
                    let mut text = String::new();
                    std::io::stdin().read_to_string(&mut text)?;
                    text
                }
            };
            if instructions.trim().is_empty() {
                return Err(AppError::Validation(
                    "the skill needs instructions; pass --file or pipe them on stdin".into(),
                ));
            }
            let mut body = json!({
                "name": name,
                "description": description,
                "instructions": instructions,
            });
            if let Some(tools) = tools {
                body["tools"] = json!(tools);
            }
            let data = client.post("/api/skills", body).await?;
            if json {
                return print_json(&data);
            }
            println!("{} installed skill {}", "✔".green(), name.bold());
        }
        SkillsAction::Remove { name, json } => {
            let data = client
                .delete(&format!("/api/skills/{}", segment(&name)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} removed skill {}", "✔".green(), name.bold());
        }
    }
    Ok(())
}

fn print_list(data: &Value, empty: &str) {
    let items = data["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("{} {empty}", "i".yellow());
    }
    for item in &items {
        let off = if item["enabled"].as_bool() == Some(false) {
            " (off)"
        } else {
            ""
        };
        println!(
            "  {}{} {}",
            item["name"].as_str().unwrap_or("-").bold(),
            off.dimmed(),
            item["description"].as_str().unwrap_or("").dimmed()
        );
    }
}
