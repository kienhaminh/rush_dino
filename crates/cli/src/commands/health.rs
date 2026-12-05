use colored::Colorize;
use reqwest::Method;
use serde_json::Value;

use rushdino_common::{AppConfig, AppError, Result};

use crate::api_client::ApiClient;

pub async fn run() -> Result<()> {
    let config = AppConfig::load()?;
    let client = ApiClient::unsigned(&config)?;

    println!(
        "{} Fetching health from the running server...",
        "⏳".yellow()
    );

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
            Ok(())
        }
        Ok((status, body_text)) => {
            eprintln!(
                "{} {} {} ({})",
                "✖".red(),
                "Server returned error status:".bold(),
                status,
                body_text.trim()
            );
            Err(AppError::Agent(format!(
                "server health check returned HTTP {status}"
            )))
        }
        Err(e) => {
            eprintln!("{} {} {}", "✖".red(), "Failed to reach server:".bold(), e);
            Err(e)
        }
    }
}
