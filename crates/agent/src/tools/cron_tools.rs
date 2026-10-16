use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    cron_manager::{CreateCronJobInput, CronManager, CronTargetInput, UpdateCronJobInput},
    cron_runs::{CronRuns, CronTraceSource, CronTurnAdmission},
    safety::Safety,
    spend::SpendLedger,
    system_broker::{SharedSystemBroker, WorkflowToolContext},
    tool_registry::Tool,
    tools::{
        agent_turn::{run_agent_turn_traced, AgentTurnCtx},
        bash::current_tool_execution_context,
    },
};

macro_rules! json_tool {
    ($name:expr, $desc:expr, $schema:expr, $body:expr) => {{
        struct ToolImpl<F>(F, Value);
        #[async_trait]
        impl<F, Fut> Tool for ToolImpl<F>
        where
            F: Send + Sync + Fn(Value) -> Fut,
            Fut: std::future::Future<Output = Result<String>> + Send,
        {
            fn name(&self) -> &str { $name }
            fn description(&self) -> &str { $desc }
            fn parameters(&self) -> Value { self.1.clone() }
            async fn execute(&self, args: Value) -> Result<String> { (self.0)(args).await }
        }
        ToolImpl($body, $schema)
    }};
    ($name:expr, $desc:expr, $body:expr) => {
        json_tool!($name, $desc, json!({"type": "object", "properties": {}}), $body)
    };
}

pub fn cron_list_tool(manager: Arc<CronManager>) -> impl Tool {
    json_tool!("cron_list", "List configured cron jobs.", move |_args| {
        let manager = manager.clone();
        async move {
            serde_json::to_string_pretty(&json!({ "items": manager.list_jobs().await? }))
                .map_err(|e| AppError::Agent(e.to_string()))
        }
    })
}

pub fn cron_manage_tool(
    manager: Arc<CronManager>,
    safety: Arc<Safety>,
    spend: Arc<SpendLedger>,
    ctx: AgentTurnCtx,
    workflow_broker: SharedSystemBroker,
) -> impl Tool {
    let runs = CronRuns::new(
        manager.clone(),
        ctx.conversation.clone(),
        workflow_broker.clone(),
        spend,
        safety,
    );
    json_tool!(
        "cron_manage",
        "Manage cron jobs: get, create, update, pause, resume, run_now, or delete.",
        {
            let schedule_schema = json!({
                "type": "object",
                "description": "Schedule definition. Use one of: {kind:'cron', expr:'0 8 * * *'} | {kind:'every', interval_seconds:3600} | {kind:'at', run_at:'2026-01-01T08:00:00Z'}",
                "properties": {
                    "kind": {"type": "string", "enum": ["cron", "every", "at"]},
                    "expr": {"type": "string", "description": "Cron expression (required when kind=cron)"},
                    "interval_seconds": {"type": "integer", "description": "Interval in seconds (required when kind=every)"},
                    "run_at": {"type": "string", "description": "ISO8601 datetime (required when kind=at)"}
                },
                "required": ["kind"]
            });
            let target_schema = json!({
                "type": "object",
                "description": "Target to execute. Use {kind:'agent_turn', message:'...', conversation_id?:'...', title?:'...'} or {kind:'workflow_run', workflow_id:'...', input?:'...'}.",
                "properties": {
                    "kind": {"type": "string", "enum": ["agent_turn", "workflow_run"]},
                    "message": {"type": "string", "description": "Message to send (required when kind=agent_turn)"},
                    "conversation_id": {"type": "string"},
                    "title": {"type": "string"},
                    "agent_id": {"type": "string"},
                    "workflow_id": {"type": "string", "description": "Canonical Workflow ID (required when kind=workflow_run)"},
                    "input": {"type": "string"}
                },
                "required": ["kind"]
            });
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["get", "create", "update", "pause", "resume", "run_now", "delete"],
                        "description": "The action to perform on a cron job."
                    },
                    "jobId": {"type": "string", "description": "Cron job ID (required for get, update, pause, resume, run_now, delete)"},
                    "name": {"type": "string", "description": "Job name (required for create)"},
                    "schedule": schedule_schema,
                    "enabled": {"type": "boolean", "description": "Whether the job is enabled (optional for create/update)"},
                    "target": target_schema
                },
                "required": ["action"]
            })
        },
        move |args: Value| {
            let manager = manager.clone();
            let runs = runs.clone();
            let ctx = ctx.clone();
            let workflow_broker = workflow_broker.clone();
            async move {
                let action = args
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;

                match action {
                    "get" => {
                        let job_id = args
                            .get("jobId")
                            .and_then(Value::as_str)
                            .ok_or_else(|| AppError::Validation("jobId is required for get".to_owned()))?;
                        serde_json::to_string_pretty(&json!({
                            "job": manager.get_job(job_id).await?,
                            "runs": manager.list_runs(job_id, 20).await?,
                        }))
                        .map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "create" => {
                        let payload: CreateCronJobInput = serde_json::from_value(args)
                            .map_err(|e| AppError::Validation(e.to_string()))?;
                        validate_target(&ctx, workflow_broker.as_ref(), &payload.target).await?;
                        serde_json::to_string_pretty(&manager.create_job(payload).await?)
                            .map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "update" => {
                        let job_id = args
                            .get("jobId")
                            .and_then(Value::as_str)
                            .ok_or_else(|| AppError::Validation("jobId is required for update".to_owned()))?
                            .to_owned();
                        let payload: UpdateCronJobInput = serde_json::from_value(args)
                            .map_err(|e| AppError::Validation(e.to_string()))?;
                        if let Some(target) = payload.target.as_ref() {
                            validate_target(&ctx, workflow_broker.as_ref(), target).await?;
                        }
                        serde_json::to_string_pretty(&manager.update_job(&job_id, payload).await?)
                            .map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "pause" => {
                        let job_id = required_job_id(&args, "pause")?;
                        serde_json::to_string_pretty(&manager.pause_job(job_id).await?)
                            .map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "resume" => {
                        let job_id = required_job_id(&args, "resume")?;
                        serde_json::to_string_pretty(&manager.resume_job(job_id).await?)
                            .map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "run_now" => {
                        let job_id = required_job_id(&args, "run_now")?;
                        let job = manager.get_job(job_id).await?;
                        if let CronTargetInput::WorkflowRun { workflow_id, .. } = &job.target {
                            inspect_workflow_from_tool_context(workflow_broker.as_ref(), workflow_id).await?;
                        }
                        let admission = match &job.target {
                            CronTargetInput::AgentTurn { .. } => {
                                let provider = crate::model_choice::current_provider()
                                    .unwrap_or_else(|| ctx.provider.clone());
                                let model = ctx.config.model_override.clone()
                                    .unwrap_or_else(|| provider.model().to_owned());
                                Some(Ok(CronTurnAdmission { provider, model }))
                            }
                            CronTargetInput::WorkflowRun { .. } => None,
                        };
                        let outcome = runs.run(
                            job,
                            "manual",
                            CronTraceSource::Nested(ctx.spans.clone()),
                            admission,
                            |conversation_id, message, trace| async move {
                                run_agent_turn_traced(
                                    &ctx, &conversation_id, &message, crate::spend::Origin::Cron, trace,
                                ).await.map(|response| response.content)
                            },
                        ).await?;
                        let dispatch = outcome.dispatch?;
                        let output = match dispatch.workflow_id {
                            Some(workflow_id) => json!({"workflowId": workflow_id}),
                            None => json!({"sessionId": dispatch.session_id, "reply": dispatch.reply}),
                        };
                        serde_json::to_string_pretty(&output).map_err(|e| AppError::Agent(e.to_string()))
                    }
                    "delete" => {
                        let job_id = required_job_id(&args, "delete")?;
                        manager.delete_job(job_id).await?;
                        Ok(format!("cron job deleted: {job_id}"))
                    }
                    _ => Err(AppError::Validation(format!(
                        "unknown action: {action}. Expected one of: get, create, update, pause, resume, run_now, delete"
                    ))),
                }
            }
        }
    )
}

fn required_job_id<'a>(args: &'a Value, action: &str) -> Result<&'a str> {
    args.get("jobId")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation(format!("jobId is required for {action}")))
}

async fn validate_target(
    ctx: &AgentTurnCtx,
    workflow_broker: &dyn crate::system_broker::SystemBroker,
    target: &CronTargetInput,
) -> Result<()> {
    crate::cron_runs::validate_target(&ctx.conversation, target, |workflow_id| async move {
        inspect_workflow_from_tool_context(workflow_broker, &workflow_id).await
    })
    .await
}

async fn inspect_workflow_from_tool_context(
    workflow_broker: &dyn crate::system_broker::SystemBroker,
    workflow_id: &str,
) -> Result<Value> {
    let context = current_tool_execution_context().ok_or_else(|| {
        AppError::Validation("cron Workflow targets require a trusted conversation context".into())
    })?;
    if context.delegation_depth > 0 {
        return Err(AppError::Validation(
            "delegated agents cannot schedule Workflows".into(),
        ));
    }
    let conversation_id = context.conversation_id.ok_or_else(|| {
        AppError::Validation("cron Workflow targets require a trusted conversation ID".into())
    })?;
    let run_id = context.run_id.ok_or_else(|| {
        AppError::Validation("cron Workflow targets require a trusted foreground run ID".into())
    })?;
    let tool_call_id = crate::tools::workflow::current_tool_call_id().ok_or_else(|| {
        AppError::Validation("cron Workflow targets require a provider tool-call identity".into())
    })?;
    workflow_broker
        .workflow(
            WorkflowToolContext {
                conversation_id,
                run_id,
                tool_call_id,
            },
            json!({"action": "get", "workflowId": workflow_id}),
        )
        .await
}
