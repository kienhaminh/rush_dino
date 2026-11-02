use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use tokio::sync::mpsc;
use uuid::Uuid;

use rushdino_common::Result;

use super::{
    redact::ExcerptRedactor,
    types::{FailureClass, SpanRecord, SpanStatus},
};

enum QueuedOp {
    Insert(Box<SpanRecord>, Option<String>),
    Finish(Box<SpanFinish>, String),
    Reopen(String),
}

pub struct SpanFinish {
    pub span_id: String,
    pub epoch_id: Option<String>,
    pub status: SpanStatus,
    pub failure_class: Option<FailureClass>,
    pub caused_by: Option<String>,
    pub attributes: Option<serde_json::Value>,
    pub output_excerpt: Option<String>,
    pub duration_ms: i64,
}

pub struct TraceStore {
    pool: Arc<SqlitePool>,
    tx: mpsc::Sender<QueuedOp>,
    redactor: Arc<ExcerptRedactor>,
    pub dropped_excerpts: Arc<AtomicU64>,
    pub dropped_spans: Arc<AtomicU64>,
    prefixes: Mutex<HashMap<(String, String), String>>,
}

const MAX_TRACKED_PREFIXES: usize = 4096;

impl TraceStore {
    pub fn new(
        pool: Arc<SqlitePool>,
        secrets: Vec<String>,
        max_excerpt_bytes: usize,
        capacity: usize,
    ) -> Arc<Self> {
        let capacity = capacity.max(1);
        let (tx, rx) = mpsc::channel(capacity);
        let store = Arc::new(Self {
            pool,
            tx,
            redactor: Arc::new(ExcerptRedactor::new(secrets, max_excerpt_bytes)),
            dropped_excerpts: Arc::new(AtomicU64::new(0)),
            dropped_spans: Arc::new(AtomicU64::new(0)),
            prefixes: Mutex::default(),
        });
        let worker = store.clone();
        tokio::spawn(async move {
            worker.drain(rx).await;
        });
        store
    }

    pub fn disabled(pool: Arc<SqlitePool>) -> Arc<Self> {
        Self::new(pool, Vec::new(), 4096, 16)
    }

    pub fn redact(&self, text: &str) -> String {
        self.redactor.redact(text)
    }

    pub fn redact_with_limit(&self, text: &str, max_bytes: usize) -> (String, bool) {
        self.redactor.redact_with_limit(text, max_bytes)
    }

    /// Remembers `digest` as the latest prompt prefix of the conversation in
    /// `epoch`; returns the previous one when it differs.
    pub fn swap_prefix(
        &self,
        conversation_id: &str,
        epoch_id: &str,
        digest: &str,
    ) -> Option<String> {
        let mut prefixes = self.prefixes.lock().ok()?;
        let key = (conversation_id.to_owned(), epoch_id.to_owned());
        if prefixes.len() >= MAX_TRACKED_PREFIXES && !prefixes.contains_key(&key) {
            prefixes.clear();
        }
        prefixes
            .insert(key, digest.to_owned())
            .filter(|previous| previous != digest)
    }

    pub fn record_context(
        &self,
        span: SpanRecord,
        context: super::request_context::RequestContext,
    ) {
        self.record_inner(
            span,
            Some(serde_json::to_string(&context).expect("context serializes")),
        );
    }

    pub fn record(&self, span: SpanRecord) {
        self.record_inner(span, None);
    }

    fn record_inner(&self, mut span: SpanRecord, context: Option<String>) {
        span.input_excerpt = span.input_excerpt.as_deref().map(|t| self.redact(t));
        span.output_excerpt = span.output_excerpt.as_deref().map(|t| self.redact(t));
        match self.tx.try_send(QueuedOp::Insert(Box::new(span), context)) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(mut op)) => {
                if let QueuedOp::Insert(ref mut span, ref mut context) = op {
                    *context = None;
                    span.strip_excerpts();
                }
                self.dropped_excerpts.fetch_add(1, Ordering::Relaxed);
                self.log_drop("trace excerpt dropped: span buffer full")
                    .ok();
                if self.tx.try_send(op).is_err() {
                    self.dropped_spans.fetch_add(1, Ordering::Relaxed);
                    self.log_drop("trace span dropped: span buffer full").ok();
                }
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                self.dropped_spans.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn finish(&self, mut finish: SpanFinish) {
        finish.output_excerpt = finish.output_excerpt.as_deref().map(|t| self.redact(t));
        if self
            .tx
            .try_send(QueuedOp::Finish(Box::new(finish), Utc::now().to_rfc3339()))
            .is_err()
        {
            self.dropped_spans.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Marks a closed span running again, e.g. a Workflow run resumed by a retry.
    pub fn reopen(&self, span_id: &str) {
        if self
            .tx
            .try_send(QueuedOp::Reopen(span_id.to_owned()))
            .is_err()
        {
            self.dropped_spans.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn log_drop(&self, message: &str) -> Result<()> {
        tracing::warn!(message);
        let pool = self.pool.clone();
        let message = message.to_owned();
        tokio::spawn(async move {
            let id = Uuid::new_v4().to_string();
            let now = Utc::now().to_rfc3339();
            let _ = sqlx::query(
                "INSERT INTO runtime_logs (id, level, target, message, fields, created_at) \
                 VALUES (?1, 'warn', 'tracing', ?2, NULL, ?3)",
            )
            .bind(id)
            .bind(message)
            .bind(now)
            .execute(pool.as_ref())
            .await;
        });
        Ok(())
    }

    async fn drain(self: Arc<Self>, mut rx: mpsc::Receiver<QueuedOp>) {
        while let Some(op) = rx.recv().await {
            match op {
                QueuedOp::Insert(span, context) => {
                    let result: Result<()> = async {
                        let mut tx = self.pool.begin().await?;
                        insert_span(&mut *tx, &span).await?;
                        if let Some(context) = context {
                            sqlx::query("INSERT INTO trace_request_contexts (span_id, content_json) VALUES (?, ?)")
                                .bind(&span.span_id).bind(context).execute(&mut *tx).await?;
                        }
                        tx.commit().await?;
                        Ok(())
                    }.await;
                    if let Err(err) = result {
                        tracing::warn!("trace span write failed: {err}");
                    }
                }
                QueuedOp::Finish(finish, ended_at) => {
                    if let Err(err) = finish_span(self.pool.as_ref(), &finish, &ended_at).await {
                        tracing::warn!("trace span finish failed: {err}");
                    }
                }
                QueuedOp::Reopen(span_id) => {
                    if let Err(err) = reopen_span(self.pool.as_ref(), &span_id).await {
                        tracing::warn!("trace span reopen failed: {err}");
                    }
                }
            }
        }
    }

    pub async fn link_message(&self, trace_id: &str, message_id: &str, conversation_id: &str) {
        let now = Utc::now().to_rfc3339();
        if let Err(err) = sqlx::query(
            "INSERT OR IGNORE INTO trace_message_links (message_id, trace_id, conversation_id, created_at) \
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(message_id)
        .bind(trace_id)
        .bind(conversation_id)
        .bind(now)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::warn!("trace message link failed: {err}");
        }
    }

    pub async fn traces_for_messages(
        &self,
        message_ids: &[String],
    ) -> std::collections::HashMap<String, String> {
        let mut out = std::collections::HashMap::new();
        for chunk in message_ids.chunks(200) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!("SELECT message_id, trace_id FROM trace_message_links WHERE message_id IN ({placeholders})");
            let mut query = sqlx::query(&sql);
            for id in chunk {
                query = query.bind(id);
            }
            match query.fetch_all(self.pool.as_ref()).await {
                Ok(rows) => {
                    for row in rows {
                        out.insert(row.get("message_id"), row.get("trace_id"));
                    }
                }
                Err(err) => {
                    tracing::warn!("trace message lookup failed: {err}");
                    break;
                }
            }
        }
        out
    }
}

pub(crate) async fn insert_span<'e, E>(executor: E, span: &SpanRecord) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO trace_spans \
         (span_id, trace_id, parent_span_id, kind, name, status, conversation_id, workflow_id, node_attempt_id, \
          cron_job_id, project_id, agent_id, epoch_id, failure_class, attributes_json, retention_pin, \
          provider, model, auth_method, prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens, \
          cost_micro_usd, duration_ms, input_excerpt, output_excerpt, started_at, ended_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
                 ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30)",
    )
    .bind(&span.span_id)
    .bind(&span.trace_id)
    .bind(&span.parent_span_id)
    .bind(span.kind.as_str())
    .bind(&span.name)
    .bind(span.status.as_str())
    .bind(&span.conversation_id)
    .bind(&span.workflow_id)
    .bind(&span.node_attempt_id)
    .bind(&span.cron_job_id)
    .bind(&span.project_id)
    .bind(&span.agent_id)
    .bind(&span.epoch_id)
    .bind(&span.failure_class)
    .bind(&span.attributes_json)
    .bind(if span.retention_pin { 1 } else { 0 })
    .bind(&span.provider)
    .bind(&span.model)
    .bind(&span.auth_method)
    .bind(span.prompt_tokens)
    .bind(span.completion_tokens)
    .bind(span.cache_read_tokens)
    .bind(span.cache_write_tokens)
    .bind(span.cost_micro_usd)
    .bind(span.duration_ms)
    .bind(&span.input_excerpt)
    .bind(&span.output_excerpt)
    .bind(&span.started_at)
    .bind(&span.ended_at)
    .bind(now)
    .execute(executor)
    .await?;
    Ok(())
}

async fn finish_span(pool: &SqlitePool, finish: &SpanFinish, ended_at: &str) -> Result<()> {
    sqlx::query(
        "UPDATE trace_spans SET status = ?1, output_excerpt = COALESCE(?2, output_excerpt), \
         ended_at = ?3, duration_ms = COALESCE(NULLIF(?4, 0), duration_ms), \
         failure_class = COALESCE(?5, failure_class), epoch_id = COALESCE(?9, epoch_id), \
         attributes_json = CASE WHEN ?6 IS NULL AND ?8 IS NULL THEN attributes_json \
           ELSE json_patch(json_patch(COALESCE(attributes_json, '{}'), COALESCE(?8, '{}')), \
             CASE WHEN ?6 IS NULL THEN '{}' ELSE json_object('causedBySpanId', ?6) END) END \
         WHERE span_id = ?7",
    )
    .bind(finish.status.as_str())
    .bind(&finish.output_excerpt)
    .bind(ended_at)
    .bind(finish.duration_ms)
    .bind(finish.failure_class.map(|class| class.as_str()))
    .bind(&finish.caused_by)
    .bind(&finish.span_id)
    .bind(finish.attributes.as_ref().map(|a| a.to_string()))
    .bind(&finish.epoch_id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn reopen_span(pool: &SqlitePool, span_id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE trace_spans SET status = 'running', ended_at = NULL, failure_class = NULL, \
         attributes_json = json_remove(attributes_json, '$.causedBySpanId') \
         WHERE span_id = ?1 AND status <> 'running'",
    )
    .bind(span_id)
    .execute(pool)
    .await?;
    Ok(())
}
