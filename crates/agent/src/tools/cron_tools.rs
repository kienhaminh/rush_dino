use std::sync::{Arc, Weak};

use async_trait::async_trait;
use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{
    models::{ConversationKind, Message, Role, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};
use rushdino_providers::Provider;

use crate::{
    conversation::ConversationManager,
    cron_manager::{
        CompleteRunParams, CreateCronJobInput, CronManager, CronRunStatus, CronTargetInput,
        UpdateCronJobInput,
    },
    engine::AgentConfig,
    engine_bootstrap::system_message,
    memory::MemoryManager,
    react_loop::run_react_loop,
    skill_manager::SkillManager,
    system_broker::{PlanToolContext, SharedSystemBroker},
    system_prompt::SkillEntry,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::bash::{
        current_tool_execution_context, with_tool_execution_context, ToolExecutionContext,
    },
    tracing::{Attribution, SpanKind, SpanOpener, SpanStart},
};

/// Shared context for running an agent turn (cron or manual).
#[derive(Clone)]
pub struct AgentTurnCtx {
    pub conversation: Arc<ConversationManager>,
    pub provider: Arc<Provider>,
    pub registry: Weak<ToolRegistry>,
    pub session_ctx: Weak<SessionToolContext>,
    pub memory: Arc<MemoryManager>,
    pub skill_manager: Arc<SkillManager>,
    pub config: AgentConfig,
    pub spans: SpanOpener,
}

async fn run_agent_turn(
    ctx: AgentTurnCtx,
    conversation_id: &str,
    input: &str,
    span: SpanStart<'_>,
) -> Result<String> {
    if conversation_id == DESKTOP_CONVERSATION_ID {
        return Err(AppError::Validation(
            "scheduled agent turns cannot target the desktop conversation".to_owned(),
        ));
    }
    match ctx.conversation.get_conversation(conversation_id).await {
        Ok(conversation) if conversation.kind == ConversationKind::User => {
            return Err(AppError::Validation(
                "scheduled agent turns cannot target user conversations".to_owned(),
            ));
        }
        Ok(_) => {}
        Err(AppError::NotFound(_)) => {
            ctx.conversation
                .create_agent_conversation_with_id(conversation_id, input)
                .await?;
        }
        Err(error) => return Err(error),
    }
    let registry = ctx
        .registry
        .upgrade()
        .ok_or_else(|| AppError::Agent("tool registry unavailable".to_owned()))?;
    let session_ctx = ctx
        .session_ctx
        .upgrade()
        .ok_or_else(|| AppError::Agent("session context unavailable".to_owned()))?;
    let mut messages = ctx
        .conversation
        .get_messages(conversation_id)
        .await
        .unwrap_or_default();
    let skills = ctx
        .skill_manager
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect();
    messages.insert(
        0,
        system_message(
            &ctx.config,
            ctx.memory.as_ref(),
            skills,
            session_ctx.as_ref(),
            &[],
        ),
    );
    let old_len = messages.len();
    let user_message = Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned());
    ctx.conversation
        .save_message(conversation_id, &user_message)
        .await?;
    messages.push(user_message);
    let parent_ctx = current_tool_execution_context().unwrap_or(ToolExecutionContext {
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        parent_context: None,
        ws_event_tx: None,
    });
    let tool_ctx = ToolExecutionContext {
        conversation_id: Some(conversation_id.to_owned()),
        delegation_depth: parent_ctx.delegation_depth.saturating_add(1),
        ..parent_ctx
    };
    let trace = ctx.spans.nested(span);
    let result = crate::spend::rescope(
        crate::spend::Origin::Cron,
        Some(conversation_id.to_owned()),
        with_tool_execution_context(
            tool_ctx,
            run_react_loop(
                ctx.provider,
                registry,
                session_ctx,
                messages,
                &ctx.config,
                None,
                None,
                Some(&trace),
            ),
        ),
    )
    .await;
    match &result {
        Ok((response, _, _)) => trace.finish_ok(Some(&response.content)),
        Err(err) => trace.finish_error(Some(&err.to_string())),
    }
    let (response, all_messages, _timing) = result?;
    for message in all_messages.iter().skip(old_len + 1) {
        ctx.conversation
            .save_message(conversation_id, message)
            .await?;
    }
    Ok(response.content)
}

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
    ctx: AgentTurnCtx,
    plan_broker: SharedSystemBroker,
) -> impl Tool {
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
                "description": "Target to execute. Use {kind:'agent_turn', message:'...', conversation_id?:'...', title?:'...'} or {kind:'plan_run', plan_id:'...', input?:'...'}.",
                "properties": {
                    "kind": {"type": "string", "enum": ["agent_turn", "plan_run"]},
                    "message": {"type": "string", "description": "Message to send (required when kind=agent_turn)"},
                    "conversation_id": {"type": "string"},
                    "title": {"type": "string"},
                    "agent_id": {"type": "string"},
                    "plan_id": {"type": "string", "description": "Canonical Plan ID (required when kind=plan_run)"},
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
            let ctx = ctx.clone();
            let plan_broker = plan_broker.clone();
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
                        validate_target(&ctx, plan_broker.as_ref(), &payload.target).await?;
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
                            validate_target(&ctx, plan_broker.as_ref(), target).await?;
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
                        if let CronTargetInput::PlanRun { plan_id, .. } = &job.target {
                            let _ = inspect_plan_from_tool_context(
                                plan_broker.as_ref(),
                                plan_id,
                            )
                            .await?;
                        }
                        let run_id = manager.begin_run(job_id, "manual", Utc::now()).await?;
                        let execution: Result<(Value, Option<String>, Option<String>, &'static str)> = async {
                            match &job.target {
                                CronTargetInput::PlanRun { plan_id, input } => {
                                    let result = plan_broker
                                        .start_scheduled_plan(plan_id, &run_id, input.as_deref())
                                        .await?;
                                    let launched_plan_id = result
                                        .get("planId")
                                        .and_then(Value::as_str)
                                        .ok_or_else(|| AppError::Agent("scheduled Plan response omitted planId".to_owned()))?
                                        .to_owned();
                                    Ok((json!({"planId": launched_plan_id}), None, Some(launched_plan_id), "scheduled Plan started"))
                                }
                                CronTargetInput::AgentTurn { message, conversation_id, title, .. } => {
                                    let session_id = if let Some(existing_id) = conversation_id.clone() {
                                        validate_agent_turn_conversation(&ctx, &existing_id).await?;
                                        existing_id
                                    } else {
                                        let id = Uuid::new_v4().to_string();
                                        ctx.conversation
                                            .create_agent_conversation_with_id(&id, title.as_deref().unwrap_or("Scheduled task"))
                                            .await?;
                                        id
                                    };
                                    let span_name = format!("cron: {}", job.name);
                                    let span = SpanStart {
                                        input_excerpt: Some(message),
                                        attributes: Some(json!({
                                            "cronJobId": job.id,
                                            "cronJobName": job.name,
                                            "cronRunId": run_id,
                                            "trigger": "manual",
                                        })),
                                        attribution: Attribution {
                                            conversation_id: Some(session_id.clone()),
                                            cron_job_id: Some(job.id.clone()),
                                            ..Default::default()
                                        },
                                        ..SpanStart::new(SpanKind::Request, &span_name)
                                    };
                                    let reply = run_agent_turn(ctx.clone(), &session_id, message, span).await?;
                                    Ok((json!({"sessionId": session_id, "reply": reply}), Some(session_id), None, "agent turn completed"))
                                }
                            }
                        }
                        .await;
                        let error_message = execution.as_ref().err().map(ToString::to_string);
                        match &execution {
                            Ok((_, _, Some(plan_id), _)) => {
                                manager
                                    .record_plan_dispatch(job_id, &run_id, plan_id, Utc::now())
                                    .await?;
                            }
                            Ok((_, session_id, None, summary)) => {
                                manager
                                    .complete_run(CompleteRunParams {
                                        job_id,
                                        run_id: &run_id,
                                        status: CronRunStatus::Ok,
                                        summary: Some(*summary),
                                        error: None,
                                        session_id: session_id.as_deref(),
                                        plan_id: None,
                                        now: Utc::now(),
                                    })
                                    .await?;
                            }
                            Err(_) => {
                                manager
                                    .complete_run(CompleteRunParams {
                                        job_id,
                                        run_id: &run_id,
                                        status: CronRunStatus::Error,
                                        summary: None,
                                        error: error_message.as_deref(),
                                        session_id: None,
                                        plan_id: None,
                                        now: Utc::now(),
                                    })
                                    .await?;
                            }
                        }
                        let (output, _, _, _) = execution?;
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
    plan_broker: &dyn crate::system_broker::SystemBroker,
    target: &CronTargetInput,
) -> Result<()> {
    match target {
        CronTargetInput::PlanRun { plan_id, .. } => {
            let _ = inspect_plan_from_tool_context(plan_broker, plan_id).await?;
            Ok(())
        }
        CronTargetInput::AgentTurn {
            conversation_id, ..
        } => {
            if let Some(conversation_id) = conversation_id {
                validate_agent_turn_conversation(ctx, conversation_id).await?;
            }
            Ok(())
        }
    }
}

async fn inspect_plan_from_tool_context(
    plan_broker: &dyn crate::system_broker::SystemBroker,
    plan_id: &str,
) -> Result<Value> {
    let context = current_tool_execution_context().ok_or_else(|| {
        AppError::Validation("cron Plan targets require a trusted conversation context".into())
    })?;
    if context.delegation_depth > 0 {
        return Err(AppError::Validation(
            "delegated agents cannot schedule Plans".into(),
        ));
    }
    let conversation_id = context.conversation_id.ok_or_else(|| {
        AppError::Validation("cron Plan targets require a trusted conversation ID".into())
    })?;
    let run_id = context.run_id.ok_or_else(|| {
        AppError::Validation("cron Plan targets require a trusted foreground run ID".into())
    })?;
    let tool_call_id = crate::tools::plan::current_tool_call_id().ok_or_else(|| {
        AppError::Validation("cron Plan targets require a provider tool-call identity".into())
    })?;
    plan_broker
        .plan(
            PlanToolContext {
                conversation_id,
                run_id,
                tool_call_id,
            },
            json!({"action": "get", "planId": plan_id}),
        )
        .await
}

async fn validate_agent_turn_conversation(ctx: &AgentTurnCtx, conversation_id: &str) -> Result<()> {
    if conversation_id == DESKTOP_CONVERSATION_ID {
        return Err(AppError::Validation(
            "scheduled agent turns cannot target the desktop conversation".to_owned(),
        ));
    }
    match ctx.conversation.get_conversation(conversation_id).await {
        Ok(conversation) if conversation.kind == ConversationKind::User => {
            Err(AppError::Validation(
                "scheduled agent turns cannot target user conversations".to_owned(),
            ))
        }
        Ok(_) | Err(AppError::NotFound(_)) => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "cron_tools_tests.rs"]
mod tests;
