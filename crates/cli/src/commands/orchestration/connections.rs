use std::path::PathBuf;

use clap::{Args, ValueEnum};
use rushdino_common::{orchestration::parse_probe, AppError, Result};
use serde_json::json;
use uuid::Uuid;

use crate::api_client::ApiClient;

mod envelope;
pub(super) use envelope::{persist_reconcile, read_reconcile};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Task {
    Planner,
    Code,
    Test,
    Review,
}

impl Task {
    fn as_str(self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Code => "code",
            Self::Test => "test",
            Self::Review => "review",
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ProbeClassArg {
    Metadata,
    Protocol,
    Auth,
    Inference,
    Tool,
    Lifecycle,
}

impl ProbeClassArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Protocol => "protocol",
            Self::Auth => "auth",
            Self::Inference => "inference",
            Self::Tool => "tool",
            Self::Lifecycle => "lifecycle",
        }
    }
}

#[derive(Args, Debug)]
pub struct ProbeArgs {
    connection_id: String,
    #[arg(long)]
    work_id: Option<String>,
    #[arg(long)]
    expected_work_version: Option<u64>,
    #[arg(long)]
    context_fingerprint: String,
    #[arg(long, value_enum)]
    task: Task,
    #[arg(long, value_enum)]
    class: ProbeClassArg,
    #[arg(long)]
    requested_model: Option<String>,
    #[arg(long, value_name = "PATH")]
    envelope: PathBuf,
}

#[derive(Args, Debug)]
pub struct ProbeRetryArgs {
    connection_id: String,
    #[arg(long, value_name = "PATH")]
    envelope: PathBuf,
}

pub async fn list(work_id: Option<&str>, task: Option<Task>) -> Result<()> {
    let work_id = work_id.map(super::work::validate_work_id).transpose()?;
    let mut query = Vec::new();
    if let Some(task) = task {
        query.push(format!("task={}", task.as_str()));
    }
    if let Some(work_id) = work_id {
        query.push(format!("workId={work_id}"));
    }
    let suffix = if query.is_empty() {
        String::new()
    } else {
        format!("?{}", query.join("&"))
    };
    let result = ApiClient::try_new()?
        .pilot_get(&format!("/api/orchestration/connections{suffix}"))
        .await?;
    super::print_json(&result, "Cannot render orchestration connections")
}

pub async fn probe(args: ProbeArgs) -> Result<()> {
    let connection_id = validate_connection_id(&args.connection_id)?;
    let work_id = args
        .work_id
        .as_deref()
        .map(super::work::validate_work_id)
        .transpose()?;
    let expected_work_version = match (work_id.is_some(), args.expected_work_version) {
        (true, Some(version)) => version,
        (true, None) => {
            return Err(AppError::Validation(
                "--expected-work-version is required with --work-id".into(),
            ));
        }
        (false, None) => 0,
        (false, Some(0)) => 0,
        (false, Some(_)) => {
            return Err(AppError::Validation(
                "Setup probes use expected work version 0".into(),
            ));
        }
    };
    let command = json!({
        "schemaVersion": 1,
        "commandId": Uuid::new_v4().to_string(),
        "workId": work_id,
        "expectedWorkVersion": expected_work_version,
        "expectedRevisionId": null,
        "contextFingerprint": args.context_fingerprint,
        "task": args.task.as_str(),
        "class": args.class.as_str(),
        "requestedModel": args.requested_model,
    });
    let bytes = serde_json::to_vec(&command)
        .map_err(|_| AppError::Validation("Cannot serialize probe envelope".into()))?;
    // The shared typed parser rejects duplicate/unknown keys and unsafe domain fields.
    parse_probe(&bytes).map_err(AppError::Validation)?;

    let retained = envelope::persist_probe(&args.envelope, connection_id, &bytes).await?;
    let result = post_retained(
        &retained,
        connection_id,
        &bytes,
        "Connection probe",
        "probe-retry",
    )
    .await?;
    eprintln!("Probe envelope retained at {}", retained.display());
    super::print_json(&result, "Cannot render connection probe receipt")
}

pub async fn probe_retry(args: ProbeRetryArgs) -> Result<()> {
    let connection_id = validate_connection_id(&args.connection_id)?;
    let (retained, bytes) = envelope::read_probe(&args.envelope, connection_id).await?;
    parse_probe(&bytes).map_err(AppError::Validation)?;
    let result = post_retained(
        &retained,
        connection_id,
        &bytes,
        "Connection probe retry",
        "probe-retry",
    )
    .await?;
    super::print_json(&result, "Cannot render connection probe receipt")
}

pub(super) async fn persist_resume(
    path: &std::path::Path,
    work_id: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    envelope::persist_resume(path, work_id, bytes).await
}

pub(super) async fn read_resume(
    path: &std::path::Path,
    work_id: &str,
) -> Result<(PathBuf, Vec<u8>)> {
    envelope::read_resume(path, work_id).await
}

pub(super) async fn persist_cancel(
    path: &std::path::Path,
    work_id: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    envelope::persist_cancel(path, work_id, bytes).await
}

pub(super) async fn read_cancel(
    path: &std::path::Path,
    work_id: &str,
) -> Result<(PathBuf, Vec<u8>)> {
    envelope::read_cancel(path, work_id).await
}

pub(super) async fn post_resume(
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
    result.map_err(|_| {
        AppError::Agent(format!(
            "Work resume failed; retained envelope: {}. Retry the exact command with `rushdino orchestration work resume-retry {work_id} --envelope {}`.",
            path.display(),
            path.display()
        ))
    })
}

async fn post_retained(
    retained: &std::path::Path,
    connection_id: &str,
    bytes: &[u8],
    operation: &str,
    retry_command: &str,
) -> Result<serde_json::Value> {
    let result = async {
        ApiClient::try_new()?
            .pilot_post_bytes(
                &format!("/api/orchestration/connections/{connection_id}/probes"),
                bytes,
            )
            .await
    }
    .await;
    result.map_err(|_| {
        AppError::Agent(format!(
            "{operation} failed; retained envelope: {}. Retry the exact command with `rushdino orchestration {retry_command} {connection_id} --envelope {}`.",
            retained.display(),
            retained.display()
        ))
    })
}

pub(super) fn validate_connection_id(id: &str) -> Result<&str> {
    let mut chars = id.chars();
    let valid = matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
        && id.len() <= 64;
    if valid {
        Ok(id)
    } else {
        Err(AppError::Validation("Invalid connection ID".into()))
    }
}

// Resume command serialization lives beside Work command construction, but its
// parser is imported here to keep retained envelope validation on one path.
pub(super) fn validate_resume_bytes(bytes: &[u8]) -> Result<()> {
    rushdino_common::orchestration::parse_resume(bytes)
        .map(|_| ())
        .map_err(AppError::Validation)
}
