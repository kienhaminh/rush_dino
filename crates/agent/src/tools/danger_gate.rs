use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use serde_json::Value;

use crate::{
    danger::{Chat, Guard},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// Runs `bash` unless the command is dangerous and the user does not allow it.
pub struct DangerGate {
    inner: Arc<dyn Tool>,
    guard: Arc<Guard>,
}

impl DangerGate {
    pub fn wrap(inner: impl Tool + 'static, guard: Arc<Guard>) -> Self {
        Self {
            inner: Arc::new(inner),
            guard,
        }
    }
}

#[async_trait]
impl Tool for DangerGate {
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
        let command = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(hint) = crate::background_processes::backgrounding_hint(command) {
            return Err(rushdino_common::AppError::Validation(hint));
        }
        let context = current_tool_execution_context();
        let agent = context.as_ref().map_or("main", |ctx| ctx.actor_id.as_str());
        let chat = context.as_ref().and_then(Chat::of);
        let workspace = context
            .as_ref()
            .and_then(|ctx| ctx.workspace_override.as_deref());
        self.guard
            .authorize(agent, chat.as_ref(), command, workspace)
            .await?;
        self.inner.execute(args).await
    }
}
