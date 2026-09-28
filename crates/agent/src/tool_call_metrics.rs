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

use crate::tracing::redact::ExcerptRedactor;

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
            AppError::LoopStall(_) => Self::new("loop_stall", false),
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
            AppError::BudgetExceeded(_) => Self::new("budget_exceeded", true),
            AppError::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                Self::new("timeout", false)
            }
            AppError::ProviderFailed(failure) => Self {
                kind: if failure.kind
                    == rushdino_common::provider_failure::ProviderErrorKind::Timeout
                {
                    "timeout"
                } else {
                    "execution_error"
                },
                code: Some(failure.kind.as_str().to_owned()),
                blocked: false,
            },
            _ => Self::new("execution_error", false),
        }
    }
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
