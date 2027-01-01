//! Active trace scope and transparent `ModelClient` / `ToolExecutor` wrappers.
use std::{sync::Arc, time::Instant};

use async_trait::async_trait;
use rushdino_common::{Result, models::ToolCall};
use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{
    store::TraceStore,
    types::{NewSpan, SpanFinish},
};
use crate::{
    constants::TRACE_EXCERPT_MAX_CHARS,
    provider::{
        CachePolicy, CompactRequest, CompactResponse,
        types::{ChatChunk, ChatRequest, ToolDefinition, Usage},
    },
    react_loop::{ModelClient, ToolExecutor, ToolOutput},
};

/// Active trace root for one bot operation (`turn`, `compaction`, `dream`, `greeting`).
pub struct TraceScope {
    store: TraceStore,
    trace_id: String,
    root_span_id: String,
    bot_id: String,
    conversation_id: Option<String>,
    started: Instant,
}

impl TraceScope {
    /// Creates and persists a new root trace span in SQLite.
    pub async fn start(
        store: TraceStore,
        kind: &str,
        bot_id: &str,
        conversation_id: Option<&str>,
        input_excerpt: Option<&str>,
    ) -> Result<Self> {
        let trace_id = Uuid::new_v4().to_string();
        let root_span_id = Uuid::new_v4().to_string();
        store
            .start_span(NewSpan {
                span_id: &root_span_id,
                trace_id: &trace_id,
                parent_span_id: None,
                bot_id,
                conversation_id,
                kind,
                name: kind,
                provider: None,
                model: None,
                input_excerpt: input_excerpt.map(truncate_excerpt),
                attributes: None,
            })
            .await?;
        Ok(Self {
            store,
            trace_id,
            root_span_id,
            bot_id: bot_id.to_owned(),
            conversation_id: conversation_id.map(ToOwned::to_owned),
            started: Instant::now(),
        })
    }

    pub fn trace_id(&self) -> &str {
        &self.trace_id
    }

    /// Wraps any [`ModelClient`] so every `stream` and `compact` call records an `llm_call` span.
    pub fn wrap_model(
        &self,
        inner: Arc<dyn ModelClient>,
        provider: Option<String>,
        model: Option<String>,
    ) -> TracedModel {
        TracedModel {
            inner,
            store: self.store.clone(),
            trace_id: self.trace_id.clone(),
            parent_span_id: self.root_span_id.clone(),
            bot_id: self.bot_id.clone(),
            conversation_id: self.conversation_id.clone(),
            provider,
            model,
        }
    }

    /// Wraps any [`ToolExecutor`] so every tool invocation records a `tool_call` span.
    pub fn wrap_tools<T: ToolExecutor>(&self, inner: T) -> TracedTools<T> {
        TracedTools {
            inner,
            store: self.store.clone(),
            trace_id: self.trace_id.clone(),
            parent_span_id: self.root_span_id.clone(),
            bot_id: self.bot_id.clone(),
            conversation_id: self.conversation_id.clone(),
        }
    }

    /// Marks the root span completed with `status = "ok"`.
    pub async fn finish_ok(self, output_excerpt: Option<&str>) {
        let _ = self
            .store
            .finish_span(
                &self.root_span_id,
                SpanFinish {
                    status: "ok",
                    failure_class: None,
                    prompt_tokens: None,
                    completion_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    ttft_ms: None,
                    duration_ms: Some(self.started.elapsed().as_millis() as i64),
                    output_excerpt: output_excerpt.map(truncate_excerpt),
                },
            )
            .await;
    }

    /// Marks the root span failed with `status = "error"`.
    pub async fn finish_err(self, error: &str, failure_class: Option<&str>) {
        let _ = self
            .store
            .finish_span(
                &self.root_span_id,
                SpanFinish {
                    status: "error",
                    failure_class: failure_class.map(ToOwned::to_owned),
                    prompt_tokens: None,
                    completion_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    ttft_ms: None,
                    duration_ms: Some(self.started.elapsed().as_millis() as i64),
                    output_excerpt: Some(truncate_excerpt(error)),
                },
            )
            .await;
    }

    /// Deletes an unused trace root (e.g., skipped compaction or skipped dream run).
    pub async fn discard(self) {
        let _ = self.store.delete_trace(&self.trace_id).await;
    }
}

/// [`ModelClient`] decorator recording every LLM stream and compaction call under a [`TraceScope`].
#[derive(Clone)]
pub struct TracedModel {
    inner: Arc<dyn ModelClient>,
    store: TraceStore,
    trace_id: String,
    parent_span_id: String,
    bot_id: String,
    conversation_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
}

#[async_trait]
impl ModelClient for TracedModel {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let span_id = Uuid::new_v4().to_string();
        let started = Instant::now();
        let model_name = request
            .model
            .clone()
            .or_else(|| self.model.clone())
            .unwrap_or_else(|| "default".to_owned());
        let _ = self
            .store
            .start_span(NewSpan {
                span_id: &span_id,
                trace_id: &self.trace_id,
                parent_span_id: Some(&self.parent_span_id),
                bot_id: &self.bot_id,
                conversation_id: self.conversation_id.as_deref(),
                kind: "llm_call",
                name: &model_name,
                provider: self.provider.as_deref(),
                model: Some(&model_name),
                input_excerpt: None,
                attributes: request
                    .thinking_level
                    .as_ref()
                    .map(|t| json!({ "thinkingLevel": t.as_str() })),
            })
            .await;

        let mut inner_rx = match self.inner.stream(request).await {
            Ok(rx) => rx,
            Err(err) => {
                let _ = self
                    .store
                    .finish_span(
                        &span_id,
                        SpanFinish {
                            status: "error",
                            failure_class: Some("provider_error".into()),
                            prompt_tokens: None,
                            completion_tokens: None,
                            cache_read_tokens: None,
                            cache_write_tokens: None,
                            ttft_ms: None,
                            duration_ms: Some(started.elapsed().as_millis() as i64),
                            output_excerpt: Some(truncate_excerpt(&err.to_string())),
                        },
                    )
                    .await;
                return Err(err);
            }
        };

        let store = self.store.clone();
        let (out_tx, out_rx) = mpsc::channel(128);
        tokio::spawn(async move {
            let mut ttft_ms: Option<i64> = None;
            let mut usage: Option<Usage> = None;
            let mut text_preview = String::new();
            let mut finished = false;

            while let Some(chunk) = inner_rx.recv().await {
                if ttft_ms.is_none()
                    && (!chunk.delta.is_empty()
                        || chunk
                            .thinking_delta
                            .as_deref()
                            .is_some_and(|s| !s.is_empty())
                        || !chunk.tool_calls.is_empty())
                {
                    ttft_ms = Some(started.elapsed().as_millis() as i64);
                }
                if !chunk.delta.is_empty() && text_preview.chars().count() < TRACE_EXCERPT_MAX_CHARS
                {
                    text_preview.push_str(&chunk.delta);
                }
                if chunk.usage.is_some() {
                    usage = chunk.usage.clone();
                }

                let is_terminal = chunk.done || chunk.error.is_some();
                if is_terminal {
                    finished = true;
                    let duration_ms = chunk
                        .total_ms
                        .unwrap_or_else(|| started.elapsed().as_millis() as i64);
                    let final_ttft = chunk.ttft_ms.or(ttft_ms);
                    let (status, failure_class, output_excerpt) = if let Some(err) = &chunk.error {
                        (
                            "error",
                            Some("stream_error".to_owned()),
                            Some(truncate_excerpt(&err.message)),
                        )
                    } else {
                        (
                            "ok",
                            None,
                            (!text_preview.is_empty()).then(|| truncate_excerpt(&text_preview)),
                        )
                    };
                    let _ = store
                        .finish_span(
                            &span_id,
                            finish_from_usage(
                                status,
                                failure_class,
                                usage.as_ref(),
                                final_ttft,
                                duration_ms,
                                output_excerpt,
                            ),
                        )
                        .await;
                }

                if out_tx.send(chunk).await.is_err() {
                    break;
                }
                if is_terminal {
                    break;
                }
            }

            if !finished {
                let _ = store
                    .finish_span(
                        &span_id,
                        finish_from_usage(
                            "error",
                            Some("cancelled".into()),
                            usage.as_ref(),
                            ttft_ms,
                            started.elapsed().as_millis() as i64,
                            None,
                        ),
                    )
                    .await;
            }
        });

        Ok(out_rx)
    }

    fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        self.inner.cache_policy(model)
    }

    async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        let span_id = Uuid::new_v4().to_string();
        let started = Instant::now();
        let model_name = request
            .model
            .clone()
            .or_else(|| self.model.clone())
            .unwrap_or_else(|| "default".to_owned());
        let _ = self
            .store
            .start_span(NewSpan {
                span_id: &span_id,
                trace_id: &self.trace_id,
                parent_span_id: Some(&self.parent_span_id),
                bot_id: &self.bot_id,
                conversation_id: self.conversation_id.as_deref(),
                kind: "llm_call",
                name: "compaction",
                provider: self.provider.as_deref(),
                model: Some(&model_name),
                input_excerpt: None,
                attributes: Some(json!({ "thinkingLevel": request.thinking_level.as_str() })),
            })
            .await;

        match self.inner.compact(request).await {
            Ok(resp) => {
                let duration_ms = resp
                    .total_ms
                    .unwrap_or_else(|| started.elapsed().as_millis() as i64);
                let _ = self
                    .store
                    .finish_span(
                        &span_id,
                        finish_from_usage(
                            "ok",
                            None,
                            resp.usage.as_ref(),
                            resp.ttft_ms,
                            duration_ms,
                            Some(truncate_excerpt(&resp.summary)),
                        ),
                    )
                    .await;
                Ok(resp)
            }
            Err(err) => {
                let _ = self
                    .store
                    .finish_span(
                        &span_id,
                        finish_from_usage(
                            "error",
                            Some("compaction_error".into()),
                            None,
                            None,
                            started.elapsed().as_millis() as i64,
                            Some(truncate_excerpt(&err.to_string())),
                        ),
                    )
                    .await;
                Err(err)
            }
        }
    }
}

/// [`ToolExecutor`] decorator recording every tool invocation under a [`TraceScope`].
pub struct TracedTools<T: ToolExecutor> {
    inner: T,
    store: TraceStore,
    trace_id: String,
    parent_span_id: String,
    bot_id: String,
    conversation_id: Option<String>,
}

#[async_trait]
impl<T: ToolExecutor> ToolExecutor for TracedTools<T> {
    fn definitions(&self) -> Vec<ToolDefinition> {
        self.inner.definitions()
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutput {
        let span_id = Uuid::new_v4().to_string();
        let started = Instant::now();
        let _ = self
            .store
            .start_span(NewSpan {
                span_id: &span_id,
                trace_id: &self.trace_id,
                parent_span_id: Some(&self.parent_span_id),
                bot_id: &self.bot_id,
                conversation_id: self.conversation_id.as_deref(),
                kind: "tool_call",
                name: &call.name,
                provider: None,
                model: None,
                input_excerpt: Some(truncate_excerpt(&call.arguments.to_string())),
                attributes: Some(json!({ "toolCallId": call.id })),
            })
            .await;

        let output = self.inner.execute(call).await;
        let _ = self
            .store
            .finish_span(
                &span_id,
                SpanFinish {
                    status: if output.is_error { "error" } else { "ok" },
                    failure_class: output.is_error.then(|| "tool_error".to_owned()),
                    prompt_tokens: None,
                    completion_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    ttft_ms: None,
                    duration_ms: Some(started.elapsed().as_millis() as i64),
                    output_excerpt: Some(truncate_excerpt(&output.content)),
                },
            )
            .await;
        output
    }
}

fn finish_from_usage(
    status: &'static str,
    failure_class: Option<String>,
    usage: Option<&Usage>,
    ttft_ms: Option<i64>,
    duration_ms: i64,
    output_excerpt: Option<String>,
) -> SpanFinish {
    SpanFinish {
        status,
        failure_class,
        prompt_tokens: usage.map(|u| u.prompt_tokens as u64),
        completion_tokens: usage.map(|u| u.completion_tokens as u64),
        cache_read_tokens: usage.and_then(|u| u.cache_read_tokens.map(u64::from)),
        cache_write_tokens: usage.and_then(|u| u.cache_write_tokens.map(u64::from)),
        ttft_ms,
        duration_ms: Some(duration_ms),
        output_excerpt,
    }
}

fn truncate_excerpt(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= TRACE_EXCERPT_MAX_CHARS {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(TRACE_EXCERPT_MAX_CHARS).collect();
    out.push('…');
    out
}
