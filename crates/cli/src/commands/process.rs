//! `rushdino process`: background processes kept by the server (ADR 0060).
use std::time::Duration;

use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json, segment, with_query};

#[derive(clap::Args, Debug)]
pub struct ProcessArgs {
    #[command(subcommand)]
    pub action: ProcessAction,
}

/// Long-running commands the server keeps after the call: dev servers, watchers, long test runs.
/// An agent's process runs in its workspace under the same fence and risk check as its bash.
#[derive(Subcommand, Debug)]
pub enum ProcessAction {
    /// Start a command in the background: `rushdino process start --name dev -- npm run dev`
    Start {
        /// Directory to start in; defaults to the current directory
        #[arg(long)]
        dir: Option<String>,
        /// A name to refer to it by instead of its ID
        #[arg(long)]
        name: Option<String>,
        /// Stop it after this many seconds (default 4 hours, at most 24)
        #[arg(long, value_name = "SECS")]
        max_lifetime: Option<u64>,
        /// Stop it if stdout/stderr stay silent for this many seconds
        #[arg(long, value_name = "SECS")]
        idle_timeout: Option<u64>,
        #[arg(long)]
        json: bool,
        /// The command, after `--`; one word runs as a shell command line
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<String>,
    },
    /// List the background processes you can see
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show one process by ID or name
    Status {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Read a process's output: the last 100 lines by default
    Logs {
        id: String,
        /// The last N lines (after --grep and --stream)
        #[arg(long)]
        tail: Option<usize>,
        /// Lines from this cursor on (the `next` of an earlier read)
        #[arg(long)]
        since: Option<u64>,
        /// Wait up to SECS for new output first, then print what arrived
        #[arg(long, value_name = "SECS")]
        follow_for: Option<u64>,
        /// Only lines matching this regex
        #[arg(long)]
        grep: Option<String>,
        #[arg(long, value_parser = ["stdout", "stderr"])]
        stream: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Wait for an output line matching a regex, or without --for-output for the process to end;
    /// exits 1 when the process ends first or the timeout passes
    Wait {
        id: String,
        #[arg(long, value_name = "REGEX")]
        for_output: Option<String>,
        #[arg(long, value_name = "SECS", default_value_t = 60)]
        timeout: u64,
        /// Search output from this cursor on; all kept output by default
        #[arg(long)]
        since: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Stop a process: SIGTERM to its process group, SIGKILL after 5 seconds
    Stop {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

const ROUTE: &str = "/api/background-processes";

pub async fn run(args: ProcessArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ProcessAction::Start {
            dir,
            name,
            max_lifetime,
            idle_timeout,
            json,
            command,
        } => {
            let dir = match dir {
                Some(dir) => std::path::absolute(dir)?,
                None => std::env::current_dir()?,
            };
            let body = json!({
                "operationId": uuid::Uuid::new_v4().to_string(),
                "command": rushdino_agent::background_processes::command_from_words(&command),
                "cwd": dir,
                "name": name,
                "maxLifetimeSecs": max_lifetime,
                "idleTimeoutSecs": idle_timeout,
            });
            let started = client.post(ROUTE, body).await?;
            if json {
                return print_json(&started);
            }
            let key = started["name"]
                .as_str()
                .or(started["id"].as_str())
                .unwrap_or("-");
            println!(
                "{} Started {} pid {} in {}",
                "✓".green(),
                label(&started).bold(),
                started["pid"],
                started["cwd"].as_str().unwrap_or("-")
            );
            println!(
                "  wait: rushdino process wait {key} --for-output <regex>   logs: rushdino process logs {key}   stop: rushdino process stop {key}"
            );
        }
        ProcessAction::List { json } => {
            let data = client.get(ROUTE).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No background processes.", "i".yellow());
            }
            for item in &items {
                print_row(item);
            }
        }
        ProcessAction::Status { id, json } => {
            let process = client.get(&format!("{ROUTE}/{}", segment(&id))).await?;
            if json {
                return print_json(&process);
            }
            print_row(&process);
            println!(
                "  started {}  expires {}  cursor {}",
                process["startedAt"].as_str().unwrap_or("-"),
                process["expiresAt"].as_str().unwrap_or("-"),
                process["cursor"]
            );
        }
        ProcessAction::Logs {
            id,
            tail,
            since,
            follow_for,
            grep,
            stream,
            json,
        } => {
            let mut query = Vec::new();
            if let Some(tail) = tail {
                query.push(("tail", tail.to_string()));
            }
            if let Some(since) = since {
                query.push(("since", since.to_string()));
            }
            if let Some(secs) = follow_for {
                query.push(("followForSecs", secs.to_string()));
            }
            if let Some(grep) = grep {
                query.push(("grep", grep));
            }
            if let Some(stream) = stream {
                query.push(("stream", stream));
            }
            let path = with_query(&format!("{ROUTE}/{}/logs", segment(&id)), &query);
            let page = match follow_for {
                Some(secs) => {
                    client
                        .get_with_timeout(
                            &path,
                            Duration::from_secs(secs.saturating_add(15).max(30)),
                        )
                        .await?
                }
                None => client.get(&path).await?,
            };
            if json {
                return print_json(&page);
            }
            print_lines(&page["lines"]);
            let mut footer = format!("[{} · next {}", state_text(&page["process"]), page["next"]);
            if page["dropped"].as_u64().unwrap_or(0) > 0 {
                footer.push_str(&format!(" · {} earlier lines dropped", page["dropped"]));
            }
            if page["truncated"].as_bool() == Some(true) {
                footer.push_str(&format!(" · more: --since {}", page["next"]));
            }
            footer.push(']');
            println!("{}", footer.dimmed());
        }
        ProcessAction::Wait {
            id,
            for_output,
            timeout,
            since,
            json,
        } => {
            let body = json!({
                "forOutput": for_output,
                "timeoutSecs": timeout,
                "since": since,
            });
            let outcome = client
                .post_with_timeout(
                    &format!("{ROUTE}/{}/wait", segment(&id)),
                    body,
                    Duration::from_secs(timeout.saturating_add(15).max(30)),
                )
                .await?;
            let process = &outcome["process"];
            let succeeded = match outcome["outcome"].as_str() {
                Some("matched") => true,
                Some("exited") => for_output.is_none(),
                _ => false,
            };
            if json {
                print_json(&outcome)?;
            } else {
                match outcome["outcome"].as_str() {
                    Some("matched") => println!(
                        "{} {} printed: {}",
                        "✓".green(),
                        label(process),
                        outcome["line"]["text"].as_str().unwrap_or_default()
                    ),
                    Some("exited") if succeeded => {
                        println!("{} {}", "✓".green(), state_text(process))
                    }
                    Some("exited") => {
                        println!(
                            "{} {} before any line matched; last output:",
                            "✖".red(),
                            state_text(process)
                        );
                        print_lines(&outcome["tail"]);
                    }
                    _ => {
                        println!(
                            "{} timed out after {timeout}s; {}; last output:",
                            "✖".red(),
                            state_text(process)
                        );
                        print_lines(&outcome["tail"]);
                    }
                }
            }
            if !succeeded {
                std::process::exit(1);
            }
        }
        ProcessAction::Stop { id, json } => {
            let process = client
                .post(&format!("{ROUTE}/{}/stop", segment(&id)), Value::Null)
                .await?;
            if json {
                return print_json(&process);
            }
            println!("{} {}", "✓".green(), state_text(&process));
        }
    }
    Ok(())
}

fn label(process: &Value) -> String {
    match process["name"].as_str() {
        Some(name) => format!("{name} ({})", process["id"].as_str().unwrap_or("-")),
        None => process["id"].as_str().unwrap_or("-").to_owned(),
    }
}

/// "dev (proc_…) is running", "… exited with code 3", "… was stopped (lifetime)".
fn state_text(process: &Value) -> String {
    let label = label(process);
    match process["state"].as_str() {
        Some("running") => format!("{label} is running"),
        Some("exited") => format!("{label} exited with code {}", process["exitCode"]),
        _ => format!(
            "{label} was stopped ({})",
            process["stopReason"].as_str().unwrap_or("signal")
        ),
    }
}

fn print_row(process: &Value) {
    let state = process["state"].as_str().unwrap_or("-");
    let state = match state {
        "running" => state.green(),
        "exited" => state.yellow(),
        _ => state.red(),
    };
    println!(
        "  {state} {} {}",
        label(process).bold(),
        process["command"].as_str().unwrap_or_default().dimmed()
    );
}

fn print_lines(lines: &Value) {
    for line in lines.as_array().into_iter().flatten() {
        println!("{}", line["text"].as_str().unwrap_or_default());
    }
}
