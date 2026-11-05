//! Parent Task lifecycle; generated nodes run only in the existing graph dispatcher.
use std::{
    collections::HashSet,
    sync::{Arc, Weak},
    time::Duration,
};

use rushdino_agent::{
    project_scope::{self, ProjectScope},
    tracing::{Attribution, Purpose, SpanKind, SpanOpener, SpanStart},
};
use rushdino_common::{
    models::{Message, Role},
    provider_failure::ProviderErrorKind,
    AppError, Result,
};
use rushdino_providers::types::ChatRequest;
use serde_json::{json, Value};
use tokio::task::JoinSet;

use super::{
    workflow_store::graph::{GraphAction, GraphCommand},
    OrchestrationService,
};

const MAX_ROUTER_OUTPUT: usize = 65_536;
const MAX_ROUTER_TOKENS: u32 = 8192;

impl OrchestrationService {
    pub(crate) async fn start_task_dispatch(self: &Arc<Self>) -> Result<()> {
        if self.graph_ownership.is_none() {
            return Ok(());
        }
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let now = chrono::Utc::now().to_rfc3339();
        // An interrupted model call is accounted as uncertain and never silently replayed.
        let changed = sqlx::query("UPDATE tasks SET state='needs_attention',reason='Planning was interrupted. Review and resume the Task.',version=version+1,updated_at=? WHERE state IN ('planning','running') AND task_id IN (SELECT task_id FROM task_planner_calls WHERE state='planning') RETURNING owner_id,task_id,reason")
            .bind(&now).fetch_all(&mut *tx).await?;
        for row in changed {
            super::task::publish_task_outcome(
                &mut tx,
                &sqlx::Row::get::<String, _>(&row, "owner_id"),
                &sqlx::Row::get::<String, _>(&row, "task_id"),
                "needs_attention",
                &sqlx::Row::get::<String, _>(&row, "reason"),
                &now,
            )
            .await?;
        }
        sqlx::query("UPDATE task_phases SET state='needs_attention',reason='Planning was interrupted.',updated_at=? WHERE state NOT IN ('completed','cancelled') AND task_id IN (SELECT task_id FROM tasks WHERE state='needs_attention') AND phase_id IN (SELECT phase_id FROM task_planner_calls WHERE state='planning')")
            .bind(&now).execute(&mut *tx).await?;
        sqlx::query("UPDATE task_planner_calls SET state='needs_attention',reason='Planning was interrupted.',updated_at=? WHERE state='planning'")
            .bind(&now).execute(&mut *tx).await?;
        let changed = sqlx::query("UPDATE tasks SET state='needs_attention',reason='Script planning was interrupted. Review and resume.',version=version+1,updated_at=? WHERE state IN ('planning','running') AND task_id IN (SELECT p.task_id FROM task_phases p JOIN task_script_plans c ON c.phase_id=p.phase_id WHERE c.state='planning') RETURNING owner_id,task_id,reason").bind(&now).fetch_all(&mut *tx).await?;
        for row in changed {
            super::task::publish_task_outcome(
                &mut tx,
                &sqlx::Row::get::<String, _>(&row, "owner_id"),
                &sqlx::Row::get::<String, _>(&row, "task_id"),
                "needs_attention",
                &sqlx::Row::get::<String, _>(&row, "reason"),
                &now,
            )
            .await?;
        }
        let changed = sqlx::query("UPDATE tasks SET state='needs_attention',reason='Preparation was interrupted. Resume the Task to ask Rex again.',version=version+1,updated_at=? WHERE state='planning' AND task_id IN (SELECT task_id FROM task_preparation_calls WHERE state='planning') RETURNING owner_id,task_id,reason")
            .bind(&now).fetch_all(&mut *tx).await?;
        for row in changed {
            super::task::publish_task_outcome(
                &mut tx,
                &sqlx::Row::get::<String, _>(&row, "owner_id"),
                &sqlx::Row::get::<String, _>(&row, "task_id"),
                "needs_attention",
                &sqlx::Row::get::<String, _>(&row, "reason"),
                &now,
            )
            .await?;
        }
        sqlx::query("UPDATE task_preparation_calls SET state='needs_attention',reason='Preparation was interrupted.',updated_at=? WHERE state='planning'")
            .bind(&now).execute(&mut *tx).await?;
        sqlx::query("UPDATE task_script_plans SET state='needs_attention' WHERE state='planning'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tokio::spawn(task_loop(Arc::downgrade(self)));
        Ok(())
    }

    async fn tick_task(&self, owner: &str, id: &str) -> Result<()> {
        let task = self.task_get(owner, id).await?;
        let state = task["state"].as_str().unwrap_or_default();
        if state == "cancelling" {
            return self.cancel_task_child(owner, id).await;
        }
        if !matches!(state, "planning" | "running") {
            return Ok(());
        }
        if self.safety.kill_switch.engaged() {
            return Err(AppError::Validation(
                "Autonomous work is paused. Resume after the pause is cleared.".into(),
            ));
        }
        if self.tick_preparation(owner, &task).await? {
            return Ok(());
        }
        let phase = sqlx::query("SELECT * FROM task_phases WHERE owner_id=? AND task_id=? ORDER BY ordinal DESC LIMIT 1")
            .bind(owner).bind(id).fetch_optional(self.store.pool()).await?
            .ok_or_else(|| AppError::Agent("Task has no active phase.".into()))?;
        self.tick_script_task(owner, &task, &phase).await
    }

    pub(super) async fn call_task_router_prompt(
        &self,
        task: &Value,
        call_id: &str,
        input: String,
        prompt: &str,
    ) -> Result<String> {
        self.call_task_router_messages(
            task,
            vec![
                Message::new(format!("{call_id}_system"), Role::System, prompt),
                Message::new(format!("{call_id}_user"), Role::User, input),
            ],
        )
        .await
    }

    pub(super) async fn call_task_router_messages(
        &self,
        task: &Value,
        messages: Vec<Message>,
    ) -> Result<String> {
        let source = self.background.get().ok_or_else(|| {
            AppError::Conflict("Connect a provider before processing Tasks.".into())
        })?;
        let resolved = source.resolve().await?;
        let request = ChatRequest {
            messages,
            tools: None,
            temperature: None,
            max_tokens: Some(MAX_ROUTER_TOKENS),
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: None,
        };
        let project_id = task["projectId"].as_str().unwrap_or_default().to_owned();
        let span = self
            .runtime
            .get()
            .and_then(Weak::upgrade)
            .and_then(|r| r.engine_opt())
            .map(|engine| {
                SpanOpener::new(engine.trace_store().clone(), resolved.trace_identity()).root(
                    SpanStart {
                        attributes: Some(json!({
                            "purpose": Purpose::TaskPlanning.as_str(),
                            "taskId": task["id"],
                        })),
                        attribution: Attribution {
                            project_id: Some(project_id.clone()),
                            ..Default::default()
                        },
                        ..SpanStart::new(SpanKind::Request, Purpose::TaskPlanning.as_str())
                    },
                )
            });
        let result = tokio::time::timeout(
            Duration::from_secs(120),
            project_scope::within(
                Some(ProjectScope::Project(project_id)),
                rushdino_agent::safety::guarded::killable(
                    self.safety.kill_switch.clone(),
                    rushdino_agent::tracing::scope::within(
                        span.as_ref(),
                        rushdino_agent::tracing::traced::chat(
                            &resolved.provider,
                            request,
                            Purpose::TaskPlanning,
                            None,
                        ),
                    ),
                ),
            ),
        )
        .await
        .map_err(|_| AppError::Conflict("Planning timed out. Review and resume the Task.".into()))
        .and_then(|result| result);
        if let Some(span) = span {
            match &result {
                Ok(_) => span.finish_ok(None),
                Err(error) => span.finish_error(Some(&error.to_string())),
            }
        }
        let response = result?;
        if !response.tool_calls.is_empty() || response.content.len() > MAX_ROUTER_OUTPUT {
            return Err(AppError::Validation(
                "Agent returned an oversized or tool-based planning response.".into(),
            ));
        }
        Ok(response.content)
    }

    async fn cancel_task_child(&self, owner: &str, task_id: &str) -> Result<()> {
        let work: Option<String> = sqlx::query_scalar("SELECT COALESCE((SELECT b.workflow_id FROM task_script_batches b WHERE b.phase_id=p.phase_id ORDER BY b.ordinal DESC LIMIT 1),p.workflow_id) FROM task_phases p WHERE owner_id=? AND task_id=? ORDER BY ordinal DESC LIMIT 1")
            .bind(owner).bind(task_id).fetch_optional(self.store.pool()).await?.flatten();
        if let Some(work) = work {
            match self.store.graph_get(owner, &work).await {
                Ok(child) => {
                    let pending = child["attempts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|a| a["status"] == "running" || a["status"] == "unknown");
                    let can_cancel = child["availableActions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|a| a == "cancel");
                    if can_cancel {
                        let version = child["workflowVersion"].as_u64().unwrap_or_default();
                        self.execute_graph_command(
                            &work,
                            &GraphCommand {
                                action: GraphAction::Cancel,
                                command_id: format!("task_cancel_{version}"),
                                expected_version: version,
                                graph: None,
                                reason: None,
                            },
                            None,
                            None,
                        )
                        .await?;
                        return Ok(());
                    }
                    if pending {
                        if child["attempts"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|a| a["status"] == "unknown")
                        {
                            sqlx::query("UPDATE tasks SET reason='Cancellation is waiting for uncertain phase effects to be reconciled.' WHERE task_id=? AND state='cancelling'").bind(task_id).execute(self.store.pool()).await?;
                        }
                        return Ok(());
                    }
                    if !matches!(
                        child["state"].as_str(),
                        Some("completed" | "failed" | "cancelled")
                    ) {
                        return Ok(());
                    }
                }
                Err(super::workflow_store::StoreError::NotFound) => {}
                Err(error) => return Err(super::workflow_service::store_error(error)),
            }
        }
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let now = chrono::Utc::now().to_rfc3339();
        let changed = sqlx::query("UPDATE tasks SET state='cancelled',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND state='cancelling'").bind(&now).bind(owner).bind(task_id).execute(&mut *tx).await?.rows_affected();
        if changed > 0 {
            sqlx::query("UPDATE task_phases SET state='cancelled',updated_at=? WHERE owner_id=? AND task_id=? AND state <> 'completed'").bind(&now).bind(owner).bind(task_id).execute(&mut *tx).await?;
            super::task::publish_task_outcome(
                &mut tx,
                owner,
                task_id,
                "cancelled",
                "The Task was cancelled.",
                &now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn task_attention(&self, owner: &str, id: &str, message: &str) -> Result<()> {
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let now = chrono::Utc::now().to_rfc3339();
        let changed = sqlx::query("UPDATE tasks SET state='needs_attention',reason=?,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND state IN ('planning','running')")
            .bind(message).bind(&now).bind(owner).bind(id).execute(&mut *tx).await?.rows_affected();
        if changed > 0 {
            sqlx::query("UPDATE task_phases SET state='needs_attention',reason=?,updated_at=? WHERE owner_id=? AND task_id=? AND ordinal=(SELECT MAX(ordinal) FROM task_phases WHERE task_id=?) AND state <> 'completed'")
                .bind(message).bind(&now).bind(owner).bind(id).bind(id).execute(&mut *tx).await?;
            super::task::publish_task_outcome(&mut tx, owner, id, "needs_attention", message, &now)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Operator-facing reason for a Task that stopped. Provider bodies may contain upstream data,
/// so only the failure class and HTTP status reach UI records.
fn attention_message(error: &AppError) -> String {
    match error {
        AppError::Validation(message) | AppError::Conflict(message) => message.clone(),
        AppError::ProviderFailed(failure) => {
            let cause = match failure.kind {
                ProviderErrorKind::Rejected => "rejected the request",
                ProviderErrorKind::RateLimited => "rate-limited the request",
                ProviderErrorKind::Unavailable => "was unavailable",
                ProviderErrorKind::ConnectFailed => "could not be reached",
                ProviderErrorKind::StreamError => "interrupted its reply",
                ProviderErrorKind::Timeout => "timed out",
                ProviderErrorKind::AccountVerificationRequired => {
                    "requires a verified account (credit card on file)"
                }
                ProviderErrorKind::FreeTierRestricted => "refused a free-tier request",
            };
            let status = failure
                .http_status
                .map(|status| format!(" (HTTP {status})"))
                .unwrap_or_default();
            format!("The model provider {cause}{status}. Check the provider account and connection, then resume the Task.")
        }
        _ => "Task processing could not continue. Inspect the execution and resume when the issue is resolved.".into(),
    }
}

async fn task_loop(service: Weak<OrchestrationService>) {
    let mut jobs = JoinSet::new();
    let mut active = HashSet::new();
    let mut cursor = String::new();
    loop {
        while let Some(result) = jobs.try_join_next() {
            if let Ok(id) = result {
                active.remove(&id);
            }
        }
        let Some(current) = service.upgrade() else {
            break;
        };
        if current
            .runtime
            .get()
            .is_none_or(|runtime| runtime.strong_count() == 0)
        {
            break;
        }
        let Some(runtime) = current.runtime.get().and_then(Weak::upgrade) else {
            break;
        };
        let ready = runtime.engine_opt().is_some() || current.commands.get().is_some();
        drop(runtime);
        if ready {
            let owner = current.operator_id.clone();
            let rows = sqlx::query_scalar::<_,String>("SELECT task_id FROM tasks WHERE owner_id=? AND task_id>? AND state IN ('planning','running','cancelling') ORDER BY task_id LIMIT 200")
                .bind(&owner).bind(&cursor).fetch_all(current.store.pool()).await;
            match rows {
                Ok(ids) => {
                    if ids.is_empty() {
                        cursor.clear();
                    }
                    for id in ids {
                        if active.len() >= 4 {
                            break;
                        }
                        cursor.clone_from(&id);
                        if !active.insert(id.clone()) {
                            continue;
                        }
                        let current = current.clone();
                        let owner = owner.clone();
                        jobs.spawn(async move {
                        if let Err(error) = current.tick_task(&owner, &id).await {
                            tracing::warn!(task_id=%id, error=%error, "Task processing needs attention");
                            let message = attention_message(&error);
                            if let Err(persist_error) = current.task_attention(&owner, &id, &message).await {
                                tracing::error!(task_id=%id, error=%persist_error, "Task attention state could not be saved");
                            }
                        }
                        id
                    });
                    }
                }
                Err(error) => tracing::warn!(%error, "Task dispatch query failed"),
            }
        }
        drop(current);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    jobs.abort_all();
}

#[cfg(test)]
#[path = "task_dispatch_tests.rs"]
mod tests;
