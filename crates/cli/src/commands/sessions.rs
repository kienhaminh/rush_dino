use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use clap::Subcommand;
use colored::Colorize;
use serde_json::json;

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment, with_query};

#[derive(clap::Args, Debug)]
pub struct SessionsArgs {
    #[command(subcommand)]
    pub action: SessionsAction,
}

#[derive(Subcommand, Debug)]
pub enum SessionsAction {
    /// Search past conversations
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// List sessions
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get details for a session
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List runs for a session
    #[command(alias = "runs")]
    History {
        id: String,
        #[arg(long, default_value = "20")]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Save chats as JSON Lines for evaluation: one conversation per line with its messages,
    /// tool calls and results, runs and Jev's tool scores
    Export {
        /// Only this bot's conversations (its slug or id)
        #[arg(long)]
        bot: Option<String>,
        /// From this day (YYYY-MM-DD, local time) or instant (RFC 3339)
        #[arg(long)]
        since: Option<String>,
        /// Through this day (YYYY-MM-DD, local time), or before this instant (RFC 3339)
        #[arg(long)]
        until: Option<String>,
        /// Write to this new file instead of standard output
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Reset (clear) a session's history
    Reset {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SessionsArgs) -> Result<()> {
    match args.action {
        SessionsAction::Search { query, limit, json } => {
            super::search::history(query, limit, json).await
        }
        SessionsAction::List { json } => {
            let data = client()?.get("/api/conversations/summaries").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            println!("{} {}", "📋".bold(), "Sessions".blue().bold());
            println!("{}", "========================================".dimmed());
            if items.is_empty() {
                println!("{} No sessions found.", "i".yellow());
            } else {
                for item in &items {
                    let id = item["id"].as_str().unwrap_or("-");
                    let title = item["title"].as_str().unwrap_or("-");
                    let status = item["status"].as_str().unwrap_or("-");
                    println!(
                        "  {} {} {}",
                        id.dimmed(),
                        title.bold(),
                        format!("[{status}]").yellow()
                    );
                }
                println!("\n{} {} sessions", "✔".green(), items.len());
            }
            Ok(())
        }
        SessionsAction::Get { id, json } => {
            let data = client()?
                .get(&format!("/api/conversations/{}/summary", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            let title = data["session"]["title"].as_str().unwrap_or("-");
            let status = data["session"]["status"].as_str().unwrap_or("-");
            let msg_count = data["session"]["messageCount"].as_u64().unwrap_or(0);
            println!(
                "{} {} {} — {} messages",
                "📄".bold(),
                title.bold(),
                format!("[{status}]").yellow(),
                msg_count
            );
            Ok(())
        }
        SessionsAction::History { id, limit, json } => {
            let path = with_query(
                &format!("/api/conversations/{}/runs", segment(&id)),
                &[("limit", limit.to_string())],
            );
            let data = client()?.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            println!("{} {}", "📜".bold(), "Session History".blue().bold());
            println!("{}", "========================================".dimmed());
            if items.is_empty() {
                println!("{} No runs found.", "i".yellow());
            } else {
                for item in &items {
                    let run_id = item["id"].as_str().unwrap_or("-");
                    let status = item["status"].as_str().unwrap_or("-");
                    let created = item["createdAt"].as_str().unwrap_or("-");
                    println!(
                        "  {} {} {}",
                        run_id.dimmed(),
                        format!("[{status}]").yellow(),
                        created.dimmed()
                    );
                }
                println!("\n{} {} runs", "✔".green(), items.len());
            }
            Ok(())
        }
        SessionsAction::Export {
            bot,
            since,
            until,
            out,
        } => export(bot, since, until, out).await,
        SessionsAction::Reset { id, json } => {
            let data = client()?
                .post(
                    &format!("/api/conversations/{}/reset", segment(&id)),
                    json!({}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            let session_id = data["id"].as_str().unwrap_or(&id);
            println!("{} reset session {}", "✔".green(), session_id.bold());
            Ok(())
        }
    }
}

/// How long a whole export may take; a large history streams for a while.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// One end of an export's range as the RFC 3339 instant the server takes. A bare day is local
/// midnight: the start of that day for `since`, and the start of the next day for `until`, so
/// `--until` includes the day it names.
pub(crate) fn range_end(value: &str, until: bool) -> Result<String> {
    use chrono::TimeZone as _;

    let value = value.trim();
    if chrono::DateTime::parse_from_rfc3339(value).is_ok() {
        return Ok(value.to_owned());
    }
    let flag = if until { "--until" } else { "--since" };
    let day = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| {
        AppError::Validation(format!(
            "{flag} takes a day such as 2026-12-01 or an RFC 3339 time"
        ))
    })?;
    let day = if until { day.succ_opt() } else { Some(day) }
        .ok_or_else(|| AppError::Validation(format!("{flag} is out of range")))?;
    let midnight = chrono::Local
        .from_local_datetime(&day.and_time(chrono::NaiveTime::MIN))
        .earliest()
        .ok_or_else(|| AppError::Validation(format!("{flag}: that day has no local midnight")))?;
    Ok(midnight
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

async fn export(
    bot: Option<String>,
    since: Option<String>,
    until: Option<String>,
    out: Option<PathBuf>,
) -> Result<()> {
    let mut query = Vec::new();
    if let Some(bot) = bot {
        query.push(("bot", bot));
    }
    if let Some(since) = since {
        query.push(("since", range_end(&since, false)?));
    }
    if let Some(until) = until {
        query.push(("until", range_end(&until, true)?));
    }
    let path = with_query("/api/conversations/export", &query);
    let mut response = client()?.download(&path, EXPORT_TIMEOUT).await?;
    let chats: u64 = response
        .headers()
        .get("x-rushdino-chats")
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .unwrap_or_default();
    let mut file = match &out {
        Some(out) => {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            Some(options.open(out).map_err(|error| {
                AppError::Validation(format!("cannot create {}: {error}", out.display()))
            })?)
        }
        None => None,
    };
    let written: Result<()> = async {
        let stdout = std::io::stdout();
        let mut sink: Box<dyn std::io::Write> = match file.as_mut() {
            Some(file) => Box::new(file),
            None => Box::new(stdout.lock()),
        };
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| AppError::Agent(format!("Export interrupted: {e}")))?
        {
            sink.write_all(&chunk)?;
        }
        sink.flush()?;
        Ok(())
    }
    .await;
    if let Err(error) = written {
        if let Some(out) = &out {
            let _ = std::fs::remove_file(out);
        }
        return Err(error);
    }
    let noun = if chats == 1 { "chat" } else { "chats" };
    match out {
        Some(out) => eprintln!(
            "{} Exported {chats} {noun} to {}",
            "✔".green(),
            out.display()
        ),
        None => eprintln!("{} Exported {chats} {noun}", "✔".green()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::range_end;

    #[test]
    fn a_bare_day_covers_that_local_day() {
        let since = range_end("2026-12-01", false).unwrap();
        let until = range_end("2026-12-01", true).unwrap();
        let since = chrono::DateTime::parse_from_rfc3339(&since).unwrap();
        let until = chrono::DateTime::parse_from_rfc3339(&until).unwrap();
        assert_eq!(until - since, chrono::Duration::days(1));
        assert_eq!(
            since.with_timezone(&chrono::Local).date_naive().to_string(),
            "2026-12-01"
        );
        assert_eq!(
            range_end(" 2026-12-01T07:00:00+07:00 ", true).unwrap(),
            "2026-12-01T07:00:00+07:00"
        );
        assert!(range_end("01/12/2026", false).is_err());
    }
}
