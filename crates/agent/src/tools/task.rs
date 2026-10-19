//! Main's request-level entry point to durable phase processing.
use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{
    system_broker::{SharedSystemBroker, WorkflowToolContext},
    tool_registry::Tool,
    tools::{bash::current_tool_execution_context, workflow::current_tool_call_id},
};

pub struct TaskTool {
    broker: SharedSystemBroker,
}

impl TaskTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn name(&self) -> &str {
        "task"
    }

    fn description(&self) -> &str {
        "Manage a Project Task and its reusable Workflows. Use process_list to discover definitions; process_create/process_update author fixed or adaptive script Workflows with node validators and a whole-Workflow validator in definition (expectedVersion required). Script graphs use schemaVersion 4 and capability script; scripts receive input and rd.call, and return JSON. Fixed Workflows run their approved graph unchanged; adaptive Workflows can return continuation.graph from script outputs to discover more work in the same phase. Operator approval is separate; you cannot approve your own draft. Task workflowSelection is pinned (with preferredProcessId), auto, or adaptive. Create needs the Project the user means: when the request names none and more than one Project could hold it, ask which one, naming the candidates, before creating. Create saves a draft; start begins processing. Pass taskId/current expectedVersion for update/start/cancel/resume. Update is draft-only. Inspect get before resume; unresolved child effects need operator recovery. A Task waiting on a failed Workflow recovers in two steps: retry or update that Workflow with the workflow tool, wait until it completes, then resume the Task. Criteria are deliverable outcomes a node output can quote: an instruction about the run itself, such as leaving it as a draft, is never a criterion, and a criterion about every item needs a node that returns the list of items. Only claim completion when persisted validators and the Task result support its criteria."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type":"string","enum":["list","get","create","update","start","cancel","resume","process_list","process_create","process_update"]},
                "processId":{"type":"string"},
                "definition":{"type":"object","description":"Workflow authoring payload: expectedVersion,name,purpose,instructions,completionCriteria,enabled,maxNodes,mode(fixed/adaptive),graph(schemaVersion4),validator(source and criteria)."},
                "workflowSelection":{"type":"string","enum":["auto","pinned","adaptive"]},
                "taskId": {"type":"string","minLength":1},
                "expectedVersion": {"type":"integer","minimum":0},
                "projectId": {"type":"string","minLength":1},
                "title": {"type":"string","minLength":1,"maxLength":128},
                "request": {"type":"string","minLength":1,"maxLength":8192},
                "criteria": {"type":"array","minItems":1,"maxItems":32,"items":{"type":"string","minLength":1,"maxLength":4096}},
                "preferredProcessId": {"type":"string","minLength":1}
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Validation("task requires a trusted foreground run".into()))?;
        if context.delegation_depth > 0 {
            return Err(AppError::Validation(
                "delegated agents cannot create or control Tasks".into(),
            ));
        }
        let conversation_id = context.conversation_id.ok_or_else(|| {
            AppError::Validation("task requires a trusted conversation ID".into())
        })?;
        let run_id = context.run_id.ok_or_else(|| {
            AppError::Validation("task requires a trusted foreground run ID".into())
        })?;
        let tool_call_id = current_tool_call_id().ok_or_else(|| {
            AppError::Validation("task requires a provider tool-call identity".into())
        })?;
        let result = self
            .broker
            .task(
                WorkflowToolContext {
                    conversation_id,
                    run_id,
                    tool_call_id,
                },
                args,
            )
            .await?;
        serde_json::to_string(&result).map_err(|error| AppError::Agent(error.to_string()))
    }
}
