use clap::Subcommand;
use colored::Colorize;
use rushdino_agent::safety::KillSwitch;
use rushdino_common::{db, AppConfig, Result};
use serde_json::{json, Value};

use crate::api_client::ApiClient;

const ACTOR: &str = "operator:cli";

#[derive(clap::Args, Debug)]
pub struct KillSwitchArgs {
    #[command(subcommand)]
    pub action: KillSwitchAction,
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum KillSwitchAction {
    /// Stop all autonomous work and pause executing Workflows
    Engage,
    /// Re-enable autonomous work and resume Workflows the switch paused
    Release,
    /// Show whether the switch is engaged
    Status,
}

/// Uses the running server when it answers; otherwise writes the database,
/// and the server applies the state to Workflows on its next start.
pub async fn run(args: KillSwitchArgs) -> Result<()> {
    let engaged = match args.action {
        KillSwitchAction::Engage => Some(true),
        KillSwitchAction::Release => Some(false),
        KillSwitchAction::Status => None,
    };
    let client = match ApiClient::try_new() {
        Ok(client) if client.reachable().await => Some(client),
        _ => None,
    };
    let (state, via) = if let Some(client) = client {
        let state = match engaged {
            Some(engaged) => {
                client
                    .post(
                        "/api/system/kill-switch",
                        json!({ "engaged": engaged, "source": "cli" }),
                    )
                    .await?
            }
            None => client.get("/api/system/kill-switch").await?,
        };
        (state, "server")
    } else {
        let pool = db::open_and_migrate(&AppConfig::load()?.db_path).await?;
        let state = match engaged {
            Some(engaged) => KillSwitch::write(&pool, engaged, ACTOR).await?,
            None => KillSwitch::read(&pool).await?,
        };
        pool.close().await;
        (json!(state), "database")
    };
    if args.json {
        let mut output = state;
        output["via"] = json!(via);
        println!("{output}");
        return Ok(());
    }
    print_state(&state, via);
    Ok(())
}

fn print_state(state: &Value, via: &str) {
    let label = if state["engaged"].as_bool() == Some(true) {
        "ENGAGED — autonomous work is halted".red().bold()
    } else {
        "released — autonomous work may run".green().bold()
    };
    println!("{} Kill switch {label}", "⏻".bold());
    if let (Some(by), Some(at)) = (state["changedBy"].as_str(), state["changedAt"].as_str()) {
        println!("  changed by {by} at {at}");
    }
    for (key, verb) in [
        ("pausedWorkflows", "paused"),
        ("resumedWorkflows", "resumed"),
    ] {
        if let Some(workflows) = state[key]
            .as_array()
            .filter(|workflows| !workflows.is_empty())
        {
            println!("  {verb} {} plan(s)", workflows.len());
        }
    }
    if via == "database" {
        println!(
            "  {} server not running; Workflows are reconciled on its next start",
            "i".yellow()
        );
    }
}
