//! Interrupted executions: recovery evidence pinned while a recovery is
//! open, and the operator's `execution.reconcile`, which records a
//! disposition for an unknown execution against authenticated evidence and
//! never launches anything.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;

use super::{
    artifact_store::{Encoding, NewArtifact},
    parse_arguments,
    process::page,
    tasks::{conflict, now},
    CommandHandler, CommandService, Invocation,
};

const EVIDENCE_MAX: usize = 16;
const NOTE_MAX: usize = 500;
const OUTPUT_TAIL: u64 = 4096;

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "reconciliation persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "reconciliation persistence is unavailable",
    )
}

fn stale(id: &str, state: &str, version: i64) -> CommandError {
    CommandError::new(
        ErrorCode::ExecutionStale,
        "the execution is not unknown at this version; read execution.get and retry with its version",
    )
    .with_details(json!({"executionId": id, "state": state, "version": version}))
}

fn insufficient(required: &str) -> CommandError {
    CommandError::new(
        ErrorCode::EvidenceInsufficient,
        "the evidence does not support this disposition",
    )
    .with_details(json!({"required": required}))
}

impl CommandService {
    /// Keeps a recovery artifact pinned for every unknown execution of an
    /// interrupted task, checked at start and on every execution change.
    pub(super) fn start_recovery_pins(self: &Arc<Self>) {
        let service = self.clone();
        let mut changes = self.processes.store.subscribe();
        tokio::spawn(async move {
            loop {
                if let Err(error) = service.pin_recoveries().await {
                    tracing::warn!(error = %error.message, "recovery evidence was not pinned");
                }
                if changes.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    async fn pin_recoveries(&self) -> Result<(), CommandError> {
        let open: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT e.id, e.task_id, e.invocation_id FROM command_executions e \
             JOIN command_tasks t ON t.id = e.task_id \
             WHERE e.state = 'unknown' AND t.interrupted_at IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM command_artifact_pins p \
               WHERE p.kind = 'recovery' AND p.reference = e.id)",
        )
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        for (id, task_id, invocation) in open {
            let binding = self.tasks.for_operator(&task_id).await?;
            let row = self.processes.store.owned(&id, &task_id).await?;
            let snapshot = self.recovery_snapshot(&row).await;
            let stored = self
                .artifacts
                .put(NewArtifact {
                    task: &binding,
                    invocation_id: &invocation,
                    producer: "execution.recovery",
                    bytes: serde_json::to_vec_pretty(&snapshot).unwrap_or_default(),
                    mime_type: "application/json",
                    encoding: Encoding::Utf8,
                    display_name: Some(&format!("recovery evidence for {id}")),
                })
                .await?;
            sqlx::query(
                "INSERT OR IGNORE INTO command_artifact_pins (artifact_id, kind, reference, created_at) \
                 VALUES (?, 'recovery', ?, ?)",
            )
            .bind(stored.row["artifactId"].as_str())
            .bind(&id)
            .bind(now())
            .execute(self.tasks.pool())
            .await
            .map_err(store_error)?;
        }
        Ok(())
    }

    /// The execution as recovery found it, with the tail of its output.
    async fn recovery_snapshot(&self, row: &sqlx::sqlite::SqliteRow) -> Value {
        let task_id: String = row.get("task_id");
        let parse = |column: &str| {
            row.get::<Option<String>, _>(column)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        };
        let tail = |name: &str| {
            let domain: Option<String> = row.get("domain_id");
            domain.map(|domain| {
                let path = self
                    .processes
                    .backend
                    .supervisor_home(&task_id)
                    .join("d")
                    .join(domain)
                    .join(name);
                let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                page(&path, size.saturating_sub(OUTPUT_TAIL), Some(OUTPUT_TAIL)).ok()
            })
        };
        json!({
            "executionId": row.get::<String, _>("id"),
            "taskId": task_id,
            "state": row.get::<String, _>("state"),
            "version": row.get::<i64, _>("version"),
            "argv": parse("argv"),
            "cwd": row.get::<String, _>("cwd"),
            "launch": parse("launch"),
            "cleanup": row.get::<Option<String>, _>("cleanup"),
            "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "stopEvidence": parse("stop_evidence"),
            "domainId": row.get::<Option<String>, _>("domain_id"),
            "supervisorBoot": row.get::<Option<String>, _>("supervisor_boot"),
            "policySha256": row.get::<Option<String>, _>("policy_sha256"),
            "stdoutTail": tail("stdout"),
            "stderrTail": tail("stderr"),
            "recordedAt": now(),
        })
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    ConfirmedSuccess,
    ConfirmedFailure,
    Abandoned,
}

impl Disposition {
    fn label(self) -> &'static str {
        match self {
            Self::ConfirmedSuccess => "confirmed_success",
            Self::ConfirmedFailure => "confirmed_failure",
            Self::Abandoned => "abandoned",
        }
    }

    fn outcome(self) -> &'static str {
        match self {
            Self::Abandoned => "abandoned_unknown",
            other => other.label(),
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum EvidenceRef {
    Supervisor,
    StopEvidence,
    Artifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Args {
    execution_id: String,
    expected_version: i64,
    disposition: Disposition,
    evidence: Vec<EvidenceRef>,
    note: Option<String>,
}

/// What the evidence establishes about an execution.
#[derive(Default)]
struct Proof {
    clean_exit: bool,
    stopped: bool,
}

pub struct Reconcile;

#[async_trait]
impl CommandHandler for Reconcile {
    fn command_id(&self) -> &'static str {
        "execution.reconcile"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        if !call.is_administrator() {
            return Err(CommandError::new(
                ErrorCode::CapabilityDenied,
                "only the signed operator reconciles executions",
            ));
        }
        let digest = format!("{:x}", Sha256::digest(arguments.to_string().as_bytes()));
        let args: Args = parse_arguments(arguments)?;
        if args.evidence.is_empty() || args.evidence.len() > EVIDENCE_MAX {
            return Err(CommandError::invalid(format!(
                "evidence must hold 1-{EVIDENCE_MAX} references"
            )));
        }
        if args
            .note
            .as_ref()
            .is_some_and(|n| n.chars().count() > NOTE_MAX)
        {
            return Err(CommandError::invalid(format!(
                "note is longer than {NOTE_MAX} characters"
            )));
        }
        let pool = call.tasks.pool();
        let prior: Option<(String, String)> = sqlx::query_as(
            "SELECT payload_digest, result FROM command_execution_reconciliations WHERE request_id = ?",
        )
        .bind(call.request_id)
        .fetch_optional(pool)
        .await
        .map_err(store_error)?;
        if let Some((stored, result)) = prior {
            if stored != digest {
                return Err(conflict(call.request_id));
            }
            let mut result: Value = serde_json::from_str(&result).unwrap_or_default();
            result["replayed"] = json!(true);
            return Ok(result);
        }
        let row = sqlx::query("SELECT * FROM command_executions WHERE id = ?")
            .bind(&args.execution_id)
            .fetch_optional(pool)
            .await
            .map_err(store_error)?
            .ok_or_else(|| {
                CommandError::new(ErrorCode::NotFound, "no execution has this id")
                    .with_details(json!({"executionId": args.execution_id}))
            })?;
        let state: String = row.get("state");
        let version: i64 = row.get("version");
        if row.get::<String, _>("kind") != "process" {
            return Err(CommandError::invalid(
                "only process executions are reconciled by this command",
            ));
        }
        if state != "unknown" || version != args.expected_version {
            return Err(stale(&args.execution_id, &state, version));
        }
        let task_id: String = row.get("task_id");
        let cleanup: Option<String> = row.get("cleanup");
        let mut proof = Proof {
            stopped: cleanup.as_deref() == Some("confirmed_stopped"),
            ..Proof::default()
        };
        let mut evidence = Vec::with_capacity(args.evidence.len());
        for reference in &args.evidence {
            evidence.push(
                validate(
                    call,
                    &args.execution_id,
                    &task_id,
                    &row,
                    reference,
                    &mut proof,
                )
                .await?,
            );
        }
        match args.disposition {
            Disposition::ConfirmedSuccess if !proof.clean_exit => {
                return Err(insufficient(
                    "an authenticated Supervisor record of a clean root exit with a confirmed stop",
                ))
            }
            Disposition::ConfirmedFailure if !proof.stopped => {
                return Err(insufficient(
                    "evidence that every member is confirmed stopped",
                ))
            }
            _ => {}
        }
        let parse = |column: &str| {
            row.get::<Option<String>, _>(column)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        };
        let previous = json!({
            "state": state,
            "version": version,
            "cleanup": cleanup,
            "launch": parse("launch"),
            "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "stopEvidence": parse("stop_evidence"),
        });
        let held = sqlx::query(
            "SELECT COUNT(*) AS n, COALESCE(SUM(estimated_cost_micro_usd), 0) AS cost, \
             COALESCE(SUM(estimated_tokens), 0) AS tokens FROM spend_ledger \
             WHERE origin = 'task' AND source_id = ? AND status IN ('reserved', 'unknown')",
        )
        .bind(&task_id)
        .fetch_one(pool)
        .await
        .map_err(store_error)?;
        let cost = json!({
            "processUsage": "not metered",
            "heldReservations": held.get::<i64, _>("n"),
            "heldEstimatedCostMicroUsd": held.get::<i64, _>("cost"),
            "heldEstimatedTokens": held.get::<i64, _>("tokens"),
            "treatment": "task spend without settled usage stays held at its reserved estimate",
        });
        let resulting = if args.disposition == Disposition::ConfirmedSuccess {
            "succeeded"
        } else {
            "failed"
        };
        let cleanup = if proof.stopped {
            Some("confirmed_stopped".to_owned())
        } else {
            cleanup
        };
        let reconciliation = format!("rcn_{}", uuid::Uuid::new_v4().simple());
        let mut data = json!({
            "reconciliationId": reconciliation,
            "executionId": args.execution_id,
            "taskId": task_id,
            "disposition": args.disposition.label(),
            "outcome": args.disposition.outcome(),
            "state": resulting,
            "version": version + 1,
            "cleanup": cleanup,
            "processMayAct": !proof.stopped,
            "previous": previous,
            "evidence": evidence,
            "cost": cost,
            "note": args.note,
            "replayed": false,
        });
        let now = now();
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let settled = sqlx::query(
            "UPDATE command_executions SET state = ?, outcome = ?, cleanup = ?, version = version + 1, \
             settled_at = COALESCE(settled_at, ?), updated_at = ? \
             WHERE id = ? AND state = 'unknown' AND version = ?",
        )
        .bind(resulting)
        .bind(args.disposition.outcome())
        .bind(&cleanup)
        .bind(&now)
        .bind(&now)
        .bind(&args.execution_id)
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected();
        if settled == 0 {
            return Err(stale(&args.execution_id, &state, version));
        }
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO command_execution_reconciliations (id, execution_id, task_id, \
             request_id, payload_digest, resolver, disposition, outcome, expected_version, prior_state, \
             prior, resulting_state, evidence, cost, note, result, created_at) \
             VALUES (?, ?, ?, ?, ?, 'operator', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&reconciliation)
        .bind(&args.execution_id)
        .bind(&task_id)
        .bind(call.request_id)
        .bind(&digest)
        .bind(args.disposition.label())
        .bind(args.disposition.outcome())
        .bind(args.expected_version)
        .bind(&state)
        .bind(data["previous"].to_string())
        .bind(resulting)
        .bind(data["evidence"].to_string())
        .bind(data["cost"].to_string())
        .bind(&args.note)
        .bind(data.to_string())
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected();
        if inserted == 0 {
            return Err(conflict(call.request_id));
        }
        if proof.stopped {
            sqlx::query(
                "UPDATE command_artifact_pins SET released_at = ? \
                 WHERE kind = 'recovery' AND reference = ? AND released_at IS NULL",
            )
            .bind(&now)
            .bind(&args.execution_id)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
        }
        tx.commit().await.map_err(store_error)?;
        call.processes.store.changed();
        data["taskState"] = json!(call.tasks.standing(&task_id).await?.state);
        if let Err(error) =
            sqlx::query("UPDATE command_execution_reconciliations SET result = ? WHERE id = ?")
                .bind(data.to_string())
                .bind(&reconciliation)
                .execute(pool)
                .await
        {
            tracing::error!(%error, reconciliation, "reconciliation result was not recorded");
        }
        Ok(data)
    }

    fn replayed(&self, data: &Value) -> bool {
        data["replayed"] == true
    }
}

/// Resolves one evidence reference against its authenticated source.
async fn validate(
    call: &Invocation<'_>,
    execution_id: &str,
    task_id: &str,
    row: &sqlx::sqlite::SqliteRow,
    reference: &EvidenceRef,
    proof: &mut Proof,
) -> Result<Value, CommandError> {
    match reference {
        EvidenceRef::Supervisor => {
            let processes = call.processes;
            let reply = match processes.backend.supervisor(task_id).await {
                Ok(supervisor) => processes
                    .backend
                    .request(
                        &supervisor,
                        json!({"type": "status", "execution": execution_id}),
                    )
                    .await
                    .map(|status| (status, supervisor.hello_reply())),
                Err(error) => Err(error),
            };
            let (status, hello) = match reply {
                Ok(reply) => reply,
                Err(error) => {
                    return Ok(json!({"kind": "supervisor", "reachable": false, "error": error}))
                }
            };
            if status.get("error").is_some() {
                return Ok(json!({
                    "kind": "supervisor",
                    "reachable": true,
                    "error": status["error"],
                    "journal": hello["journal"],
                }));
            }
            let domain: Option<String> = row.get("domain_id");
            let receipt = &status["receipt"];
            let same_domain = domain.is_none() || receipt["domain"].as_str() == domain.as_deref();
            let phase = receipt["phase"].as_str().unwrap_or_default();
            let confirmed = status["cleanup"] == "confirmed_stopped";
            if same_domain
                && confirmed
                && ["exited", "stopped", "lost", "launch_failed"].contains(&phase)
            {
                proof.stopped = true;
            }
            if same_domain
                && confirmed
                && phase == "exited"
                && status["rootExit"]["code"] == 0
                && status["rootExit"]["signal"].is_null()
            {
                proof.clean_exit = true;
            }
            Ok(json!({
                "kind": "supervisor",
                "reachable": true,
                "domainId": receipt["domain"],
                "bootId": receipt["boot"],
                "phase": phase,
                "rootExit": status["rootExit"],
                "cleanup": status["cleanup"],
                "stop": status["stop"],
                "journal": hello["journal"],
            }))
        }
        EvidenceRef::StopEvidence => Ok(json!({
            "kind": "stop_evidence",
            "cleanup": row.get::<Option<String>, _>("cleanup"),
            "stopEvidence": row
                .get::<Option<String>, _>("stop_evidence")
                .and_then(|text| serde_json::from_str::<Value>(&text).ok()),
        })),
        EvidenceRef::Artifact { artifact_id } => {
            let artifact = sqlx::query(
                "SELECT sha256, size_bytes, producer, state FROM command_artifacts WHERE id = ? AND task_id = ?",
            )
            .bind(artifact_id)
            .bind(task_id)
            .fetch_optional(call.tasks.pool())
            .await
            .map_err(store_error)?
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::NotFound,
                    "no artifact with this id belongs to the execution's task",
                )
                .with_details(json!({"artifactId": artifact_id}))
            })?;
            Ok(json!({
                "kind": "artifact",
                "artifactId": artifact_id,
                "sha256": artifact.get::<String, _>("sha256"),
                "sizeBytes": artifact.get::<i64, _>("size_bytes"),
                "producer": artifact.get::<String, _>("producer"),
                "state": artifact.get::<String, _>("state"),
            }))
        }
    }
}
