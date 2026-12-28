//! `LocalToolExecutor`: coordinates `LocalToolRegistry`, `LocalPolicy`, and `TaskManager`
//! to run a single RPC tool invocation with timeout and cancellation support.

use std::{sync::Arc, time::Duration};

use rushdino_client_rpc::{RemoteSkillSummary, RemoteToolSpec, RpcMessage};
use serde_json::Value;

use crate::{
    policy::LocalPolicy,
    registry::{LocalToolContext, LocalToolRegistry},
    task_manager::{Registration, TaskManager},
};

pub struct LocalToolExecutor {
    registry: Arc<LocalToolRegistry>,
    policy: Arc<LocalPolicy>,
    task_manager: Arc<TaskManager>,
}

impl LocalToolExecutor {
    pub fn new(
        registry: Arc<LocalToolRegistry>,
        policy: Arc<LocalPolicy>,
        task_manager: Arc<TaskManager>,
    ) -> Self {
        Self {
            registry,
            policy,
            task_manager,
        }
    }

    pub fn specs(&self) -> Vec<RemoteToolSpec> {
        self.registry.specs()
    }

    pub fn skills(&self) -> Vec<RemoteSkillSummary> {
        crate::skills::list_skills(&self.policy)
    }

    pub fn read_skill(&self, name: &str) -> Result<(String, String), String> {
        crate::skills::read_skill(&self.policy, name)
    }

    pub fn cancel(&self, request_id: &str) -> bool {
        self.task_manager.cancel(request_id)
    }

    pub fn cancel_all(&self) {
        self.task_manager.cancel_all();
    }

    pub async fn invoke(
        &self,
        request_id: String,
        tool_name: &str,
        arguments: Value,
        timeout_ms: Option<u64>,
    ) -> RpcMessage {
        self.invoke_registered(self.track(request_id), tool_name, arguments, timeout_ms)
            .await
    }

    pub(crate) fn track(&self, request_id: String) -> Registration {
        self.task_manager.track(request_id)
    }

    pub(crate) async fn invoke_registered(
        &self,
        registration: Registration,
        tool_name: &str,
        arguments: Value,
        timeout_ms: Option<u64>,
    ) -> RpcMessage {
        let request_id = registration.request_id.clone();
        if registration.cancel.is_cancelled() {
            return RpcMessage::ToolResult {
                request_id,
                ok: false,
                output: None,
                error: Some("Tool invocation cancelled".into()),
            };
        }
        let Some(tool) = self.registry.get(tool_name) else {
            return RpcMessage::ToolResult {
                request_id,
                ok: false,
                output: None,
                error: Some(format!("Unknown local tool: {tool_name}")),
            };
        };

        let cancel = registration.cancel.as_ref();
        let ctx = LocalToolContext {
            policy: self.policy.clone(),
            cancel: cancel.clone(),
            request_id: request_id.clone(),
        };

        let timeout_duration = timeout_ms
            .map(Duration::from_millis)
            .or_else(|| tool.spec().timeout_secs.map(Duration::from_secs));

        let result = match timeout_duration {
            Some(dur) => {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err("Tool invocation cancelled".to_owned()),
                    res = tokio::time::timeout(dur, tool.execute(&ctx, arguments)) => {
                        match res {
                            Ok(inner) => inner,
                            Err(_) => {
                                cancel.cancel();
                                Err(format!("Local tool `{tool_name}` timed out after {}s", dur.as_secs()))
                            }
                        }
                    }
                }
            }
            None => {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err("Tool invocation cancelled".to_owned()),
                    res = tool.execute(&ctx, arguments) => res,
                }
            }
        };

        match result {
            Ok(output) => RpcMessage::ToolResult {
                request_id,
                ok: true,
                output: Some(output),
                error: None,
            },
            Err(error) => RpcMessage::ToolResult {
                request_id,
                ok: false,
                output: None,
                error: Some(error),
            },
        }
    }
}
