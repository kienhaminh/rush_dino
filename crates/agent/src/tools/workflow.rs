//! Main-agent access to durable Workflow through the system broker.

use std::future::Future;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use rushdino_common::{orchestration::workflow_graph_schema, AppError, Result};

use crate::{
    system_broker::{SharedSystemBroker, WorkflowToolContext},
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

pub struct WorkflowTool {
    broker: SharedSystemBroker,
}

impl WorkflowTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

#[async_trait]
impl Tool for WorkflowTool {
    fn name(&self) -> &str {
        "workflow"
    }

    fn description(&self) -> &str {
        "Create, inspect, control, and save versioned reusable Workflow templates through the orchestration system. Keep graph.objective and template names concise; put detailed scope in node instructions and completion conditions in criteria. Criteria are deliverable outcomes a node output can quote: an instruction about the run itself, such as leaving it as a draft, is never a criterion, and a criterion about every item needs a node that returns the list of items. For a Project Workflow created from desktop Main, resolve the Project with the project list/search tool and pass its projectId to create. Only claim the Workflow is assigned after create succeeds and returns that projectId with its workflowId. schemaVersion 2 `agent` nodes run without tools; nodes that read, list or write files, run commands or search use schemaVersion 3 `agent_session` nodes with an `agentId`. To answer from a Project's Library, do the lookup inside the graph rather than before it: a `function` node with `function` `library.search`, `arguments` `{\"query\": ...}`, empty instructions and no `agentId` returns `hits` (path, root, snippet); map them by an edge into the node that answers, so the Verifier can quote the source. Template runs require a templateId and immutable version. For an explicit user deletion request, find the Workflow with list/get, and when more than one Workflow fits the user's words, ask which one, naming each candidate, and act only on their answer; then use delete with workflowId and its current expectedVersion. Delete accepts only idle drafts or settled terminal runs and retains files, chat and accounting history. Do not cancel running work unless the user authorizes stopping it. A running Workflow cannot stop to ask the user: when they have already approved an action in chat, build it into the graph; otherwise run the read-only part, ask in chat, then start the action as a second Workflow. Only report deletion after the tool confirms deleted=true. Use the workflow-orchestration skill for naming, planning, and graph examples."
    }

    fn parameters(&self) -> Value {
        let mut properties = Map::new();
        properties.insert(
            "action".to_owned(),
            json!({
                "type": "string",
                "enum": ["create", "get", "list", "nodes", "node_attempts", "events", "start", "revise", "pause", "resume", "cancel", "retry", "delete", "template_save", "template_list", "template_get", "template_run"],
                "description": "Operation to perform. create may include projectId to bind a desktop Main Workflow to an existing Project. name applies only to template_save. template_save requires name, expectedVersion (0 to create), graph and inputSchema; template_list accepts limit; template_get requires templateId and may accept version; template_run requires templateId and immutable version and accepts JSON input."
            }),
        );
        properties.insert(
            "workflowId".to_owned(),
            json!({"type": "string", "minLength": 1}),
        );
        properties.insert(
            "projectId".to_owned(),
            json!({"type": "string", "minLength": 1}),
        );
        properties.insert(
            "expectedVersion".to_owned(),
            json!({"type": "integer", "minimum": 0}),
        );
        properties.insert(
            "version".to_owned(),
            json!({"type": "integer", "minimum": 1}),
        );
        properties.insert(
            "templateId".to_owned(),
            json!({"type": "string", "minLength": 1}),
        );
        properties.insert(
            "name".to_owned(),
            json!({"type": "string", "minLength": 1, "maxLength": 128}),
        );
        properties.insert("inputSchema".to_owned(), json!({"type": "object"}));
        properties.insert("input".to_owned(), json!({}));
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
        properties.insert("graph".to_owned(), workflow_graph_schema());

        json!({
            "type": "object",
            "properties": properties,
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Validation(
                "workflow requires a trusted conversation and run context".to_owned(),
            )
        })?;
        if context.delegation_depth > 0 {
            return Err(AppError::Validation(
                "delegated agents cannot create or control Workflows".to_owned(),
            ));
        }
        let conversation_id = context.conversation_id.ok_or_else(|| {
            AppError::Validation("workflow requires a trusted conversation ID".to_owned())
        })?;
        let run_id = context.run_id.ok_or_else(|| {
            AppError::Validation("workflow requires a trusted foreground run ID".to_owned())
        })?;
        let tool_call_id = current_tool_call_id().ok_or_else(|| {
            AppError::Validation("workflow requires a provider tool-call identity".to_owned())
        })?;

        validate_arguments(&args)?;
        let result = self
            .broker
            .workflow(
                WorkflowToolContext {
                    conversation_id,
                    run_id,
                    tool_call_id,
                },
                args,
            )
            .await?;
        serde_json::to_string(&result)
            .map_err(|error| AppError::Agent(format!("could not encode workflow result: {error}")))
    }
}

fn validate_arguments(args: &Value) -> Result<()> {
    let object = args
        .as_object()
        .ok_or_else(|| AppError::Validation("workflow arguments must be an object".to_owned()))?;
    let action = object
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation("workflow action is required".to_owned()))?;

    let allowed_fields: &[&str] = match action {
        "create" => &["action", "graph", "projectId"],
        "get" => &["action", "workflowId"],
        "list" => &["action", "limit"],
        "nodes" => &["action", "workflowId"],
        "node_attempts" => &["action", "workflowId", "nodeId", "limit"],
        "events" => &["action", "workflowId", "cursor", "limit"],
        "start" | "pause" | "resume" | "cancel" | "retry" | "delete" => {
            &["action", "workflowId", "expectedVersion"]
        }
        "revise" => &["action", "workflowId", "expectedVersion", "graph"],
        "template_save" => &["action", "name", "expectedVersion", "graph", "inputSchema"],
        "template_list" => &["action", "limit"],
        "template_get" => &["action", "templateId", "version"],
        "template_run" => &["action", "templateId", "version", "input"],
        _ => {
            return Err(AppError::Validation(format!(
                "unsupported workflow action: {action}"
            )));
        }
    };
    reject_unknown_fields(object, allowed_fields)?;

    match action {
        "create" => {
            require_graph(object)?;
            if let Some(project_id) = object.get("projectId") {
                match project_id.as_str() {
                    Some(project_id) if !project_id.trim().is_empty() => Ok(()),
                    _ => Err(AppError::Validation(
                        "projectId must be a non-empty string".to_owned(),
                    )),
                }
            } else {
                Ok(())
            }
        }
        "get" => require_workflow_id(object),
        "list" => {
            check_limit(object)?;
            Ok(())
        }
        "nodes" => require_workflow_id(object),
        "node_attempts" => {
            require_workflow_id(object)?;
            require_node_id(object)?;
            check_limit(object)?;
            Ok(())
        }
        "events" => {
            require_workflow_id(object)?;
            if let Some(cursor) = object.get("cursor") {
                cursor.as_u64().ok_or_else(|| {
                    AppError::Validation(
                        "workflow cursor must be a non-negative integer".to_owned(),
                    )
                })?;
            }
            check_limit(object)?;
            Ok(())
        }
        "start" | "pause" | "resume" | "cancel" | "retry" | "delete" => {
            require_workflow_id(object)?;
            require_expected_version(object)
        }
        "revise" => {
            require_workflow_id(object)?;
            require_expected_version(object)?;
            require_graph(object)
        }
        "template_save" => {
            require_name(object)?;
            require_expected_template_version(object)?;
            require_graph(object)?;
            match object.get("inputSchema") {
                Some(Value::Object(_)) => Ok(()),
                _ => Err(AppError::Validation("inputSchema is required".into())),
            }
        }
        "template_list" => {
            check_limit(object)?;
            Ok(())
        }
        "template_get" => {
            require_template_id(object)?;
            check_template_version(object, false)
        }
        "template_run" => {
            require_template_id(object)?;
            check_template_version(object, true)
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
            "unknown workflow argument: {field}"
        )));
    }
    Ok(())
}

fn check_limit(object: &Map<String, Value>) -> Result<()> {
    if let Some(limit) = object.get("limit") {
        let limit = limit.as_u64().ok_or_else(|| {
            AppError::Validation("workflow limit must be a positive integer".to_owned())
        })?;
        if !(1..=100).contains(&limit) {
            return Err(AppError::Validation(
                "workflow limit must be between 1 and 100".to_owned(),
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

fn require_workflow_id(object: &Map<String, Value>) -> Result<()> {
    match object.get("workflowId").and_then(Value::as_str) {
        Some(workflow_id) if !workflow_id.trim().is_empty() => Ok(()),
        _ => Err(AppError::Validation("workflowId is required".to_owned())),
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

fn require_expected_template_version(object: &Map<String, Value>) -> Result<()> {
    match object.get("expectedVersion").and_then(Value::as_u64) {
        Some(_) => Ok(()),
        _ => Err(AppError::Validation(
            "expectedVersion must be a non-negative integer".into(),
        )),
    }
}

fn require_template_id(object: &Map<String, Value>) -> Result<()> {
    match object.get("templateId").and_then(Value::as_str) {
        Some(template_id) if !template_id.trim().is_empty() => Ok(()),
        _ => Err(AppError::Validation("templateId is required".into())),
    }
}

fn require_name(object: &Map<String, Value>) -> Result<()> {
    match object.get("name").and_then(Value::as_str) {
        Some(name) if !name.trim().is_empty() => Ok(()),
        _ => Err(AppError::Validation("name is required".into())),
    }
}

fn check_template_version(object: &Map<String, Value>, required: bool) -> Result<()> {
    let Some(value) = object.get("version") else {
        return if required {
            Err(AppError::Validation("version is required".into()))
        } else {
            Ok(())
        };
    };
    match value.as_u64() {
        Some(version) if version > 0 => Ok(()),
        _ => Err(AppError::Validation(
            "version must be a positive integer".into(),
        )),
    }
}

fn require_graph(object: &Map<String, Value>) -> Result<()> {
    match object.get("graph") {
        Some(Value::Object(_)) => Ok(()),
        _ => Err(AppError::Validation("graph is required".to_owned())),
    }
}
