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
            if items.is_empty() {
                println!("  No Spaces found.");
            }
            for item in &items {
                let path = if item["managed"].as_bool() == Some(true) {
                    ""
                } else {
                    item["path"].as_str().unwrap_or("")
                };
                if path.is_empty() {
                    println!(
                        "  {} {}",
                        item["name"].as_str().unwrap_or("-").bold(),
                        item["id"].as_str().unwrap_or("-").dimmed(),
                    );
                } else {
                    println!(
                        "  {} {} {}",
                        item["name"].as_str().unwrap_or("-").bold(),
                        item["id"].as_str().unwrap_or("-").dimmed(),
                        path
                    );
                }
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
    }
    Ok(())
}

fn print_tree(data: &Value) {
    let entries = data["entries"].as_array().cloned().unwrap_or_default();
    if entries.is_empty() {
        println!(
            "  No desktop folder is linked to My Space yet. Link it from the RushDino desktop app."
        );
        return;
    }
    let needs_relink = entries
        .iter()
        .any(|entry| entry["needsRelink"].as_bool() == Some(true));
    if needs_relink {
        let device = entries
            .iter()
            .find_map(|entry| entry["deviceName"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("your desktop");
        println!(
            "  {}",
            format!("Warning: My Space needs to be re-linked from {device}.").yellow()
        );
    }
    let mut printed = 0usize;
    for entry in &entries {
        let path = entry["path"].as_str().unwrap_or("-");
        if path.is_empty() {
            continue;
        }
        printed += 1;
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
    if printed == 0 {
        println!("  No files in My Space yet.");
    }
    if data["truncated"].as_bool() == Some(true) {
        println!("  {}", "(list cut short)".yellow());
    }
}
