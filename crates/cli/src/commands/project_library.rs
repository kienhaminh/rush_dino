use clap::Subcommand;
use colored::Colorize;
use rushdino_common::Result;
use serde_json::{json, Value};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct ProjectLibraryArgs {
    #[command(subcommand)]
    pub action: ProjectLibraryAction,
}

#[derive(Subcommand, Debug)]
pub enum ProjectLibraryAction {
    /// List Markdown documents in the project's library
    Documents {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: bool,
    },
    /// Read a document by its root and relative path
    Read {
        #[arg(long)]
        project: String,
        #[arg(long)]
        root: String,
        path: String,
        #[arg(long)]
        json: bool,
    },
    /// List outdated marks and link repairs
    Marks {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: bool,
    },
    /// List uploaded files
    Uploads {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: bool,
    },
    /// Read the extracted text of an upload
    UploadText {
        #[arg(long)]
        project: String,
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a file and its extracted text to the library
    Upload {
        #[arg(long)]
        project: String,
        /// Path to the original file accessible to the server
        #[arg(long)]
        path: String,
        /// Local UTF-8 file containing extracted text
        #[arg(long)]
        text_file: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ProjectLibraryArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ProjectLibraryAction::Documents { project, json } => {
            let data = client
                .get(&format!(
                    "/api/projects/{}/library/documents",
                    encode_segment(&project)
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            for item in items(&data, "items") {
                println!("  {}  {}", field(item, "root").cyan(), field(item, "path"));
            }
            if items(&data, "items").is_empty() {
                println!("{} No documents.", "i".yellow());
            }
            for warning in items(&data, "warnings") {
                if let Some(warning) = warning.as_str() {
                    eprintln!("Warning: {warning}");
                }
            }
            if data["truncated"].as_bool() == Some(true) {
                eprintln!("Warning: document listing was truncated.");
            }
        }
        ProjectLibraryAction::Read {
            project,
            root,
            path,
            json,
        } => {
            let mut url = reqwest::Url::parse("http://localhost/").expect("valid URL");
            url.query_pairs_mut()
                .append_pair("root", &root)
                .append_pair("path", &path);
            let request = format!(
                "/api/projects/{}/library/documents/text?{}",
                encode_segment(&project),
                url.query().unwrap_or_default()
            );
            let data = client.get(&request).await?;
            print_text(&data, json)?;
        }
        ProjectLibraryAction::Marks { project, json } => {
            let data = client
                .get(&format!(
                    "/api/projects/{}/library/marks",
                    encode_segment(&project)
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            for mark in items(&data, "marks") {
                println!(
                    "  {}  {}:{}",
                    field(mark, "kind").cyan(),
                    field(mark, "root"),
                    field(mark, "path")
                );
                for key in ["reason", "link", "target"] {
                    if let Some(value) = mark[key].as_str() {
                        println!("      {key}: {value}");
                    }
                }
            }
            if items(&data, "marks").is_empty() {
                println!("{} No marks.", "i".yellow());
            }
        }
        ProjectLibraryAction::Uploads { project, json } => {
            let data = client
                .get(&format!(
                    "/api/projects/{}/library/uploads",
                    encode_segment(&project)
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            for item in items(&data, "items") {
                println!(
                    "  {}  {} bytes",
                    field(item, "name"),
                    item["bytes"].as_u64().unwrap_or(0)
                );
            }
            if items(&data, "items").is_empty() {
                println!("{} No uploads.", "i".yellow());
            }
        }
        ProjectLibraryAction::UploadText {
            project,
            name,
            json,
        } => {
            let path = format!(
                "/api/projects/{}/library/uploads/{}/text",
                encode_segment(&project),
                encode_segment(&name)
            );
            let data = client.get(&path).await?;
            print_text(&data, json)?;
        }
        ProjectLibraryAction::Upload {
            project,
            path,
            text_file,
            json,
        } => {
            let text = std::fs::read_to_string(text_file)?;
            let data = client
                .post(
                    &format!("/api/projects/{}/library/uploads", encode_segment(&project)),
                    json!({"path": path, "text": text}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} uploaded {}",
                "✓".green(),
                field(&data["upload"], "name")
            );
        }
    }
    Ok(())
}

fn encode_segment(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(encoded, "%{byte:02X}").expect("write to string");
        }
    }
    encoded
}

fn items<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}

fn field<'a>(data: &'a Value, key: &str) -> &'a str {
    data[key].as_str().unwrap_or("-")
}

fn print_text(data: &Value, json: bool) -> Result<()> {
    if json {
        return print_json(data);
    }
    print!("{}", data["text"].as_str().unwrap_or_default());
    Ok(())
}
