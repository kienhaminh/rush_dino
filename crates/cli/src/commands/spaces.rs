use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json, segment, with_query};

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
    /// Create an empty named Space with its own storage
    Create {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a local folder as a Space; the bots may then write in it
    Add {
        path: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Rename a Space
    Rename {
        id: String,
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Remove a Space; its folder and files are left as they are
    Remove {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List a Space's folders and files with their kinds
    Files {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Print one file of a Space
    Read {
        id: String,
        path: String,
        #[arg(long)]
        json: bool,
    },
    /// List what the bots made for a Space
    Results {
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
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!(
                    "{} No Spaces yet. Create one with `rushdino space create <name>`.",
                    "i".yellow()
                );
            }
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
        SpaceAction::Create { name, json } => {
            let data = client.post("/api/spaces", json!({ "name": name })).await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} created Space {} ({})",
                "✔".green(),
                data["name"].as_str().unwrap_or("-").bold(),
                data["id"].as_str().unwrap_or("-")
            );
        }
        SpaceAction::Add { path, name, json } => {
            let data = client
                .post("/api/spaces", json!({ "path": path, "name": name }))
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} added Space {} ({})",
                "✔".green(),
                data["name"].as_str().unwrap_or("-").bold(),
                data["id"].as_str().unwrap_or("-")
            );
        }
        SpaceAction::Rename { id, name, json } => {
            let data = client
                .patch(
                    &format!("/api/spaces/{}", segment(&id)),
                    json!({ "name": name }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} renamed Space to {}", "✔".green(), name.bold());
        }
        SpaceAction::Remove { id, json } => {
            let data = client
                .delete(&format!("/api/spaces/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} removed Space {} (folder kept)", "✔".green(), id.bold());
        }
        SpaceAction::Files { id, json } => {
            let data = client
                .get(&format!("/api/spaces/{}/tree", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_tree(&data);
        }
        SpaceAction::Read { id, path, json } => {
            let data = client
                .get(&with_query(
                    &format!("/api/spaces/{}/file", segment(&id)),
                    &[("path", path)],
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            match data["file"]["content"].as_str() {
                Some(text) => println!("{text}"),
                None => println!("{} binary file", "i".yellow()),
            }
        }
        SpaceAction::Results { id, json } => {
            let data = client
                .get(&format!("/api/spaces/{}/results", segment(&id)))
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
