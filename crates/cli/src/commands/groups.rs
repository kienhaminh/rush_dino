use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment, with_query};

const MAX_BODY_BYTES: u64 = 256 * 1024;

#[derive(clap::Args, Debug)]
pub struct GroupsArgs {
    #[command(subcommand)]
    pub action: GroupsAction,
}

/// Inspect groups and post messages or tasks to them.
#[derive(Subcommand, Debug)]
pub enum GroupsAction {
    /// List group conversations
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show one group and its recent messages
    Get {
        id: String,
        #[arg(long)]
        before: Option<i64>,
        #[arg(long, default_value_t = 30)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Post a message to a group conversation
    Post {
        /// Group id
        #[arg(long = "group", alias = "id")]
        group: String,
        /// Message text (pass `-` to read from stdin)
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        /// Read message text from a file (pass `-` to read from stdin)
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        /// Optional parent message id to reply to
        #[arg(long)]
        parent_id: Option<String>,
        /// Post as a silent note without waking bots
        #[arg(long)]
        silent: bool,
        /// Optional idempotency key for safe retries
        #[arg(long)]
        request_id: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Stop all running or queued bot turns in a group
    Stop {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a Kanban task linked to a group
    Task {
        /// Group id
        #[arg(long = "group", alias = "id")]
        group: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long, alias = "bot")]
        assignee: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: GroupsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        GroupsAction::List { json } => {
            let data = client.get("/api/groups").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No groups found.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                let id = item["id"].as_str().unwrap_or("-");
                let title = item["title"].as_str().unwrap_or("-");
                let lead = item["lead"].as_str().unwrap_or("-");
                let members = item["members"].as_array().map_or(0, Vec::len);
                println!(
                    "  {}  {}  (lead: {}, members: {})",
                    id.dimmed(),
                    title.bold(),
                    lead,
                    members
                );
            }
        }
        GroupsAction::Get {
            id,
            before,
            limit,
            json,
        } => {
            let mut query = vec![("limit", limit.to_string())];
            if let Some(before) = before {
                query.push(("before", before.to_string()));
            }
            let path = with_query(&format!("/api/groups/{}", segment(&id)), &query);
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let title = data["group"]["title"].as_str().unwrap_or(&id);
            let lead = data["group"]["lead"].as_str().unwrap_or("-");
            println!("{} {} (lead: {})", "Group:".bold(), title.bold(), lead);
            let messages = data["messages"].as_array().cloned().unwrap_or_default();
            if messages.is_empty() {
                println!("  {}", "(no messages)".dimmed());
                return Ok(());
            }
            for msg in &messages {
                let seq = msg["seq"].as_i64().unwrap_or(0);
                let author = msg["author"].as_str().unwrap_or("-");
                let body = msg["body"].as_str().unwrap_or("");
                println!("  #{seq} {}: {body}", author.bold());
            }
        }
        GroupsAction::Post {
            group,
            body,
            body_file,
            parent_id,
            silent,
            request_id,
            json: raw,
        } => {
            let text =
                read_message_body(body.as_deref(), body_file.as_deref(), io::stdin().lock())?;
            let payload = build_post_payload(text, parent_id, silent, request_id);
            let path = format!("/api/groups/{}/messages", segment(&group));
            let data = client.post(&path, payload).await?;
            if raw {
                return print_json(&data);
            }
            let msg_id = data["id"].as_str().unwrap_or("-");
            let seq = data["seq"].as_i64().unwrap_or(0);
            let deliveries = data["deliveries"].as_array().map_or(0, Vec::len);
            println!(
                "{} Posted message {} (#{seq}, {deliveries} deliveries)",
                "✔".green(),
                msg_id.bold()
            );
        }
        GroupsAction::Stop { id, json: raw } => {
            let path = format!("/api/groups/{}/stop", segment(&id));
            let data = client.post(&path, json!({})).await?;
            if raw {
                return print_json(&data);
            }
            let stopped = data["stopped"].as_u64().unwrap_or(0);
            println!("{} Stopped {stopped} group run(s).", "✔".green());
        }
        GroupsAction::Task {
            group,
            title,
            description,
            assignee,
            json: raw,
        } => {
            let mut payload = json!({
                "title": title,
                "description": description,
            });
            if let Some(assignee) = assignee.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload["assignee"] = json!(assignee);
            }
            let path = format!("/api/groups/{}/tasks", segment(&group));
            let data = client.post(&path, payload).await?;
            if raw {
                return print_json(&data);
            }
            let task_id = data["id"].as_str().unwrap_or("-");
            println!(
                "{} Created task {} in group {}",
                "✔".green(),
                task_id.bold(),
                group
            );
        }
    }
    Ok(())
}

fn read_bounded(reader: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| AppError::Validation(format!("failed to read message body: {e}")))?;
    if bytes.len() as u64 > MAX_BODY_BYTES {
        return Err(AppError::Validation(format!(
            "message body exceeds the {} KiB limit",
            MAX_BODY_BYTES / 1024
        )));
    }
    String::from_utf8(bytes)
        .map_err(|e| AppError::Validation(format!("message body is not valid UTF-8: {e}")))
}

fn read_message_body(
    inline: Option<&str>,
    file: Option<&Path>,
    stdin: impl Read,
) -> Result<String> {
    let text = match (inline, file) {
        (Some("-"), None) => read_bounded(stdin)?,
        (Some(body), None) => {
            if body.len() as u64 > MAX_BODY_BYTES {
                return Err(AppError::Validation(format!(
                    "message body exceeds the {} KiB limit",
                    MAX_BODY_BYTES / 1024
                )));
            }
            body.to_owned()
        }
        (None, Some(path)) if path == Path::new("-") => read_bounded(stdin)?,
        (None, Some(path)) => {
            let file = fs::File::open(path).map_err(|e| {
                AppError::Validation(format!("failed to open {}: {e}", path.display()))
            })?;
            read_bounded(file)?
        }
        (None, None) => {
            return Err(AppError::Validation(
                "provide message text via --body <TEXT> or --body-file <PATH>".into(),
            ));
        }
        (Some(_), Some(_)) => {
            return Err(AppError::Validation(
                "pass either --body or --body-file, not both".into(),
            ));
        }
    };
    if text.trim().is_empty() {
        return Err(AppError::Validation("message body cannot be empty".into()));
    }
    Ok(text)
}

fn build_post_payload(
    body: String,
    parent_id: Option<String>,
    silent: bool,
    request_id: Option<String>,
) -> Value {
    let mut payload = json!({
        "body": body,
        "silent": silent,
    });
    if let Some(parent_id) = parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["parentId"] = json!(parent_id);
    }
    if let Some(request_id) = request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["requestId"] = json!(request_id);
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_inline_stdin_and_file_bodies_and_rejects_empty_or_oversized() {
        assert_eq!(
            read_message_body(Some("hello"), None, io::empty()).unwrap(),
            "hello"
        );
        assert_eq!(
            read_message_body(Some("-"), None, "from stdin".as_bytes()).unwrap(),
            "from stdin"
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("brief.md");
        fs::write(&file, "New brief").unwrap();
        assert_eq!(
            read_message_body(None, Some(&file), io::empty()).unwrap(),
            "New brief"
        );
        assert_eq!(
            read_message_body(None, Some(Path::new("-")), "via file flag".as_bytes()).unwrap(),
            "via file flag"
        );
        assert!(read_message_body(None, None, io::empty()).is_err());
        assert!(read_message_body(Some("   "), None, io::empty()).is_err());
        assert!(read_message_body(Some("a"), Some(&file), io::empty()).is_err());

        let too_big = "x".repeat(MAX_BODY_BYTES as usize + 1);
        assert!(read_message_body(Some(&too_big), None, io::empty()).is_err());
        assert!(read_message_body(Some("-"), None, too_big.as_bytes()).is_err());
    }

    #[test]
    fn post_payload_uses_camel_case_and_omits_empty_optional_fields() {
        let minimal = build_post_payload("hi".into(), None, false, None);
        assert_eq!(minimal, json!({"body": "hi", "silent": false}));

        let full = build_post_payload(
            "brief".into(),
            Some("  msg-1  ".into()),
            true,
            Some("  req-42  ".into()),
        );
        assert_eq!(
            full,
            json!({
                "body": "brief",
                "silent": true,
                "parentId": "msg-1",
                "requestId": "req-42",
            })
        );
        let blank_opts =
            build_post_payload("hi".into(), Some("   ".into()), false, Some("".into()));
        assert_eq!(blank_opts, json!({"body": "hi", "silent": false}));
    }
}
