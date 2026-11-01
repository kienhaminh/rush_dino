//! The gate that keeps a command task's file access on the `files` commands.
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use crate::{
    system_broker::SharedSystemBroker, tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

const LEGACY_FILE_TOOLS: [&str; 5] = ["read", "write", "edit", "glob", "grep"];

/// A legacy file tool that refuses to run for a command task or its
/// delegates, whose file access goes through the `files` commands.
pub struct CommandTaskGate {
    inner: Arc<dyn Tool>,
    broker: SharedSystemBroker,
}

impl CommandTaskGate {
    pub fn wrap(inner: impl Tool + 'static, broker: SharedSystemBroker) -> Self {
        debug_assert!(LEGACY_FILE_TOOLS.contains(&inner.name()));
        Self {
            inner: Arc::new(inner),
            broker,
        }
    }
}

#[async_trait]
impl Tool for CommandTaskGate {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn parameters(&self) -> Value {
        self.inner.parameters()
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        self.inner.max_calls_per_turn()
    }

    fn concurrency_safe(&self) -> bool {
        self.inner.concurrency_safe()
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.inner.timeout()
    }

    async fn execute(&self, args: Value) -> Result<String> {
        if let Some(ctx) = current_tool_execution_context() {
            let runs = [ctx.run_id.as_deref(), ctx.root_run_id.as_deref()];
            for run in runs.into_iter().flatten() {
                if self.broker.runs_command_task(run).await.unwrap_or(true) {
                    return Err(AppError::Validation(format!(
                        "{} is unavailable to a command task; use `rushdino files find|search|\
                         read|write|patch` from bash",
                        self.inner.name()
                    )));
                }
            }
        }
        self.inner.execute(args).await
    }
}
