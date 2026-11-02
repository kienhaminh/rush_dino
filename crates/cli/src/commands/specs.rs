use clap::Subcommand;
use colored::Colorize;

use rushdino_common::Result;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct SpecsArgs {
    #[command(subcommand)]
    pub action: SpecsAction,
}

/// A project's living Specs (`rushdino project spec`). Drafts are Markdown files in the project's managed library; revisions
/// are decided by the operator.
#[derive(Subcommand, Debug)]
pub enum SpecsAction {
    /// List a project's Specs
    List {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: bool,
    },
    /// Show a Spec with its revisions
    Get {
        #[arg(long)]
        project: String,
        slug: String,
        #[arg(long)]
        json: bool,
    },
    /// Open or replace a Spec's draft from a Markdown file
    Draft {
        #[arg(long)]
        project: String,
        slug: String,
        /// Title, required for a new Spec
        #[arg(long)]
        title: Option<String>,
        /// The draft's full Markdown
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Send a Spec's draft for the operator's approval
    Submit {
        #[arg(long)]
        project: String,
        slug: String,
        #[arg(long)]
        json: bool,
    },
    /// Decide a submitted revision as the operator
    Decision {
        #[arg(long)]
        project: String,
        slug: String,
        revision: String,
        /// approve, request_changes, or reject
        decision: String,
        /// Required when requesting changes or rejecting
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Retire a Spec as the operator
    Retire {
        #[arg(long)]
        project: String,
        slug: String,
        #[arg(long)]
        json: bool,
    },
    /// Reinstate a retired Spec as the operator
    Reinstate {
        #[arg(long)]
        project: String,
        slug: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SpecsArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        SpecsAction::List { project, json } => {
            let data = client
                .get(&format!("/api/projects/{project}/specs"))
                .await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No specs.", "i".yellow());
            }
            for spec in &items {
                println!(
                    "  {} {} {}",
                    spec["status"].as_str().unwrap_or("-").cyan(),
                    spec["title"].as_str().unwrap_or("-").bold(),
                    spec["slug"].as_str().unwrap_or("-").dimmed()
                );
            }
        }
        SpecsAction::Get {
            project,
            slug,
            json,
        } => {
            let data = client
                .get(&format!("/api/projects/{project}/specs/{slug}"))
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&data).unwrap_or_default()
            );
        }
        SpecsAction::Draft {
            project,
            slug,
            title,
            file,
            json,
        } => {
            let content = std::fs::read_to_string(&file)?;
            let data = client
                .post(
                    &format!("/api/projects/{project}/specs/{slug}/draft"),
                    serde_json::json!({"title": title, "content": content}),
                )
                .await?;
            print_revision(&data, json)?;
        }
        SpecsAction::Submit {
            project,
            slug,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/projects/{project}/specs/{slug}/submit"),
                    serde_json::json!({}),
                )
                .await?;
            print_revision(&data, json)?;
        }
        SpecsAction::Decision {
            project,
            slug,
            revision,
            decision,
            note,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/projects/{project}/specs/{slug}/revisions/{revision}/decision"),
                    serde_json::json!({"decision": decision, "note": note}),
                )
                .await?;
            print_revision(&data, json)?;
        }
        SpecsAction::Retire {
            project,
            slug,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/projects/{project}/specs/{slug}/retire"),
                    serde_json::json!({}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} Spec {} retired", "✓".green(), slug);
        }
        SpecsAction::Reinstate {
            project,
            slug,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/projects/{project}/specs/{slug}/reinstate"),
                    serde_json::json!({}),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} Spec {} reinstated", "✓".green(), slug);
        }
    }
    Ok(())
}

fn print_revision(data: &serde_json::Value, json: bool) -> Result<()> {
    if json {
        return print_json(data);
    }
    println!(
        "{} revision {} is {}",
        "✓".green(),
        data["revision"]["id"].as_str().unwrap_or("-"),
        data["revision"]["state"].as_str().unwrap_or("-")
    );
    Ok(())
}
