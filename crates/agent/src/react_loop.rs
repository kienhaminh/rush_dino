//! Clean, standard ReAct loop: Think/Act -> Done? -> Observe -> Repeat.
//!
//! Tool errors and refusals are returned as soft [`ToolOutput::err`] messages so the model can
//! try another approach or ask the user in chat.
use std::sync::Arc;

use crate::provider::{
    CachePolicy, CompactRequest, CompactResponse,
    types::{ChatChunk, ChatRequest, ChatResponse, ThinkingLevel, ToolDefinition, Usage},
};
use async_trait::async_trait;
use rushdino_common::{
    AppError, Result, RichContent,
    models::{Message, Role, ToolCall},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    session::{CompactionConfig, compaction},
    steering::SteeringInbox,
};

/// Streaming model interface used by [`run`] and session compaction.
#[async_trait]
pub trait ModelClient: Send + Sync {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>>;

    /// Prompt-cache and compaction rules for this model/provider.
    fn cache_policy(&self, _model: Option<&str>) -> CachePolicy {
        CachePolicy::safe_default()
    }

    /// Executes warm-cache conversation compaction using this client's provider-specific strategy.
    async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        let policy = self.cache_policy(request.model.as_deref());
        let chat_req = request.to_chat(policy);
        let response = ChatResponse::collect(self.stream(chat_req).await?).await?;
        Ok(CompactResponse::from(response))
    }
}

#[async_trait]
impl<T: ModelClient + ?Sized> ModelClient for Arc<T> {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.as_ref().stream(request).await
    }

    fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        self.as_ref().cache_policy(model)
    }

    async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        self.as_ref().compact(request).await
    }
}

/// Result returned to the model for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
        }
    }

    pub fn err(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
        }
    }
}

/// Tool menu and execution contract used by [`run`].
/// Implementations should return recoverable errors/refusals as [`ToolOutput::err`].
#[async_trait]
pub trait ToolExecutor: Send + Sync {
    fn definitions(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, call: &ToolCall) -> ToolOutput;
}

#[async_trait]
impl<T: ToolExecutor + ?Sized> ToolExecutor for Arc<T> {
    fn definitions(&self) -> Vec<ToolDefinition> {
        self.as_ref().definitions()
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutput {
        self.as_ref().execute(call).await
    }
}

/// Live events emitted while [`run`] progresses.
#[derive(Debug, Clone)]
pub enum LoopEvent {
    TextDelta(String),
    ThinkingDelta(String),
    DraftReset,
    ToolStart {
        id: String,
        name: String,
        arguments: serde_json::Value,
    },
    ToolEnd {
        id: String,
        name: String,
        output: String,
        is_error: bool,
    },
}

/// Why [`run`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Completed,
    MaxSteps,
    BudgetExceeded,
}

pub(crate) struct StepCommit {
    pub persist: Vec<Message>,
    pub history_only: Vec<Message>,
    pub allow_compact: bool,
}

pub(crate) type StepSender =
    mpsc::Sender<(StepCommit, oneshot::Sender<Result<Option<Vec<Message>>>>)>;

/// Configuration for one ReAct run.
#[derive(Debug, Clone)]
pub struct LoopConfig {
    pub max_steps: usize,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub model: Option<String>,
    pub thinking_level: ThinkingLevel,
    pub prompt_cache_key: Option<String>,
    /// Token threshold for mid-loop overflow compaction (typically 80% of effective window).
    pub compact_threshold: Option<usize>,
    /// Optional cumulative token budget (`prompt + completion`) for unattended background runs.
    pub max_total_tokens: Option<u64>,
    pub steering: Option<SteeringInbox>,
}

impl Default for LoopConfig {
    fn default() -> Self {
        Self {
            max_steps: crate::constants::DEFAULT_MAX_STEPS,
            temperature: Some(crate::constants::DEFAULT_TEMPERATURE),
            max_tokens: None,
            model: None,
            thinking_level: ThinkingLevel::default(),
            prompt_cache_key: None,
            compact_threshold: Some(CompactionConfig::threshold_for_window(None)),
            max_total_tokens: None,
            steering: None,
        }
    }
}

/// Final output of one ReAct run.
#[derive(Debug, Clone)]
pub struct LoopOutcome {
    pub response: ChatResponse,
    pub messages: Vec<Message>,
    pub steps: usize,
    pub usage: Usage,
    pub stop_reason: StopReason,
}

/// Runs one pure ReAct loop until the model returns a final answer with no tool calls
/// or `config.max_steps` is reached.
pub async fn run(
    model: &dyn ModelClient,
    tools: &dyn ToolExecutor,
    messages: Vec<Message>,
    config: &LoopConfig,
    cancel: Option<&CancellationToken>,
    events: Option<&mpsc::Sender<LoopEvent>>,
) -> Result<LoopOutcome> {
    run_with_commit(model, tools, messages, config, cancel, events, None).await
}

pub(crate) async fn run_with_commit(
    model: &dyn ModelClient,
    tools: &dyn ToolExecutor,
    mut messages: Vec<Message>,
    config: &LoopConfig,
    cancel: Option<&CancellationToken>,
    events: Option<&mpsc::Sender<LoopEvent>>,
    step_tx: Option<&StepSender>,
) -> Result<LoopOutcome> {
    let tool_defs = tools.definitions();
    let mut total_usage = Usage::default();
    let mut step = 0usize;

    loop {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(AppError::Agent("Run cancelled".into()));
        }

        // 1. THINK / ACT
        let request = build_request(&messages, &tool_defs, config);
        let stream = model.stream(request).await?;
        let response = collect_stream(stream, cancel, events).await?;
        if let Some(usage) = &response.usage {
            merge_usage(&mut total_usage, usage);
        }

        // 2. DONE?
        if response.tool_calls.is_empty() {
            if let Some(inbox) = &config.steering
                && let Err(steered) = inbox.try_close()
            {
                let assistant_msg = assistant_text_message(&response);
                let persist = assistant_msg.iter().cloned().collect::<Vec<_>>();
                let rebuilt = commit_step(step_tx, persist, steered.clone(), true).await?;
                if let Some(next_messages) = rebuilt {
                    messages = next_messages;
                } else {
                    if let Some(msg) = assistant_msg {
                        messages.push(msg);
                    }
                    messages.extend(steered);
                    if step_tx.is_none() {
                        maybe_compact_inline(model, &mut messages, &tool_defs, config, cancel)
                            .await?;
                    }
                }
                if let Some(tx) = events {
                    let _ = tx.send(LoopEvent::DraftReset).await;
                }
                continue;
            }
            if let Some(msg) = assistant_text_message(&response) {
                commit_step(step_tx, vec![msg], Vec::new(), false).await?;
            }
            return Ok(finalize(
                response,
                messages,
                step,
                total_usage,
                StopReason::Completed,
            ));
        }

        if let Some(cap) = config.max_total_tokens
            && u64::from(total_usage.total_tokens) >= cap
        {
            if let Some(inbox) = &config.steering {
                inbox.force_close();
            }
            return Ok(budget_exceeded_outcome(
                response,
                messages,
                step,
                total_usage,
                cap,
            ));
        }

        if step >= config.max_steps {
            if let Some(inbox) = &config.steering {
                inbox.force_close();
            }
            return Ok(max_steps_outcome(response, messages, step, total_usage));
        }

        // 3. OBSERVE (cancel-safe: every tool_use gets a matching Role::Tool result)
        let assistant_msg = Message {
            tool_calls: Some(response.tool_calls.clone()),
            thinking: response.thinking.clone(),
            anthropic_content: response.anthropic_content.clone(),
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        };
        let mut step_messages = vec![assistant_msg.clone()];
        messages.push(assistant_msg);

        let mut cancelled_mid_batch = false;
        for call in &response.tool_calls {
            if cancelled_mid_batch || cancel.is_some_and(CancellationToken::is_cancelled) {
                cancelled_mid_batch = true;
                let skipped =
                    Message::new(call.id.clone(), Role::Tool, "[skipped: stopped by user]");
                step_messages.push(skipped.clone());
                messages.push(skipped);
                continue;
            }
            if let Some(tx) = events {
                let _ = tx
                    .send(LoopEvent::ToolStart {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    })
                    .await;
            }

            let exec_output = match cancel {
                Some(token) => tokio::select! {
                    biased;
                    () = token.cancelled() => None,
                    out = tools.execute(call) => Some(out),
                },
                None => Some(tools.execute(call).await),
            };

            let (output_text, is_error, msg_content) = match exec_output {
                Some(output) => {
                    let content = if output.is_error {
                        format!("[tool_error:{}] {}", call.name, output.content)
                    } else {
                        output.content.clone()
                    };
                    (output.content, output.is_error, content)
                }
                None => {
                    cancelled_mid_batch = true;
                    let note = "[interrupted: stopped by user]".to_owned();
                    (note.clone(), true, note)
                }
            };

            if let Some(tx) = events {
                let _ = tx
                    .send(LoopEvent::ToolEnd {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        output: output_text,
                        is_error,
                    })
                    .await;
            }
            let tool_msg = Message::new(call.id.clone(), Role::Tool, msg_content);
            step_messages.push(tool_msg.clone());
            messages.push(tool_msg);
        }

        if cancelled_mid_batch {
            // Persist the complete assistant + synthetic tool_result pair before reporting abort.
            let _ = commit_step(step_tx, step_messages, Vec::new(), false).await;
            if let Some(inbox) = &config.steering {
                inbox.force_close();
            }
            return Err(AppError::Agent("Run cancelled".into()));
        }

        let steered = config
            .steering
            .as_ref()
            .map(SteeringInbox::drain)
            .unwrap_or_default();
        let will_continue = step + 1 < config.max_steps;
        let rebuilt = commit_step(step_tx, step_messages, steered.clone(), will_continue).await?;
        if let Some(next_messages) = rebuilt {
            messages = next_messages;
        } else {
            messages.extend(steered);
            if step_tx.is_none() && will_continue {
                maybe_compact_inline(model, &mut messages, &tool_defs, config, cancel).await?;
            }
        }

        step += 1;
        if step >= config.max_steps {
            if let Some(inbox) = &config.steering {
                inbox.force_close();
            }
            return Ok(max_steps_outcome(response, messages, step, total_usage));
        }
    }
}

fn assistant_text_message(response: &ChatResponse) -> Option<Message> {
    if response.content.is_empty()
        && response.thinking.is_none()
        && response.anthropic_content.is_none()
    {
        return None;
    }
    Some(Message {
        thinking: response.thinking.clone(),
        anthropic_content: response.anthropic_content.clone(),
        ..Message::new(
            Uuid::new_v4().to_string(),
            Role::Assistant,
            response.content.clone(),
        )
    })
}

async fn commit_step(
    step_tx: Option<&StepSender>,
    persist: Vec<Message>,
    history_only: Vec<Message>,
    allow_compact: bool,
) -> Result<Option<Vec<Message>>> {
    let Some(tx) = step_tx else {
        return Ok(None);
    };
    if persist.is_empty() && history_only.is_empty() {
        return Ok(None);
    }
    let (ack_tx, ack_rx) = oneshot::channel();
    if tx
        .send((
            StepCommit {
                persist,
                history_only,
                allow_compact,
            },
            ack_tx,
        ))
        .await
        .is_err()
    {
        return Ok(None);
    }
    ack_rx.await.unwrap_or(Ok(None))
}

async fn maybe_compact_inline(
    model: &dyn ModelClient,
    messages: &mut Vec<Message>,
    tool_defs: &[ToolDefinition],
    config: &LoopConfig,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let Some(threshold) = config.compact_threshold else {
        return Ok(());
    };
    let sys_end = messages
        .iter()
        .take_while(|m| m.role == Role::System)
        .count();
    let body = &messages[sys_end..];
    if body.is_empty() {
        return Ok(());
    }
    let compact_cfg = CompactionConfig {
        max_tokens: threshold,
        model: config.model.clone(),
        thinking_level: config.thinking_level.clone(),
        ..CompactionConfig::default()
    };
    let tools_opt = (!tool_defs.is_empty()).then_some(tool_defs);
    let compact_fut = compaction::compact_for_overflow(
        model,
        messages,
        body,
        tools_opt,
        config.prompt_cache_key.clone(),
        &compact_cfg,
    );
    let result = match cancel {
        Some(token) => tokio::select! {
            biased;
            () = token.cancelled() => return Err(AppError::Agent("Run cancelled".into())),
            res = compact_fut => res,
        },
        None => compact_fut.await,
    };
    if let Ok(Some(res)) = result {
        let mut summary_msg = Message::new(
            format!("summary:{}", res.state.upto_message_id),
            Role::User,
            format!("[Earlier conversation summary]\n{}", res.state.summary),
        );
        summary_msg.cache_breakpoint = Some(true);
        let mut rebuilt = Vec::with_capacity(sys_end + 1 + res.remaining.len());
        rebuilt.extend_from_slice(&messages[..sys_end]);
        rebuilt.push(summary_msg);
        rebuilt.extend(res.remaining);
        *messages = rebuilt;
    }
    Ok(())
}

fn max_steps_outcome(
    mut response: ChatResponse,
    messages: Vec<Message>,
    steps: usize,
    usage: Usage,
) -> LoopOutcome {
    response.usage = Some(usage.clone());
    LoopOutcome {
        response,
        messages,
        steps,
        usage,
        stop_reason: StopReason::MaxSteps,
    }
}

fn budget_exceeded_outcome(
    mut response: ChatResponse,
    messages: Vec<Message>,
    steps: usize,
    usage: Usage,
    cap: u64,
) -> LoopOutcome {
    if response.content.trim().is_empty() {
        response.content = format!(
            "Stopped background run after reaching the {cap}-token budget ({} tokens used).",
            usage.total_tokens
        );
    }
    response.usage = Some(usage.clone());
    LoopOutcome {
        response,
        messages,
        steps,
        usage,
        stop_reason: StopReason::BudgetExceeded,
    }
}

fn build_request(
    messages: &[Message],
    tool_defs: &[ToolDefinition],
    config: &LoopConfig,
) -> ChatRequest {
    let mut req_messages = messages.to_vec();
    if let Some(last) = req_messages
        .iter_mut()
        .rev()
        .find(|m| m.role != Role::System && m.is_ephemeral != Some(true))
    {
        last.cache_breakpoint = Some(true);
    }
    ChatRequest {
        messages: req_messages,
        tools: (!tool_defs.is_empty()).then(|| tool_defs.to_vec()),
        temperature: config.temperature,
        max_tokens: config.max_tokens,
        model: config.model.clone(),
        thinking_level: Some(config.thinking_level.clone()),
        prompt_cache_key: config.prompt_cache_key.clone(),
        ..Default::default()
    }
}

async fn collect_stream(
    mut stream: mpsc::Receiver<ChatChunk>,
    cancel: Option<&CancellationToken>,
    events: Option<&mpsc::Sender<LoopEvent>>,
) -> Result<ChatResponse> {
    let mut response = ChatResponse {
        content: String::new(),
        tool_calls: Vec::new(),
        rich_content: None,
        usage: None,
        finish_reason: "stop".to_owned(),
        total_ms: None,
        ttft_ms: None,
        thinking: None,
        anthropic_content: None,
    };
    let mut saw_tool_calls = false;

    loop {
        let next = match cancel {
            Some(token) => tokio::select! {
                () = token.cancelled() => return Err(AppError::Agent("Run cancelled".into())),
                item = stream.recv() => item,
            },
            None => stream.recv().await,
        };
        let Some(chunk) = next else {
            return Err(AppError::Agent("Stream ended before completion".into()));
        };
        if let Some(err) = chunk.error {
            return Err(AppError::ProviderFailed(err));
        }

        let has_tools = !chunk.tool_calls.is_empty();
        if has_tools && !saw_tool_calls {
            saw_tool_calls = true;
            if let Some(tx) = events {
                let _ = tx.send(LoopEvent::DraftReset).await;
            }
        }

        response.content.push_str(&chunk.delta);
        response.tool_calls.extend(chunk.tool_calls);
        if let Some(delta) = chunk.thinking_delta
            && !delta.is_empty()
        {
            response.thinking.get_or_insert_default().push_str(&delta);
            if !saw_tool_calls && let Some(tx) = events {
                let _ = tx.send(LoopEvent::ThinkingDelta(delta)).await;
            }
        }
        if !saw_tool_calls
            && !chunk.delta.is_empty()
            && let Some(tx) = events
        {
            let _ = tx.send(LoopEvent::TextDelta(chunk.delta)).await;
        }
        if let Some(blocks) = chunk.anthropic_content {
            response
                .anthropic_content
                .get_or_insert_default()
                .extend(blocks);
        }
        if chunk.usage.is_some() {
            response.usage = chunk.usage;
        }
        if let Some(reason) = chunk.finish_reason {
            response.finish_reason = reason;
        }
        if chunk.done {
            response.total_ms = chunk.total_ms;
            response.ttft_ms = chunk.ttft_ms;
            return Ok(response);
        }
    }
}

fn merge_usage(total: &mut Usage, next: &Usage) {
    total.prompt_tokens = total.prompt_tokens.saturating_add(next.prompt_tokens);
    total.completion_tokens = total
        .completion_tokens
        .saturating_add(next.completion_tokens);
    total.total_tokens = total.total_tokens.saturating_add(next.total_tokens);
    if let Some(v) = next.cache_read_tokens {
        *total.cache_read_tokens.get_or_insert(0) += v;
    }
    if let Some(v) = next.cache_write_tokens {
        *total.cache_write_tokens.get_or_insert(0) += v;
    }
    if next.context_tokens.is_some() {
        total.context_tokens = next.context_tokens;
    }
}

fn finalize(
    mut response: ChatResponse,
    mut messages: Vec<Message>,
    steps: usize,
    usage: Usage,
    stop_reason: StopReason,
) -> LoopOutcome {
    let rich = RichContent::from_markdown(response.content.clone());
    response.rich_content = Some(rich.clone());
    response.usage = Some(usage.clone());
    messages.push(Message {
        rich_content: Some(rich),
        thinking: response.thinking.clone(),
        anthropic_content: response.anthropic_content.clone(),
        ..Message::new(
            Uuid::new_v4().to_string(),
            Role::Assistant,
            response.content.clone(),
        )
    });
    LoopOutcome {
        response,
        messages,
        steps,
        usage,
        stop_reason,
    }
}
