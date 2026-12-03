use colored::Colorize;

use rushdino_common::{AppConfig, Result};

use crate::api_client::ApiClient;

pub async fn run() -> Result<()> {
    let manager = crate::service::detect()?;

    if !manager.is_running() {
        println!("{}", "RushDino is not running".yellow());
        return Ok(());
    }

    println!("{}", manager.status_line());

    let config = AppConfig::load()?;
    let client = ApiClient::unsigned(&config)?;
    if let Ok(health) = client.get("/healthz").await {
        println!("status: {}", health["status"].as_str().unwrap_or("unknown"));
        println!("uptime_secs: {}", health["uptime_secs"]);
        println!("provider: {}", health["provider"]);
    }
    Ok(())
}
