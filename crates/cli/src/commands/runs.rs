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
    /// Show a run and its latest events
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Start a run
    Start {
        #[arg(long)]
        message: String,
        /// Project ID or name
        #[arg(long)]
        project: Option<String>,
        /// Run in this session (an ID from `session list`) instead of Main's desktop chat
        #[arg(long, conflicts_with = "project")]
        conversation: Option<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Wait until a run changes state or finishes
    Wait {
        id: String,
        #[arg(long, default_value_t = 25_000)]
        timeout_ms: u64,
        /// Keep waiting until the run finishes
        #[arg(long)]
        finished: bool,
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
        RunsAction::Get { id, json } => {
            let data = client.get(&format!("/api/runs/{id}")).await?;
            if json {
                return print_json(&data);
            }
            print_run(&data["snapshot"]);
            let events = data["events"].as_array().map_or(0, Vec::len);
            println!("      {events} events");
            if let Some(output) = data["snapshot"]["outputText"].as_str() {
                println!("\n{output}");
            }
        }
        RunsAction::Start {
            message,
            project,
            conversation,
            session,
            profile,
            model,
            json,
        } => {
            let body = json!({
                "message": message,
                "projectId": project,
                "conversationId": conversation,
                "sessionId": session,
                "profileId": profile,
                "model": model,
            });
            let data = client.post("/api/runs", body).await?;
            if json {
                return print_json(&data);
            }
            println!("{} started run", "✔".green());
            print_run(&data);
        }
        RunsAction::Wait {
            id,
            timeout_ms,
            finished,
            json,
        } => {
            let data = client
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs={timeout_ms}&requireTerminal={finished}"
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            print_run(&data);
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
