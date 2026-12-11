use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::Result;

use super::{client, print_json, segment, with_query};

#[derive(clap::Args, Debug)]
pub struct ProfilesArgs {
    #[command(subcommand)]
    pub action: ProfilesAction,
}

/// Inspect and remove provider profiles and their available models.
#[derive(Subcommand, Debug)]
pub enum ProfilesAction {
    /// List configured and CLI-discovered provider profiles
    List {
        #[arg(long)]
        json: bool,
    },
    /// Delete a configured provider profile
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List models available for a provider profile
    Models {
        profile_id: String,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ProfilesArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ProfilesAction::List { json } => {
            let data = client.get("/api/profiles").await?;
            if json {
                return print_json(&data);
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No provider profiles configured.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_profile(item);
            }
        }
        ProfilesAction::Delete { id, json } => {
            let data = client
                .delete(&format!("/api/profiles/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} deleted profile {}", "✔".green(), id.bold());
        }
        ProfilesAction::Models {
            profile_id,
            refresh,
            json,
        } => {
            let query = if refresh {
                vec![("refresh", "true".to_owned())]
            } else {
                Vec::new()
            };
            let path = with_query(
                &format!("/api/providers/{}/models", segment(&profile_id)),
                &query,
            );
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No models reported for {}.", "i".yellow(), profile_id);
                return Ok(());
            }
            for item in &items {
                println!(
                    "  {} {}",
                    item["id"].as_str().unwrap_or("-").bold(),
                    item["name"].as_str().unwrap_or("").dimmed()
                );
            }
        }
    }
    Ok(())
}

fn print_profile(item: &Value) {
    println!(
        "  {} [{}/{}] {}",
        item["name"].as_str().unwrap_or("-").bold(),
        item["provider_kind"].as_str().unwrap_or("-").cyan(),
        item["auth_method"].as_str().unwrap_or("-"),
        item["id"].as_str().unwrap_or("-").dimmed()
    );
}
