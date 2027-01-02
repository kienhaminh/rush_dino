//! Composable [`ToolInterceptor`] pipeline wrapping any [`ToolExecutor`].
//!
//! Preserves tool definitions byte-for-byte so the provider prompt-cache prefix stays stable,
//! and provides a single seam for built-in guardrails (and future user/plugin hooks).
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::models::ToolCall;

use super::{CommandGuard, LoopGuard, SecretRedactor};
use crate::{
    constants::LOOP_REPEAT_LIMIT,
    provider::types::ToolDefinition,
    react_loop::{ToolExecutor, ToolOutput},
};

/// Decision returned by [`ToolInterceptor::before`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardAction {
    /// Proceed to the next interceptor and underlying tool.
    Continue,
    /// Short-circuit execution and return a recoverable [`ToolOutput::err`] message to the model.
    Block(String),
}

/// Lifecycle interceptor invoked around every tool call in [`ToolGuard`].
pub trait ToolInterceptor: Send + Sync {
    /// Runs before the tool executes. Returning [`GuardAction::Block`] skips execution and
    /// surfaces a recoverable error so the bot can adapt or ask the user.
    fn before(&self, _call: &ToolCall) -> GuardAction {
        GuardAction::Continue
    }

    /// Runs after the tool executes (even on tool error) before outputs reach traces, SSE,
    /// session storage, or the next LLM prompt.
    fn after(&self, _call: &ToolCall, output: ToolOutput) -> ToolOutput {
        output
    }
}

/// [`ToolExecutor`] wrapper running ordered [`ToolInterceptor`]s around an inner executor.
pub struct ToolGuard {
    inner: Arc<dyn ToolExecutor>,
    interceptors: Vec<Arc<dyn ToolInterceptor>>,
}

impl ToolGuard {
    pub fn new(inner: Arc<dyn ToolExecutor>, interceptors: Vec<Arc<dyn ToolInterceptor>>) -> Self {
        Self {
            inner,
            interceptors,
        }
    }

    /// Builds the standard RushDino guardrail stack for one turn:
    /// 1. [`CommandGuard`] (`before` on `bash`)
    /// 2. [`LoopGuard`] (`before` + `after`)
    /// 3. [`SecretRedactor`] (`after` on every tool)
    pub fn for_turn(
        inner: Arc<dyn ToolExecutor>,
        operator_text: Option<String>,
        strict_background: bool,
    ) -> Self {
        Self::new(
            inner,
            vec![
                Arc::new(CommandGuard::new(operator_text, strict_background)),
                Arc::new(LoopGuard::new(LOOP_REPEAT_LIMIT)),
                Arc::new(SecretRedactor),
            ],
        )
    }
}

#[async_trait]
impl ToolExecutor for ToolGuard {
    fn definitions(&self) -> Vec<ToolDefinition> {
        self.inner.definitions()
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutput {
        for interceptor in &self.interceptors {
            if let GuardAction::Block(reason) = interceptor.before(call) {
                return ToolOutput::err(reason);
            }
        }
        let mut output = self.inner.execute(call).await;
        for interceptor in &self.interceptors {
            output = interceptor.after(call, output);
        }
        output
    }
}
