use colored::Colorize;
use reqwest::Method;
use serde_json::Value;

use rushdino_common::{AppConfig, AppError, Result};

use crate::api_client::ApiClient;

pub async fn run() -> Result<()> {
    let manager = crate::service::detect()?;
    let service_running = manager.is_running();

    let config = AppConfig::load()?;
    let client = ApiClient::unsigned(&config)?;
    match client.send(Method::GET, "/healthz", None).await {
        Ok((status, body)) if (200..300).contains(&status) => {
            if service_running {
                println!("{}", manager.status_line());
            } else {
                println!("{}", "RushDino is running (foreground)".green());
            }
            let health: Value = serde_json::from_str(&body).unwrap_or_default();
            println!(
                "status: {}",
                health["status"].as_str().unwrap_or("unknown")
            );
            println!("uptime_secs: {}", health["uptime_secs"]);
            println!("provider: {}", health["provider"]);
            Ok(())
        }
        Ok((status, body)) => {
            if service_running {
                println!("{}", manager.status_line());
            }
            Err(AppError::Agent(format!(
                "server health check returned HTTP {status}: {}",
                body.trim()
            )))
        }
        Err(err) => {
            if service_running {
                println!("{}", manager.status_line());
                Err(err)
            } else {
                println!("{}", "RushDino is not running".yellow());
                Err(AppError::Agent("RushDino is not running".into()))
            }
        }
    }
}
