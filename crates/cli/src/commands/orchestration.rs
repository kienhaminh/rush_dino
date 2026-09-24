use clap::{Args, Subcommand};
use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

mod work;

#[derive(Args, Debug)]
pub struct OrchestrationArgs {
    #[command(subcommand)]
    action: OrchestrationAction,
}

#[derive(Subcommand, Debug)]
enum OrchestrationAction {
    /// Inspect validated workspace, scope, budget and connection choices.
    Profiles,
    /// Inspect setup status. Pilot execution is not available yet.
    Status,
    /// Submit and inspect durable pilot Work records.
    Work(Box<work::WorkArgs>),
}

pub async fn run(args: OrchestrationArgs) -> Result<()> {
    match args.action {
        OrchestrationAction::Profiles => inspect("/api/orchestration/profiles").await,
        OrchestrationAction::Status => inspect("/api/orchestration/status").await,
        OrchestrationAction::Work(args) => work::run(*args).await,
    }
}

async fn inspect(path: &str) -> Result<()> {
    let result = ApiClient::try_new()?.pilot_get(path).await?;
    print_json(&result, "Cannot render pilot status")
}

fn print_json(value: &serde_json::Value, error: &str) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|_| AppError::Agent(error.into()))?
    );
    Ok(())
}
