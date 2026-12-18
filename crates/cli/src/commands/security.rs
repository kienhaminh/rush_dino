//! `rushdino security`: the security log (control-plane changes, hosts bots reached first), the
//! hosts bots' commands connected to, a check that the log is intact, the folders and hosts the
//! sandbox lets each bot reach, and the checkpoints taken before bots' runs with their undo.
use clap::{Args, Subcommand};
use colored::Colorize;
use rushdino_common::Result;
use serde_json::Value;

use super::{print_json, segment, with_query};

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
    /// List the folders, hosts and connector actions bots were granted beyond their turn's own
    Grants {
        /// Only this bot's grants
        #[arg(long)]
        bot: Option<String>,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a folder, host or connector action a bot was granted
    #[command(group(clap::ArgGroup::new("grant").required(true)))]
    Revoke {
        /// The bot
        #[arg(long)]
        bot: String,
        /// The folder to take back
        #[arg(long, group = "grant")]
        path: Option<String>,
        /// The host to take back (as listed, `*.example.com` included)
        #[arg(long, group = "grant")]
        host: Option<String>,
        /// The connector action to ask about again (`<server>__<tool>`, as listed)
        #[arg(long, group = "grant")]
        connector: Option<String>,
    },
    /// List the snapshots taken before bots' runs changed a repository
    Checkpoints {
        /// Only this bot's checkpoints
        #[arg(long)]
        bot: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Put a repository's files back as they were before a bot's run
    Undo {
        /// The checkpoint id (`rushdino security checkpoints`)
        id: String,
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
        SecurityCommand::Grants { bot, json } => {
            let mut query = Vec::new();
            if let Some(bot) = bot {
                query.push(("bot", bot));
            }
            let path = with_query("/api/security/grants", &query);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!(
                    "No bot has been granted a folder, host or connector action beyond its turn's own."
                );
            }
            for grant in &items {
                println!(
                    "  {}  {} {}  by {}, {}  {}",
                    grant["botId"].as_str().unwrap_or("-").bold(),
                    grant["kind"].as_str().unwrap_or("-"),
                    grant["value"].as_str().unwrap_or("-"),
                    grant["grantedBy"].as_str().unwrap_or("-"),
                    grant["createdAt"].as_str().unwrap_or("-").dimmed(),
                    grant["reason"].as_str().unwrap_or("").dimmed(),
                );
            }
        }
        SecurityCommand::Revoke {
            bot,
            path,
            host,
            connector,
        } => {
            let (kind, value) = match (path, host, connector) {
                (Some(path), _, _) => ("path", path),
                (None, Some(host), _) => ("host", host),
                (None, None, Some(connector)) => ("connector", connector),
                (None, None, None) => {
                    unreachable!("clap requires --path, --host or --connector")
                }
            };
            let query = vec![
                ("bot", bot.clone()),
                ("kind", kind.to_owned()),
                ("value", value.clone()),
            ];
            let path = with_query("/api/security/grants", &query);
            client.delete(&path).await?;
            println!("{} {bot} no longer has {kind} {value}.", "✔".green());
        }
        SecurityCommand::Checkpoints { bot, limit, json } => {
            let mut query = vec![("limit", limit.to_string())];
            if let Some(bot) = bot {
                query.push(("bot", bot));
            }
            let path = with_query("/api/security/checkpoints", &query);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("No checkpoint has been taken yet.");
            }
            for checkpoint in &items {
                let restored = match checkpoint["restoredAt"].as_str() {
                    Some(at) => format!("undone {at}").yellow().to_string(),
                    None => String::new(),
                };
                println!(
                    "  {}  {}  {}  {}  {restored}",
                    checkpoint["id"].as_str().unwrap_or("-").bold(),
                    checkpoint["createdAt"].as_str().unwrap_or("-").dimmed(),
                    checkpoint["botId"].as_str().unwrap_or("-"),
                    checkpoint["repo"].as_str().unwrap_or("-"),
                );
            }
        }
        SecurityCommand::Undo { id, json } => {
            let path = format!("/api/security/checkpoints/{}/restore", segment(&id));
            let data = client.post(&path, serde_json::json!({})).await?;
            if json {
                return print_json(&data);
            }
            let count = |key: &str| data[key].as_array().map_or(0, Vec::len);
            println!(
                "{} {}: {} files put back, {} files the run added removed.",
                "✔".green(),
                data["repo"].as_str().unwrap_or("-"),
                count("restored"),
                count("removed"),
            );
            if let (Some(then), Some(now)) = (data["headThen"].as_str(), data["headNow"].as_str()) {
                println!(
                    "  The run moved HEAD from {then} to {now}; its commits stay \
                     (`git reset --keep {then}` drops them)."
                );
            }
            if data["untrackedKept"].as_bool() == Some(true) {
                println!("  Untracked files were too large to snapshot, so new ones stayed.");
            }
            println!(
                "  The files from just before are kept: `git restore --source {} -- .`",
                data["undoCommit"].as_str().unwrap_or("-")
            );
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
