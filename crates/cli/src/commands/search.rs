//! Commands that run on the server as the calling agent: `rushdino session search`,
//! `memory search`, `knowledge search` and `agent message|inbox`. From an agent's shell they run as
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

/// Memory in two layers: a Project's own Memory, and global Memory about the user.
#[derive(Subcommand, Debug)]
pub enum MemoryAction {
    /// Search Memory; results come in separate `project` and `global` layers
    Search {
        query: String,
        /// all, project or global
        #[arg(long, default_value = "all")]
        layer: String,
        /// The Project whose layer to read; an agent inside a Project always reads its own
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub struct KnowledgeArgs {
    #[command(subcommand)]
    pub action: KnowledgeAction,
}

/// Knowledge: Documents (a Project's files, sources of truth) and facts the knowledge graph
/// derived, in a global layer and one layer per Project.
#[derive(Subcommand, Debug)]
pub enum KnowledgeAction {
    /// Search Knowledge; results come in labelled `project`/`projects` and `global` layers
    Search {
        query: String,
        /// The Project to search; omitted, every Project (an agent inside a Project always
        /// searches its own)
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

pub async fn memory(args: MemoryArgs) -> Result<()> {
    match args.action {
        MemoryAction::Search {
            query,
            layer,
            project,
            limit,
            json,
        } => {
            let data = client()?
                .post(
                    "/api/agent-tools/memory",
                    json!({
                        "args": {"query": query, "layer": layer, "maxResults": limit},
                        "projectId": project,
                    }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_layers(&data);
            Ok(())
        }
    }
}

pub async fn knowledge(args: KnowledgeArgs) -> Result<()> {
    let KnowledgeAction::Search {
        query,
        project,
        limit,
        json,
    } = args.action;
    let data = client()?
        .post(
            "/api/agent-tools/knowledge",
            json!({"args": {"query": query, "limit": limit.min(50)}, "projectId": project}),
        )
        .await?;
    if json {
        return print_json(&data);
    }
    let projects: Vec<&serde_json::Value> = data
        .get("project")
        .filter(|project| !project.is_null())
        .into_iter()
        .chain(data["projects"].as_array().into_iter().flatten())
        .collect();
    for project in projects {
        let name = project["name"]
            .as_str()
            .or(project["projectId"].as_str())
            .unwrap_or("-");
        println!("{}", format!("## Project Knowledge: {name}").bold());
        print_knowledge(project);
    }
    println!("{}", "## Global Knowledge".bold());
    print_knowledge(&data["global"]);
    if let Some(precedence) = data["precedence"].as_str() {
        println!("{}", precedence.dimmed());
    }
    Ok(())
}

fn print_knowledge(layer: &serde_json::Value) {
    let documents = layer["documents"].as_array().cloned().unwrap_or_default();
    let facts = layer["facts"].as_array().cloned().unwrap_or_default();
    if documents.is_empty() && facts.is_empty() {
        println!("  {} Nothing found.\n", "i".yellow());
        return;
    }
    if !documents.is_empty() {
        println!("  Documents:");
        for hit in documents {
            let outdated = if hit.get("outdated").is_some() {
                " (outdated)".red().to_string()
            } else {
                String::new()
            };
            println!(
                "  - {}{} {}",
                hit["path"].as_str().unwrap_or("-"),
                outdated,
                hit["snippet"].as_str().unwrap_or("").replace('\n', " ")
            );
        }
    }
    if !facts.is_empty() {
        println!("  Facts (derived, may be stale):");
        for fact in facts {
            println!(
                "  - {} --{}--> {}",
                fact["subject"].as_str().unwrap_or("-"),
                fact["predicate"].as_str().unwrap_or("-"),
                fact["object"].as_str().unwrap_or("-")
            );
        }
    }
    println!();
}

/// Searches past conversations: inside a Project its own and general history, otherwise all of
/// it, printed per layer.
pub async fn history(query: String, project: Option<String>, limit: u32, json: bool) -> Result<()> {
    let data = client()?
        .post(
            "/api/agent-tools/history",
            json!({
                "args": {"action": "search", "query": query, "limit": limit.min(30)},
                "projectId": project,
            }),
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
    let mut layers: Vec<(String, Vec<&serde_json::Value>)> = Vec::new();
    for item in &items {
        let heading = match item["layer"].as_str() {
            Some("project") => format!(
                "## Project: {}",
                item["projectName"]
                    .as_str()
                    .or(item["projectId"].as_str())
                    .unwrap_or("-")
            ),
            _ => "## General conversations".to_owned(),
        };
        match layers.iter_mut().find(|(known, _)| *known == heading) {
            Some((_, found)) => found.push(item),
            None => layers.push((heading, vec![item])),
        }
    }
    for (heading, found) in layers {
        println!("{}", heading.bold());
        for item in found {
            println!(
                "  - {} [{}] {}",
                item["title"].as_str().unwrap_or("-"),
                item["conversationId"].as_str().unwrap_or("-").dimmed(),
                item["content"].as_str().unwrap_or("").replace('\n', " ")
            );
        }
        println!();
    }
    Ok(())
}

/// Prints each Memory layer under its own heading, so the two are never read as one.
fn print_layers(data: &serde_json::Value) {
    // Inside a Project its one layer; outside, every Project that has a match.
    let projects: Vec<&serde_json::Value> = data
        .get("project")
        .into_iter()
        .chain(data["projects"].as_array().into_iter().flatten())
        .collect();
    for project in &projects {
        let name = project["name"]
            .as_str()
            .or(project["projectId"].as_str())
            .unwrap_or("-");
        println!("{}", format!("## Project Memory: {name}").bold());
        print_layer(project);
    }
    if let Some(precedence) = data["precedence"].as_str() {
        println!("{}\n", precedence.dimmed());
    }
    if let Some(global) = data.get("global") {
        println!("{}", "## Global Memory (the user, across all work)".bold());
        print_layer(global);
    }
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

pub(super) async fn agent_tool(
    kind: &str,
    tool_args: serde_json::Value,
    project: Option<String>,
    json: bool,
) -> Result<()> {
    let data = client()?
        .post(
            &format!("/api/agent-tools/{kind}"),
            json!({"args": tool_args, "projectId": project}),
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
