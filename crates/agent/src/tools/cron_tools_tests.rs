use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;

use rushdino_common::{AppError, Result};
use rushdino_providers::{types::ProviderConfig, Provider};

use super::{cron_manage_tool, AgentTurnCtx};
use crate::{
    conversation::ConversationManager,
    cron_manager::{
        CreateCronJobInput, CronJobState, CronManager, CronRunStatus, CronScheduleInput,
        CronTargetInput,
    },
    memory::MemoryManager,
    skill_manager::SkillManager,
    system_broker::{
        InputRequest, InputRequestResult, PlanToolContext, ShellExecRequest, ShellExecResult,
        SystemBroker,
    },
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::{
        bash::{with_tool_execution_context, ToolExecutionContext},
        plan::with_tool_call_id,
    },
};

#[derive(Default)]
struct MockBroker {
    plan_calls: Mutex<Vec<(PlanToolContext, Value)>>,
    starts: Mutex<Vec<(String, String, Option<String>)>>,
    reject_start: bool,
}

#[async_trait]
impl SystemBroker for MockBroker {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        Err(AppError::Agent("unexpected shell request".into()))
    }

    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        Err(AppError::Agent("unexpected input request".into()))
    }

    async fn plan(&self, context: PlanToolContext, args: Value) -> Result<Value> {
        self.plan_calls
            .lock()
            .unwrap()
            .push((context, args.clone()));
        if args != json!({"action":"get", "planId":"template-work"}) {
            return Err(AppError::Validation("unexpected Plan lookup".into()));
        }
        Ok(json!({"planId":"template-work", "state":"draft"}))
    }

    async fn start_scheduled_plan(
        &self,
        template_id: &str,
        cron_run_id: &str,
        input: Option<&str>,
    ) -> Result<Value> {
        self.starts.lock().unwrap().push((
            template_id.to_owned(),
            cron_run_id.to_owned(),
            input.map(str::to_owned),
        ));
        if self.reject_start {
            return Err(AppError::Agent("scheduled Plan broker unavailable".into()));
        }
        Ok(json!({"planId":"launched-work", "state":"executing"}))
    }
}

fn execution_context(conversation_id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: Some("session-1".into()),
        conversation_id: Some(conversation_id.into()),
        run_id: Some("foreground-run".into()),
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn setup() -> (Arc<CronManager>, Arc<sqlx::SqlitePool>, AgentTurnCtx) {
    let pool = Arc::new(
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(pool.as_ref())
        .await
        .unwrap();
    let registry = Arc::new(ToolRegistry::new());
    let session = Arc::new(SessionToolContext::new(Vec::new()));
    let ctx = AgentTurnCtx {
        agent_manager: Arc::new(crate::agent_manager::AgentManager::new(
            std::env::temp_dir().join("cron-tools-test-agents"),
        )),
        conversation: Arc::new(ConversationManager::new(pool.clone())),
        provider: Arc::new(
            Provider::from_config(&ProviderConfig::Ollama {
                base_url: "http://127.0.0.1:11434".into(),
                model: "test-model".into(),
                api_key: None,
            })
            .unwrap(),
        ),
        registry: Arc::downgrade(&registry),
        session_ctx: Arc::downgrade(&session),
        memory: Arc::new(MemoryManager::new(std::env::temp_dir())),
        skill_manager: Arc::new(SkillManager::new(std::env::temp_dir())),
        config: Default::default(),
        epochs: Arc::new(crate::epoch::EpochStore::new(pool.clone())),
        spans: crate::tracing::SpanOpener::new(
            crate::tracing::TraceStore::disabled(pool.clone()),
            Default::default(),
        ),
    };
    (Arc::new(CronManager::new(pool.clone())), pool, ctx)
}

async fn add_plan_job(manager: &CronManager) -> String {
    manager
        .create_job(CreateCronJobInput {
            name: "scheduled-work".into(),
            description: String::new(),
            schedule: CronScheduleInput::Every {
                interval_seconds: 3600,
            },
            target: CronTargetInput::PlanRun {
                plan_id: "template-work".into(),
                input: Some("publish weekly summary".into()),
            },
            enabled: Some(true),
            timezone: Some("UTC".into()),
            reentrant: Some(false),
        })
        .await
        .unwrap()
        .id
}

async fn invoke(
    tool: &impl Tool,
    conversation_id: &str,
    call_id: &str,
    args: Value,
) -> Result<String> {
    with_tool_execution_context(
        execution_context(conversation_id),
        with_tool_call_id(call_id.into(), tool.execute(args)),
    )
    .await
}

#[tokio::test]
async fn broker_rejection_settles_the_receipt() {
    let (manager, pool, ctx) = setup().await;
    let broker = Arc::new(MockBroker {
        reject_start: true,
        ..Default::default()
    });
    let auto_pause = Arc::new(crate::safety::AutoPause::new(
        pool.as_ref().clone(),
        rushdino_common::config::LimitsConfig::default().consecutive_failures_before_pause,
    ));
    let tool = cron_manage_tool(manager.clone(), auto_pause, ctx, broker);
    let job_id = add_plan_job(&manager).await;

    let error = invoke(
        &tool,
        "external-chat",
        "provider-call-3",
        json!({"action":"run_now", "jobId":job_id}),
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("scheduled Plan broker unavailable"));
    let runs = manager.list_runs(&job_id, 10).await.unwrap();
    assert_eq!(runs[0].status, CronRunStatus::Error);
    assert!(runs[0].completed_at.is_some());
    assert!(runs[0].plan_id.is_none());
    assert_eq!(
        manager.get_job(&job_id).await.unwrap().state,
        CronJobState::Error
    );
}
