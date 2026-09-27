//! The host side of a script worker: it hands the worker its immutable
//! source and input once, admits every `rd.call` as a child request of the
//! task with a runtime-assigned request ID, and records each child before
//! and after admission. The outcome `execution.get` reports is built from
//! these records, not from what the script chose to return.
use std::sync::Arc;

use rushdino_common::commands::{CommandError, CommandResult, ErrorCode, PROTOCOL_VERSION};
use rushdino_supervisor::channel::REQUEST_MAX;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use super::{
    channel::{read_frame, write_frame, Origin},
    tasks::now,
    CommandService,
};

const FAILED_STATES: [&str; 4] = ["failed", "expired", "cancelled", "unknown"];

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "script persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "script persistence is unavailable",
    )
}

/// Serves one worker until it reports completion or its connection ends.
pub(crate) async fn host(
    service: Arc<CommandService>,
    origin: Origin,
    stream: tokio::net::UnixStream,
) -> std::io::Result<()> {
    let pool = service.tasks.shared_pool();
    let claimed = sqlx::query(
        "UPDATE command_scripts SET claimed_at = ? WHERE execution_id = ? AND claimed_at IS NULL \
         RETURNING source_artifact_id, input_artifact_id, limits",
    )
    .bind(now())
    .bind(&origin.execution_id)
    .fetch_optional(pool.as_ref())
    .await
    .map_err(std::io::Error::other)?;
    let Some(claimed) = claimed else {
        return Ok(());
    };
    let limits: Value =
        serde_json::from_str(&claimed.get::<String, _>("limits")).unwrap_or_default();
    let start = match start_frame(&service, &origin, &claimed, &limits).await {
        Ok(start) => start,
        Err(error) => {
            tracing::warn!(
                message = error.message,
                execution = origin.execution_id,
                "script start unavailable"
            );
            return Ok(());
        }
    };
    let (mut reader, mut writer) = stream.into_split();
    let (replies, mut outgoing) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(frame) = outgoing.recv().await {
            if write_frame(&mut writer, &frame).await.is_err() {
                break;
            }
        }
    });
    let _ = replies.send(start);
    let max_calls = limits["maxCalls"].as_u64().unwrap_or(0);
    let output_max = limits["outputBytes"].as_u64().unwrap_or(0);
    let mut next = 1u64;
    let mut output = 0u64;
    while let Some(frame) = read_frame(&mut reader, REQUEST_MAX).await? {
        match frame["kind"].as_str() {
            Some("call") => {
                let Some(sequence) = frame["id"].as_u64().filter(|id| *id == next) else {
                    return Ok(());
                };
                next += 1;
                if sequence > max_calls {
                    let _ = replies
                        .send(json!({"kind": "refused", "id": sequence, "reason": "calls_limit"}));
                    continue;
                }
                call(&service, &pool, &origin, sequence, &frame, replies.clone()).await;
            }
            Some("emit") => {
                let size = frame.to_string().len() as u64;
                if output + size > output_max {
                    continue;
                }
                output += size;
                sqlx::query(
                    "UPDATE command_scripts SET emitted = json_insert(emitted, '$[#]', json(?)), \
                     output_bytes = output_bytes + ? WHERE execution_id = ?",
                )
                .bind(frame["value"].to_string())
                .bind(i64::try_from(size).unwrap_or(i64::MAX))
                .bind(&origin.execution_id)
                .execute(pool.as_ref())
                .await
                .map_err(std::io::Error::other)?;
            }
            Some("complete") => {
                complete(&pool, &origin.execution_id, &frame, output_max - output).await?;
                return Ok(());
            }
            _ => return Ok(()),
        }
    }
    Ok(())
}

async fn start_frame(
    service: &CommandService,
    origin: &Origin,
    claimed: &SqliteRow,
    limits: &Value,
) -> Result<Value, CommandError> {
    let artifacts = &service.artifacts;
    let read = |id: String| async move {
        let artifact = artifacts.owned(&origin.task_id, &id).await?;
        let size = usize::try_from(artifact.size).unwrap_or(usize::MAX);
        artifacts.read_range(&artifact, 0, size).await
    };
    let source = String::from_utf8(read(claimed.get("source_artifact_id")).await?)
        .map_err(|_| CommandError::new(ErrorCode::InvalidEncoding, "the source is not UTF-8"))?;
    let input: Value = serde_json::from_slice(&read(claimed.get("input_artifact_id")).await?)
        .map_err(|_| CommandError::invalid("the stored input is not JSON"))?;
    let binding = service.tasks.for_domain(&origin.task_id).await?;
    Ok(json!({
        "kind": "start",
        "source": source,
        "input": input,
        "limits": limits,
        "context": {
            "taskId": origin.task_id,
            "executionId": origin.execution_id,
            "projectId": binding.project_id,
            "protocolVersion": PROTOCOL_VERSION,
        },
    }))
}

/// Records the child, then admits it and settles the record with its
/// receipt; the reply reaches the worker only after both.
async fn call(
    service: &Arc<CommandService>,
    pool: &Arc<SqlitePool>,
    origin: &Origin,
    sequence: u64,
    frame: &Value,
    replies: tokio::sync::mpsc::UnboundedSender<Value>,
) {
    let command_id = frame["commandId"].as_str().unwrap_or_default().to_owned();
    let request_id = frame["requestId"].as_str().map_or_else(
        || format!("{}:{sequence}", origin.execution_id),
        str::to_owned,
    );
    let recorded = sqlx::query(
        "INSERT INTO command_script_calls (execution_id, sequence, request_id, command_id, status, \
         created_at) VALUES (?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&origin.execution_id)
    .bind(i64::try_from(sequence).unwrap_or(i64::MAX))
    .bind(&request_id)
    .bind(&command_id)
    .bind(now())
    .execute(pool.as_ref())
    .await;
    if let Err(error) = recorded {
        tracing::error!(%error, "script call was not recorded");
        let _ = replies
            .send(json!({"kind": "refused", "id": sequence, "reason": "journal_unavailable"}));
        return;
    }
    let version = service
        .registry
        .catalog()
        .command(&command_id)
        .map_or(1, |contract| contract.contract_version);
    let envelope = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "commandId": command_id,
        "contractVersion": version,
        "requestId": request_id,
        "arguments": frame["arguments"],
    });
    let (service, pool, origin) = (service.clone(), pool.clone(), origin.clone());
    tokio::spawn(async move {
        let result = service.invoke_in_domain(&origin.task_id, envelope).await;
        let status = serde_json::to_value(result.status).unwrap_or_default();
        let settled = sqlx::query(
            "UPDATE command_script_calls SET status = ?, error_code = ?, invocation_id = ?, \
             child_execution_id = ?, replayed = ?, settled_at = ? WHERE execution_id = ? AND sequence = ?",
        )
        .bind(status.as_str().unwrap_or("unknown"))
        .bind(
            result
                .error
                .as_ref()
                .and_then(|e| serde_json::to_value(e.code).ok())
                .and_then(|c| c.as_str().map(str::to_owned)),
        )
        .bind(&result.invocation_id)
        .bind(&result.execution_id)
        .bind(result.replayed)
        .bind(now())
        .bind(&origin.execution_id)
        .bind(i64::try_from(sequence).unwrap_or(i64::MAX))
        .execute(pool.as_ref())
        .await;
        if let Err(error) = settled {
            tracing::error!(%error, "script call was not settled");
        }
        let _ = replies.send(json!({"kind": "result", "id": sequence, "result": result}));
    });
}

/// Settles the host calls a script left pending when its host went away,
/// each from its own invocation receipt or pending approval. Nothing is
/// admitted again.
pub(crate) async fn reconcile_calls(
    pool: &SqlitePool,
    execution_id: &str,
    task_id: &str,
) -> Result<(), sqlx::Error> {
    let pending: Vec<(i64, String)> = sqlx::query_as(
        "SELECT sequence, request_id FROM command_script_calls \
         WHERE execution_id = ? AND status = 'pending' ORDER BY sequence",
    )
    .bind(execution_id)
    .fetch_all(pool)
    .await?;
    for (sequence, request_id) in pending {
        let invocation: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT invocation_id, result FROM command_invocations WHERE task_id = ? AND request_id = ?",
        )
        .bind(task_id)
        .bind(&request_id)
        .fetch_optional(pool)
        .await?;
        let awaiting: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM command_approvals WHERE task_id = ? AND request_id = ? \
             AND state = 'pending')",
        )
        .bind(task_id)
        .bind(&request_id)
        .fetch_one(pool)
        .await?;
        let receipt = invocation
            .as_ref()
            .and_then(|(_, result)| result.as_deref())
            .and_then(|text| serde_json::from_str::<CommandResult>(text).ok());
        let (status, code, child, recovered) = match (&invocation, receipt) {
            (_, Some(receipt)) => (
                serde_json::to_value(receipt.status)
                    .ok()
                    .and_then(|s| s.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "unknown".to_owned()),
                receipt
                    .error
                    .as_ref()
                    .and_then(|e| serde_json::to_value(e.code).ok())
                    .and_then(|c| c.as_str().map(str::to_owned)),
                receipt.execution_id,
                "receipt",
            ),
            (Some(_), None) => (
                "unknown".to_owned(),
                None,
                None,
                "interrupted_without_receipt",
            ),
            (None, None) if awaiting => (
                "awaiting_approval".to_owned(),
                None,
                None,
                "pending_approval",
            ),
            (None, None) => ("not_admitted".to_owned(), None, None, "never_admitted"),
        };
        sqlx::query(
            "UPDATE command_script_calls SET status = ?, error_code = ?, invocation_id = ?, \
             child_execution_id = ?, recovered = ?, settled_at = ? \
             WHERE execution_id = ? AND sequence = ? AND status = 'pending'",
        )
        .bind(status)
        .bind(code)
        .bind(invocation.map(|(id, _)| id))
        .bind(child)
        .bind(recovered)
        .bind(now())
        .bind(execution_id)
        .bind(sequence)
        .execute(pool)
        .await?;
    }
    Ok(())
}

async fn complete(
    pool: &SqlitePool,
    execution_id: &str,
    frame: &Value,
    output_left: u64,
) -> std::io::Result<()> {
    let completion = match frame["completion"].as_str() {
        Some(c @ ("returned" | "threw" | "limit" | "stalled")) => c,
        _ => return Ok(()),
    };
    let value = frame["value"].to_string();
    let (completion, reason, value) =
        if completion == "returned" && value.len() as u64 > output_left {
            ("limit", Some("output"), None)
        } else {
            (
                completion,
                frame["reason"].as_str(),
                (completion == "returned").then_some(value),
            )
        };
    let error = frame["error"]
        .is_object()
        .then(|| frame["error"].to_string());
    sqlx::query(
        "UPDATE command_scripts SET completion = ?, reason = ?, value = ?, error = ?, completed_at = ? \
         WHERE execution_id = ? AND completion IS NULL",
    )
    .bind(completion)
    .bind(reason)
    .bind(value)
    .bind(error)
    .bind(now())
    .bind(execution_id)
    .execute(pool)
    .await
    .map_err(std::io::Error::other)?;
    Ok(())
}

/// The mandatory outcome of a script execution: completion, selected
/// output and every child call with its settled state.
pub(crate) async fn outcome(pool: &SqlitePool, row: &SqliteRow) -> Result<Value, CommandError> {
    let id: String = row.get("id");
    let state: String = row.get("state");
    let script = sqlx::query("SELECT * FROM command_scripts WHERE execution_id = ?")
        .bind(&id)
        .fetch_one(pool)
        .await
        .map_err(store_error)?;
    let calls = sqlx::query(
        "SELECT c.*, e.state AS child_state FROM command_script_calls c \
         LEFT JOIN command_executions e ON e.id = c.child_execution_id \
         WHERE c.execution_id = ? ORDER BY c.sequence",
    )
    .bind(&id)
    .fetch_all(pool)
    .await
    .map_err(store_error)?;
    let parse = |column: &str| -> Value {
        script
            .get::<Option<String>, _>(column)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null)
    };
    let completion = script
        .get::<Option<String>, _>("completion")
        .unwrap_or_else(|| {
            let host_lost = row.get::<Option<String>, _>("stop_reason").as_deref()
                == Some(super::process::reason::HOST_LOST);
            match state.as_str() {
                _ if host_lost => "interrupted",
                "queued" | "running" | "cancel_requested" => "running",
                "expired" => "expired",
                "cancelled" => "cancelled",
                "unknown" => "unknown",
                _ => "crashed",
            }
            .to_owned()
        });
    let children: Vec<Value> = calls
        .iter()
        .map(|call| {
            json!({
                "sequence": call.get::<i64, _>("sequence"),
                "requestId": call.get::<String, _>("request_id"),
                "commandId": call.get::<String, _>("command_id"),
                "status": call.get::<String, _>("status"),
                "errorCode": call.get::<Option<String>, _>("error_code"),
                "invocationId": call.get::<Option<String>, _>("invocation_id"),
                "executionId": call.get::<Option<String>, _>("child_execution_id"),
                "executionState": call.get::<Option<String>, _>("child_state"),
                "replayed": call.get::<bool, _>("replayed"),
                "recovered": call.get::<Option<String>, _>("recovered"),
            })
        })
        .collect();
    let failed = children
        .iter()
        .filter(|c| {
            c["status"] == "failed"
                || c["executionState"]
                    .as_str()
                    .is_some_and(|s| FAILED_STATES.contains(&s))
        })
        .count();
    let pending = children.iter().filter(|c| c["status"] == "pending").count();
    Ok(json!({
        "completion": completion,
        "reason": script.get::<Option<String>, _>("reason"),
        "error": parse("error"),
        "value": parse("value"),
        "emitted": parse("emitted"),
        "outputBytes": script.get::<i64, _>("output_bytes"),
        "source": {
            "artifactId": script.get::<String, _>("source_artifact_id"),
            "sha256": script.get::<String, _>("source_sha256"),
        },
        "inputArtifactId": script.get::<String, _>("input_artifact_id"),
        "limits": parse("limits"),
        "children": children,
        "failedChildren": failed,
        "pendingChildren": pending,
    }))
}
