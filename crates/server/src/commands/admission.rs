//! Initial `exec.task` admission by the signed operator: one queued
//! assistant run and one task per principal and request ID.
use std::sync::Arc;

use rushdino_agent::{spend::Decision, AgentEngine};
use rushdino_common::commands::{
    CommandError, CommandRequest, CommandResult, CommandStatus, ErrorCode,
};
use rushdino_common::models::DESKTOP_CONVERSATION_ID;
use rushdino_security::grants::issue_task_credential;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    tasks::{self, conflict, deadline_after, now},
    CommandService, AGENT_CAPABILITIES,
};

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Reasoning,
    Observe,
    Auto,
}

impl Mode {
    pub(crate) fn require_reasoning(self) -> Result<(), CommandError> {
        if self == Mode::Reasoning {
            return Ok(());
        }
        Err(CommandError::new(
            ErrorCode::CommandUnavailable,
            "observe and auto modes need a validated JEV policy; only reasoning is admitted",
        )
        .with_details(json!({"reason": "jev_policy_unvalidated"})))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Limits {
    max_admissions: Option<i64>,
    deadline_ms: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InitialTask {
    project_id: String,
    conversation_id: String,
    objective: String,
    mode: Mode,
    #[serde(default)]
    checks: Vec<Value>,
    #[serde(default)]
    candidates: Vec<Value>,
    limits: Option<Limits>,
    grant: Option<GrantArgs>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GrantArgs {
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    approval_required: Vec<String>,
}

/// The capabilities an operator grants and those needing approval; only
/// task capabilities can be granted.
fn validate_grant(grant: Option<GrantArgs>) -> Result<(Vec<String>, Vec<String>), CommandError> {
    let grant = grant.unwrap_or_default();
    let mut capabilities = grant
        .capabilities
        .unwrap_or_else(|| AGENT_CAPABILITIES.iter().map(|c| (*c).to_owned()).collect());
    let denied = |capability: &str, why: &str| {
        CommandError::new(ErrorCode::CapabilityDenied, why.to_owned())
            .with_details(json!({"capability": capability}))
    };
    for capability in &capabilities {
        if !AGENT_CAPABILITIES.contains(&capability.as_str()) {
            return Err(denied(capability, "only task capabilities can be granted"));
        }
    }
    for capability in &grant.approval_required {
        if !capabilities.contains(capability) {
            return Err(denied(
                capability,
                "approvalRequired names a capability the grant does not hold",
            ));
        }
    }
    capabilities.sort();
    capabilities.dedup();
    let mut required = grant.approval_required;
    required.sort();
    required.dedup();
    Ok((capabilities, required))
}

fn validate_limits(limits: Option<Limits>) -> Result<(i64, i64), CommandError> {
    let limits = limits.unwrap_or(Limits {
        max_admissions: None,
        deadline_ms: None,
    });
    let admissions = limits
        .max_admissions
        .unwrap_or(tasks::DEFAULT_MAX_ADMISSIONS);
    let deadline = limits.deadline_ms.unwrap_or(tasks::DEFAULT_DEADLINE_MS);
    if !(1..=tasks::DEFAULT_MAX_ADMISSIONS).contains(&admissions) {
        return Err(CommandError::invalid("limits.maxAdmissions must be 1-64"));
    }
    if !(1_000..=tasks::DEFAULT_DEADLINE_MS).contains(&deadline) {
        return Err(CommandError::invalid(
            "limits.deadlineMs must be 1000-1800000",
        ));
    }
    Ok((admissions, deadline))
}

fn run_input(task_id: &str, objective: &str) -> String {
    format!(
        "Command task {task_id} (reasoning mode).\nObjective: {objective}\n\
         Work through the `command` tool; calls are bound to this task's grant and limits."
    )
}

impl CommandService {
    /// Admits a task for the operator `principal`, or replays the receipt
    /// of an earlier admission with the same request ID and payload.
    pub async fn admit_task(
        &self,
        engine: &Arc<AgentEngine>,
        principal: &str,
        request: Value,
    ) -> CommandResult {
        let request = match self.initial_request(request) {
            Ok(request) => request,
            Err(result) => return *result,
        };
        let outcome = self.admit_initial(engine, principal, &request).await;
        match outcome {
            Ok(result) => result,
            Err(error) => CommandResult::failed(
                Some(request.command_id.clone()),
                Some(request.contract_version),
                Some(request.request_id.clone()),
                error,
            ),
        }
    }

    fn initial_request(&self, request: Value) -> Result<CommandRequest, Box<CommandResult>> {
        let command_id = request["commandId"].as_str().map(str::to_owned);
        let request_id = request["requestId"].as_str().map(str::to_owned);
        let fail = |error: CommandError| {
            Box::new(CommandResult::failed(
                command_id.clone(),
                Some(1),
                request_id.clone(),
                error,
            ))
        };
        let parsed: CommandRequest = serde_json::from_value(request).map_err(|error| {
            fail(CommandError::invalid(format!(
                "invalid request envelope: {error}"
            )))
        })?;
        if parsed.command_id != "exec.task" {
            return Err(fail(CommandError::invalid(
                "the task-admission route admits exec.task only",
            )));
        }
        if parsed.task_id.is_some() {
            return Err(fail(CommandError::invalid(
                "initial admission takes no taskId; join a task through the invoke route",
            )));
        }
        let contract = self
            .registry
            .catalog()
            .command("exec.task")
            .expect("exec.task is compiled");
        self.validate_envelope(contract, &parsed).map_err(fail)?;
        Ok(parsed)
    }

    async fn admit_initial(
        &self,
        engine: &Arc<AgentEngine>,
        principal: &str,
        request: &CommandRequest,
    ) -> Result<CommandResult, CommandError> {
        let args: InitialTask = super::parse_arguments(request.arguments.clone())?;
        args.mode.require_reasoning()?;
        let (max_admissions, deadline_ms) = validate_limits(args.limits)?;
        let (capabilities, approval_required) = validate_grant(args.grant)?;
        if args.objective.trim().is_empty() {
            return Err(CommandError::invalid("objective must not be empty"));
        }
        let digest = request.payload_digest();
        let pool = self.tasks.pool();
        let _admission = self.tasks.admission.lock().await;
        if let Some(receipt) = self
            .admission_receipt(principal, &request.request_id, Some(&digest))
            .await?
        {
            return Ok(receipt);
        }

        let project_exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
                .bind(&args.project_id)
                .fetch_one(pool)
                .await
                .map_err(internal)?;
        if !project_exists {
            return Err(CommandError::new(
                ErrorCode::ProjectMismatch,
                "the requested Project does not exist",
            )
            .with_details(json!({"projectId": args.project_id})));
        }
        let conversation = sqlx::query(
            "SELECT project_id, source, kind FROM conversations \
             WHERE id = ? AND owner_id = ? AND archived_at IS NULL",
        )
        .bind(&args.conversation_id)
        .bind(rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::TaskNotFound,
                "no conversation with this id is visible to the operator",
            )
            .with_details(json!({"conversationId": args.conversation_id}))
        })?;
        let bound: Option<String> = conversation.get("project_id");
        let source: String = conversation.get("source");
        let kind: String = conversation.get("kind");
        let canonical_main = args.conversation_id == DESKTOP_CONVERSATION_ID
            && source == "desktop"
            && kind == "user"
            && bound.is_none();
        if !canonical_main {
            return Err(CommandError::new(
                ErrorCode::ProjectMismatch,
                "initial admission requires unbound Main; Project transcripts are read-only",
            )
            .with_details(json!({
                "projectId": args.project_id,
                "conversationId": args.conversation_id,
            })));
        }
        if engine
            .task_spend_decision(&args.project_id)
            .await
            .map_err(internal)?
            == Decision::Deny
        {
            return Err(CommandError::new(
                ErrorCode::BudgetExceeded,
                "the project or global daily spend cap is exhausted",
            )
            .with_details(json!({"projectId": args.project_id})));
        }
        let checks = super::checks::pin(
            pool,
            &args.project_id,
            &self.runtime.protected_dirs,
            args.checks,
        )
        .await?;
        let epoch = engine
            .pin_conversation_epoch(&args.conversation_id)
            .await
            .map_err(internal)?;

        let task_id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let run_id = uuid::Uuid::new_v4().to_string();
        let input = run_input(&task_id, &args.objective);
        let catalog = self.registry.catalog();
        let deadline = deadline_after(deadline_ms);
        let now = now();
        let credential = issue_task_credential();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(internal)?;
        sqlx::query(
            "INSERT INTO command_tasks (id, owner_id, project_id, conversation_id, run_id, admitted_by, \
             objective, mode, checks, checks_sha256, candidates, state, max_admissions, deadline_at, \
             catalog_version, catalog_hash, epoch_id, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'operator', ?, 'reasoning', ?, ?, ?, 'running', ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&task_id)
        .bind(rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID)
        .bind(&args.project_id)
        .bind(&args.conversation_id)
        .bind(&run_id)
        .bind(&args.objective)
        .bind(&checks.text)
        .bind(&checks.sha256)
        .bind(Value::Array(args.candidates).to_string())
        .bind(max_admissions)
        .bind(&deadline)
        .bind(catalog.catalog_version)
        .bind(catalog.hash())
        .bind(&epoch)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        sqlx::query(
            "INSERT INTO command_task_grants (task_id, capabilities, approval_required, token_digest, \
             token_version, expires_at, created_at, updated_at) VALUES (?, ?, ?, ?, 1, ?, ?, ?)",
        )
        .bind(&task_id)
        .bind(json!(capabilities).to_string())
        .bind(json!(approval_required).to_string())
        .bind(&credential.digest)
        .bind(&deadline)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        engine
            .insert_task_run_in(&mut tx, &run_id, &task_id, &args.conversation_id, &input)
            .await
            .map_err(internal)?;
        sqlx::query(
            "INSERT INTO runtime_run_projects (run_id,project_id,agent_id,origin_conversation_id) \
             VALUES (?,?, 'operator', ?)",
        )
        .bind(&run_id)
        .bind(&args.project_id)
        .bind(&args.conversation_id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        let mut data = json!({
            "taskId": task_id,
            "runId": run_id,
            "projectId": args.project_id,
            "conversationId": args.conversation_id,
            "state": "running",
            "version": 1,
            "mode": "reasoning",
            "checks": {"criteriaVersion": 1, "sha256": checks.sha256, "ids": checks.ids},
            "limits": {"maxAdmissions": max_admissions, "deadlineAt": deadline},
            "consumed": {"admissions": 0, "tokens": 0, "meteredAs": "task"},
            "grant": {
                "capabilities": capabilities,
                "approvalRequired": approval_required,
                "version": 1,
            },
            "pinned": {
                "epochId": epoch,
                "catalogVersion": catalog.catalog_version,
                "catalogHash": catalog.hash(),
            },
            "payloadDigest": digest,
        });
        let mut receipt = CommandResult::succeeded(request, data.clone());
        receipt.status = CommandStatus::Accepted;
        receipt.invocation_id = Some(uuid::Uuid::new_v4().to_string());
        receipt.trace = Some(json!({"taskId": task_id, "runId": run_id, "principal": "operator"}));
        sqlx::query(
            "INSERT INTO command_task_admissions (principal, request_id, payload_digest, task_id, \
             run_id, receipt, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(principal)
        .bind(&request.request_id)
        .bind(&digest)
        .bind(&task_id)
        .bind(&run_id)
        .bind(serde_json::to_string(&receipt).unwrap_or_default())
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;

        if let Err(error) = engine
            .start_task_run(&run_id, &task_id, &args.conversation_id, &input)
            .await
        {
            tracing::error!(%error, task_id, run_id, "admitted task run did not enter its lane");
        }
        data["credential"] = json!({
            "token": credential.token,
            "version": 1,
            "expiresAt": deadline,
        });
        receipt.data = data;
        Ok(receipt)
    }

    /// The operator's own admission receipt, with a freshly rotated
    /// credential. A digest that differs from the stored one conflicts.
    pub(crate) async fn admission_receipt(
        &self,
        principal: &str,
        request_id: &str,
        digest: Option<&str>,
    ) -> Result<Option<CommandResult>, CommandError> {
        let Some(row) = sqlx::query(
            "SELECT payload_digest, task_id, receipt FROM command_task_admissions \
             WHERE principal = ? AND request_id = ?",
        )
        .bind(principal)
        .bind(request_id)
        .fetch_optional(self.tasks.pool())
        .await
        .map_err(internal)?
        else {
            return Ok(None);
        };
        if digest.is_some_and(|digest| digest != row.get::<String, _>("payload_digest")) {
            return Err(conflict(request_id));
        }
        let mut receipt: CommandResult = serde_json::from_str(&row.get::<String, _>("receipt"))
            .map_err(|_| {
                CommandError::new(ErrorCode::ExecutionFailed, "stored receipt is unreadable")
            })?;
        let task_id: String = row.get("task_id");
        receipt.replayed = true;
        let binding = self.tasks.for_operator(&task_id).await?;
        let live = self
            .tasks
            .check_live(&binding, tasks::Access::Observe)
            .await
            .is_ok()
            && self.tasks.is_live(&task_id).await?;
        receipt.data["credential"] = if live {
            self.tasks.rotate_credential(&task_id).await?
        } else {
            Value::Null
        };
        receipt.data["state"] = json!(self.tasks.standing(&task_id).await?.state);
        Ok(Some(receipt))
    }
}

impl CommandService {
    /// Receipt lookup after a lost reply; never re-executes anything.
    pub async fn receipt(
        &self,
        caller: &super::Caller,
        operator: Option<&str>,
        request_id: &str,
        task_id: Option<&str>,
    ) -> Result<CommandResult, CommandError> {
        if caller.own_task().is_some() || task_id.is_some() {
            let binding = self
                .bind_task(caller, task_id, tasks::Access::Observe)
                .await?
                .ok_or_else(|| tasks::receipt_not_found(request_id))?;
            let receipt = self
                .tasks
                .invocation_receipt(&binding.task_id, request_id)
                .await;
            return match receipt {
                Err(error) if error.code == ErrorCode::ReceiptNotFound => {
                    match self
                        .approvals
                        .pending_receipt(&binding.task_id, request_id)
                        .await?
                    {
                        Some(pending) => Ok(pending),
                        None => {
                            self.tasks
                                .invocation_receipt(&binding.task_id, request_id)
                                .await
                        }
                    }
                }
                other => other,
            };
        }
        let principal = operator.ok_or_else(|| tasks::receipt_not_found(request_id))?;
        self.admission_receipt(principal, request_id, None)
            .await?
            .ok_or_else(|| tasks::receipt_not_found(request_id))
    }
}

fn internal(error: impl std::fmt::Display) -> CommandError {
    tracing::error!(%error, "task admission failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "task admission could not be completed",
    )
}
