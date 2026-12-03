use colored::Colorize;
use reqwest::Method;
use serde_json::Value;

use rushdino_common::{AppConfig, Result};

use crate::api_client::ApiClient;

pub async fn run() -> Result<()> {
    let manager = crate::service::detect()?;

    if !manager.is_running() {
        println!("{} {}", "✖".red(), "Server is not running.".bold());
        return Ok(());
    }

    println!(
        "{} Fetching health from the running server...",
        "⏳".yellow()
    );

    let config = AppConfig::load()?;
    let client = ApiClient::unsigned(&config)?;
    match client.send(Method::GET, "/healthz", None).await {
        Ok((status, body_text)) if (200..300).contains(&status) => {
            let body: Value = serde_json::from_str(&body_text).unwrap_or_default();
            println!("\n{} {}", "✔".green(), "Server is healthy!".bold().green());
            println!("  {} {}", "Uptime (secs):".bold(), body["uptime_secs"]);
            println!(
                "  {} {}",
                "Provider:".bold(),
                body["provider"].as_str().unwrap_or("Unknown").blue()
            );
        }
        Ok((status, _)) => {
            println!(
                "{} {} {}",
                "✖".red(),
                "Server returned error status:".bold(),
                status
            );
        }
        Err(e) => {
            println!("{} {} {}", "✖".red(), "Failed to reach server:".bold(), e);
            return Err(e);
        }
    }

    Ok(())
}
