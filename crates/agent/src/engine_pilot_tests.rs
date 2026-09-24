use std::{path::PathBuf, sync::Arc, time::Duration};

use async_trait::async_trait;
use rushdino_common::{config::AuthMethod, AppError, Result};
use rushdino_providers::{CompletionsProvider, Provider};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};

use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::{AgentMessageState, AgentMessageStore},
    engine::{AgentConfig, AgentEngine},
    engine_deps::EngineBuildInput,
    kanban_store::{CreateTaskInput, KanbanStore, TaskPriority, TaskStatus},
    runtime::AgentRuntime,
    system_broker::{
        InputRequest, InputRequestResult, SharedSystemBroker, ShellExecRequest, ShellExecResult,
        SystemBroker,
    },
};

struct UnavailableBroker;

#[async_trait]
impl SystemBroker for UnavailableBroker {
    async fn execute_shell(&self, _request: ShellExecRequest) -> Result<ShellExecResult> {
        Err(AppError::Agent("test broker is unavailable".to_owned()))
    }

    async fn request_user_input(&self, _request: InputRequest) -> Result<InputRequestResult> {
        Err(AppError::Agent("test broker is unavailable".to_owned()))
    }

    async fn resolve_secrets(&self, input: String) -> String {
        input
    }
}

async fn test_pool() -> Arc<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(":memory:")
        .foreign_keys(true);
    let pool = Arc::new(
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("memory db"),
    );
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("run migrations");
    pool
}

#[tokio::test]
async fn blocked_engine_does_not_start_dispatchers_for_seeded_work() {
    let pool = test_pool().await;
    let home = tempfile::tempdir().expect("temporary home");
    let agents_dir = home.path().join("agents");
    std::fs::create_dir_all(&agents_dir).expect("create agents directory");
    AgentManager::new(agents_dir)
        .save(&AgentTemplate {
            name: "data-agent".to_owned(),
            description: "handles data tasks".to_owned(),
            system_prompt: "Do the task".to_owned(),
            icon: None,
            tools: None,
            skills: None,
            color: None,
            model: None,
            inbox_enabled: true,
            claims_tasks: true,
            claim_tags: vec!["data".to_owned()],
            sandbox_policy: None,
        })
        .expect("seed dispatchable agent");

    let task_store = KanbanStore::new(pool.clone());
    let task = task_store
        .create_task(&CreateTaskInput {
            title: "Must remain in backlog".to_owned(),
            description: "Should not be auto-claimed".to_owned(),
            tags: vec!["data".to_owned()],
            priority: TaskPriority::High,
            parent_task_id: None,
            source_request_id: None,
            complexity_level: 1,
            notify_conversation_id: None,
        })
        .await
        .expect("seed kanban task");
    let message_store = AgentMessageStore::new(pool.clone());
    let message = message_store
        .send(
            "main",
            "data-agent",
            "Must remain pending",
            AgentMessageState::Pending,
            None,
        )
        .await
        .expect("seed inbox message");

    let provider = Arc::new(Provider::Ollama(CompletionsProvider::new(
        "http://127.0.0.1:0".to_owned(),
        "offline-model".to_owned(),
        None,
        Some("ollama".to_owned()),
    )));
    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let (broadcast_tx, _) = tokio::sync::broadcast::channel(8);
    let system_broker: SharedSystemBroker = Arc::new(UnavailableBroker);
    let config = AgentConfig {
        legacy_execution_blocked: true,
        ..AgentConfig::default()
    };

    let engine = AgentEngine::new(
        EngineBuildInput {
            provider,
            pool,
            home_dir: PathBuf::from(home.path()),
            brave_api_key: None,
            gemini_api_key: None,
            config,
            runtime,
            system_broker,
            knowledge_graph: None,
            guardrail_pipeline: None,
            broadcast_tx,
        },
        "ollama".to_owned(),
        AuthMethod::None,
    )
    .expect("build pilot engine");

    tokio::time::sleep(Duration::from_millis(150)).await;

    let task_after = engine
        .kanban_store()
        .get_task(&task.id)
        .await
        .expect("read kanban task");
    assert_eq!(task_after.status, TaskStatus::Backlog);
    assert!(task_after.assigned_agent.is_none());

    let message_after = engine
        .message_store()
        .get(&message.id)
        .await
        .expect("read inbox message")
        .expect("message row");
    assert_eq!(message_after.state, AgentMessageState::Pending);
}
