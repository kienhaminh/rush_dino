use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use rushdino_common::{models::ToolCall, AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::sync::{mpsc, oneshot, Semaphore};
use uuid::Uuid;

use crate::{jev::JevClient, tracing::redact::ExcerptRedactor};

struct InsertInvocation {
    id: String,
    tool_call_id: String,
    trace_id: Option<String>,
    conversation_id: Option<String>,
    agent_id: String,
    provider: String,
    model: String,
    selection_source: String,
    tool_name: String,
    status: &'static str,
    failure_kind: Option<&'static str>,
    failure_code: Option<String>,
    task_excerpt: String,
    arguments_excerpt: String,
    result_excerpt: String,
    duration_ms: i64,
    judge_status: &'static str,
    repeat_count: i64,
    created_at: String,
    completed_at: String,
    span_id: Option<String>,
}

enum MetricOp {
    Insert(Box<InsertInvocation>),
    LinkSpan {
        id: String,
        span_id: String,
    },
    UpdateJudge {
        id: String,
        status: &'static str,
        relevance: Option<f64>,
        arguments_alignment: Option<f64>,
        usefulness: Option<f64>,
        judged_at: String,
    },
    Flush(oneshot::Sender<()>),
}

pub struct ToolCallMetricsStore {
    pool: Arc<SqlitePool>,
    jev: Option<Arc<JevClient>>,
    redactor: ExcerptRedactor,
    judges: Arc<Semaphore>,
    writer_tx: Option<mpsc::Sender<MetricOp>>,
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
    trace_id: Option<String>,
    conversation_id: Option<String>,
    agent_id: String,
    provider: String,
    model: String,
    selection_source: String,
    tool_name: String,
    task_excerpt: String,
    arguments_excerpt: String,
    repeat_count: i64,
    created_at: String,
    state: Value,
    operator_pin: bool,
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
                    (
                        ProviderErrorKind::AccountVerificationRequired
                        | ProviderErrorKind::FreeTierRestricted,
                        _,
                    ) => "account_refused",
                    (
                        ProviderErrorKind::Timeout
                        | ProviderErrorKind::FirstSignalTimeout
                        | ProviderErrorKind::StreamStalled,
                        _,
                    ) => "timeout",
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
        "review_failed" => "Automatic review could not finish. The action did not run. Resolve the review failure or ask the user for guidance; do not bypass the approval check.",
        "policy_refusal" | "security_block" | "halted" => {
            "The runtime refused this attempt. Do not bypass it; tell the user what blocked the task. Only a review_rejected or approval_rejected refusal may be submitted through its normal approval gate again after the operator explicitly grants new authorization. A later grant does not override hard security restrictions or automatically allow execution."
        }
        _ => return None,
    })
}

impl ToolCallMetricsStore {
    pub fn new(pool: Arc<SqlitePool>, jev: Option<Arc<JevClient>>, secrets: Vec<String>) -> Self {
        Self::with_redactor(
            pool,
            jev,
            Arc::new(rushdino_security::SecretRedactor::new(secrets)),
        )
    }

    pub fn with_redactor(
        pool: Arc<SqlitePool>,
        jev: Option<Arc<JevClient>>,
        redactor: Arc<rushdino_security::SecretRedactor>,
    ) -> Self {
        let writer_tx = if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let (tx, rx) = mpsc::channel(2048);
            let writer_pool = pool.clone();
            handle.spawn(async move {
                drain_metric_ops(writer_pool, rx).await;
            });
            Some(tx)
        } else {
            None
        };
        Self {
            pool,
            jev,
            redactor: ExcerptRedactor::from_shared(redactor, 4000),
            judges: Arc::new(Semaphore::new(4)),
            writer_tx,
        }
    }

    /// Waits for all queued metric writes to commit to SQLite.
    pub async fn flush(&self) {
        let Some(tx) = &self.writer_tx else {
            return;
        };
        let (done_tx, done_rx) = oneshot::channel();
        if tx.send(MetricOp::Flush(done_tx)).await.is_ok() {
            let _ = done_rx.await;
        }
    }

    pub(crate) fn secret_redactor(&self) -> Arc<rushdino_security::SecretRedactor> {
        self.redactor.secret_redactor()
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
        let created_at = Utc::now().to_rfc3339();
        Ok(StartedInvocation {
            id,
            tool_call_id: call.id.clone(),
            trace_id: observer.trace_id.clone(),
            conversation_id: observer.conversation_id.clone(),
            agent_id: observer.agent_id.clone(),
            provider: observer.provider.clone(),
            model: observer.model.clone(),
            selection_source: source,
            tool_name: call.name.clone(),
            operator_pin: call.name == "memory"
                && call.arguments["action"].as_str() == Some("remember_instruction"),
            task_excerpt: task.clone(),
            arguments_excerpt: arguments.clone(),
            repeat_count,
            created_at,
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
            .filter(|_| !invocation.operator_pin)
            .and_then(|_| self.judges.clone().try_acquire_owned().ok());
        let judge_status = if invocation.operator_pin {
            "skipped"
        } else if self.jev.is_none() {
            "unavailable"
        } else if permit.is_some() {
            "pending"
        } else {
            "skipped"
        };
        let insert_row = InsertInvocation {
            id: invocation.id.clone(),
            tool_call_id: invocation.tool_call_id,
            trace_id: invocation.trace_id,
            conversation_id: invocation.conversation_id,
            agent_id: invocation.agent_id,
            provider: invocation.provider,
            model: invocation.model,
            selection_source: invocation.selection_source,
            tool_name: invocation.tool_name,
            status,
            failure_kind: failure.map(|f| f.kind),
            failure_code: failure.and_then(|f| f.code.clone()),
            task_excerpt: invocation.task_excerpt,
            arguments_excerpt: invocation.arguments_excerpt,
            result_excerpt: result,
            duration_ms,
            judge_status,
            repeat_count: invocation.repeat_count,
            created_at: invocation.created_at,
            completed_at: Utc::now().to_rfc3339(),
            span_id: None,
        };
        if let Some(tx) = &self.writer_tx {
            if let Err(mpsc::error::TrySendError::Full(op)) =
                tx.try_send(MetricOp::Insert(Box::new(insert_row)))
            {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(op).await;
                });
            }
        } else {
            insert_invocation(self.pool.as_ref(), &insert_row).await?;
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
                let op = MetricOp::UpdateJudge {
                    id: invocation.id.clone(),
                    status,
                    relevance: score("relevance"),
                    arguments_alignment: score("arguments"),
                    usefulness: score("usefulness"),
                    judged_at: Utc::now().to_rfc3339(),
                };
                if let Some(tx) = &store.writer_tx {
                    if tx.send(op).await.is_err() {
                        tracing::warn!("failed to queue tool assessment");
                    }
                } else if let Err(error) = update_judge(store.pool.as_ref(), &op).await {
                    tracing::warn!(%error, "failed to persist tool assessment");
                }
            });
        }
        Ok(id)
    }

    pub(crate) async fn link_span(&self, id: &str, span_id: Option<&str>) {
        let Some(span_id) = span_id else {
            return;
        };
        if let Some(tx) = &self.writer_tx {
            let op = MetricOp::LinkSpan {
                id: id.to_owned(),
                span_id: span_id.to_owned(),
            };
            if let Err(mpsc::error::TrySendError::Full(op)) = tx.try_send(op) {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(op).await;
                });
            }
            return;
        }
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

async fn insert_invocation<'e, E>(executor: E, row: &InsertInvocation) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO tool_invocations \
         (id, tool_call_id, trace_id, conversation_id, agent_id, provider, model, selection_source, \
          tool_name, status, failure_kind, failure_code, task_excerpt, arguments_excerpt, result_excerpt, \
          duration_ms, judge_status, repeat_count, created_at, completed_at, span_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
    )
    .bind(&row.id)
    .bind(&row.tool_call_id)
    .bind(&row.trace_id)
    .bind(&row.conversation_id)
    .bind(&row.agent_id)
    .bind(&row.provider)
    .bind(&row.model)
    .bind(&row.selection_source)
    .bind(&row.tool_name)
    .bind(row.status)
    .bind(row.failure_kind)
    .bind(&row.failure_code)
    .bind(&row.task_excerpt)
    .bind(&row.arguments_excerpt)
    .bind(&row.result_excerpt)
    .bind(row.duration_ms)
    .bind(row.judge_status)
    .bind(row.repeat_count)
    .bind(&row.created_at)
    .bind(&row.completed_at)
    .bind(&row.span_id)
    .execute(executor)
    .await?;
    Ok(())
}

async fn update_judge<'e, E>(executor: E, op: &MetricOp) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let MetricOp::UpdateJudge {
        id,
        status,
        relevance,
        arguments_alignment,
        usefulness,
        judged_at,
    } = op
    else {
        return Ok(());
    };
    sqlx::query(
        "UPDATE tool_invocations SET judge_status = ?2, relevance = ?3, \
         arguments_alignment = ?4, usefulness = ?5, judge_model = 'jev-latest', \
         rubric_version = 1, judged_at = ?6 WHERE id = ?1",
    )
    .bind(id)
    .bind(*status)
    .bind(*relevance)
    .bind(*arguments_alignment)
    .bind(*usefulness)
    .bind(judged_at)
    .execute(executor)
    .await?;
    Ok(())
}

async fn drain_metric_ops(pool: Arc<SqlitePool>, mut rx: mpsc::Receiver<MetricOp>) {
    const MAX_BATCH: usize = 64;
    while let Some(first) = rx.recv().await {
        let mut batch = Vec::with_capacity(MAX_BATCH);
        batch.push(first);
        while batch.len() < MAX_BATCH {
            match rx.try_recv() {
                Ok(op) => batch.push(op),
                Err(_) => break,
            }
        }

        // Fold same-batch LinkSpan ops directly into their Insert so completed tool calls
        // require a single INSERT (including `span_id`) instead of an INSERT + UPDATE.
        let mut inserts: Vec<Box<InsertInvocation>> = Vec::new();
        let mut insert_index: HashMap<String, usize> = HashMap::new();
        let mut trailing_ops: Vec<MetricOp> = Vec::new();
        let mut flushes: Vec<oneshot::Sender<()>> = Vec::new();
        for op in batch {
            match op {
                MetricOp::Insert(row) => {
                    insert_index.insert(row.id.clone(), inserts.len());
                    inserts.push(row);
                }
                MetricOp::LinkSpan { id, span_id } => {
                    if let Some(&idx) = insert_index.get(&id) {
                        inserts[idx].span_id = Some(span_id);
                    } else {
                        trailing_ops.push(MetricOp::LinkSpan { id, span_id });
                    }
                }
                MetricOp::UpdateJudge { .. } => trailing_ops.push(op),
                MetricOp::Flush(done) => flushes.push(done),
            }
        }

        if !inserts.is_empty() || !trailing_ops.is_empty() {
            let result: Result<()> = async {
                let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
                for row in &inserts {
                    insert_invocation(&mut *tx, row).await?;
                }
                for op in &trailing_ops {
                    match op {
                        MetricOp::LinkSpan { id, span_id } => {
                            sqlx::query("UPDATE tool_invocations SET span_id = ?2 WHERE id = ?1")
                                .bind(id)
                                .bind(span_id)
                                .execute(&mut *tx)
                                .await?;
                        }
                        MetricOp::UpdateJudge { .. } => {
                            update_judge(&mut *tx, op).await?;
                        }
                        MetricOp::Insert(_) | MetricOp::Flush(_) => {}
                    }
                }
                tx.commit().await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                tracing::warn!(%error, "failed to flush tool invocation metrics batch");
            }
        }
        for done in flushes {
            let _ = done.send(());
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
