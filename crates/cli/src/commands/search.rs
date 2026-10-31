//! Commands that run an agent tool on the server: `rushdino session search`, `memory search`,
//! `memory ask`, `knowledge search` and `agent message|inbox`. From an agent's shell they run as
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

/// Memory files and the Observations dreams keep.
#[derive(Subcommand, Debug)]
pub enum MemoryAction {
    /// Search memory files and Observations
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Ask Main a question; answered from Memory, or put to the user from a chat run
    Ask {
        question: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub struct KnowledgeArgs {
    #[command(subcommand)]
    pub action: KnowledgeAction,
}

/// A project's library: its managed documents, uploads and linked folders.
#[derive(Subcommand, Debug)]
pub enum KnowledgeAction {
    /// Full-text search a project's library
    Search {
        query: String,
        #[arg(long)]
        project: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

pub async fn memory(args: MemoryArgs) -> Result<()> {
    match args.action {
        MemoryAction::Search { query, limit, json } => {
            agent_tool(
                "memory",
                json!({"query": query, "maxResults": limit}),
                None,
                json,
            )
            .await
        }
        MemoryAction::Ask { question, json } => {
            agent_tool("ask", json!({"question": question}), None, json).await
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
    agent_tool(
        "library",
        json!({"query": query, "limit": limit.min(50)}),
        Some(project),
        json,
    )
    .await
}

/// Searches past conversations, optionally within one project.
pub async fn history(query: String, project: Option<String>, limit: u32, json: bool) -> Result<()> {
    agent_tool(
        "history",
        json!({"action": "search", "query": query, "limit": limit.min(30)}),
        project,
        json,
    )
    .await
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
