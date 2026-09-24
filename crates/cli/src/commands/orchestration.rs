use clap::{Args, Subcommand};
use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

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
}

pub async fn run(args: OrchestrationArgs) -> Result<()> {
    let path = match args.action {
        OrchestrationAction::Profiles => "/api/orchestration/profiles",
        OrchestrationAction::Status => "/api/orchestration/status",
    };
    let result = ApiClient::try_new()?.pilot_get(path).await?;
    println!(
        "{}",
        serde_json::to_string_pretty(&result)
            .map_err(|_| AppError::Agent("Cannot render pilot status".into()))?
    );
    Ok(())
}
