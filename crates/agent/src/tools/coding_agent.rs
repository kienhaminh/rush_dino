use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};
use rushdino_security::guardrail::types::{ActionCategory, TrustLevel};

use crate::{
    system_broker::{CodingAgentTask, SharedSystemBroker, ToolPermission},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
    trust::{Chat, TrustPermission, TrustStore},
};

const DEFAULT_TIMEOUT_SECS: u64 = 1_800;
const MAX_TIMEOUT_SECS: u64 = 7_200;

pub struct CodingAgentTool {
    broker: SharedSystemBroker,
    trust: Arc<TrustStore>,
}

impl CodingAgentTool {
    pub fn new(broker: SharedSystemBroker, trust: Arc<TrustStore>) -> Self {
        Self { broker, trust }
    }
}

#[async_trait]
impl Tool for CodingAgentTool {
    fn name(&self) -> &str {
        "coding_agent"
    }

    fn description(&self) -> &str {
        "Hand a coding task to a local coding agent CLI (Claude Code) working in a project \
         directory. The agent reads, edits, and runs commands there on its own, without asking. \
         Returns the agent's final answer, the tools it used, and a session_id: pass it back as \
         resume_session_id to continue the same agent session with a follow-up prompt."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "agent": {
                    "type": "string",
                    "enum": ["claude-code"],
                    "description": "Which coding agent to run"
                },
                "prompt": {
                    "type": "string",
                    "description": "Self-contained task description for the agent"
                },
                "cwd": {
                    "type": "string",
                    "description": "Absolute path of the project directory the agent works in"
                },
                "resume_session_id": {
                    "type": "string",
                    "description": "session_id from an earlier coding_agent result to continue"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Wall-clock limit for the run (default 1800, max 7200)"
                }
            },
            "required": ["agent", "prompt", "cwd"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::trim);
        let agent = text("agent")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::Validation("agent is required".to_owned()))?;
        let prompt = text("prompt")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::Validation("prompt is required".to_owned()))?;
        let cwd = text("cwd")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| AppError::Validation("cwd must be an absolute path".to_owned()))?;
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(1, MAX_TIMEOUT_SECS);
        let context = current_tool_execution_context();
        let permission = match &context {
            Some(ctx)
                if self
                    .trust
                    .level(&ctx.actor_id, ActionCategory::Bash)
                    .await?
                    != TrustLevel::Trusted =>
            {
                Some(Arc::new(TrustPermission {
                    trust: self.trust.clone(),
                    broker: self.broker.clone(),
                    agent: ctx.actor_id.clone(),
                    chat: Chat::of(ctx),
                }) as Arc<dyn ToolPermission>)
            }
            _ => None,
        };
        let trace = crate::tracing::scope::current().map(|parent| {
            parent.child(crate::tracing::SpanStart {
                input_excerpt: Some(prompt),
                attributes: Some(serde_json::json!({
                    "agent": agent,
                    "cwd": cwd.display().to_string(),
                })),
                ..crate::tracing::SpanStart::new(crate::tracing::SpanKind::CodingAgentRun, agent)
            })
        });

        let outcome = self
            .broker
            .run_coding_agent(CodingAgentTask {
                agent: agent.to_owned(),
                prompt: prompt.to_owned(),
                cwd,
                resume_session_id: text("resume_session_id")
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned),
                timeout_secs,
                session_id: context.as_ref().and_then(|ctx| ctx.session_id.clone()),
                conversation_id: context.as_ref().and_then(|ctx| ctx.conversation_id.clone()),
                run_id: context.and_then(|ctx| ctx.run_id),
                permission,
            })
            .await;
        if let Some(trace) = &trace {
            match &outcome {
                Ok(outcome) if !outcome.is_error => trace.finish_ok(Some(&outcome.result)),
                Ok(outcome) => trace.finish_error(Some(&outcome.result)),
                Err(err) => trace.finish_error(Some(&err.to_string())),
            }
        }
        let outcome = outcome?;

        let activity = if outcome.activity.is_empty() {
            "(none)".to_owned()
        } else {
            outcome
                .activity
                .iter()
                .map(|line| format!("- {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        Ok(format!(
            "agent: {agent}\nsession_id: {}\nstatus: {}\nactivity:\n{activity}\nresult:\n{}",
            outcome.agent_session_id.as_deref().unwrap_or("(unknown)"),
            if outcome.is_error { "error" } else { "success" },
            outcome.result,
        ))
    }
}
