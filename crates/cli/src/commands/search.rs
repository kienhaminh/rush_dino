use colored::Colorize;
use serde_json::json;

use rushdino_common::Result;

use super::{client, print_json};

const KINDS: &[&str] = &["history", "memory", "library"];

/// Search conversation history, memory files or a project's library, as trusted Main.
#[derive(clap::Args, Debug)]
pub struct SearchArgs {
    #[arg(value_parser = clap::builder::PossibleValuesParser::new(KINDS))]
    pub kind: String,
    pub query: String,
    /// Project ID; required for library, narrows history
    #[arg(long)]
    pub project: Option<String>,
    #[arg(long, default_value_t = 10)]
    pub limit: u32,
    #[arg(long)]
    pub json: bool,
}

pub async fn run(args: SearchArgs) -> Result<()> {
    let tool_args = match args.kind.as_str() {
        "history" => json!({"action": "search", "query": args.query, "limit": args.limit.min(30)}),
        "memory" => json!({"query": args.query, "maxResults": args.limit}),
        _ => json!({"query": args.query, "limit": args.limit.min(50)}),
    };
    let data = client()?
        .post(
            &format!("/api/search/{}", args.kind),
            json!({"args": tool_args, "projectId": args.project}),
        )
        .await?;
    if args.json {
        return print_json(&data);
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
