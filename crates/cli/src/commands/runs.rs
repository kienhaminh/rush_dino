use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json};

const STATES: &[&str] = &[
    "queued",
    "running",
    "awaiting_approval",
    "awaiting_input",
    "blocked",
    "completed",
    "failed",
    "aborted",
];

#[derive(clap::Args, Debug)]
pub struct RunsArgs {
    #[command(subcommand)]
    pub action: RunsAction,
}

#[derive(Subcommand, Debug)]
pub enum RunsAction {
    /// List recent runs
    List {
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(STATES))]
        state: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Abort a run
    Abort {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: RunsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        RunsAction::List { state, limit, json } => {
            let mut path = format!("/api/runs?limit={limit}");
            if let Some(state) = state {
                path.push_str(&format!("&state={state}"));
            }
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No runs.", "i".yellow());
            }
            for item in &items {
                print_run(item);
            }
        }
        RunsAction::Abort { id, json } => {
            let data = client
                .post(&format!("/api/runs/{id}/abort"), json!({}))
                .await?;
            if json {
                return print_json(&data);
            }
            print_run(&data);
        }
    }
    Ok(())
}

fn print_run(run: &Value) {
    let text = |key: &str| run[key].as_str().unwrap_or("-").to_owned();
    println!(
        "  {} {} {}",
        text("state").cyan(),
        text("title").bold(),
        text("id").dimmed()
    );
    println!("      {} / {}", text("provider"), text("model"));
}
