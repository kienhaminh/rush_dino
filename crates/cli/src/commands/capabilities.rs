//! `rushdino capabilities`: inspect configured Layer A LLM providers and installed Layer B local CLIs.
use colored::Colorize;
use serde_json::Value;

use rushdino_common::Result;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct CapabilitiesArgs {
    /// Output raw JSON instead of human-readable text
    #[arg(long)]
    pub json: bool,
}

pub async fn run(args: CapabilitiesArgs) -> Result<()> {
    let client = client()?;
    let data = client.get("/api/system/capabilities").await?;
    if args.json {
        return print_json(&data);
    }
    print_report(&data);
    Ok(())
}

fn print_report(data: &Value) {
    println!("{}", "RushDino Capabilities".blue().bold());

    println!("\n{}", "Layer A — LLM Provider Connections".bold());
    let providers = data["providers"].as_array().cloned().unwrap_or_default();
    if providers.is_empty() {
        println!("  {} No LLM provider connections configured.", "i".yellow());
    } else {
        for provider in &providers {
            let connected = provider["connected"].as_bool() == Some(true);
            let active = provider["active"].as_bool() == Some(true);
            let icon = if connected {
                "✔".green()
            } else {
                "✖".yellow()
            };
            let name = provider["name"].as_str().unwrap_or("-");
            let id = provider["id"].as_str().unwrap_or("-");
            let kind = provider["provider"].as_str().unwrap_or("-");
            let auth_mode = provider["authMode"].as_str().unwrap_or("-");
            let active_badge = if active { " [active]" } else { "" };
            println!(
                "  {icon} {} ({kind}, id: {id}, auth: {auth_mode}){active_badge}",
                name.bold()
            );
            if let Some(note) = provider["complianceNote"].as_str() {
                println!("      {}", note.dimmed());
            }
        }
    }

    println!(
        "\n{}",
        "Layer B — Installed Local CLI Tools (cli_only)".bold()
    );
    let clis = data["localClis"].as_array().cloned().unwrap_or_default();
    if clis.is_empty() {
        println!("  {} No local CLI entries reported.", "i".yellow());
    } else {
        for cli in &clis {
            let available = cli["available"].as_bool() == Some(true);
            let icon = if available {
                "✔".green()
            } else {
                "-".dimmed()
            };
            let id = cli["id"].as_str().unwrap_or("-");
            let path = cli["path"].as_str().unwrap_or("not installed");
            let caps = cli["capabilities"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            println!(
                "  {icon} {} [{}] — {}",
                id.bold(),
                caps,
                if available {
                    path.normal()
                } else {
                    path.dimmed()
                }
            );
            if available {
                if let Some(hint) = cli["usageHint"].as_str() {
                    println!("      {}", hint.dimmed());
                }
            }
        }
    }
}
