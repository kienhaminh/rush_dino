use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use rushdino_common::{jev::JevClient, models::ToolCall, AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    observations::{Evidence, NewObservation, ObservationKind, ObservationStore, Provenance},
    tracing::redact::ExcerptRedactor,
};

pub struct ToolCallMetricsStore {
    pool: Arc<SqlitePool>,
    jev: Option<Arc<JevClient>>,
    redactor: ExcerptRedactor,
    judges: Arc<Semaphore>,
}

#[derive(Clone)]
pub(crate) struct ToolCallObserver {
    pub store: Arc<ToolCallMetricsStore>,
    pub task: String,
    pub trace_id: Option<String>,
    pub conversation_id: Option<String>,
    pub agent_id: String,
    pub provider: String,
    pub model: String,
    pub tools: HashMap<String, (String, String)>,
    pub repeats: Arc<Mutex<HashMap<String, i64>>>,
}

pub(crate) struct StartedInvocation {
    pub id: String,
    tool_call_id: String,
    tool_name: String,
    state: Value,
}

pub(crate) struct ToolFailure {
    pub kind: &'static str,
    pub code: Option<String>,
    pub blocked: bool,
}

impl ToolFailure {
    pub fn new(kind: &'static str, blocked: bool) -> Self {
        Self {
            kind,
            code: None,
            blocked,
        }
    }

    pub fn from_error(error: &AppError) -> Self {
        match error {
            AppError::Validation(_) => Self::new("invalid_arguments", false),
            AppError::Refused {
                code: NOT_CONFIGURED,
                ..
            } => Self {
                kind: NOT_CONFIGURED,
                code: None,
                blocked: true,
            },
            AppError::Refused { code, .. } => Self {
                kind: "policy_refusal",
                code: Some((*code).to_owned()),
                blocked: true,
            },
            AppError::Halted(kind, _) => Self {
                kind: "halted",
                code: Some(kind.as_str().to_owned()),
                blocked: true,
            },
            AppError::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                Self::new("timeout", false)
            }
            AppError::ProviderFailed(failure) => {
                use rushdino_common::provider_failure::ProviderErrorKind;
                let kind = match (failure.kind, failure.http_status) {
                    (ProviderErrorKind::RateLimited, _) => "rate_limited",
                    (ProviderErrorKind::Rejected, Some(401 | 403)) => "auth_failed",
                    (ProviderErrorKind::Rejected, Some(404)) => "not_found",
                    (ProviderErrorKind::Rejected, _) => "rejected",
                    (ProviderErrorKind::Timeout, _) => "timeout",
                    (ProviderErrorKind::ConnectFailed, _) => "connect_failed",
                    (ProviderErrorKind::Unavailable | ProviderErrorKind::StreamError, _) => {
                        "unavailable"
                    }
                };
                Self {
                    kind,
                    code: Some(failure.kind.as_str().to_owned()),
                    blocked: false,
                }
            }
            _ => Self::new("execution_error", false),
        }
    }
}

/// `Refused` code a tool returns when a key or connection it needs is missing.
pub const NOT_CONFIGURED: &str = "not_configured";

/// Failure kinds that will not clear within the turn, so the tool is refused
/// for the rest of it.
pub(crate) fn shuts_out_for_turn(kind: &str) -> bool {
    matches!(kind, "rate_limited" | "auth_failed" | NOT_CONFIGURED)
}

/// What the model should do after a tool call fails with `kind`.
pub(crate) fn next_step(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "rate_limited" => {
            "The service is rate-limiting this tool, so it is refused for the rest of this \
             turn. Use another tool, or answer with what you have and say the results may \
             be incomplete."
        }
        "auth_failed" => {
            "The service rejected RushDino's credentials, so the tool is refused for the \
             rest of this turn. Tell the user which key or connection to check."
        }
        NOT_CONFIGURED => {
            "The tool is not set up, so it is refused for the rest of this turn. Tell the \
             user what to configure."
        }
        "not_found" => "The resource does not exist. Do not retry with the same arguments.",
        "rejected" | "invalid_arguments" => {
            "Fix the arguments to match the tool's schema before calling it again."
        }
        "unavailable" | "connect_failed" => {
            "The service is down or unreachable. Retry at most once, then use another tool \
             or answer with what you have."
        }
        "timeout" => {
            "The call took too long. Retry once with a smaller request, or use another tool."
        }
        "crashed" => "The tool failed inside RushDino. Do not retry with the same arguments.",
        "policy_refusal" | "security_block" | "halted" => {
            "This call is not allowed. Do not retry it; tell the user if it blocks the task."
        }
        _ => return None,
    })
}

impl ToolCallMetricsStore {
    pub fn new(pool: Arc<SqlitePool>, jev: Option<Arc<JevClient>>, secrets: Vec<String>) -> Self {
        Self {
            pool,
            jev,
            redactor: ExcerptRedactor::new(secrets, 4000),
            judges: Arc::new(Semaphore::new(4)),
        }
    }

    async fn start(
        &self,
        observer: &ToolCallObserver,
        call: &ToolCall,
    ) -> Result<StartedInvocation> {
        let id = Uuid::new_v4().to_string();
        let task = self.redactor.redact(&observer.task);
        let arguments = self.redactor.redact(&call.arguments.to_string());
        let (description, source) = observer
            .tools
            .get(&call.name)
            .cloned()
            .unwrap_or_else(|| (String::new(), "unadvertised".to_owned()));
        let repeat_count = {
            let mut repeats = observer.repeats.lock().expect("tool metrics lock poisoned");
            let count = repeats
                .entry(format!("{}:{}", call.name, call.arguments))
                .or_insert(0);
            *count += 1;
            *count
        };
        sqlx::query("INSERT INTO tool_invocations (id, tool_call_id, trace_id, conversation_id, agent_id, provider, model, selection_source, tool_name, status, task_excerpt, arguments_excerpt, judge_status, repeat_count, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'running', ?10, ?11, 'not_ready', ?12, ?13)")
            .bind(&id).bind(&call.id).bind(&observer.trace_id).bind(&observer.conversation_id)
            .bind(&observer.agent_id).bind(&observer.provider).bind(&observer.model)
            .bind(source).bind(&call.name).bind(&task).bind(&arguments).bind(repeat_count)
            .bind(Utc::now().to_rfc3339()).execute(self.pool.as_ref()).await?;
        Ok(StartedInvocation {
            id,
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            state: json!({
                "task": task, "tool": self.redactor.redact(&call.name),
                "description": self.redactor.redact(&description), "arguments": arguments,
                "repeatCount": repeat_count,
            }),
        })
    }

    async fn finish(
        self: &Arc<Self>,
        mut invocation: StartedInvocation,
        result: &str,
        duration_ms: i64,
        failure: Option<&ToolFailure>,
    ) -> Result<String> {
        let result = self.redactor.redact(result);
        invocation.state["result"] = result.clone().into();
        let status = match failure {
            Some(failure) if failure.blocked => "blocked",
            Some(_) => "failed",
            None => "succeeded",
        };
        invocation.state["executionStatus"] = status.into();
        invocation.state["failureKind"] = failure.map(|failure| failure.kind).into();
        let permit = self
            .jev
            .as_ref()
            .and_then(|_| self.judges.clone().try_acquire_owned().ok());
        let judge_status = if self.jev.is_none() {
            "unavailable"
        } else if permit.is_some() {
            "pending"
        } else {
            "skipped"
        };
        sqlx::query("UPDATE tool_invocations SET status = ?2, failure_kind = ?3, failure_code = ?4, result_excerpt = ?5, duration_ms = ?6, completed_at = ?7, judge_status = ?8 WHERE id = ?1")
            .bind(&invocation.id).bind(status).bind(failure.map(|failure| failure.kind))
            .bind(failure.and_then(|failure| failure.code.as_deref())).bind(result).bind(duration_ms)
            .bind(Utc::now().to_rfc3339()).bind(judge_status).execute(self.pool.as_ref()).await?;
        if let Some(failure) = failure.filter(|failure| !failure.blocked) {
            // Boxed: this future runs inside deeply nested delegations.
            Box::pin(self.record_failure(&invocation, failure)).await;
        }
        let id = invocation.id.clone();
        if let (Some(jev), Some(permit)) = (self.jev.clone(), permit) {
            let store = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let outcome = tokio::time::timeout(
                    Duration::from_secs(2),
                    jev.judge_tool_call(invocation.state),
                )
                .await;
                let (status, scores) = match outcome {
                    Ok(Ok(scores)) => ("evaluated", Some(scores)),
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "Jev tool assessment failed");
                        ("error", None)
                    }
                    Err(_) => ("timeout", None),
                };
                let score = |key: &str| scores.as_ref().and_then(|scores| scores.get(key)).copied();
                if let Err(error) = sqlx::query("UPDATE tool_invocations SET judge_status = ?2, relevance = ?3, arguments_alignment = ?4, usefulness = ?5, judge_model = 'jev-latest', rubric_version = 1, judged_at = ?6 WHERE id = ?1")
                    .bind(&invocation.id).bind(status).bind(score("relevance")).bind(score("arguments"))
                    .bind(score("usefulness")).bind(Utc::now().to_rfc3339())
                    .execute(store.pool.as_ref()).await {
                    tracing::warn!(%error, "failed to persist tool assessment");
                }
            });
        }
        Ok(id)
    }

    /// A tool call that failed, not one a policy or the user refused, is a `system` trace
    /// Observation for Dreaming (ADR 0035). Only the tool's name and failure kind are stored.
    async fn record_failure(&self, invocation: &StartedInvocation, failure: &ToolFailure) {
        let context = crate::tools::bash::current_tool_execution_context();
        let observation = NewObservation {
            source_id: format!("tool_invocation:{}", invocation.id),
            project_id: crate::project_scope::current()
                .and_then(|scope| scope.project_id().map(str::to_owned)),
            provenance: Provenance::System,
            kind: ObservationKind::Trace,
            signal: Some("tool_failed".to_owned()),
            content: format!(
                "The {} tool failed ({}).",
                self.redactor.redact(&invocation.tool_name),
                failure.kind
            ),
            evidence: Evidence {
                conversation_id: context
                    .as_ref()
                    .and_then(|context| context.conversation_id.clone()),
                run_id: context.as_ref().and_then(|context| context.run_id.clone()),
                tool_call_id: Some(invocation.tool_call_id.clone()),
                agent_id: context.map(|context| context.actor_id),
                ..Evidence::default()
            },
        };
        if let Err(error) = ObservationStore::new(self.pool.clone())
            .append(observation)
            .await
        {
            tracing::warn!(%error, "a failed tool call was not recorded");
        }
    }

    pub(crate) async fn link_span(&self, id: &str, span_id: Option<&str>) {
        if let Err(error) = sqlx::query("UPDATE tool_invocations SET span_id = ?2 WHERE id = ?1")
            .bind(id)
            .bind(span_id)
            .execute(self.pool.as_ref())
            .await
        {
            tracing::warn!(%error, "failed to link tool invocation span");
        }
    }
}

impl ToolCallObserver {
    pub async fn start(&self, call: &ToolCall) -> Option<StartedInvocation> {
        match self.store.start(self, call).await {
            Ok(invocation) => Some(invocation),
            Err(error) => {
                tracing::warn!(%error, "failed to record tool invocation");
                None
            }
        }
    }

    pub async fn finish(
        &self,
        invocation: Option<StartedInvocation>,
        result: &str,
        duration_ms: i64,
        failure: Option<&ToolFailure>,
    ) -> Option<String> {
        let invocation = invocation?;
        match self
            .store
            .finish(invocation, result, duration_ms, failure)
            .await
        {
            Ok(id) => Some(id),
            Err(error) => {
                tracing::warn!(%error, "failed to complete tool invocation");
                None
            }
        }
    }
}
