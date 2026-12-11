//! `rushdino security`: the security log (control-plane changes, hosts bots reached first), the
//! hosts bots' commands connected to, and a check that the log is intact.
use clap::{Args, Subcommand};
use colored::Colorize;
use rushdino_common::Result;
use serde_json::Value;

use super::{print_json, with_query};

#[derive(Args, Debug)]
pub struct SecurityArgs {
    #[command(subcommand)]
    pub action: SecurityCommand,
}

#[derive(Subcommand, Debug)]
pub enum SecurityCommand {
    /// Show the security log, newest first
    Log {
        /// Only events of this kind (config_changed, credentials_changed, skills_changed,
        /// bots_changed, channel_roles_changed, egress_new_host, watch_baseline)
        #[arg(long)]
        kind: Option<String>,
        /// Only events older than this sequence number
        #[arg(long)]
        before: Option<i64>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// List the network hosts bots' commands connected to
    Egress {
        /// Only this bot's hosts
        #[arg(long)]
        bot: Option<String>,
        /// Only hosts with this verdict: known, new, private, denylisted
        #[arg(long)]
        verdict: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: u32,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Check that no row of the security log was changed or removed
    Verify {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SecurityArgs) -> Result<()> {
    let client = super::client()?;
    match args.action {
        SecurityCommand::Log {
            kind,
            before,
            limit,
            json,
        } => {
            let mut query = vec![("limit", limit.to_string())];
            if let Some(kind) = kind {
                query.push(("kind", kind));
            }
            if let Some(before) = before {
                query.push(("before", before.to_string()));
            }
            let path = with_query("/api/security/log", &query);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("The security log is empty.");
            }
            for event in &items {
                print_event(event);
            }
        }
        SecurityCommand::Egress {
            bot,
            verdict,
            limit,
            json,
        } => {
            let mut query = vec![("limit", limit.to_string())];
            if let Some(bot) = bot {
                query.push(("bot", bot));
            }
            if let Some(verdict) = verdict {
                query.push(("verdict", verdict));
            }
            let path = with_query("/api/security/egress", &query);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("No bot command has connected through the egress proxy yet.");
            }
            for host in &items {
                let verdict = host["verdict"].as_str().unwrap_or("-");
                let verdict = match verdict {
                    "denylisted" => verdict.red().bold().to_string(),
                    "private" => verdict.yellow().to_string(),
                    "new" => verdict.cyan().to_string(),
                    _ => verdict.dimmed().to_string(),
                };
                println!(
                    "  {}  {}:{}  {verdict}  {} connections, last {}",
                    host["botId"].as_str().unwrap_or("-").bold(),
                    host["host"].as_str().unwrap_or("-"),
                    host["port"],
                    host["connections"],
                    host["lastAt"].as_str().unwrap_or("-").dimmed(),
                );
            }
        }
        SecurityCommand::Verify { json } => {
            let data = client.get("/api/security/verify").await?;
            if json {
                return print_json(&data);
            }
            let rows = data["rows"].as_i64().unwrap_or(0);
            match data["brokenAt"].as_i64() {
                None => println!("{} The security log is intact ({rows} rows).", "✔".green()),
                Some(seq) => println!(
                    "{} The security log was changed: row {seq} does not follow the row before it.",
                    "✘".red()
                ),
            }
        }
    }
    Ok(())
}

fn print_event(event: &Value) {
    let actor = match (event["actorKind"].as_str(), event["actorId"].as_str()) {
        (Some("bot"), Some(id)) => format!("bot {id}"),
        (Some(kind), _) => kind.to_owned(),
        _ => "-".to_owned(),
    };
    let detail = match &event["detail"] {
        Value::Object(map) if map.is_empty() => String::new(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    println!(
        "{} {}  {}  {}  {}  {}",
        format!("#{}", event["seq"]).dimmed(),
        event["at"].as_str().unwrap_or("-").dimmed(),
        event["kind"].as_str().unwrap_or("-").bold(),
        event["subject"].as_str().unwrap_or("-"),
        actor.dimmed(),
        detail,
    );
}
