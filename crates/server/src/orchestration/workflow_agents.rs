//! Runs `agent.run` sessions on the runtime's agent engine with the provider and model the
//! Workflow was admitted with.
use std::sync::Weak;

use async_trait::async_trait;
use rushdino_agent::{WorkflowAgentOutcome, WorkflowAgentRequest};
use rushdino_common::{AppError, Result};
use serde_json::Value;

use crate::{
    commands::{WorkflowAgentCall, WorkflowAgents},
    runtime_state::RuntimeState,
};

pub(crate) struct RuntimeWorkflowAgents {
    runtime: Weak<RuntimeState>,
}

impl RuntimeWorkflowAgents {
    pub(crate) fn new(runtime: Weak<RuntimeState>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl WorkflowAgents for RuntimeWorkflowAgents {
    async fn run(&self, call: WorkflowAgentCall) -> Result<WorkflowAgentOutcome> {
        let state = self
            .runtime
            .upgrade()
            .ok_or_else(|| AppError::Agent("the agent runtime has stopped".into()))?;
        let engine = state
            .engine_opt()
            .ok_or_else(|| AppError::Agent("no agent engine is running".into()))?;
        let choices = state.background_choices();
        let pool = state.pool();
        drop(state);
        let admission: String =
            sqlx::query_scalar("SELECT admission_json FROM works WHERE work_id = ?")
                .bind(&call.workflow_id)
                .fetch_optional(pool.as_ref())
                .await?
                .ok_or_else(|| AppError::NotFound(format!("Workflow {}", call.workflow_id)))?;
        let admission: Value = serde_json::from_str(&admission)
            .map_err(|_| AppError::Agent("the Workflow's admission is unreadable".into()))?;
        let (Some(profile), Some(model)) = (
            admission["providerProfileId"].as_str(),
            admission["model"].as_str(),
        ) else {
            return Err(AppError::Validation(
                "the Workflow has no provider and model to run an agent with".into(),
            ));
        };
        let mut choice = choices.resolve_pinned(profile, model).await?;
        if let Some(tier) = call.model_tier {
            choice.model =
                rushdino_agent::model_choice::resolve_delegation_model(&choice.provider, tier)
                    .model;
        }
        engine
            .run_workflow_agent(WorkflowAgentRequest {
                workflow_id: &call.workflow_id,
                attempt_id: &call.attempt_id,
                call_id: &call.call_id,
                agent: call.agent.as_deref(),
                prompt: &call.prompt,
                workspace: &call.workspace,
                project_id: Some(&call.project_id),
                environment: &call.environment,
                chat: call.chat.as_deref(),
                identity: choice.trace_identity(),
                provider: choice.provider,
                model: choice.model,
                timeout: call.timeout,
            })
            .await
    }
}
