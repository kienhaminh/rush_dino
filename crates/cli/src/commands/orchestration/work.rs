use std::path::PathBuf;

use clap::{Args, Subcommand};
use rushdino_common::{
    orchestration::{
        parse_cancel, parse_create_work, CancelCommand, CancelOperation, CancelPayload,
        CreateWorkCommand,
    },
    AppError, Result,
};
use uuid::Uuid;

use crate::api_client::ApiClient;

mod envelope;
mod ids;
mod reconcile;

use ids::validate_command_id;
pub(super) use ids::validate_work_id;

#[derive(Args, Debug)]
pub struct WorkArgs {
    #[command(subcommand)]
    action: WorkAction,
}

#[derive(Subcommand, Debug)]
enum WorkAction {
    /// Create a Work and retain its exact command envelope at PATH.
    Submit {
        #[arg(long)]
        request: String,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long = "criteria")]
        criteria: Vec<String>,
        #[arg(long)]
        workspace_profile_id: String,
        #[arg(long)]
        base_ref: String,
        #[arg(long)]
        scope_profile_id: String,
        #[arg(long)]
        budget_profile_id: String,
        #[arg(long)]
        conversation_id: Option<String>,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Replay a previously retained create envelope without changing its IDs or body.
    Retry {
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Read the current authoritative Work snapshot, including planning attempts.
    Status { work_id: String },
    /// Read the admitted immutable plan revision and planning attempt diagnostics.
    Plan { work_id: String },
    /// Read a registered immutable candidate manifest or its binary Git diff.
    Artifact {
        work_id: String,
        artifact_id: String,
        #[arg(long)]
        diff: bool,
    },
    /// Read ordered Work events after a cursor.
    Events {
        work_id: String,
        #[arg(long, default_value_t = 0)]
        after: u64,
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
        limit: u16,
    },
    /// Read the durable receipt for a create command.
    Receipt { work_id: String, command_id: String },
    /// Resume a waiting Work and retain its exact command envelope at PATH.
    Resume {
        work_id: String,
        #[arg(long)]
        expected_work_version: u64,
        #[arg(long)]
        connection_id: Option<String>,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Replay a retained Work resume envelope against its original Work.
    ResumeRetry {
        work_id: String,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Inspect interrupted execution evidence; never force success or clear unknown.
    Reconcile {
        work_id: String,
        #[arg(long)]
        expected_work_version: u64,
        #[arg(long)]
        expected_revision_id: Option<String>,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Replay an unchanged reconciliation request against its original Work.
    ReconcileRetry {
        work_id: String,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Cancel a Work and retain its exact command envelope at PATH. The receipt means
    /// the launch fence is durable; read status to see whether processes stopped.
    Cancel {
        work_id: String,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
    /// Replay a retained cancel envelope; the server continues any pending cleanup.
    CancelRetry {
        work_id: String,
        #[arg(long, value_name = "PATH")]
        envelope: PathBuf,
    },
}

pub async fn run(args: WorkArgs) -> Result<()> {
    match args.action {
        WorkAction::Submit {
            request,
            objective,
            criteria,
            workspace_profile_id,
            base_ref,
            scope_profile_id,
            budget_profile_id,
            conversation_id,
            envelope: path,
        } => {
            let command = CreateWorkCommand {
                schema_version: 1,
                command_id: Uuid::new_v4().to_string(),
                work_id: format!("work_{}", Uuid::new_v4()),
                expected_work_version: 0,
                expected_revision_id: None,
                request,
                objective,
                criteria,
                workspace_profile_id,
                base_ref,
                scope_profile_id,
                budget_profile_id,
                conversation_id,
            };
            let bytes = serde_json::to_vec(&command)
                .map_err(|_| AppError::Validation("Cannot serialize Work envelope".into()))?;
            validate_envelope(&bytes)?;
            let retained = persist_envelope(&path, &bytes).await?;
            let result = submit_bytes(&retained, &bytes).await?;
            eprintln!("Work envelope retained at {}", retained.display());
            print_json(&result)
        }
        WorkAction::Retry { envelope: path } => {
            let (retained, bytes) = read_envelope(&path).await?;
            validate_envelope(&bytes)?;
            let result = submit_bytes(&retained, &bytes).await?;
            print_json(&result)
        }
        WorkAction::Status { work_id } => {
            let work_id = validate_work_id(&work_id)?;
            let result = ApiClient::try_new()?
                .pilot_get(&format!("/api/orchestration/works/{work_id}"))
                .await?;
            print_json(&result)
        }
        WorkAction::Plan { work_id } => {
            let work_id = validate_work_id(&work_id)?;
            let result = ApiClient::try_new()?
                .pilot_get(&format!("/api/orchestration/works/{work_id}/plan"))
                .await?;
            print_json(&result)
        }
        WorkAction::Artifact {
            work_id,
            artifact_id,
            diff,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let id = Uuid::parse_str(&artifact_id)
                .map_err(|_| AppError::Validation("Invalid artifact ID".into()))?;
            if id.to_string() != artifact_id {
                return Err(AppError::Validation("Invalid artifact ID".into()));
            }
            let result = ApiClient::try_new()?
                .pilot_get(&format!(
                    "/api/orchestration/works/{work_id}/artifacts/{artifact_id}"
                ))
                .await?;
            if diff {
                let encoded = result["diffHex"]
                    .as_str()
                    .ok_or_else(|| AppError::Validation("Candidate diff is missing".into()))?;
                let bytes = hex::decode(encoded)
                    .map_err(|_| AppError::Validation("Candidate diff is corrupt".into()))?;
                use std::io::Write as _;
                std::io::stdout().write_all(&bytes)?;
                Ok(())
            } else {
                print_json(&result)
            }
        }
        WorkAction::Events {
            work_id,
            after,
            limit,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let result = ApiClient::try_new()?
                .pilot_get(&format!(
                    "/api/orchestration/works/{work_id}/events?after={after}&limit={limit}"
                ))
                .await?;
            print_json(&result)
        }
        WorkAction::Receipt {
            work_id,
            command_id,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let command_id = validate_command_id(&command_id)?;
            let result = ApiClient::try_new()?
                .pilot_get(&format!(
                    "/api/orchestration/works/{work_id}/commands/{command_id}"
                ))
                .await?;
            print_json(&result)
        }
        WorkAction::Resume {
            work_id,
            expected_work_version,
            connection_id,
            envelope: path,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let connection_id = connection_id
                .as_deref()
                .map(super::connections::validate_connection_id)
                .transpose()?;
            let command = serde_json::json!({
                "schemaVersion": 1,
                "commandId": Uuid::new_v4().to_string(),
                "operation": "resume",
                "expectedWorkVersion": expected_work_version,
                "expectedRevisionId": null,
                "payload": {
                    "preferredConnectionId": connection_id,
                    "task": "planner"
                }
            });
            let bytes = serde_json::to_vec(&command)
                .map_err(|_| AppError::Validation("Cannot serialize resume envelope".into()))?;
            super::connections::validate_resume_bytes(&bytes)?;
            let retained = super::connections::persist_resume(&path, work_id, &bytes).await?;
            let result = super::connections::post_resume(&retained, work_id, &bytes).await?;
            eprintln!("Work resume envelope retained at {}", retained.display());
            print_json(&result)
        }
        WorkAction::ResumeRetry {
            work_id,
            envelope: path,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let (retained, bytes) = super::connections::read_resume(&path, work_id).await?;
            super::connections::validate_resume_bytes(&bytes)?;
            let result = super::connections::post_resume(&retained, work_id, &bytes).await?;
            print_json(&result)
        }
        WorkAction::Reconcile {
            work_id,
            expected_work_version,
            expected_revision_id,
            envelope,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let value = reconcile::submit(
                work_id,
                expected_work_version,
                expected_revision_id,
                &envelope,
            )
            .await?;
            print_json(&value)
        }
        WorkAction::ReconcileRetry { work_id, envelope } => {
            let work_id = validate_work_id(&work_id)?;
            let value = reconcile::retry(work_id, &envelope).await?;
            print_json(&value)
        }
        WorkAction::Cancel {
            work_id,
            envelope: path,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let command = CancelCommand {
                schema_version: 1,
                command_id: Uuid::new_v4().to_string(),
                operation: CancelOperation::Cancel,
                payload: CancelPayload::default(),
            };
            let bytes = serde_json::to_vec(&command)
                .map_err(|_| AppError::Validation("Cannot serialize cancel envelope".into()))?;
            validate_cancel_bytes(&bytes)?;
            let retained = super::connections::persist_cancel(&path, work_id, &bytes).await?;
            let result = post_cancel(&retained, work_id, &bytes).await?;
            eprintln!("Work cancel envelope retained at {}", retained.display());
            print_json(&result)
        }
        WorkAction::CancelRetry {
            work_id,
            envelope: path,
        } => {
            let work_id = validate_work_id(&work_id)?;
            let (retained, bytes) = super::connections::read_cancel(&path, work_id).await?;
            validate_cancel_bytes(&bytes)?;
            let result = post_cancel(&retained, work_id, &bytes).await?;
            print_json(&result)
        }
    }
}

fn validate_cancel_bytes(bytes: &[u8]) -> Result<()> {
    parse_cancel(bytes)
        .map(|_| ())
        .map_err(AppError::Validation)
}

async fn post_cancel(
    path: &std::path::Path,
    work_id: &str,
    bytes: &[u8],
) -> Result<serde_json::Value> {
    let result = async {
        ApiClient::try_new()?
            .pilot_post_bytes(
                &format!("/api/orchestration/works/{work_id}/commands"),
                bytes,
            )
            .await
    }
    .await;
    result.map_err(|error| {
        AppError::Agent(format!(
            "Work cancel failed; retained envelope: {}. Retry the exact command with `rushdino orchestration work cancel-retry {work_id} --envelope {}`. {error}",
            path.display(),
            path.display()
        ))
    })
}

fn validate_envelope(bytes: &[u8]) -> Result<()> {
    parse_create_work(bytes)
        .map(|_| ())
        .map_err(AppError::Validation)
}

pub(super) async fn persist_envelope(path: &std::path::Path, bytes: &[u8]) -> Result<PathBuf> {
    let path = path.to_path_buf();
    let bytes = bytes.to_vec();
    tokio::task::spawn_blocking(move || envelope::persist_new(&path, &bytes))
        .await
        .map_err(|_| AppError::Agent("Work envelope persistence task failed".into()))?
}

pub(super) async fn read_envelope(path: &std::path::Path) -> Result<(PathBuf, Vec<u8>)> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || envelope::read_retained(&path))
        .await
        .map_err(|_| AppError::Agent("Work envelope read task failed".into()))?
}

async fn submit_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<serde_json::Value> {
    let result = async {
        ApiClient::try_new()?
            .pilot_post_bytes("/api/orchestration/works", bytes)
            .await
    }
    .await;
    result.map_err(|error| {
        AppError::Agent(format!(
            "Work submission failed; retained envelope: {}. Retry the exact command with `rushdino orchestration work retry --envelope {}`. {error}",
            path.display(),
            path.display()
        ))
    })
}

fn print_json(value: &serde_json::Value) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value)
            .map_err(|_| AppError::Agent("Cannot render orchestration response".into()))?
    );
    Ok(())
}
