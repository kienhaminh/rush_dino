use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    tool_registry::Tool, workflow_manager::WorkflowManager, workflow_runner::WorkflowRunner,
};

/// Starts a new run of an existing (active) workflow.
pub struct RunWorkflowTool {
    manager: Arc<WorkflowManager>,
    runner: Arc<WorkflowRunner>,
}

impl RunWorkflowTool {
    pub fn new(manager: Arc<WorkflowManager>, runner: Arc<WorkflowRunner>) -> Self {
        Self { manager, runner }
    }
}

#[async_trait]
impl Tool for RunWorkflowTool {
    fn name(&self) -> &str {
        "workflow_run"
    }

    fn description(&self) -> &str {
        "Start a new run of a workflow"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "workflow_id": {"type": "string"},
                "input": {"type": "string"}
            },
            "required": ["workflow_id"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        crate::ensure_legacy_execution_allowed(self.runner.config.legacy_execution_blocked)?;
        let workflow_id = args
            .get("workflow_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("workflow_id is required".to_owned()))?;

        let input = args
            .get("input")
            .and_then(Value::as_str)
            .unwrap_or_default();

        // Create the run record in the database.
        let run = self
            .manager
            .create_run(workflow_id, "agent-tool", input)
            .await?;

        // Fire-and-forget: the runner executes steps asynchronously in a tokio task.
        self.runner.try_spawn_run(run.run_id.clone())?;

        Ok(format!(
            "workflow run {} started (status={})",
            run.run_id,
            run.status.as_str()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use sqlx::SqlitePool;

    use rushdino_providers::{CompletionsProvider, Provider};

    use crate::{
        agent_manager::AgentManager,
        conversation::ConversationManager,
        engine::AgentConfig,
        memory::MemoryManager,
        runtime::AgentRuntime,
        tool_registry::ToolRegistry,
        workflow_manager::WorkflowManager,
        workflow_types::{CreateWorkflowInput, WorkflowSource, WorkflowStatus, WorkflowStepInput},
    };

    use super::*;

    async fn setup_pool() -> Arc<SqlitePool> {
        let pool = SqlitePool::connect(":memory:").await.expect("memory db");
        rushdino_common::db::run_migrations(&pool)
            .await
            .expect("run migrations");
        Arc::new(pool)
    }

    fn build_runner(pool: Arc<SqlitePool>) -> Arc<WorkflowRunner> {
        build_runner_with_policy(pool, false)
    }

    fn build_runner_with_policy(
        pool: Arc<SqlitePool>,
        legacy_execution_blocked: bool,
    ) -> Arc<WorkflowRunner> {
        let provider = Arc::new(Provider::Ollama(CompletionsProvider::new(
            "http://localhost:11434".to_owned(),
            "test-model".to_owned(),
            None,
            None,
        )));
        let tool_registry = Arc::new(ToolRegistry::new());
        let conversation = Arc::new(ConversationManager::new(pool.clone()));
        let memory = Arc::new(MemoryManager::new(std::env::temp_dir()));
        let agent_manager = Arc::new(AgentManager::new(std::env::temp_dir()));
        let workflow_manager = Arc::new(WorkflowManager::new(pool.clone()));
        let runtime = Arc::new(AgentRuntime::new(pool));
        Arc::new(WorkflowRunner {
            provider,
            tool_registry,
            // Dead weak reference — tests do not reach run_react_loop.
            session_ctx: std::sync::Weak::new(),
            conversation,
            memory,
            agent_manager,
            manager: workflow_manager,
            runtime,
            config: AgentConfig {
                legacy_execution_blocked,
                ..AgentConfig::default()
            },
        })
    }

    #[tokio::test]
    async fn rejects_draft_workflow() {
        let pool = setup_pool().await;
        let manager = Arc::new(WorkflowManager::new(pool.clone()));

        let workflow = manager
            .create_workflow(
                CreateWorkflowInput {
                    name: "Draft Wf".to_owned(),
                    description: String::new(),
                    status: WorkflowStatus::Draft,
                    steps: vec![WorkflowStepInput {
                        name: "Step".to_owned(),
                        instructions: "Do work".to_owned(),
                        agent_id: "software-engineer".to_owned(),
                        ..Default::default()
                    }],
                },
                WorkflowSource::Agent,
                "test",
            )
            .await
            .expect("create workflow");

        let tool = RunWorkflowTool::new(manager, build_runner(pool));

        let err = tool
            .execute(json!({"workflow_id": workflow.id}))
            .await
            .expect_err("draft workflow should not be runnable");

        assert!(err.to_string().contains("draft"));
    }

    #[tokio::test]
    async fn rejects_missing_workflow_id() {
        let pool = setup_pool().await;
        let manager = Arc::new(WorkflowManager::new(pool.clone()));
        let tool = RunWorkflowTool::new(manager, build_runner(pool));

        let err = tool
            .execute(json!({}))
            .await
            .expect_err("must require workflow_id");
        assert!(err.to_string().contains("workflow_id"));
    }

    #[tokio::test]
    async fn pilot_rejects_workflow_tool_before_creating_a_run() {
        let pool = setup_pool().await;
        let manager = Arc::new(WorkflowManager::new(pool.clone()));
        let workflow = manager
            .create_workflow(
                CreateWorkflowInput {
                    name: "Pilot blocked workflow".to_owned(),
                    description: String::new(),
                    status: WorkflowStatus::Active,
                    steps: vec![WorkflowStepInput {
                        name: "Step".to_owned(),
                        instructions: "touch /tmp/workflow-must-not-run".to_owned(),
                        agent_id: "software-engineer".to_owned(),
                        ..Default::default()
                    }],
                },
                WorkflowSource::Agent,
                "test",
            )
            .await
            .expect("create workflow");
        let tool = RunWorkflowTool::new(manager.clone(), build_runner_with_policy(pool, true));

        let error = tool
            .execute(json!({"workflow_id": workflow.id}))
            .await
            .expect_err("pilot must reject legacy workflow execution");

        assert!(matches!(
            error,
            AppError::PilotSetup {
                code: "unsupported_in_pilot",
                ..
            }
        ));
        assert!(manager
            .list_runs(&workflow.id, 10)
            .await
            .expect("list runs")
            .is_empty());
    }
}
