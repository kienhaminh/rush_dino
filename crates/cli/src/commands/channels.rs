use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment, with_query};

#[derive(clap::Args, Debug)]
pub struct ChannelsArgs {
    #[command(subcommand)]
    pub action: ChannelsAction,
}

/// Inspect and update outside channels (e.g. Telegram chats).
#[derive(Subcommand, Debug)]
pub enum ChannelsAction {
    /// List outside channels
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get one channel with its seats
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Update a channel's state or operator notes
    Update {
        id: String,
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read recent messages for a channel
    Messages {
        id: String,
        #[arg(long, default_value_t = 50)]
        limit: i64,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ChannelsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ChannelsAction::List { json } => {
            let data = client.get("/api/channels").await?;
            if json {
                return print_json(&data);
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No channels found.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_channel(item);
            }
        }
        ChannelsAction::Get { id, json } => {
            let data = client
                .get(&format!("/api/channels/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_channel(&data);
        }
        ChannelsAction::Update {
            id,
            state,
            notes,
            json,
        } => {
            let mut body = Map::new();
            if let Some(state) = state {
                body.insert("state".into(), json!(state));
            }
            if let Some(notes) = notes {
                body.insert("notes".into(), json!(notes));
            }
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(
                    &format!("/api/channels/{}", segment(&id)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_channel(&data);
        }
        ChannelsAction::Messages { id, limit, json } => {
            let path = with_query(
                &format!("/api/channels/{}/messages", segment(&id)),
                &[("limit", limit.to_string())],
            );
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No messages in channel {}.", "i".yellow(), id);
                return Ok(());
            }
            for msg in &items {
                println!(
                    "  [{}] {}: {}",
                    msg["direction"].as_str().unwrap_or("-").dimmed(),
                    msg["senderName"]
                        .as_str()
                        .or_else(|| msg["botId"].as_str())
                        .unwrap_or("-")
                        .bold(),
                    msg["text"].as_str().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}

fn print_channel(item: &Value) {
    println!(
        "  {} {} [{}] {}",
        item["platform"].as_str().unwrap_or("-").cyan(),
        item["title"]
            .as_str()
            .or_else(|| item["externalId"].as_str())
            .unwrap_or("-")
            .bold(),
        item["state"].as_str().unwrap_or("-"),
        item["id"].as_str().unwrap_or("-").dimmed()
    );
}
