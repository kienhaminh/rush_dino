use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::Result;

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct SpaceArgs {
    #[command(subcommand)]
    pub action: SpaceAction,
}

#[derive(Subcommand, Debug)]
pub enum SpaceAction {
    /// List Spaces
    List {
        #[arg(long)]
        json: bool,
    },
    /// List a Space's folders and files with their kinds
    Files {
        #[arg(long)]
        json: bool,
    },
    /// List what the bots made for a Space
    Results {
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SpaceArgs) -> Result<()> {
    let client = client()?;
    let id = "00000000-0000-4000-8000-000000000001";
    match args.action {
        SpaceAction::List { json } => {
            let data = client.get("/api/spaces").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            for item in &items {
                println!(
                    "  {} {} {}",
                    item["name"].as_str().unwrap_or("-").bold(),
                    item["id"].as_str().unwrap_or("-").dimmed(),
                    if item["managed"].as_bool() == Some(true) {
                        ""
                    } else {
                        item["path"].as_str().unwrap_or("")
                    }
                );
            }
        }
        SpaceAction::Files { json } => {
            let data = client
                .get(&format!("/api/spaces/{}/tree", segment(id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_tree(&data);
        }
        SpaceAction::Results { json } => {
            let data = client
                .get(&format!("/api/spaces/{}/results", segment(id)))
                .await?;
            if json {
                return print_json(&data);
            }
            for item in data.as_array().cloned().unwrap_or_default() {
                let place = item["path"]
                    .as_str()
                    .or_else(|| item["url"].as_str())
                    .unwrap_or("chat");
                println!(
                    "  {} [{}] {} {}",
                    item["title"].as_str().unwrap_or("-").bold(),
                    item["kind"].as_str().unwrap_or("-"),
                    place.dimmed(),
                    item["createdAt"].as_str().unwrap_or("").dimmed()
                );
            }
        }
    }
    Ok(())
}

fn print_tree(data: &Value) {
    for entry in data["entries"].as_array().cloned().unwrap_or_default() {
        let path = entry["path"].as_str().unwrap_or("-");
        let Some(path) = path.strip_prefix("@local/") else {
            continue;
        };
        let depth = path.matches('/').count();
        let name = path.rsplit('/').next().unwrap_or(path);
        let kind = entry["kind"].as_str().unwrap_or("-");
        let label = if kind == "folder" {
            format!("{name}/").bold()
        } else {
            name.normal()
        };
        println!("  {}{} {}", "  ".repeat(depth), label, kind.dimmed());
    }
    if data["truncated"].as_bool() == Some(true) {
        println!("  {}", "(list cut short)".yellow());
    }
}
