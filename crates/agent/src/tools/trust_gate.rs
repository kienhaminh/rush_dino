use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use rushdino_security::guardrail::types::ActionCategory;
use serde_json::Value;

use crate::{
    system_broker::SharedSystemBroker,
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
    trust::{action_of, Chat, TrustStore},
};

/// Runs a shell or file-write tool only as far as the calling agent's trust level allows.
pub struct TrustGate {
    inner: Arc<dyn Tool>,
    trust: Arc<TrustStore>,
    broker: SharedSystemBroker,
    category: ActionCategory,
}

impl TrustGate {
    pub fn wrap(
        inner: impl Tool + 'static,
        category: ActionCategory,
        trust: Arc<TrustStore>,
        broker: SharedSystemBroker,
    ) -> Self {
        Self {
            inner: Arc::new(inner),
            trust,
            broker,
            category,
        }
    }
}

#[async_trait]
impl Tool for TrustGate {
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
        if let Some(context) = current_tool_execution_context() {
            let action = action_of(self.category, &args).unwrap_or_default();
            self.trust
                .authorize(
                    &self.broker,
                    &context.actor_id,
                    Chat::of(&context).as_ref(),
                    self.category,
                    &action,
                )
                .await?;
        }
        self.inner.execute(args).await
    }
}
