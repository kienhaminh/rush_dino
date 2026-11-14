//! Commands that run on the server as the calling agent: `rushdino session search`,
//! `memory search` and `agent message|inbox`. From an agent's shell they run as
//! that agent; otherwise as trusted Main.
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

/// Memory: distilled records, Observations not yet consolidated and memory-file excerpts.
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
                    "/api/agent-tools/memory",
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
            "/api/agent-tools/history",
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
    print_layer(data);
}

fn print_layer(layer: &serde_json::Value) {
    let items = |key: &str, field: &str| -> Vec<String> {
        layer[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item[field].as_str().map(str::to_owned))
            .collect()
    };
    let memory = items("memory", "text");
    let observations = items("observations", "content");
    let files: Vec<String> = layer["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|hit| {
            format!(
                "{}:{} {}",
                hit["path"].as_str().unwrap_or("-"),
                hit["line"],
                hit["snippet"].as_str().unwrap_or("").replace('\n', " ")
            )
        })
        .collect();
    if memory.is_empty() && observations.is_empty() && files.is_empty() {
        println!("  {} Nothing found.\n", "i".yellow());
        return;
    }
    for (label, lines) in [
        ("Memory", memory),
        ("Not yet consolidated", observations),
        ("Memory files", files),
    ] {
        if !lines.is_empty() {
            println!("  {label}:");
            for line in lines {
                println!("  - {line}");
            }
        }
    }
    println!();
}

pub(super) async fn agent_tool(kind: &str, tool_args: serde_json::Value, json: bool) -> Result<()> {
    let data = client()?
        .post(
            &format!("/api/agent-tools/{kind}"),
            json!({"args": tool_args}),
        )
        .await?;
    if json {
        return print_json(&data);
    }
    if let Some(text) = data.as_str() {
        println!("{text}");
        return Ok(());
    }
    if data.is_null() || data.as_array().is_some_and(Vec::is_empty) {
        println!("{} Nothing found.", "i".yellow());
        return Ok(());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&data).unwrap_or_default()
    );
    Ok(())
}
