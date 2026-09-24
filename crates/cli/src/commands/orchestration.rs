use clap::{Args, Subcommand};
use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

mod connections;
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
    /// Inspect sanitized task-scoped connection readiness.
    Connections {
        #[arg(long)]
        work_id: Option<String>,
        #[arg(long, value_enum)]
        task: Option<connections::Task>,
    },
    /// Record a classified connection probe and retain it for exact retry.
    Probe(connections::ProbeArgs),
    /// Replay a retained probe against its original connection.
    ProbeRetry(connections::ProbeRetryArgs),
}

pub async fn run(args: OrchestrationArgs) -> Result<()> {
    match args.action {
        OrchestrationAction::Profiles => inspect("/api/orchestration/profiles").await,
        OrchestrationAction::Status => inspect("/api/orchestration/status").await,
        OrchestrationAction::Work(args) => work::run(*args).await,
        OrchestrationAction::Connections { work_id, task } => {
            connections::list(work_id.as_deref(), task).await
        }
        OrchestrationAction::Probe(args) => connections::probe(args).await,
        OrchestrationAction::ProbeRetry(args) => connections::probe_retry(args).await,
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
