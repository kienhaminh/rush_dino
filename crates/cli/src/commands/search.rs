//! Operator search CLI (`rushdino session search` and `memory search`).
use clap::Subcommand;
use colored::Colorize;
use serde_json::json;

use rushdino_common::Result;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct MemoryArgs {
    #[command(subcommand)]
    pub action: MemoryAction,
}

/// Memory: the notes bots keep and your instructions.
#[derive(Subcommand, Debug)]
pub enum MemoryAction {
    /// Search Memory
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

pub async fn memory(args: MemoryArgs) -> Result<()> {
    match args.action {
        MemoryAction::Search { query, limit, json } => {
            let data = client()?
                .post(
                    "/api/search/memory",
                    json!({"args": {"query": query, "maxResults": limit}}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_memory(&data);
            Ok(())
        }
    }
}

/// Searches past conversations.
pub async fn history(query: String, limit: u32, json: bool) -> Result<()> {
    let data = client()?
        .post(
            "/api/search/history",
            json!({"args": {"action": "search", "query": query, "limit": limit.min(30)}}),
        )
        .await?;
    if json {
        return print_json(&data);
    }
    let items = data["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("{} Nothing found.", "i".yellow());
        return Ok(());
    }
    for item in &items {
        println!(
            "  - {} [{}] {}",
            item["title"].as_str().unwrap_or("-"),
            item["conversationId"].as_str().unwrap_or("-").dimmed(),
            item["content"].as_str().unwrap_or("").replace('\n', " ")
        );
    }
    Ok(())
}

/// Prints what a Memory search found.
fn print_memory(data: &serde_json::Value) {
    let items = |key: &str, field: &str| -> Vec<String> {
        data[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item[field].as_str().map(str::to_owned))
            .collect()
    };
    let instructions = items("instructions", "text");
    let notes = items("lessons", "content");
    if instructions.is_empty() && notes.is_empty() {
        println!("  {} Nothing found.\n", "i".yellow());
        return;
    }
    for (label, lines) in [("Your instructions", instructions), ("Notes", notes)] {
        if !lines.is_empty() {
            println!("  {label}:");
            for line in lines {
                println!("  - {line}");
            }
        }
    }
    println!();
}
