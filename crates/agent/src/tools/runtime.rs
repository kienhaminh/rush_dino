use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    runtime_registry::{RuntimeDescriptor, RuntimeRegistry},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeAction {
    List,
    Select,
    Clear,
}

#[derive(Deserialize, JsonSchema)]
pub struct RuntimeArgs {
    /// Operation to perform (`list`, `select`, or `clear`).
    pub action: RuntimeAction,
    /// Target runtime id or device name (e.g., `cloud`, `MacBook`, `Mac Mini`) for `select`.
    pub runtime: Option<String>,
}

pub struct RuntimeTool {
    runtimes: Arc<RuntimeRegistry>,
}

impl RuntimeTool {
    pub fn new(runtimes: Arc<RuntimeRegistry>) -> Self {
        Self { runtimes }
    }
}

fn summarize_runtime(rt: &RuntimeDescriptor) -> Value {
    let tools: Vec<&str> = rt.tools.iter().map(|t| t.name.as_str()).collect();
    json!({
        "id": rt.runtime_id,
        "name": rt.name,
        "kind": rt.kind,
        "platform": rt.platform,
        "arch": rt.arch,
        "capabilities": rt.capabilities,
        "tools": tools,
    })
}

#[async_trait]
impl TypedTool for RuntimeTool {
    type Args = RuntimeArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::RUNTIME;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime).with_concurrency_safe(true)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        args.get("action").and_then(Value::as_str) == Some("list")
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.channel_receipt_id.is_none() && !ctx.channel_group && ctx.telegram_card_dm_id.is_none()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if !self.offered(ctx) {
            return Err(AppError::Agent(
                "Runtime switching is unavailable from external channels".to_owned(),
            ));
        }

        match args.action {
            RuntimeAction::List => {
                let runtimes: Vec<Value> =
                    self.runtimes.list().iter().map(summarize_runtime).collect();
                Ok(json!({
                    "active_runtime": ctx.active_runtime(),
                    "runtimes": runtimes,
                }))
            }
            RuntimeAction::Select => {
                let query = args
                    .runtime
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::Validation(
                            "runtime is required when action is \"select\"".to_owned(),
                        )
                    })?;
                let found = self.runtimes.find(query).ok_or_else(|| {
                    let available: Vec<String> = self
                        .runtimes
                        .list()
                        .into_iter()
                        .map(|r| format!("{} ({})", r.name, r.runtime_id))
                        .collect();
                    AppError::Validation(format!(
                        "Unknown runtime `{query}`. Available runtimes: {}",
                        available.join(", ")
                    ))
                })?;
                ctx.set_active_runtime(Some(found.runtime_id.clone()));
                Ok(json!({
                    "active_runtime": found.runtime_id,
                    "runtime": summarize_runtime(&found),
                }))
            }
            RuntimeAction::Clear => {
                ctx.set_active_runtime(None);
                Ok(json!({
                    "active_runtime": Value::Null,
                    "mode": "auto",
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        client_gateway::{ClientGateway, RemoteClientTool},
        harness::ExecutionRouter,
        runtime_registry::CLOUD_RUNTIME_ID,
        tool_contract::{Tool, ToolInvocation},
        tool_registry::ToolRegistry,
    };
    use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
    use std::time::Duration;

    struct DummyCloudBash;
    #[async_trait]
    impl Tool for DummyCloudBash {
        fn name(&self) -> &str {
            "bash"
        }
        fn description(&self) -> &str {
            "cloud bash"
        }
        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }
        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::builtin("bash", ToolCategory::Runtime)
        }
        async fn execute_with_context(&self, _: &ToolContext, _: Value) -> Result<String> {
            Ok("cloud".into())
        }
    }

    struct DummyGw;
    #[async_trait]
    impl ClientGateway for DummyGw {
        fn is_client_connected(&self, _: &str) -> bool {
            true
        }
        fn connected_clients(&self) -> Vec<String> {
            vec![]
        }
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: Value,
            _: Option<Duration>,
        ) -> Result<Value> {
            Ok(json!("device"))
        }
    }

    #[test]
    fn yaml_matches_tool_arguments() {
        crate::tool_catalog::check_schema::<RuntimeTool>();
    }

    #[tokio::test]
    async fn runtime_tool_lists_selects_clears_and_updates_router() {
        let registry = ToolRegistry::new();
        registry.register(DummyCloudBash);

        let bash_spec = RemoteToolSpec {
            name: "bash".into(),
            description: "local bash".into(),
            parameters: json!({"type": "object"}),
            category: Some("runtime".into()),
            concurrency_safe: false,
            timeout_secs: Some(30),
        };
        registry.runtimes().register_device(DeviceDescriptor {
            device_id: "dev-mbp".into(),
            device_name: "MacBook".into(),
            platform: "macos".into(),
            arch: "aarch64".into(),
            capabilities: vec!["fs".into(), "shell".into()],
            tools: vec![bash_spec.clone()],
            connected_at_unix: 1,
        });
        let gw: Arc<dyn ClientGateway> = Arc::new(DummyGw);
        registry.replace_client_tools(
            "dev-mbp",
            vec![Arc::new(RemoteClientTool::new("dev-mbp", bash_spec, gw))],
        );

        let tool = RuntimeTool::new(registry.runtimes().clone());
        let ctx = ToolContext::default();

        // 1. List runtimes
        let list_out = tool
            .execute_with_context(&ctx, json!({"action": "list"}))
            .await
            .unwrap();
        let list_json: Value = serde_json::from_str(&list_out).unwrap();
        assert_eq!(list_json["runtimes"].as_array().unwrap().len(), 2);

        // 2. Before selecting, bash without cwd defaults to Cloud
        let bash_inv = ToolInvocation {
            call_id: "b1".into(),
            tool_name: "bash".into(),
            arguments: json!({"command": "uname"}),
            context: ctx.clone(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &bash_inv)
                .unwrap()
                .runtime_id,
            CLOUD_RUNTIME_ID
        );

        // 3. Select MacBook — ctx is shared across turn clones via Arc<RwLock<_>>
        let select_out = tool
            .execute_with_context(&ctx, json!({"action": "select", "runtime": "MacBook"}))
            .await
            .unwrap();
        let select_json: Value = serde_json::from_str(&select_out).unwrap();
        assert_eq!(select_json["active_runtime"], "dev-mbp");

        assert_eq!(
            ExecutionRouter::resolve(&registry, &bash_inv)
                .unwrap()
                .runtime_id,
            "dev-mbp"
        );

        // 4. Unknown runtime fails cleanly
        let err = tool
            .execute_with_context(&ctx, json!({"action": "select", "runtime": "missing"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Unknown runtime"), "{err}");

        // 5. Clear returns to auto routing (Cloud)
        tool.execute_with_context(&ctx, json!({"action": "clear"}))
            .await
            .unwrap();
        assert_eq!(
            ExecutionRouter::resolve(&registry, &bash_inv)
                .unwrap()
                .runtime_id,
            CLOUD_RUNTIME_ID
        );

        // 6. External channels cannot use runtime tool
        let channel_ctx = ToolContext {
            channel_group: true,
            ..Default::default()
        };
        let err = tool
            .execute_with_context(&channel_ctx, json!({"action": "list"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("external channels"), "{err}");
    }
}
