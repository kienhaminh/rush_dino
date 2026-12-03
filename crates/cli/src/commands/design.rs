use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::Result;

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct DesignArgs {
    #[command(subcommand)]
    pub action: DesignAction,
}

/// Inspect Space Design files (`/spaces/design`).
#[derive(Subcommand, Debug)]
pub enum DesignAction {
    /// List registered Design files
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get one Design file with its pages and frames
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: DesignArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        DesignAction::List { json } => {
            let data = client.get("/api/spaces/design/files").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No Design files.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_file(item);
            }
        }
        DesignAction::Get { id, json } => {
            let data = client
                .get(&format!("/api/spaces/design/files/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_file(data.get("file").unwrap_or(&data));
        }
    }
    Ok(())
}

fn print_file(file: &Value) {
    println!(
        "  {} {} {}",
        file["name"].as_str().unwrap_or("-").bold(),
        file["path"].as_str().unwrap_or("-").dimmed(),
        file["id"].as_str().unwrap_or("-").dimmed()
    );
}
