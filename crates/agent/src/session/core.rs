//! Multi-turn conversation session coordinating prompt assembly, history, storage, compaction,
//! and ReAct execution.
use crate::provider::types::ToolDefinition;
use rushdino_common::{
    AppError, Result,
    models::{Message, Role},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    compaction::{self, CompactionConfig},
    snapshot::{ContextDelta, ContextSnapshot},
    store::{CompactionState, SessionStore},
};
use crate::{
    prompt::BotIdentity,
    react_loop::{self, LoopConfig, LoopEvent, LoopOutcome, ModelClient, StepCommit, ToolExecutor},
};

/// Maintains one multi-turn conversation with a pinned system prompt, optional compaction summary,
/// and active message history.
pub struct Session {
    id: String,
    bot_id: String,
    system_message: Message,
    memory_context: Option<String>,
    skills_context: Option<String>,
    bootstrap_context: Option<String>,
    context_snapshot: Option<ContextSnapshot>,
    context_deltas: Vec<ContextDelta>,
    compaction: Option<CompactionState>,
    history: Vec<Message>,
    store: Option<SessionStore>,
}

impl Session {
    /// Creates an in-memory session with no backing store.
    pub fn new(id: impl Into<String>, identity: &BotIdentity<'_>) -> Self {
        Self {
            id: id.into(),
            bot_id: rushdino_common::constants::MAIN_BOT_ID.to_owned(),
            system_message: identity.system_message(),
            memory_context: None,
            skills_context: None,
            bootstrap_context: None,
            context_snapshot: None,
            context_deltas: Vec::new(),
            compaction: None,
            history: Vec::new(),
            store: None,
        }
    }

    /// Opens a session backed by `store` and loads any saved compaction state, frozen prefix
    /// snapshot, and active messages.
    pub async fn open(
        id: impl Into<String>,
        identity: &BotIdentity<'_>,
        store: SessionStore,
    ) -> Result<Self> {
        let id = id.into();
        let loaded = store.load(&id).await?;
        let history = loaded
            .messages
            .into_iter()
            .filter(is_persisted_history_message)
            .collect();
        Ok(Self {
            id,
            bot_id: rushdino_common::constants::MAIN_BOT_ID.to_owned(),
            system_message: identity.system_message(),
            memory_context: None,
            skills_context: None,
            bootstrap_context: None,
            context_snapshot: loaded.context_snapshot,
            context_deltas: Vec::new(),
            compaction: loaded.compaction,
            history,
            store: Some(store),
        })
    }

    /// Sets the owning `bot_id` stamped on persisted sessions and messages.
    pub fn with_bot_id(mut self, bot_id: impl Into<String>) -> Self {
        let trimmed = bot_id.into().trim().to_owned();
        if !trimmed.is_empty() {
            self.bot_id = trimmed;
        }
        self
    }

    /// Attaches an ephemeral `[Long-term memory]` block injected after `Role::System`.
    pub fn with_memory_context(mut self, block: Option<String>) -> Self {
        self.memory_context = block.filter(|s| !s.trim().is_empty());
        self
    }

    /// Attaches a compact `[Available skills]` index injected after `[Long-term memory]`.
    pub fn with_skills_context(mut self, block: Option<String>) -> Self {
        self.skills_context = block.filter(|s| !s.trim().is_empty());
        self
    }

    /// Attaches an ephemeral `[Bootstrap]` block omitted automatically once onboarding finishes.
    pub fn with_bootstrap_context(mut self, block: Option<String>) -> Self {
        self.bootstrap_context = block.filter(|s| !s.trim().is_empty());
        self
    }

    /// Attaches chronological `[Runtime update]` deltas interleaved before their target messages.
    pub fn with_context_deltas(mut self, deltas: Vec<ContextDelta>) -> Self {
        self.context_deltas = deltas;
        self
    }

    pub fn context_snapshot(&self) -> Option<&ContextSnapshot> {
        self.context_snapshot.as_ref()
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn system_message(&self) -> &Message {
        &self.system_message
    }

    pub fn compaction(&self) -> Option<&CompactionState> {
        self.compaction.as_ref()
    }

    pub fn history(&self) -> &[Message] {
        &self.history
    }

    /// Estimates active context token count (optional compaction summary + active history).
    pub fn estimated_tokens(&self) -> usize {
        compaction::estimate_history_tokens(
            self.compaction.as_ref().map(|c| c.summary.as_str()),
            &self.history,
        )
    }

    /// Clears in-memory history/compaction and removes stored data if backed by a [`SessionStore`].
    pub async fn clear(&mut self) -> Result<()> {
        if let Some(store) = &self.store {
            store.clear(&self.id).await?;
        }
        self.compaction = None;
        self.history.clear();
        Ok(())
    }

    /// Compacts older history into a summary when estimated tokens exceed `config.max_tokens`.
    /// Returns `Ok(true)` if compaction ran, or `Ok(false)` if no compaction was needed.
    pub async fn compact(
        &mut self,
        model: &dyn ModelClient,
        config: &CompactionConfig,
    ) -> Result<bool> {
        self.compact_with_tools(model, None, config).await
    }

    /// Cache-preserving compaction: sends the warm conversation prefix and delegates
    /// provider-specific cache rules to [`ModelClient::compact`].
    pub async fn compact_with_tools(
        &mut self,
        model: &dyn ModelClient,
        tool_defs: Option<&[ToolDefinition]>,
        config: &CompactionConfig,
    ) -> Result<bool> {
        let existing = self.compaction.as_ref().map(|c| c.summary.as_str());
        let prefix_messages = self.build_turn_messages();
        let Some(result) = compaction::compact_with_prefix(
            model,
            &prefix_messages,
            existing,
            &self.history,
            tool_defs,
            Some(self.id.clone()),
            config,
        )
        .await?
        else {
            return Ok(false);
        };

        if let Some(store) = &self.store {
            store.set_compaction(&self.id, &result.state).await?;
        }
        self.compaction = Some(result.state);
        self.history = result.remaining;
        self.context_snapshot = None;
        self.context_deltas.clear();
        Ok(true)
    }

    /// Validates and persists one user message into the session history and backing store.
    pub async fn push_user_message(&mut self, user_text: impl Into<String>) -> Result<Message> {
        let text = user_text.into();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("message must not be empty".into()));
        }
        let user_msg = Message::new(Uuid::new_v4().to_string(), Role::User, trimmed);
        if let Some(store) = &self.store {
            store
                .append_for_bot(&self.id, &self.bot_id, std::slice::from_ref(&user_msg))
                .await?;
        }
        self.history.push(user_msg.clone());
        Ok(user_msg)
    }

    /// Runs [`react_loop::run`] against the current session history, persisting each tool batch
    /// and final reply incrementally so mid-run steering and cancellation always keep SQLite valid.
    pub async fn respond(
        &mut self,
        model: &dyn ModelClient,
        tools: &dyn ToolExecutor,
        config: &LoopConfig,
        cancel: Option<&CancellationToken>,
        events: Option<&mpsc::Sender<LoopEvent>>,
    ) -> Result<LoopOutcome> {
        let turn_messages = self.build_turn_messages();
        let tool_defs = tools.definitions();
        let mut effective_cfg = config.clone();
        if effective_cfg.prompt_cache_key.is_none() {
            effective_cfg.prompt_cache_key = Some(self.id.clone());
        }
        let (step_tx, mut step_rx) =
            mpsc::channel::<(StepCommit, oneshot::Sender<Result<Option<Vec<Message>>>>)>(8);
        let run_fut = react_loop::run_with_commit(
            model,
            tools,
            turn_messages,
            &effective_cfg,
            cancel,
            events,
            Some(&step_tx),
        );
        tokio::pin!(run_fut);

        let outcome = loop {
            tokio::select! {
                biased;
                Some((commit, ack)) = step_rx.recv() => {
                    let res = self
                        .apply_step_commit(commit, model, &tool_defs, &effective_cfg, cancel)
                        .await;
                    let _ = ack.send(res);
                }
                res = &mut run_fut => break res,
            }
        };
        while let Ok((commit, ack)) = step_rx.try_recv() {
            let res = self
                .apply_step_commit(commit, model, &tool_defs, &effective_cfg, cancel)
                .await;
            let _ = ack.send(res);
        }
        outcome
    }

    async fn apply_step_commit(
        &mut self,
        commit: StepCommit,
        model: &dyn ModelClient,
        tool_defs: &[ToolDefinition],
        config: &LoopConfig,
        cancel: Option<&CancellationToken>,
    ) -> Result<Option<Vec<Message>>> {
        let to_store: Vec<Message> = commit
            .persist
            .into_iter()
            .filter(is_persisted_history_message)
            .collect();
        if !to_store.is_empty() {
            if let Some(store) = &self.store {
                store
                    .append_for_bot(&self.id, &self.bot_id, &to_store)
                    .await?;
            }
            self.history.extend(to_store);
        }
        for msg in commit.history_only {
            if is_persisted_history_message(&msg) && !self.history.iter().any(|h| h.id == msg.id) {
                self.history.push(msg);
            }
        }
        if !commit.allow_compact {
            return Ok(None);
        }
        let Some(threshold) = config.compact_threshold else {
            return Ok(None);
        };
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(AppError::Agent("Run cancelled".into()));
        }
        self.compact_mid_loop(model, tool_defs, config, threshold, cancel)
            .await
    }

    async fn compact_mid_loop(
        &mut self,
        model: &dyn ModelClient,
        tool_defs: &[ToolDefinition],
        config: &LoopConfig,
        threshold: usize,
        cancel: Option<&CancellationToken>,
    ) -> Result<Option<Vec<Message>>> {
        let prefix_messages = self.build_turn_messages();
        let compact_cfg = CompactionConfig {
            max_tokens: threshold,
            model: config.model.clone(),
            thinking_level: config.thinking_level.clone(),
            ..CompactionConfig::default()
        };
        let tools_opt = (!tool_defs.is_empty()).then_some(tool_defs);
        let compact_fut = compaction::compact_for_overflow(
            model,
            &prefix_messages,
            &self.history,
            tools_opt,
            Some(self.id.clone()),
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
        match result {
            Ok(Some(res)) => {
                if let Some(store) = &self.store {
                    store.set_compaction(&self.id, &res.state).await?;
                }
                self.compaction = Some(res.state);
                self.history = res.remaining;
                self.context_snapshot = None;
                self.context_deltas.clear();
                Ok(Some(self.build_turn_messages()))
            }
            Ok(None) | Err(_) => Ok(None),
        }
    }

    fn build_turn_messages(&self) -> Vec<Message> {
        let memory_msg = self.memory_context.as_ref().map(|block| {
            let mut msg = Message::new(format!("memory:{}", self.id), Role::User, block.clone());
            msg.cache_breakpoint = Some(true);
            msg
        });

        let skills_msg = self.skills_context.as_ref().map(|block| {
            let mut msg = Message::new(format!("skills:{}", self.id), Role::User, block.clone());
            msg.cache_breakpoint = Some(true);
            msg
        });

        let summary_msg = self.compaction.as_ref().map(|cp| {
            let mut msg = Message::new(
                format!("summary:{}", cp.upto_message_id),
                Role::User,
                format!("[Earlier conversation summary]\n{}", cp.summary),
            );
            msg.cache_breakpoint = Some(true);
            msg
        });

        let bootstrap_msg = self
            .bootstrap_context
            .as_ref()
            .map(|block| Message::new(format!("bootstrap:{}", self.id), Role::User, block.clone()));

        let extra = usize::from(memory_msg.is_some())
            + usize::from(skills_msg.is_some())
            + usize::from(summary_msg.is_some())
            + usize::from(bootstrap_msg.is_some());
        let mut turn_messages = Vec::with_capacity(1 + extra + self.history.len());
        turn_messages.push(self.system_message.clone());
        if let Some(memory) = memory_msg {
            turn_messages.push(memory);
        }
        if let Some(skills) = skills_msg {
            turn_messages.push(skills);
        }
        if let Some(summary) = summary_msg {
            turn_messages.push(summary);
        }
        if let Some(bootstrap) = bootstrap_msg {
            turn_messages.push(bootstrap);
        }
        // Skip leading assistant welcome bubbles before the first user turn (never when a
        // compaction summary already precedes history or on assistant tool_calls messages).
        // Interleave any append-only [Runtime update] deltas at their exact chronological positions.
        let skip_leading_welcome = self.compaction.is_none();
        for msg in self.history.iter().skip_while(|m| {
            skip_leading_welcome && m.role == Role::Assistant && m.tool_calls.is_none()
        }) {
            for (idx, delta) in self.context_deltas.iter().enumerate() {
                if delta.before_message_id == msg.id {
                    turn_messages.push(Message::new(
                        format!("delta:{}:{idx}", self.id),
                        Role::User,
                        delta.content.clone(),
                    ));
                }
            }
            turn_messages.push(msg.clone());
        }
        turn_messages
    }

    /// Runs one user turn through [`react_loop::run`] by recording the user message and then
    /// generating and persisting the assistant response.
    pub async fn send(
        &mut self,
        user_text: impl Into<String>,
        model: &dyn ModelClient,
        tools: &dyn ToolExecutor,
        config: &LoopConfig,
        cancel: Option<&CancellationToken>,
        events: Option<&mpsc::Sender<LoopEvent>>,
    ) -> Result<LoopOutcome> {
        let text = user_text.into();
        if text.trim().is_empty() {
            return Err(AppError::Validation("message must not be empty".into()));
        }
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(AppError::Agent("Run cancelled".into()));
        }
        self.push_user_message(text).await?;
        self.respond(model, tools, config, cancel, events).await
    }
}

fn is_persisted_history_message(msg: &Message) -> bool {
    msg.role != Role::System && msg.is_ephemeral != Some(true)
}
