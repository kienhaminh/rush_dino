//! Main-agent access to durable Plan through the system broker.

use std::future::Future;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use rushdino_common::{orchestration::plan_graph_schema, AppError, Result};

use crate::{
    system_broker::{PlanToolContext, SharedSystemBroker},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

tokio::task_local! {
    static TOOL_CALL_ID: String;
}

/// Scope the provider's tool-call identity around execution without extending
/// the context object passed through every existing tool and sub-agent.
pub async fn with_tool_call_id<F, T>(tool_call_id: String, future: F) -> T
where
    F: Future<Output = T>,
{
    TOOL_CALL_ID.scope(tool_call_id, future).await
}

pub fn current_tool_call_id() -> Option<String> {
    TOOL_CALL_ID.try_with(String::clone).ok()
}

pub struct PlanTool {
    broker: SharedSystemBroker,
}

impl PlanTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

#[async_trait]
impl Tool for PlanTool {
    fn name(&self) -> &str {
        "plan"
    }

    fn description(&self) -> &str {
        "Create, inspect, and control durable multi-step Plans through the orchestration system. Use the plan-orchestration skill for planning and graph examples."
    }

    fn parameters(&self) -> Value {
        let mut properties = Map::new();
        properties.insert(
            "action".to_owned(),
            json!({
                "type": "string",
                "enum": ["create", "get", "list", "nodes", "node_attempts", "events", "start", "revise", "pause", "resume", "cancel", "retry"],
                "description": "Operation to perform. create requires graph; get and nodes require planId; list accepts limit; node_attempts requires planId and nodeId and accepts limit; events requires planId and accepts cursor and limit; start/pause/resume/cancel/retry require planId and expectedVersion; revise also requires graph."
            }),
        );
        properties.insert(
            "planId".to_owned(),
            json!({"type": "string", "minLength": 1}),
        );
        properties.insert(
            "expectedVersion".to_owned(),
            json!({"type": "integer", "minimum": 1}),
        );
        properties.insert(
            "limit".to_owned(),
            json!({"type": "integer", "minimum": 1, "maximum": 100}),
        );
        properties.insert(
            "nodeId".to_owned(),
            json!({"type": "string", "minLength": 1}),
        );
        properties.insert(
            "cursor".to_owned(),
            json!({"type": "integer", "minimum": 0}),
        );
        properties.insert("graph".to_owned(), plan_graph_schema());

        json!({
            "type": "object",
            "properties": properties,
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Validation("plan requires a trusted conversation and run context".to_owned())
        })?;
        if context.delegation_depth > 0 {
            return Err(AppError::Validation(
                "delegated agents cannot create or control Plans".to_owned(),
            ));
        }
        let conversation_id = context.conversation_id.ok_or_else(|| {
            AppError::Validation("plan requires a trusted conversation ID".to_owned())
        })?;
        let run_id = context.run_id.ok_or_else(|| {
            AppError::Validation("plan requires a trusted foreground run ID".to_owned())
        })?;
        let tool_call_id = current_tool_call_id().ok_or_else(|| {
            AppError::Validation("plan requires a provider tool-call identity".to_owned())
        })?;

        validate_arguments(&args)?;
        let result = self
            .broker
            .plan(
                PlanToolContext {
                    conversation_id,
                    run_id,
                    tool_call_id,
                },
                args,
            )
            .await?;
        serde_json::to_string(&result)
            .map_err(|error| AppError::Agent(format!("could not encode plan result: {error}")))
    }
}

fn validate_arguments(args: &Value) -> Result<()> {
    let object = args
        .as_object()
        .ok_or_else(|| AppError::Validation("plan arguments must be an object".to_owned()))?;
    let action = object
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation("plan action is required".to_owned()))?;

    let allowed_fields: &[&str] = match action {
        "create" => &["action", "graph"],
        "get" => &["action", "planId"],
        "list" => &["action", "limit"],
        "nodes" => &["action", "planId"],
        "node_attempts" => &["action", "planId", "nodeId", "limit"],
        "events" => &["action", "planId", "cursor", "limit"],
        "start" | "pause" | "resume" | "cancel" | "retry" => {
            &["action", "planId", "expectedVersion"]
        }
        "revise" => &["action", "planId", "expectedVersion", "graph"],
        _ => {
            return Err(AppError::Validation(format!(
                "unsupported plan action: {action}"
            )))
        }
    };
    reject_unknown_fields(object, allowed_fields)?;

    match action {
        "create" => require_graph(object),
        "get" => require_plan_id(object),
        "list" => {
            check_limit(object)?;
            Ok(())
        }
        "nodes" => require_plan_id(object),
        "node_attempts" => {
            require_plan_id(object)?;
            require_node_id(object)?;
            check_limit(object)?;
            Ok(())
        }
        "events" => {
            require_plan_id(object)?;
            if let Some(cursor) = object.get("cursor") {
                cursor.as_u64().ok_or_else(|| {
                    AppError::Validation("plan cursor must be a non-negative integer".to_owned())
                })?;
            }
            check_limit(object)?;
            Ok(())
        }
        "start" | "pause" | "resume" | "cancel" | "retry" => {
            require_plan_id(object)?;
            require_expected_version(object)
        }
        "revise" => {
            require_plan_id(object)?;
            require_expected_version(object)?;
            require_graph(object)
        }
        _ => unreachable!("actions are checked above"),
    }
}

fn reject_unknown_fields(object: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    if let Some(field) = object
        .keys()
        .find(|field| !allowed.contains(&field.as_str()))
    {
        return Err(AppError::Validation(format!(
            "unknown plan argument: {field}"
        )));
    }
    Ok(())
}

fn check_limit(object: &Map<String, Value>) -> Result<()> {
    if let Some(limit) = object.get("limit") {
        let limit = limit.as_u64().ok_or_else(|| {
            AppError::Validation("plan limit must be a positive integer".to_owned())
        })?;
        if !(1..=100).contains(&limit) {
            return Err(AppError::Validation(
                "plan limit must be between 1 and 100".to_owned(),
            ));
        }
    }
    Ok(())
}

fn require_node_id(object: &Map<String, Value>) -> Result<()> {
    match object.get("nodeId").and_then(Value::as_str) {
        Some(node_id) if !node_id.trim().is_empty() => Ok(()),
        _ => Err(AppError::Validation("nodeId is required".to_owned())),
    }
}

fn require_plan_id(object: &Map<String, Value>) -> Result<()> {
    match object.get("planId").and_then(Value::as_str) {
        Some(plan_id) if !plan_id.trim().is_empty() => Ok(()),
        _ => Err(AppError::Validation("planId is required".to_owned())),
    }
}

fn require_expected_version(object: &Map<String, Value>) -> Result<()> {
    match object.get("expectedVersion").and_then(Value::as_u64) {
        Some(version) if version > 0 => Ok(()),
        _ => Err(AppError::Validation(
            "expectedVersion must be a positive integer".to_owned(),
        )),
    }
}

fn require_graph(object: &Map<String, Value>) -> Result<()> {
    match object.get("graph") {
        Some(Value::Object(_)) => Ok(()),
        _ => Err(AppError::Validation("graph is required".to_owned())),
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
