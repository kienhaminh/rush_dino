//! `rushdino office`: Office pages for bots and the operator. Rules: docs/features/office.md.
use std::io::Read;

use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment};

#[derive(clap::Args, Debug)]
pub struct OfficeArgs {
    #[command(subcommand)]
    pub action: OfficeAction,
}

/// The page body: `--markdown <text>` or `--file <path>` (`-` reads standard input).
#[derive(clap::Args, Debug)]
#[group(multiple = false)]
pub struct BodyArgs {
    /// The page body in Markdown
    #[arg(long)]
    markdown: Option<String>,
    /// Read the Markdown body from a file, or `-` for standard input
    #[arg(long)]
    file: Option<String>,
}

impl BodyArgs {
    fn read(self) -> Result<Option<String>> {
        match (self.markdown, self.file) {
            (Some(text), _) => Ok(Some(text)),
            (None, Some(path)) if path == "-" => {
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text)?;
                Ok(Some(text))
            }
            (None, Some(path)) => Ok(Some(std::fs::read_to_string(path)?)),
            (None, None) => Ok(None),
        }
    }
}

/// Office pages (`/spaces/office`): a bot writes and rewrites only the pages it created.
#[derive(Subcommand, Debug)]
pub enum OfficeAction {
    /// List pages not in Trash
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get one page with its properties and blocks
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a page in Team, and print its link
    Create {
        #[arg(long)]
        title: String,
        /// Put the page under this Team page
        #[arg(long)]
        parent: Option<String>,
        #[command(flatten)]
        body: BodyArgs,
        #[arg(long)]
        json: bool,
    },
    /// Rewrite a page's title or body (the body replaces the old one), and print its link
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        body: BodyArgs,
        #[arg(long)]
        json: bool,
    },
    /// Permanently delete a trashed Office page
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

fn title_of(page: &Value) -> &str {
    match page["title"].as_str().map(str::trim) {
        Some(title) if !title.is_empty() => title,
        _ => "Untitled",
    }
}

/// Who wrote the page: a bot id, or the operator.
fn writer_of(page: &Value) -> &str {
    page["createdBy"].as_str().unwrap_or("operator")
}

/// The link a bot puts in its message: `[Title](/spaces/office/<id>)`.
fn print_link(page: &Value) {
    let id = page["id"].as_str().unwrap_or("-");
    println!("[{}](/spaces/office/{id})", title_of(page));
}

pub async fn run(args: OfficeArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        OfficeAction::List { json } => {
            let data = client.get("/api/spaces/office/pages").await?;
            let items: Vec<Value> = data["items"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|page| page["trashed"] != Value::Bool(true))
                .collect();
            if json {
                return print_json(&json!({ "items": items }));
            }
            if items.is_empty() {
                println!("{} No Office pages.", "i".yellow());
            }
            for page in &items {
                println!(
                    "  {} {} by {} {}",
                    title_of(page).bold(),
                    page["section"].as_str().unwrap_or("-").cyan(),
                    writer_of(page),
                    page["id"].as_str().unwrap_or("-").dimmed(),
                );
            }
        }
        OfficeAction::Get { id, json } => {
            let page = client
                .get(&format!("/api/spaces/office/pages/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&page);
            }
            println!("{} (by {})", title_of(&page).bold(), writer_of(&page));
            for block in page["blocks"].as_array().cloned().unwrap_or_default() {
                let text = block["text"].as_str().unwrap_or("");
                match block["type"].as_str() {
                    Some("heading") => println!("# {text}"),
                    Some("todo") if block["checked"] == Value::Bool(true) => {
                        println!("- [x] {text}")
                    }
                    Some("todo") => println!("- [ ] {text}"),
                    Some("callout") => println!("> {text}"),
                    Some("table") => {
                        let table = &block["table"];
                        let rows = table["rows"].as_array().map_or(0, Vec::len);
                        match table["name"].as_str().filter(|name| !name.is_empty()) {
                            Some(name) => println!("[table {name}: {rows} rows]"),
                            None => println!("[table: {rows} rows]"),
                        }
                    }
                    _ => println!("{text}"),
                }
            }
        }
        OfficeAction::Create {
            title,
            parent,
            body,
            json,
        } => {
            let mut payload = Map::new();
            payload.insert("title".into(), Value::String(title));
            if let Some(parent) = parent {
                payload.insert("parentId".into(), Value::String(parent));
            }
            if let Some(markdown) = body.read()? {
                payload.insert("markdown".into(), Value::String(markdown));
            }
            let page = client
                .post("/api/spaces/office/pages", Value::Object(payload))
                .await?;
            if json {
                return print_json(&page);
            }
            print_link(&page);
        }
        OfficeAction::Update {
            id,
            title,
            body,
            json,
        } => {
            let mut payload = Map::new();
            if let Some(title) = title {
                payload.insert("title".into(), Value::String(title));
            }
            if let Some(markdown) = body.read()? {
                payload.insert("markdown".into(), Value::String(markdown));
            }
            if payload.is_empty() {
                return Err(AppError::Validation(
                    "give --title, --markdown or --file".into(),
                ));
            }
            let page = client
                .patch(
                    &format!("/api/spaces/office/pages/{}", segment(&id)),
                    Value::Object(payload),
                )
                .await?;
            if json {
                return print_json(&page);
            }
            print_link(&page);
        }
        OfficeAction::Delete { id, json } => {
            let data = client
                .delete(&format!("/api/spaces/office/pages/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} deleted Office page {}",
                "✔".green(),
                data["id"].as_str().unwrap_or(&id).bold()
            );
        }
    }
    Ok(())
}
