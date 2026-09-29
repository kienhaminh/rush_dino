//! Persisted command tasks: bindings, credentials, live checks, admission
//! slots and invocation receipts.
use std::{sync::Arc, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
use rushdino_security::grants::{issue_task_credential, token_digest, Grant};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

pub(crate) const DEFAULT_MAX_ADMISSIONS: i64 = 64;
pub(crate) const DEFAULT_DEADLINE_MS: i64 = 30 * 60 * 1000;
const IN_FLIGHT_WAIT: Duration = Duration::from_secs(10);
/// Delay before each retry of a receipt write that failed.
const SETTLE_RETRIES: [Duration; 6] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1600),
];
/// States in which a task's grant is in force.
pub(crate) const LIVE: [&str; 3] = ["running", "awaiting_agent", "verifying"];
/// States in which a task admits commands beyond observing its lifecycle.
pub(crate) const ADMITTING: [&str; 2] = ["running", "awaiting_agent"];

/// What a call needs from its task's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Admit,
    /// Reads of the task's lifecycle, receipts and artifacts; also after
    /// success or expiry.
    Observe,
}

pub(crate) fn passed(deadline: &str) -> bool {
    DateTime::parse_from_rfc3339(deadline).map_or(true, |deadline| deadline <= Utc::now())
}

/// An execution `e` whose processes may still act: a live one, or one that
/// spawned or ended unknown without a confirmed stop.
pub(crate) const MAY_ACT: &str = "(e.state IN ('queued', 'running', 'cancel_requested') \
     OR (COALESCE(e.cleanup, '') != 'confirmed_stopped' \
         AND (e.domain_id IS NOT NULL OR e.state = 'unknown')))";

/// A task's state as callers see it: an interrupted admitting task is
/// `unknown` while anything it launched may act, then `awaiting_agent`.
pub(crate) struct Standing {
    pub state: String,
    pub interrupted_at: Option<String>,
    pub process_may_act: bool,
}

/// The task a call runs under, loaded from persistence.
#[derive(Debug, Clone)]
pub struct TaskBinding {
    pub task_id: String,
    pub project_id: String,
    pub conversation_id: String,
    pub run_id: String,
    pub grant: Grant,
    pub grant_version: i64,
    /// Granted capabilities whose non-observation uses wait for approval.
    pub approval_required: Vec<String>,
    pub catalog_hash: String,
}

pub(crate) enum Begin {
    Fresh(String),
    Replay(Box<CommandResult>),
}

/// One invocation to record; `release` is the operator approval whose
/// pending-to-released transition commits with it.
pub(crate) struct NewInvocation<'a> {
    pub task_id: &'a str,
    pub request_id: &'a str,
    pub command: (&'a str, u32),
    pub digest: &'a str,
    pub principal: &'a str,
    pub reserve: bool,
    pub release: Option<Release<'a>>,
    /// The trace and parent span the caller runs under, if it carries one.
    pub trace: Option<(&'a str, &'a str)>,
}

pub(crate) struct Release<'a> {
    pub approval_id: &'a str,
    pub invocation_id: &'a str,
    pub expected_version: i64,
    pub grant_version: i64,
    pub decided_by: &'a str,
    pub resolve_request_id: &'a str,
}

pub(crate) fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "command task persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "task persistence is unavailable",
    )
}

pub(crate) fn inactive(task_id: &str, state: &str) -> CommandError {
    CommandError::new(
        ErrorCode::TaskInactive,
        format!("task is {state}; it admits no further commands"),
    )
    .with_details(json!({"taskId": task_id, "state": state}))
}

const BINDING: &str = "SELECT t.id, t.project_id, t.conversation_id, t.run_id, t.catalog_hash, \
     g.capabilities, g.version AS grant_version, g.approval_required \
     FROM command_tasks t JOIN command_task_grants g ON g.task_id = t.id";

fn binding(row: &sqlx::sqlite::SqliteRow) -> Result<TaskBinding, sqlx::Error> {
    let capabilities: String = row.try_get("capabilities")?;
    let capabilities: Vec<String> = serde_json::from_str(&capabilities).unwrap_or_default();
    Ok(TaskBinding {
        task_id: row.try_get("id")?,
        project_id: row.try_get("project_id")?,
        conversation_id: row.try_get("conversation_id")?,
        run_id: row.try_get("run_id")?,
        grant: Grant::new(capabilities),
        grant_version: row.try_get("grant_version")?,
        approval_required: serde_json::from_str(&row.try_get::<String, _>("approval_required")?)
            .unwrap_or_default(),
        catalog_hash: row.try_get("catalog_hash")?,
    })
}

pub struct TaskStore {
    pool: Arc<SqlitePool>,
    pub(crate) admission: tokio::sync::Mutex<()>,
}

impl TaskStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            admission: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub(crate) fn shared_pool(&self) -> Arc<SqlitePool> {
        self.pool.clone()
    }

    /// The task a credential belongs to; unknown or rotated tokens fail.
    pub async fn by_token(&self, token: &str) -> Result<TaskBinding, CommandError> {
        let row = sqlx::query(&format!("{BINDING} WHERE g.token_digest = ?"))
            .bind(token_digest(token))
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::Unauthenticated,
                    "the task credential is unknown, rotated or revoked",
                )
            })?;
        binding(&row).map_err(store_error)
    }

    /// A task the operator names explicitly.
    pub async fn for_operator(&self, task_id: &str) -> Result<TaskBinding, CommandError> {
        let row = sqlx::query(&format!("{BINDING} WHERE t.id = ? AND t.owner_id = ?"))
            .bind(task_id)
            .bind(rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID)
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .ok_or_else(|| task_not_found(task_id))?;
        binding(&row).map_err(store_error)
    }

    /// The task a domain was launched for, as it stands now.
    pub(crate) async fn for_domain(&self, task_id: &str) -> Result<TaskBinding, CommandError> {
        let row = sqlx::query(&format!("{BINDING} WHERE t.id = ?"))
            .bind(task_id)
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .ok_or_else(|| task_not_found(task_id))?;
        binding(&row).map_err(store_error)
    }

    /// The task bound to an assistant run; a Project run binding establishes
    /// its Project when the source conversation is Main.
    pub async fn for_run(
        &self,
        run_id: &str,
        conversation_id: &str,
        project_id: &str,
        capabilities: &[&str],
        catalog: (u32, &str),
    ) -> rushdino_common::Result<TaskBinding> {
        let objective: Option<String> =
            sqlx::query_scalar("SELECT input_text FROM runtime_runs WHERE id = ?")
                .bind(run_id)
                .fetch_optional(self.pool.as_ref())
                .await?
                .flatten();
        let epoch: Option<String> = sqlx::query_scalar(
            "SELECT epoch_id FROM conversation_epochs WHERE conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let task_id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let now = now();
        let deadline = deadline_after(DEFAULT_DEADLINE_MS);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO command_tasks (id, owner_id, project_id, conversation_id, run_id, \
             admitted_by, objective, mode, state, max_admissions, deadline_at, catalog_version, \
             catalog_hash, epoch_id, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'broker', ?, 'reasoning', 'running', ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&task_id)
        .bind(rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID)
        .bind(project_id)
        .bind(conversation_id)
        .bind(run_id)
        .bind(objective.unwrap_or_default())
        .bind(DEFAULT_MAX_ADMISSIONS)
        .bind(&deadline)
        .bind(catalog.0)
        .bind(catalog.1)
        .bind(epoch)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted == 1 {
            sqlx::query(
                "INSERT INTO command_task_grants (task_id, capabilities, expires_at, created_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&task_id)
            .bind(serde_json::to_string(capabilities).unwrap_or_default())
            .bind(&deadline)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        let row = sqlx::query(&format!("{BINDING} WHERE t.run_id = ?"))
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(binding(&row)?)
    }

    /// Revocation, cancellation and deadline always win over pinned state.
    /// A verifying or verified task still answers observations of its
    /// lifecycle and evidence.
    pub async fn check_live(
        &self,
        binding: &TaskBinding,
        access: Access,
    ) -> Result<(), CommandError> {
        let row = sqlx::query(
            "SELECT t.state, t.deadline_at, g.revoked_at, \
             EXISTS(SELECT 1 FROM conversations c WHERE c.id = t.conversation_id \
                    AND c.project_id = t.project_id) OR EXISTS( \
               SELECT 1 FROM runtime_run_projects p WHERE p.run_id=t.run_id \
                    AND p.project_id=t.project_id AND p.origin_conversation_id=t.conversation_id \
             ) AS bound \
             FROM command_tasks t JOIN command_task_grants g ON g.task_id = t.id WHERE t.id = ?",
        )
        .bind(&binding.task_id)
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        let state: String = row.get("state");
        let live = LIVE.contains(&state.as_str());
        let revoked: Option<String> = row.get("revoked_at");
        if revoked.is_some() && live {
            return Err(inactive(&binding.task_id, "cancelled"));
        }
        let allowed = match access {
            Access::Admit => ADMITTING.contains(&state.as_str()),
            Access::Observe => live || state == "succeeded" || state == "expired",
        };
        if !allowed {
            return Err(inactive(&binding.task_id, &state));
        }
        if !live {
            return Ok(());
        }
        if !row.get::<bool, _>("bound") {
            self.revoke(&binding.task_id).await.map_err(store_error)?;
            return Err(inactive(&binding.task_id, "cancelled")
                .with_details(json!({"taskId": binding.task_id, "state": "cancelled", "reason": "project_binding_removed"})));
        }
        let deadline: String = row.get("deadline_at");
        if passed(&deadline) {
            self.expire(&binding.task_id).await.map_err(store_error)?;
            return Err(inactive(&binding.task_id, "expired"));
        }
        Ok(())
    }

    pub(crate) async fn standing(&self, task_id: &str) -> Result<Standing, CommandError> {
        let row = sqlx::query(&format!(
            "SELECT t.state, t.interrupted_at, EXISTS(SELECT 1 FROM command_executions e \
             WHERE e.task_id = t.id AND {MAY_ACT}) AS may_act FROM command_tasks t WHERE t.id = ?"
        ))
        .bind(task_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .ok_or_else(|| task_not_found(task_id))?;
        let stored: String = row.get("state");
        let interrupted_at: Option<String> = row.get("interrupted_at");
        let process_may_act: bool = row.get("may_act");
        let state = match (&interrupted_at, stored.as_str(), process_may_act) {
            (Some(_), "running" | "awaiting_agent", true) => "unknown".to_owned(),
            (Some(_), "running" | "awaiting_agent", false) => "awaiting_agent".to_owned(),
            _ => stored,
        };
        Ok(Standing {
            state,
            interrupted_at,
            process_may_act,
        })
    }

    /// Refuses further effects of an interrupted task; observation and
    /// stopping stay open.
    pub(crate) async fn check_continuable(&self, task_id: &str) -> Result<(), CommandError> {
        let standing = self.standing(task_id).await?;
        if standing.interrupted_at.is_none() || standing.state == "running" {
            return Ok(());
        }
        Err(inactive(task_id, &standing.state).with_details(json!({
            "taskId": task_id,
            "state": standing.state,
            "interruptedAt": standing.interrupted_at,
            "processMayAct": standing.process_may_act,
        })))
    }

    /// Credentials issued before this start stop working; the operator
    /// renews a task's binding by replaying its admission.
    pub(crate) async fn revoke_credentials(&self) -> Result<u64, sqlx::Error> {
        Ok(sqlx::query(
            "UPDATE command_task_grants SET token_digest = NULL, token_version = token_version + 1, \
             updated_at = ? WHERE token_digest IS NOT NULL",
        )
        .bind(now())
        .execute(self.pool.as_ref())
        .await?
        .rows_affected())
    }

    /// Whether the task's grant is still in force.
    pub(crate) async fn is_live(&self, task_id: &str) -> Result<bool, CommandError> {
        let state: String = sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
            .bind(task_id)
            .fetch_optional(self.pool.as_ref())
            .await
            .map_err(store_error)?
            .ok_or_else(|| task_not_found(task_id))?;
        Ok(LIVE.contains(&state.as_str()))
    }

    /// Ends a live task whose deadline passed.
    pub(crate) async fn expire(&self, task_id: &str) -> Result<bool, sqlx::Error> {
        Ok(sqlx::query(
            "UPDATE command_tasks SET state = 'expired', version = version + 1, updated_at = ? \
             WHERE id = ? AND state IN ('running', 'awaiting_agent', 'verifying')",
        )
        .bind(now())
        .bind(task_id)
        .execute(self.pool.as_ref())
        .await?
        .rows_affected()
            == 1)
    }

    pub async fn runs_command_task(&self, run_id: &str) -> rushdino_common::Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM command_tasks WHERE run_id = ?)")
                .bind(run_id)
                .fetch_one(self.pool.as_ref())
                .await?,
        )
    }

    /// Cancels a running task and revokes its grant and credential.
    pub(crate) async fn revoke(&self, task_id: &str) -> Result<(), sqlx::Error> {
        let now = now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let cancelled = sqlx::query(
            "UPDATE command_tasks SET state = 'cancelled', version = version + 1, updated_at = ? \
             WHERE id = ? AND state IN ('running', 'awaiting_agent', 'verifying')",
        )
        .bind(&now)
        .bind(task_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if cancelled == 1 {
            sqlx::query(
                "UPDATE command_task_grants SET revoked_at = ?, version = version + 1, updated_at = ? \
                 WHERE task_id = ?",
            )
            .bind(&now)
            .bind(&now)
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    /// Issues a new credential; the previous token stops working.
    pub(crate) async fn rotate_credential(&self, task_id: &str) -> Result<Value, CommandError> {
        let credential = issue_task_credential();
        let row = sqlx::query(
            "UPDATE command_task_grants SET token_digest = ?, token_version = token_version + 1, \
             updated_at = ? WHERE task_id = ? RETURNING token_version, expires_at",
        )
        .bind(&credential.digest)
        .bind(now())
        .bind(task_id)
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        Ok(json!({
            "token": credential.token,
            "version": row.get::<i64, _>("token_version"),
            "expiresAt": row.get::<String, _>("expires_at"),
        }))
    }

    pub(crate) async fn snapshot(&self, task_id: &str) -> Result<Value, CommandError> {
        let row = sqlx::query(
            "SELECT t.*, g.capabilities, g.approval_required, g.version AS grant_version, \
             (SELECT COALESCE(SUM(CASE WHEN status = 'released' THEN 0 \
                WHEN prompt_tokens IS NOT NULL THEN prompt_tokens + completion_tokens \
                ELSE estimated_tokens END), 0) \
              FROM spend_ledger WHERE origin = 'task' AND source_id = t.id) AS tokens \
             FROM command_tasks t JOIN command_task_grants g ON g.task_id = t.id WHERE t.id = ?",
        )
        .bind(task_id)
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        let capabilities: Value =
            serde_json::from_str(&row.get::<String, _>("capabilities")).unwrap_or_default();
        let approval_required: Value =
            serde_json::from_str(&row.get::<String, _>("approval_required")).unwrap_or_default();
        let metered_as_task = row.get::<String, _>("admitted_by") == "operator";
        let standing = self.standing(task_id).await?;
        let interruption = standing
            .interrupted_at
            .as_ref()
            .map(|at| json!({"at": at, "processMayAct": standing.process_may_act}));
        let check_ids: Vec<Value> =
            serde_json::from_str::<Vec<Value>>(&row.get::<String, _>("checks"))
                .unwrap_or_default()
                .into_iter()
                .map(|check| check["id"].clone())
                .collect();
        Ok(json!({
            "taskId": row.get::<String, _>("id"),
            "runId": row.get::<String, _>("run_id"),
            "projectId": row.get::<String, _>("project_id"),
            "conversationId": row.get::<String, _>("conversation_id"),
            "state": standing.state,
            "interruption": interruption,
            "version": row.get::<i64, _>("version"),
            "mode": row.get::<String, _>("mode"),
            "limits": {
                "maxAdmissions": row.get::<i64, _>("max_admissions"),
                "deadlineAt": row.get::<String, _>("deadline_at"),
            },
            "consumed": {
                "admissions": row.get::<i64, _>("admissions_used"),
                "tokens": metered_as_task.then(|| row.get::<i64, _>("tokens")),
                "meteredAs": if metered_as_task { "task" } else { "conversation" },
            },
            "grant": {
                "capabilities": capabilities,
                "approvalRequired": approval_required,
                "version": row.get::<i64, _>("grant_version"),
            },
            "checks": {
                "criteriaVersion": row.get::<i64, _>("criteria_version"),
                "sha256": row.get::<Option<String>, _>("checks_sha256"),
                "ids": check_ids,
            },
            "pinned": {
                "epochId": row.get::<Option<String>, _>("epoch_id"),
                "catalogVersion": row.get::<i64, _>("catalog_version"),
                "catalogHash": row.get::<String, _>("catalog_hash"),
            },
        }))
    }

    /// Records the invocation and, when `reserve`, takes one admission slot
    /// in the same transaction, or returns the earlier receipt for the same
    /// identity.
    pub(crate) async fn begin_invocation(
        &self,
        new: NewInvocation<'_>,
    ) -> Result<Begin, CommandError> {
        let NewInvocation {
            task_id,
            request_id,
            command,
            digest,
            principal,
            reserve,
            release,
            trace,
        } = new;
        let started = std::time::Instant::now();
        loop {
            let mut tx = self
                .pool
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(store_error)?;
            let existing = sqlx::query(
                "SELECT invocation_id, payload_digest, state, result, effect FROM command_invocations \
                 WHERE task_id = ? AND request_id = ?",
            )
            .bind(task_id)
            .bind(request_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(store_error)?;
            if let Some(row) = existing {
                tx.commit().await.map_err(store_error)?;
                if row.get::<String, _>("payload_digest") != digest {
                    return Err(conflict(request_id));
                }
                if let Some(result) = row.get::<Option<String>, _>("result") {
                    let mut result: CommandResult =
                        serde_json::from_str(&result).map_err(|_| {
                            CommandError::new(
                                ErrorCode::ExecutionFailed,
                                "stored receipt is unreadable",
                            )
                        })?;
                    result.replayed = true;
                    return Ok(Begin::Replay(Box::new(result)));
                }
                if started.elapsed() > IN_FLIGHT_WAIT {
                    let invocation: String = row.get("invocation_id");
                    let effect = row
                        .get::<Option<String>, _>("effect")
                        .and_then(|effect| serde_json::from_str::<Value>(&effect).ok());
                    return Err(CommandError::new(
                        ErrorCode::ExecutionFailed,
                        "the earlier admission of this request has no recorded result",
                    )
                    .with_details(
                        json!({"invocationId": invocation, "state": "unknown", "effect": effect}),
                    ));
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
            if reserve || release.is_some() {
                let state: String =
                    sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
                        .bind(task_id)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(store_error)?;
                if !ADMITTING.contains(&state.as_str()) {
                    return Err(inactive(task_id, &state));
                }
            }
            let reserved = !reserve
                || sqlx::query(
                    "UPDATE command_tasks SET admissions_used = admissions_used + 1, version = version + 1, \
                     updated_at = ? WHERE id = ? AND admissions_used < max_admissions",
                )
                .bind(now())
                .bind(task_id)
                .execute(&mut *tx)
                .await
                .map_err(store_error)?
                .rows_affected()
                    > 0;
            if !reserved {
                let row = sqlx::query(
                    "SELECT max_admissions, admissions_used, deadline_at FROM command_tasks WHERE id = ?",
                )
                .bind(task_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(store_error)?;
                return Err(CommandError::new(
                    ErrorCode::LimitExceeded,
                    "the task has used all of its command admissions",
                )
                .with_details(json!({
                    "taskId": task_id,
                    "maxAdmissions": row.get::<i64, _>("max_admissions"),
                    "used": row.get::<i64, _>("admissions_used"),
                    "deadlineAt": row.get::<String, _>("deadline_at"),
                })));
            }
            if let Some(release) = &release {
                let released = sqlx::query(
                    "UPDATE command_approvals SET state = 'released', version = version + 1, \
                     decided_by = ?, decided_at = ?, released_at = ?, resolve_request_id = ?, \
                     updated_at = ? WHERE id = ? AND state = 'pending' AND version = ? \
                     AND (SELECT version FROM command_task_grants WHERE task_id = ?) = ?",
                )
                .bind(release.decided_by)
                .bind(now())
                .bind(now())
                .bind(release.resolve_request_id)
                .bind(now())
                .bind(release.approval_id)
                .bind(release.expected_version)
                .bind(task_id)
                .bind(release.grant_version)
                .execute(&mut *tx)
                .await
                .map_err(store_error)?
                .rows_affected();
                if released == 0 {
                    return Err(super::approvals::stale(
                        release.approval_id,
                        "the approval changed before it could be released",
                    ));
                }
            }
            let invocation = release.as_ref().map_or_else(
                || uuid::Uuid::new_v4().to_string(),
                |release| release.invocation_id.to_owned(),
            );
            sqlx::query(
                "INSERT INTO command_invocations (task_id, request_id, invocation_id, command_id, \
                 contract_version, payload_digest, principal, state, created_at, trace_id, \
                 parent_span_id) VALUES (?, ?, ?, ?, ?, ?, ?, 'admitted', ?, ?, ?)",
            )
            .bind(task_id)
            .bind(request_id)
            .bind(&invocation)
            .bind(command.0)
            .bind(command.1)
            .bind(digest)
            .bind(principal)
            .bind(now())
            .bind(trace.map(|(trace, _)| trace))
            .bind(trace.map(|(_, span)| span))
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
            tx.commit().await.map_err(store_error)?;
            return Ok(Begin::Fresh(invocation));
        }
    }

    /// An earlier use of `request_id` in the task, checked before the new
    /// request is validated: a changed identity conflicts, a settled one replays.
    pub(crate) async fn prior_invocation(
        &self,
        task_id: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<CommandResult>, CommandError> {
        let Some(row) = sqlx::query(
            "SELECT payload_digest, result FROM command_invocations WHERE task_id = ? AND request_id = ?",
        )
        .bind(task_id)
        .bind(request_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?
        else {
            return Ok(None);
        };
        if row.get::<String, _>("payload_digest") != digest {
            return Err(conflict(request_id));
        }
        Ok(row
            .get::<Option<String>, _>("result")
            .and_then(|result| serde_json::from_str::<CommandResult>(&result).ok())
            .map(|mut result| {
                result.replayed = true;
                result
            }))
    }

    pub(crate) async fn settle_invocation(
        &self,
        task_id: &str,
        request_id: &str,
        result: &CommandResult,
    ) {
        let stored = serde_json::to_string(result).unwrap_or_default();
        let mut retries = SETTLE_RETRIES.iter();
        loop {
            let Err(error) = sqlx::query(
                "UPDATE command_invocations SET state = 'settled', result = ?, settled_at = ? \
                 WHERE task_id = ? AND request_id = ? AND state = 'admitted'",
            )
            .bind(&stored)
            .bind(now())
            .bind(task_id)
            .bind(request_id)
            .execute(self.pool.as_ref())
            .await
            else {
                return;
            };
            let Some(delay) = retries.next() else {
                tracing::error!(%error, task_id, request_id, "command receipt was not recorded");
                return;
            };
            tracing::warn!(%error, task_id, request_id, "retrying a command receipt");
            tokio::time::sleep(*delay).await;
        }
    }

    pub(crate) async fn invocation_receipt(
        &self,
        task_id: &str,
        request_id: &str,
    ) -> Result<CommandResult, CommandError> {
        let row = sqlx::query(
            "SELECT invocation_id, command_id, contract_version, result, effect FROM command_invocations \
             WHERE task_id = ? AND request_id = ?",
        )
        .bind(task_id)
        .bind(request_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .ok_or_else(|| receipt_not_found(request_id))?;
        let mut result = match row.get::<Option<String>, _>("result") {
            Some(result) => serde_json::from_str(&result).map_err(|_| {
                CommandError::new(ErrorCode::ExecutionFailed, "stored receipt is unreadable")
            })?,
            None => {
                let mut unknown = CommandResult::failed(
                    Some(row.get("command_id")),
                    Some(row.get::<i64, _>("contract_version") as u32),
                    Some(request_id.to_owned()),
                    CommandError::new(
                        ErrorCode::ExecutionFailed,
                        "admitted without a recorded result",
                    ),
                );
                unknown.status = rushdino_common::commands::CommandStatus::Unknown;
                unknown.invocation_id = Some(row.get("invocation_id"));
                if let Some(mut effect) = row
                    .get::<Option<String>, _>("effect")
                    .and_then(|effect| serde_json::from_str::<Value>(&effect).ok())
                {
                    effect["state"] = json!("unknown");
                    unknown.operation_outcomes.push(effect);
                }
                unknown
            }
        };
        result.replayed = true;
        Ok(result)
    }
}

/// Records the effect an admitted invocation is about to apply.
pub(crate) async fn record_effect(
    pool: &SqlitePool,
    task_id: &str,
    request_id: &str,
    effect: &Value,
) -> Result<(), sqlx::Error> {
    let recorded = sqlx::query(
        "UPDATE command_invocations SET effect = ? WHERE task_id = ? AND request_id = ? \
         AND state = 'admitted'",
    )
    .bind(effect.to_string())
    .bind(task_id)
    .bind(request_id)
    .execute(pool)
    .await?
    .rows_affected();
    if recorded == 1 {
        Ok(())
    } else {
        Err(sqlx::Error::RowNotFound)
    }
}

pub(crate) fn deadline_after(ms: i64) -> String {
    (Utc::now() + chrono::Duration::milliseconds(ms)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn task_not_found(task_id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::TaskNotFound,
        "no task with this id is visible to the caller",
    )
    .with_details(json!({"taskId": task_id}))
}

pub(crate) fn conflict(request_id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::RequestConflict,
        "this requestId was already used with a different command, version or payload",
    )
    .with_details(json!({"requestId": request_id}))
}

pub(crate) fn receipt_not_found(request_id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::ReceiptNotFound,
        "no receipt for this requestId is visible to the caller",
    )
    .with_details(json!({"requestId": request_id}))
}
