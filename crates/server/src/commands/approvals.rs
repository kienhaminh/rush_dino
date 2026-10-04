//! Durable command approvals. Persistence owns every pending request; the
//! approval gate only notifies clients. An operation approval pins the exact
//! request, grant version and resource fingerprint and releases the request
//! once through normal admission; a scope approval adds exactly its delta.
use std::{sync::Arc, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use rushdino_common::commands::{
    CommandContract, CommandError, CommandRequest, CommandResult, CommandStatus, Effect, ErrorCode,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use super::{
    execute, parse_arguments,
    process::reason,
    tasks::{self, now, Access, NewInvocation, Release, TaskBinding},
    workspaces, Caller, CommandHandler, Invocation, AGENT_CAPABILITIES,
};
use crate::command_approval_events::{CommandApprovalEvent, CommandApprovalEvents};

const OPEN_MAX: i64 = 8;
const OPERATOR: &str = "operator";

pub struct Approvals {
    pool: Arc<SqlitePool>,
    events: Arc<CommandApprovalEvents>,
    ttl: Duration,
}

#[derive(Clone)]
struct Record {
    id: String,
    task_id: String,
    project_id: String,
    conversation_id: String,
    kind: String,
    request_id: String,
    invocation_id: String,
    command_id: String,
    contract_version: u32,
    payload_digest: String,
    request: Option<String>,
    display: Value,
    resource_digest: String,
    grant_version: i64,
    capabilities_delta: Vec<String>,
    reason: Option<String>,
    requested_by: String,
    state: String,
    version: i64,
    expires_at: String,
    decided_by: Option<String>,
    decided_at: Option<String>,
    resolve_request_id: Option<String>,
    resolution: Option<Value>,
    released_at: Option<String>,
    execution_id: Option<String>,
    created_at: String,
}

impl Record {
    fn from_row(row: &SqliteRow) -> Self {
        let json = |column: &str| -> Option<Value> {
            row.get::<Option<String>, _>(column)
                .and_then(|text| serde_json::from_str(&text).ok())
        };
        Self {
            id: row.get("id"),
            task_id: row.get("task_id"),
            project_id: row.get("project_id"),
            conversation_id: row.get("conversation_id"),
            kind: row.get("kind"),
            request_id: row.get("request_id"),
            invocation_id: row.get("invocation_id"),
            command_id: row.get("command_id"),
            contract_version: row.get::<i64, _>("contract_version") as u32,
            payload_digest: row.get("payload_digest"),
            request: row.get("request"),
            display: json("display").unwrap_or_default(),
            resource_digest: row.get("resource_digest"),
            grant_version: row.get("grant_version"),
            capabilities_delta: json("capabilities_delta")
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default(),
            reason: row.get("reason"),
            requested_by: row.get("requested_by"),
            state: row.get("state"),
            version: row.get("version"),
            expires_at: row.get("expires_at"),
            decided_by: row.get("decided_by"),
            decided_at: row.get("decided_at"),
            resolve_request_id: row.get("resolve_request_id"),
            resolution: json("resolution"),
            released_at: row.get("released_at"),
            execution_id: row.get("execution_id"),
            created_at: row.get("created_at"),
        }
    }

    fn expired(&self) -> bool {
        DateTime::parse_from_rfc3339(&self.expires_at).map_or(true, |at| at <= Utc::now())
    }

    fn view(&self) -> Value {
        json!({
            "approvalId": self.id,
            "kind": self.kind,
            "state": self.state,
            "version": self.version,
            "taskId": self.task_id,
            "projectId": self.project_id,
            "conversationId": self.conversation_id,
            "commandId": self.command_id,
            "contractVersion": self.contract_version,
            "requestId": self.request_id,
            "effects": self.display["effects"],
            "resources": self.display["resources"],
            "arguments": self.display["arguments"],
            "capabilitiesDelta": self.capabilities_delta,
            "reason": self.reason,
            "grantVersion": self.grant_version,
            "expiresAt": self.expires_at,
            "createdAt": self.created_at,
            "decision": self.decided_at.as_ref().map(|at| json!({"by": self.decided_by, "at": at})),
            "outcome": self.released_at.as_ref().map(|at| json!({
                "invocationId": self.invocation_id,
                "executionId": self.execution_id,
                "releasedAt": at,
            })),
        })
    }
}

const SELECT: &str = "SELECT a.*, t.conversation_id FROM command_approvals a \
     JOIN command_tasks t ON t.id = a.task_id";

pub(crate) fn stale(approval_id: &str, why: &str) -> CommandError {
    CommandError::new(
        ErrorCode::ApprovalStale,
        format!("the approval cannot be used: {why}"),
    )
    .with_details(json!({"approvalId": approval_id, "reason": why}))
}

fn not_found(approval_id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::NotFound,
        "no approval with this id is visible to the caller",
    )
    .with_details(json!({"approvalId": approval_id}))
}

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "approval persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "approval persistence is unavailable",
    )
}

fn sha256(value: &Value) -> String {
    hex::encode(Sha256::digest(value.to_string().as_bytes()))
}

fn fingerprint(task: &TaskBinding, resources: &Value) -> String {
    sha256(&json!([task.project_id, task.conversation_id, resources]))
}

/// The refusal a settled request replays, keyed by the state that ended it.
fn refusal(record: &Record, state: &str) -> CommandError {
    let details = json!({"approvalId": record.id, "state": state});
    match state {
        "denied" => CommandError::new(
            ErrorCode::CapabilityDenied,
            "the operator denied this request",
        ),
        "expired" => CommandError::new(
            ErrorCode::Expired,
            "the approval expired before the operator decided",
        ),
        "cancelled" => CommandError::new(
            ErrorCode::TaskInactive,
            "the task ended before the operator decided",
        ),
        _ => CommandError::new(
            ErrorCode::ApprovalStale,
            "the request, grant or resources changed before release",
        ),
    }
    .with_details(details)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Approve,
    Deny,
    Revoke,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolveArgs {
    approval_id: String,
    expected_version: i64,
    decision: Decision,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RequestArgs {
    invocation_id: Option<String>,
    capabilities: Option<Vec<String>>,
    reason: Option<String>,
}

impl Approvals {
    pub fn new(pool: Arc<SqlitePool>, events: Arc<CommandApprovalEvents>, ttl: Duration) -> Self {
        Self { pool, events, ttl }
    }

    async fn load(&self, id: &str) -> Result<Option<Record>, CommandError> {
        Ok(sqlx::query(&format!("{SELECT} WHERE a.id = ?"))
            .bind(id)
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .as_ref()
            .map(Record::from_row))
    }

    async fn find(&self, task_id: &str, request_id: &str) -> Result<Option<Record>, CommandError> {
        Ok(sqlx::query(&format!(
            "{SELECT} WHERE a.task_id = ? AND a.request_id = ?"
        ))
        .bind(task_id)
        .bind(request_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .as_ref()
        .map(Record::from_row))
    }

    async fn announce(&self, id: &str) {
        if let Ok(Some(record)) = self.load(id).await {
            self.events.notify(CommandApprovalEvent {
                approval_id: record.id,
                task_id: record.task_id,
                state: record.state,
                version: record.version,
            });
        }
    }

    /// The receipt of a request still waiting on the operator, for lost-reply
    /// recovery; settled requests have an invocation receipt instead.
    pub(super) async fn pending_receipt(
        &self,
        task_id: &str,
        request_id: &str,
    ) -> Result<Option<CommandResult>, CommandError> {
        let Some(record) = self.find(task_id, request_id).await? else {
            return Ok(None);
        };
        if record.kind != "operation" || record.state != "pending" {
            return Ok(None);
        }
        if record.expired() {
            self.settle(&record, "expired", None).await;
            return Ok(None);
        }
        let mut result = CommandResult::succeeded(
            &CommandRequest {
                protocol_version: rushdino_common::commands::PROTOCOL_VERSION,
                command_id: record.command_id.clone(),
                contract_version: record.contract_version,
                request_id: record.request_id.clone(),
                task_id: Some(record.task_id.clone()),
                arguments: Value::Null,
            },
            record.view(),
        );
        result.status = CommandStatus::AwaitingApproval;
        result.invocation_id = Some(record.invocation_id.clone());
        result.replayed = true;
        Ok(Some(result))
    }

    /// Pending approvals for the operator's Decisions panel, newest first.
    pub async fn pending(&self) -> Result<Vec<Value>, CommandError> {
        let rows = sqlx::query(&format!(
            "{SELECT} WHERE a.state = 'pending' ORDER BY a.created_at DESC"
        ))
        .fetch_all(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        Ok(rows
            .iter()
            .map(Record::from_row)
            .filter(|record| !record.expired())
            .map(|record| record.view())
            .collect())
    }

    /// Ends a pending approval with `state`. An operation's request settles
    /// as a failed receipt that spends no admission.
    async fn settle(&self, record: &Record, state: &str, decided_by: Option<&str>) -> bool {
        let settled = self.try_settle(record, state, decided_by).await;
        match settled {
            Ok(true) => {
                self.announce(&record.id).await;
                true
            }
            Ok(false) => false,
            Err(error) => {
                tracing::error!(%error, approval = record.id, state, "approval was not settled");
                false
            }
        }
    }

    async fn try_settle(
        &self,
        record: &Record,
        state: &str,
        decided_by: Option<&str>,
    ) -> Result<bool, sqlx::Error> {
        let now = now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed = sqlx::query(
            "UPDATE command_approvals SET state = ?, version = version + 1, decided_by = ?, \
             decided_at = CASE WHEN ? IS NULL THEN decided_at ELSE ? END, updated_at = ? \
             WHERE id = ? AND version = ? AND state = 'pending'",
        )
        .bind(state)
        .bind(decided_by)
        .bind(decided_by)
        .bind(&now)
        .bind(&now)
        .bind(&record.id)
        .bind(record.version)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        if changed && record.kind == "operation" {
            let mut result = CommandResult::failed(
                Some(record.command_id.clone()),
                Some(record.contract_version),
                Some(record.request_id.clone()),
                refusal(record, state),
            );
            result.invocation_id = Some(record.invocation_id.clone());
            sqlx::query(
                "INSERT OR IGNORE INTO command_invocations (task_id, request_id, invocation_id, \
                 command_id, contract_version, payload_digest, principal, state, result, created_at, \
                 settled_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'settled', ?, ?, ?)",
            )
            .bind(&record.task_id)
            .bind(&record.request_id)
            .bind(&record.invocation_id)
            .bind(&record.command_id)
            .bind(record.contract_version)
            .bind(&record.payload_digest)
            .bind(&record.requested_by)
            .bind(serde_json::to_string(&result).unwrap_or_default())
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// A task request that needs the operator becomes one durable pending
    /// approval; its retries return it. Returns `None` when the request may
    /// proceed to admission.
    pub(super) async fn gate(
        &self,
        call: &Invocation<'_>,
        contract: &CommandContract,
        handler: &dyn CommandHandler,
        request: &CommandRequest,
        digest: &str,
    ) -> Result<Option<CommandResult>, CommandError> {
        let Some(task) = call.task else {
            return Ok(None);
        };
        if let Some(record) = self.find(&task.task_id, &request.request_id).await? {
            if record.payload_digest != digest {
                return Err(tasks::conflict(&request.request_id));
            }
            if record.state != "pending" || record.kind != "operation" {
                return Ok(None);
            }
            if record.expired() {
                self.settle(&record, "expired", None).await;
                return Err(refusal(&record, "expired"));
            }
            return Ok(Some(awaiting(request, &record, true)));
        }
        let gated = contract.effects != [Effect::Observation]
            && handler.needs_admission()
            && contract.scope != "approval"
            && contract
                .required_capabilities
                .iter()
                .any(|capability| task.approval_required.contains(capability));
        if !gated {
            return Ok(None);
        }
        conforms(&contract.input_schema, &request.arguments)?;
        let resources = resources(call, &request.arguments).await?;
        let mut arguments = request.arguments.clone();
        call.artifacts.redactor().redact_value(&mut arguments);
        let display = json!({
            "effects": contract.effects.iter().map(|effect| effect.label()).collect::<Vec<_>>(),
            "resources": resources,
            "arguments": arguments,
        });
        let mut scoped = request.clone();
        scoped.task_id = Some(task.task_id.clone());
        let id = self
            .insert(
                call,
                Pending {
                    kind: "operation",
                    request_id: &request.request_id,
                    invocation_id: &uuid::Uuid::new_v4().to_string(),
                    command: (&contract.id, contract.contract_version),
                    digest,
                    request: Some(serde_json::to_string(&scoped).unwrap_or_default()),
                    display,
                    resource_digest: fingerprint(task, &resources),
                    delta: &[],
                    reason: None,
                },
            )
            .await?;
        let record = self.load(&id).await?.ok_or_else(|| not_found(&id))?;
        if record.payload_digest != digest {
            return Err(tasks::conflict(&request.request_id));
        }
        Ok(Some(awaiting(request, &record, false)))
    }

    async fn insert(
        &self,
        call: &Invocation<'_>,
        new: Pending<'_>,
    ) -> Result<String, CommandError> {
        let task = call.task.ok_or_else(|| tasks::task_not_found(""))?;
        let deadline: String =
            sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
                .bind(&task.task_id)
                .fetch_one(self.pool.as_ref())
                .await
                .map_err(store_error)?;
        let ttl = (Utc::now() + chrono::Duration::from_std(self.ttl).unwrap_or_default())
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_at = ttl.min(deadline);
        let id = format!("apr_{}", uuid::Uuid::new_v4().simple());
        let now = now();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM command_approvals WHERE task_id = ? AND state = 'pending'",
        )
        .bind(&task.task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        if open >= OPEN_MAX {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "the task already has the maximum number of open approvals",
            )
            .with_details(
                json!({"taskId": task.task_id, "limit": "open_approvals", "max": OPEN_MAX}),
            ));
        }
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO command_approvals (id, task_id, project_id, run_id, kind, request_id, \
             invocation_id, command_id, contract_version, payload_digest, request, display, \
             resource_digest, grant_version, capabilities_delta, reason, requested_by, state, \
             expires_at, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?)",
        )
        .bind(&id)
        .bind(&task.task_id)
        .bind(&task.project_id)
        .bind(&task.run_id)
        .bind(new.kind)
        .bind(new.request_id)
        .bind(new.invocation_id)
        .bind(new.command.0)
        .bind(new.command.1)
        .bind(new.digest)
        .bind(new.request)
        .bind(new.display.to_string())
        .bind(new.resource_digest)
        .bind(task.grant_version)
        .bind(json!(new.delta).to_string())
        .bind(new.reason)
        .bind(call.caller.label())
        .bind(&expires_at)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected()
            == 1;
        let id = if inserted {
            id
        } else {
            sqlx::query_scalar(
                "SELECT id FROM command_approvals WHERE task_id = ? AND request_id = ?",
            )
            .bind(&task.task_id)
            .bind(new.request_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(store_error)?
        };
        tx.commit().await.map_err(store_error)?;
        if inserted {
            self.announce(&id).await;
        }
        Ok(id)
    }

    /// `approval.request`: the approval an invocation waits on, or a new
    /// request for a capability delta.
    pub(super) async fn request(
        &self,
        call: &Invocation<'_>,
        args: RequestArgs,
    ) -> Result<Value, CommandError> {
        let task = workspaces::task_of(call)?;
        match (args.invocation_id, args.capabilities) {
            (Some(invocation), None) if args.reason.is_none() => {
                let row = sqlx::query(&format!(
                    "{SELECT} WHERE a.task_id = ? AND a.invocation_id = ?"
                ))
                .bind(&task.task_id)
                .bind(&invocation)
                .fetch_optional(self.pool.as_ref())
                .await
                .map_err(store_error)?
                .ok_or_else(|| {
                    CommandError::new(
                        ErrorCode::NotFound,
                        "no approval of this task has this invocationId",
                    )
                    .with_details(json!({"invocationId": invocation}))
                })?;
                Ok(Record::from_row(&row).view())
            }
            (None, Some(capabilities)) => {
                let reason = args
                    .reason
                    .filter(|reason| !reason.trim().is_empty())
                    .ok_or_else(|| {
                        CommandError::invalid("reason is required when requesting capabilities")
                    })?;
                let mut delta: Vec<String> = Vec::new();
                for capability in capabilities {
                    if !AGENT_CAPABILITIES.contains(&capability.as_str()) {
                        return Err(CommandError::new(
                            ErrorCode::CapabilityDenied,
                            "only task capabilities can be requested",
                        )
                        .with_details(json!({"capability": capability})));
                    }
                    if task.grant.holds(&capability) {
                        return Err(CommandError::invalid(format!(
                            "the grant already holds {capability}"
                        )));
                    }
                    if !delta.contains(&capability) {
                        delta.push(capability);
                    }
                }
                if delta.is_empty() {
                    return Err(CommandError::invalid("capabilities must not be empty"));
                }
                delta.sort();
                let (request_id, digest) = call.request.ok_or_else(|| {
                    CommandError::new(ErrorCode::ExecutionFailed, "the request was not recorded")
                })?;
                let invocation = call.invocation_id.unwrap_or_default();
                let resources =
                    json!([{"resource": "grant", "taskId": task.task_id, "capabilities": delta}]);
                let id = self
                    .insert(
                        call,
                        Pending {
                            kind: "scope",
                            request_id,
                            invocation_id: invocation,
                            command: ("approval.request", 1),
                            digest,
                            request: None,
                            display: json!({"effects": [], "resources": resources, "arguments": null}),
                            resource_digest: fingerprint(task, &resources),
                            delta: &delta,
                            reason: Some(&reason),
                        },
                    )
                    .await?;
                Ok(self.load(&id).await?.ok_or_else(|| not_found(&id))?.view())
            }
            _ => Err(CommandError::invalid(
                "give exactly one of invocationId, or capabilities with a reason",
            )),
        }
    }

    /// `approval.get`: tasks see their own approvals, the operator all.
    pub(super) async fn get(
        &self,
        call: &Invocation<'_>,
        approval_id: &str,
    ) -> Result<Value, CommandError> {
        let record = self
            .load(approval_id)
            .await?
            .ok_or_else(|| not_found(approval_id))?;
        let visible = match call.task {
            Some(task) => task.task_id == record.task_id,
            None => call.is_administrator(),
        };
        if !visible {
            return Err(not_found(approval_id));
        }
        if record.state == "pending"
            && record.expired()
            && self.settle(&record, "expired", None).await
        {
            return Ok(self
                .load(approval_id)
                .await?
                .ok_or_else(|| not_found(approval_id))?
                .view());
        }
        Ok(record.view())
    }

    /// `approval.resolve`, for the operator outside any task.
    pub(super) async fn resolve(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> Result<Value, CommandError> {
        if !call.is_administrator() {
            return Err(CommandError::new(
                ErrorCode::CapabilityDenied,
                "only the signed operator resolves approvals",
            ));
        }
        let args: ResolveArgs = parse_arguments(arguments)?;
        let record = self
            .load(&args.approval_id)
            .await?
            .ok_or_else(|| not_found(&args.approval_id))?;
        if record.resolve_request_id.as_deref() == Some(call.request_id) {
            let mut resolution = record.resolution.clone().unwrap_or_else(|| record.view());
            resolution["replayed"] = json!(true);
            return Ok(resolution);
        }
        if record.version != args.expected_version {
            return Err(
                stale(&record.id, "its version changed").with_details(json!({
                    "approvalId": record.id,
                    "state": record.state,
                    "version": record.version,
                })),
            );
        }
        let mut data = match (&args.decision, record.kind.as_str(), record.state.as_str()) {
            (Decision::Approve | Decision::Deny, _, "pending") if record.expired() => {
                self.settle(&record, "expired", None).await;
                return Err(stale(&record.id, "it expired"));
            }
            (Decision::Deny, _, "pending") => {
                if !self.settle(&record, "denied", Some(OPERATOR)).await {
                    return Err(stale(&record.id, "it changed while being denied"));
                }
                json!({})
            }
            (Decision::Approve, "operation", "pending") => self.release(call, &record).await?,
            (Decision::Approve, "scope", "pending") => self.widen(call, &record).await?,
            (Decision::Revoke, "operation", "released") => self.withdraw(call, &record).await?,
            (Decision::Revoke, "scope", "approved") => self.narrow(call, &record).await?,
            _ => {
                return Err(stale(&record.id, "it is not open to this decision").with_details(
                    json!({"approvalId": record.id, "state": record.state, "version": record.version}),
                ))
            }
        };
        let after = self
            .load(&record.id)
            .await?
            .ok_or_else(|| not_found(&record.id))?;
        let mut view = after.view();
        if let Some(extra) = data.as_object_mut() {
            for (key, value) in std::mem::take(extra) {
                view[key] = value;
            }
        }
        view["decidedAt"] = json!(after.decided_at);
        view["replayed"] = json!(false);
        if let Err(error) = sqlx::query(
            "UPDATE command_approvals SET resolve_request_id = ?, resolution = ? WHERE id = ?",
        )
        .bind(call.request_id)
        .bind(view.to_string())
        .bind(&record.id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::error!(%error, approval = record.id, "resolution receipt was not recorded");
        }
        self.announce(&record.id).await;
        Ok(view)
    }

    /// The task binding behind an approval, or the approval cancelled when
    /// the task can no longer act.
    async fn live_task(
        &self,
        call: &Invocation<'_>,
        record: &Record,
    ) -> Result<TaskBinding, CommandError> {
        let binding = call.tasks.for_operator(&record.task_id).await?;
        if let Err(error) = call.tasks.check_live(&binding, Access::Admit).await {
            if error.details["state"] == "verifying" {
                return Err(stale(
                    &record.id,
                    "its task is verifying; resolve it afterwards",
                ));
            }
            self.settle(record, "cancelled", None).await;
            return Err(stale(&record.id, "its task is no longer running"));
        }
        Ok(binding)
    }

    async fn release(&self, call: &Invocation<'_>, record: &Record) -> Result<Value, CommandError> {
        let binding = self.live_task(call, record).await?;
        call.tasks.check_continuable(&binding.task_id).await?;
        let stored: CommandRequest = record
            .request
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or_else(|| stale(&record.id, "its request is unreadable"))?;
        let caller = Caller::Task(binding.clone());
        let task_call = Invocation {
            caller: &caller,
            request_id: &stored.request_id,
            task: Some(&binding),
            invocation_id: None,
            request: None,
            ..*call
        };
        let contract = call.registry.catalog().command(&stored.command_id);
        let handler = call.registry.handlers.get(&stored.command_id);
        let why = match (contract, handler) {
            _ if binding.catalog_hash != call.registry.catalog().hash() => {
                Some("the command catalog changed")
            }
            (Some(contract), Some(_)) if contract.contract_version != record.contract_version => {
                Some("the command contract changed")
            }
            (Some(_), Some(_)) if stored.payload_digest() != record.payload_digest => {
                Some("its payload changed")
            }
            (Some(_), Some(_)) if binding.grant_version != record.grant_version => {
                Some("the task grant changed")
            }
            (Some(contract), Some(_))
                if !contract
                    .required_capabilities
                    .iter()
                    .all(|capability| task_call.holds(capability)) =>
            {
                Some("the task grant no longer holds the command's capabilities")
            }
            (Some(_), Some(_)) => match resources(&task_call, &stored.arguments).await {
                Ok(resources) if fingerprint(&binding, &resources) == record.resource_digest => {
                    None
                }
                _ => Some("the resources it names changed"),
            },
            _ => Some("the command is no longer served"),
        };
        if let Some(why) = why {
            self.settle(record, "stale", Some(OPERATOR)).await;
            return Err(stale(&record.id, why));
        }
        let (Some(contract), Some(handler)) = (contract, handler) else {
            return Err(stale(&record.id, "the command is no longer served"));
        };
        let outcome = execute(
            &task_call,
            contract,
            handler.as_ref(),
            &stored,
            NewInvocation {
                task_id: &binding.task_id,
                request_id: &stored.request_id,
                command: (&contract.id, contract.contract_version),
                digest: &record.payload_digest,
                principal: &record.requested_by,
                reserve: handler.needs_admission(),
                release: Some(Release {
                    approval_id: &record.id,
                    invocation_id: &record.invocation_id,
                    expected_version: record.version,
                    grant_version: record.grant_version,
                    decided_by: OPERATOR,
                    resolve_request_id: call.request_id,
                }),
                trace: None,
            },
        )
        .await;
        let result = outcome?;
        if let Some(execution) = &result.execution_id {
            if let Err(error) =
                sqlx::query("UPDATE command_approvals SET execution_id = ? WHERE id = ?")
                    .bind(execution)
                    .bind(&record.id)
                    .execute(self.pool.as_ref())
                    .await
            {
                tracing::error!(%error, approval = record.id, "released execution was not linked");
            }
        }
        Ok(json!({"release": {
            "invocationId": result.invocation_id,
            "status": result.status,
            "executionId": result.execution_id,
            "error": result.error,
        }}))
    }

    async fn widen(&self, call: &Invocation<'_>, record: &Record) -> Result<Value, CommandError> {
        let binding = self.live_task(call, record).await?;
        let mut capabilities: Vec<String> =
            binding.grant.capabilities().map(str::to_owned).collect();
        for capability in &record.capabilities_delta {
            if !capabilities.contains(capability) {
                capabilities.push(capability.clone());
            }
        }
        capabilities.sort();
        let applied = self
            .regrant(
                record,
                &capabilities,
                &binding.approval_required,
                "approved",
            )
            .await?;
        if !applied {
            self.settle(record, "stale", Some(OPERATOR)).await;
            return Err(stale(&record.id, "the task grant changed"));
        }
        self.grant(&record.task_id).await
    }

    async fn narrow(&self, call: &Invocation<'_>, record: &Record) -> Result<Value, CommandError> {
        let binding = call.tasks.for_operator(&record.task_id).await?;
        let keep = |list: Vec<String>| -> Vec<String> {
            list.into_iter()
                .filter(|capability| !record.capabilities_delta.contains(capability))
                .collect()
        };
        let capabilities = keep(binding.grant.capabilities().map(str::to_owned).collect());
        let required = keep(binding.approval_required.clone());
        let revoked = self
            .regrant(
                &Record {
                    grant_version: binding.grant_version,
                    ..record.clone()
                },
                &capabilities,
                &required,
                "revoked",
            )
            .await?;
        if !revoked {
            return Err(stale(&record.id, "it changed while being revoked"));
        }
        if record
            .capabilities_delta
            .iter()
            .any(|capability| capability == "exec.process")
        {
            call.processes
                .stop_task(&record.task_id, reason::APPROVAL_REVOKED)
                .await;
        }
        self.grant(&record.task_id).await
    }

    /// Replaces the grant at the version the approval pinned and moves the
    /// approval to `state` in one transaction.
    async fn regrant(
        &self,
        record: &Record,
        capabilities: &[String],
        approval_required: &[String],
        state: &str,
    ) -> Result<bool, CommandError> {
        let now = now();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let granted = sqlx::query(
            "UPDATE command_task_grants SET capabilities = ?, approval_required = ?, \
             version = version + 1, updated_at = ? WHERE task_id = ? AND version = ? \
             AND revoked_at IS NULL",
        )
        .bind(json!(capabilities).to_string())
        .bind(json!(approval_required).to_string())
        .bind(&now)
        .bind(&record.task_id)
        .bind(record.grant_version)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected()
            == 1;
        let moved = granted
            && sqlx::query(
                "UPDATE command_approvals SET state = ?, version = version + 1, decided_by = ?, \
                 decided_at = ?, released_at = CASE WHEN ? = 'approved' THEN ? ELSE released_at END, \
                 updated_at = ? WHERE id = ? AND version = ?",
            )
            .bind(state)
            .bind(OPERATOR)
            .bind(&now)
            .bind(state)
            .bind(&now)
            .bind(&now)
            .bind(&record.id)
            .bind(record.version)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?
            .rows_affected()
                == 1;
        if moved {
            tx.commit().await.map_err(store_error)?;
        }
        Ok(moved)
    }

    async fn grant(&self, task_id: &str) -> Result<Value, CommandError> {
        let row = sqlx::query(
            "SELECT capabilities, approval_required, version FROM command_task_grants WHERE task_id = ?",
        )
        .bind(task_id)
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        let parse = |column: &str| -> Value {
            serde_json::from_str(&row.get::<String, _>(column)).unwrap_or_default()
        };
        Ok(json!({"grant": {
            "capabilities": parse("capabilities"),
            "approvalRequired": parse("approval_required"),
            "version": row.get::<i64, _>("version"),
        }}))
    }

    /// Withdraws a released operation; its execution is stopped at once
    /// and by every later sweep.
    async fn withdraw(
        &self,
        call: &Invocation<'_>,
        record: &Record,
    ) -> Result<Value, CommandError> {
        let now = now();
        let revoked = sqlx::query(
            "UPDATE command_approvals SET state = 'revoked', version = version + 1, decided_by = ?, \
             decided_at = ?, updated_at = ? WHERE id = ? AND version = ? AND state = 'released'",
        )
        .bind(OPERATOR)
        .bind(&now)
        .bind(&now)
        .bind(&record.id)
        .bind(record.version)
        .execute(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .rows_affected()
            == 1;
        if !revoked {
            return Err(stale(&record.id, "it changed while being revoked"));
        }
        let stop = match &record.execution_id {
            Some(execution) => call
                .processes
                .stop(&record.task_id, execution, reason::APPROVAL_REVOKED, None)
                .await
                .map(|requested| json!({"executionId": execution, "requested": requested}))
                .unwrap_or_else(|error| json!({"executionId": execution, "error": error})),
            None => Value::Null,
        };
        Ok(json!({"stop": stop}))
    }

    /// Expires pending approvals past their deadline and cancels those whose
    /// task can no longer act.
    pub(super) async fn sweep(&self) -> Result<(), sqlx::Error> {
        let rows = sqlx::query(&format!(
            "{SELECT} JOIN command_task_grants g ON g.task_id = a.task_id \
             WHERE a.state = 'pending' AND (a.expires_at <= ? \
             OR t.state NOT IN ('running', 'awaiting_agent', 'verifying') \
             OR g.revoked_at IS NOT NULL OR t.deadline_at <= ?)"
        ))
        .bind(now())
        .bind(now())
        .fetch_all(self.pool.as_ref())
        .await?;
        for row in rows {
            let record = Record::from_row(&row);
            let task_ended: bool = sqlx::query_scalar(
                "SELECT t.state NOT IN ('running', 'awaiting_agent', 'verifying') \
                 OR g.revoked_at IS NOT NULL FROM command_tasks t \
                 JOIN command_task_grants g ON g.task_id = t.id WHERE t.id = ?",
            )
            .bind(&record.task_id)
            .fetch_one(self.pool.as_ref())
            .await?;
            let state = if task_ended { "cancelled" } else { "expired" };
            self.settle(&record, state, None).await;
        }
        Ok(())
    }
}

struct Pending<'a> {
    kind: &'a str,
    request_id: &'a str,
    invocation_id: &'a str,
    command: (&'a str, u32),
    digest: &'a str,
    request: Option<String>,
    display: Value,
    resource_digest: String,
    delta: &'a [String],
    reason: Option<&'a str>,
}

fn awaiting(request: &CommandRequest, record: &Record, replayed: bool) -> CommandResult {
    let mut result = CommandResult::succeeded(request, record.view());
    result.status = CommandStatus::AwaitingApproval;
    result.invocation_id = Some(record.invocation_id.clone());
    result.replayed = replayed;
    result
}

/// Top-level closed-schema check, so an approval is never shown for a
/// payload admission would reject as malformed.
fn conforms(schema: &Value, arguments: &Value) -> Result<(), CommandError> {
    let properties = schema["properties"].as_object();
    let arguments = arguments
        .as_object()
        .ok_or_else(|| CommandError::invalid("arguments must be a JSON object"))?;
    for (name, value) in arguments {
        let Some(property) = properties.and_then(|p| p.get(name)) else {
            return Err(CommandError::invalid(format!(
                "invalid arguments: unknown field `{name}`"
            )));
        };
        let kinds: Vec<&str> = match &property["type"] {
            Value::String(kind) => vec![kind.as_str()],
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let fits = kinds.is_empty()
            || kinds.iter().any(|kind| match *kind {
                "string" => value.is_string(),
                "integer" => value.is_i64() || value.is_u64(),
                "number" => value.is_number(),
                "boolean" => value.is_boolean(),
                "array" => value.is_array(),
                "object" => value.is_object(),
                "null" => value.is_null(),
                _ => true,
            });
        let listed = property["enum"]
            .as_array()
            .is_none_or(|allowed| allowed.contains(value));
        if !fits || !listed {
            return Err(CommandError::invalid(format!(
                "invalid arguments: `{name}` has the wrong type or value"
            )));
        }
    }
    for name in schema["required"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        if !arguments.contains_key(name) {
            return Err(CommandError::invalid(format!(
                "invalid arguments: missing field `{name}`"
            )));
        }
    }
    Ok(())
}

/// The workspaces an operation names, resolved as its task would see them.
async fn resources(call: &Invocation<'_>, arguments: &Value) -> Result<Value, CommandError> {
    let Some(id) = arguments["workspaceId"].as_str() else {
        return Ok(json!([]));
    };
    let mut named = vec![("workspace", id)];
    if let Some(target) = arguments["targetWorkspaceId"].as_str() {
        named.push(("target workspace", target));
    }
    let mut out = Vec::new();
    for (resource, id) in named {
        let target = workspaces::resolve(call, id).await?;
        out.push(json!({
            "resource": resource,
            "workspaceId": id,
            "path": target.root.path.to_string_lossy(),
        }));
    }
    Ok(Value::Array(out))
}
