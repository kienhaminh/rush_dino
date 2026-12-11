use std::time::Duration;

use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::Result;

use super::{client, print_json, segment, with_query};
use crate::journal::{self, Recorded};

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

const WAIT_UNTIL: &[&str] = &["actionable", "terminal"];

#[derive(clap::Args, Debug)]
pub struct RunsArgs {
    #[command(subcommand)]
    pub action: RunsAction,
}

#[derive(Subcommand, Debug)]
pub enum RunsAction {
    /// Start a run on the running server
    Start {
        #[arg(long)]
        message: String,
        #[arg(long)]
        conversation_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long = "profile-id", alias = "profile")]
        profile_id: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        thinking_mode: Option<String>,
        /// Skill names to attach, repeatable or comma-separated
        #[arg(long = "skill", alias = "skills", value_delimiter = ',')]
        skills: Vec<String>,
        /// Durable idempotency key for safe retry on uncertain transport
        #[arg(long)]
        request_id: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Get one run with its events
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Wait for a run to reach an actionable or terminal state
    Wait {
        id: String,
        #[arg(long, default_value = "actionable", value_parser = clap::builder::PossibleValuesParser::new(WAIT_UNTIL))]
        until: String,
        #[arg(long, default_value_t = 25_000)]
        timeout_ms: u64,
        #[arg(long)]
        json: bool,
    },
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
        RunsAction::Start {
            message,
            conversation_id,
            session_id,
            profile_id,
            model,
            thinking_mode,
            skills,
            request_id,
            json,
        } => {
            let mut body = Map::new();
            body.insert("message".into(), json!(message));
            if let Some(conversation_id) = conversation_id {
                body.insert("conversationId".into(), json!(conversation_id));
            }
            if let Some(session_id) = session_id {
                body.insert("sessionId".into(), json!(session_id));
            }
            if let Some(profile_id) = profile_id {
                body.insert("profileId".into(), json!(profile_id));
            }
            if let Some(model) = model {
                body.insert("model".into(), json!(model));
            }
            if let Some(thinking_mode) = thinking_mode {
                body.insert("thinkingMode".into(), json!(thinking_mode));
            }
            if !skills.is_empty() {
                body.insert("skillNames".into(), json!(skills));
            }
            if let Some(request_id) = request_id {
                let journal_root = rushdino_common::init::default_home_dir();
                match journal::record(
                    &journal_root,
                    &request_id,
                    &Value::Object(body.clone()),
                    "/api/runs",
                )? {
                    Recorded::New => eprintln!("rushdino: run start request {request_id}"),
                    Recorded::Retry => eprintln!(
                        "rushdino: run start request {request_id} (retrying the journaled request)"
                    ),
                }
                body.insert("requestId".into(), json!(request_id));
            }
            let data = client.post("/api/runs", Value::Object(body)).await?;
            if json {
                return print_json(&data);
            }
            print_run(&data);
        }
        RunsAction::Get { id, json } => {
            let data = client.get(&format!("/api/runs/{}", segment(&id))).await?;
            if json {
                return print_json(&data);
            }
            let snapshot = data.get("snapshot").unwrap_or(&data);
            print_run(snapshot);
        }
        RunsAction::Wait {
            id,
            until,
            timeout_ms,
            json,
        } => {
            let require_terminal = until == "terminal";
            let path = with_query(
                &format!("/api/runs/{}/wait", segment(&id)),
                &[
                    ("timeoutMs", timeout_ms.to_string()),
                    ("requireTerminal", require_terminal.to_string()),
                ],
            );
            let http_timeout = Duration::from_secs((timeout_ms / 1000).saturating_add(15).max(30));
            let data = client.get_with_timeout(&path, http_timeout).await?;
            if json {
                return print_json(&data);
            }
            print_run(&data);
        }
        RunsAction::List { state, limit, json } => {
            let mut query = vec![("limit", limit.to_string())];
            if let Some(state) = state {
                query.push(("state", state));
            }
            let path = with_query("/api/runs", &query);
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
                .post(&format!("/api/runs/{}/abort", segment(&id)), json!({}))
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
