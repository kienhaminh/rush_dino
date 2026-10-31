//! Coding sessions an agent or the operator starts with `rushdino session code`: one run of a
//! local coding-agent CLI (Claude Code, OpenCode, Pi) in a project directory, judged and fenced
//! like the agent's own shell (ADR 0017, 0018). Workflow scripts start theirs through
//! `coding_agent.run` instead.
use std::{path::PathBuf, sync::Arc};

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde::{Deserialize, Serialize};

use crate::{
    caller::Caller,
    coding_events::{CodingAgentEventSink, CodingAgentTrace},
    danger::{Guard, ShellPermission},
    system_broker::CodingAgentTask,
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart, TraceContext, TraceStore},
};

pub const DEFAULT_TIMEOUT_SECS: u64 = 1_800;
pub const MAX_TIMEOUT_SECS: u64 = 7_200;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingSessionRequest {
    /// `claude-code`, `opencode`, `pi` or `codex`; the broker refuses one it cannot run.
    pub agent: String,
    /// Self-contained task for the agent.
    pub task: String,
    /// Absolute path of the project directory the agent works in.
    pub dir: PathBuf,
    /// The agent's own session id from an earlier result, to continue that session.
    #[serde(default)]
    pub resume_session_id: Option<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingSessionResult {
    pub agent: String,
    pub session_id: Option<String>,
    /// `succeeded`, or `failed` when the agent ended in an error or timed out.
    pub status: &'static str,
    /// One line per tool the agent used, e.g. `Bash: cargo test`.
    pub activity: Vec<String>,
    pub result: String,
}

/// Where a coding session records itself: under the caller's turn span when the caller names
/// one, otherwise as its own trace.
pub struct SessionTrace<'a> {
    pub store: Arc<TraceStore>,
    pub identity: ModelIdentity,
    pub parent: Option<(&'a str, &'a str)>,
}

/// Runs one coding session for `caller`, or for Main in the desktop chat when the operator
/// starts it. Its shell calls ask in the caller's chat; a Workflow session cannot start one,
/// and the broker refuses it inside a command task, while the kill switch is engaged, and in a
/// directory that is not a project directory.
pub async fn run(
    guard: &Arc<Guard>,
    trace: SessionTrace<'_>,
    request: CodingSessionRequest,
    caller: Option<&Caller>,
) -> Result<CodingSessionResult> {
    let agent = request.agent.trim().to_owned();
    if agent.is_empty() {
        return Err(AppError::Validation("agent is required".to_owned()));
    }
    let task = request.task.trim().to_owned();
    if task.is_empty() {
        return Err(AppError::Validation("task is required".to_owned()));
    }
    if !request.dir.is_absolute() {
        return Err(AppError::Validation(
            "dir must be an absolute path".to_owned(),
        ));
    }
    let timeout_secs = request
        .timeout_secs
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .clamp(1, MAX_TIMEOUT_SECS);
    let caller = caller.cloned().unwrap_or_else(|| Caller {
        actor: "main".to_owned(),
        conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
        ..Caller::default()
    });
    if caller
        .conversation
        .as_deref()
        .is_some_and(|id| id.starts_with("workflow-session-"))
    {
        return Err(AppError::Validation(
            "a Workflow session cannot start a coding session; a Workflow script uses \
             coding_agent.run"
                .to_owned(),
        ));
    }
    let context = caller.context();
    let permission =
        ShellPermission::for_context(guard.clone(), Some(&context), request.dir.clone());
    let start = SpanStart {
        input_excerpt: Some(&task),
        attributes: Some(serde_json::json!({
            "agent": agent,
            "cwd": request.dir.display().to_string(),
        })),
        attribution: Attribution {
            conversation_id: caller.conversation.clone(),
            project_id: caller.project.clone(),
            agent_id: Some(caller.actor.clone()),
            ..Attribution::default()
        },
        ..SpanStart::new(SpanKind::CodingAgentRun, &agent)
    };
    let span = match trace.parent {
        Some((trace_id, span_id)) => TraceContext::attach(
            trace.store,
            trace_id,
            span_id,
            SpanKind::ToolCall,
            trace.identity,
            Attribution::default(),
        )
        .child(start),
        None => TraceContext::root(
            trace.store,
            uuid::Uuid::new_v4().to_string(),
            trace.identity,
            start,
        ),
    };
    let events = CodingAgentTrace::new(span.clone(), &agent);
    let outcome = guard
        .broker
        .run_coding_agent(CodingAgentTask {
            agent: agent.clone(),
            prompt: task,
            cwd: request.dir,
            resume_session_id: request
                .resume_session_id
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            timeout_secs,
            session_id: caller
                .session
                .clone()
                .or_else(|| caller.conversation.clone()),
            conversation_id: caller.conversation.clone(),
            run_id: caller.run.clone(),
            permission: Some(permission),
            events: Some(events.clone() as Arc<dyn CodingAgentEventSink>),
            env: Vec::new(),
        })
        .await;
    events.close();
    match &outcome {
        Ok(outcome) if !outcome.is_error => span.finish_ok(Some(&outcome.result)),
        Ok(outcome) => span.finish_error(Some(&outcome.result)),
        Err(err) => span.finish_error(Some(&err.to_string())),
    }
    let outcome = outcome?;
    Ok(CodingSessionResult {
        agent,
        session_id: outcome.agent_session_id,
        status: if outcome.is_error {
            "failed"
        } else {
            "succeeded"
        },
        activity: outcome.activity,
        result: outcome.result,
    })
}
