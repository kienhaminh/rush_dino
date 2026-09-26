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

    async fn resolve_secrets(&self, input: String) -> String {
        input
    }
}

fn execution_context(conversation_id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        session_id: Some("session-1".into()),
        conversation_id: Some(conversation_id.into()),
        run_id: Some("foreground-run".into()),
        delegation_depth: 0,
        workspace_override: None,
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
async fn manual_plan_run_is_scoped_and_keeps_nonreentrant_receipt_open() {
    let (manager, _, ctx) = setup().await;
    let broker = Arc::new(MockBroker::default());
    let tool = cron_manage_tool(manager.clone(), ctx, broker.clone());
    let job_id = add_plan_job(&manager).await;

    let output = invoke(
        &tool,
        "external-chat",
        "provider-call-1",
        json!({"action":"run_now", "jobId":job_id}),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap()["planId"],
        "launched-work"
    );

    let lookups = broker.plan_calls.lock().unwrap();
    assert_eq!(lookups.len(), 1);
    assert_eq!(lookups[0].0.conversation_id, "external-chat");
    assert_eq!(lookups[0].0.run_id, "foreground-run");
    assert_eq!(lookups[0].0.tool_call_id, "provider-call-1");
    assert_eq!(
        lookups[0].1,
        json!({"action":"get", "planId":"template-work"})
    );
    drop(lookups);
    let starts = broker.starts.lock().unwrap();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].0, "template-work");
    assert!(!starts[0].1.is_empty());
    assert_eq!(starts[0].2.as_deref(), Some("publish weekly summary"));
    drop(starts);

    let runs = manager.list_runs(&job_id, 10).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, CronRunStatus::Running);
    assert_eq!(runs[0].plan_id.as_deref(), Some("launched-work"));
    assert!(runs[0].completed_at.is_none());
    assert_eq!(
        manager.get_job(&job_id).await.unwrap().state,
        CronJobState::Running
    );

    let overlap = invoke(
        &tool,
        "external-chat",
        "provider-call-2",
        json!({"action":"run_now", "jobId":job_id}),
    )
    .await
    .unwrap_err();
    assert!(overlap.to_string().contains("unfinished run"));
    assert_eq!(broker.starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn broker_rejection_settles_the_receipt() {
    let (manager, _, ctx) = setup().await;
    let broker = Arc::new(MockBroker {
        reject_start: true,
        ..Default::default()
    });
    let tool = cron_manage_tool(manager.clone(), ctx, broker);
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

#[tokio::test]
async fn archived_workflow_cron_target_cannot_execute() {
    let (manager, pool, ctx) = setup().await;
    let broker = Arc::new(MockBroker::default());
    let tool = cron_manage_tool(manager.clone(), ctx, broker.clone());
    let now = chrono::Utc::now().to_rfc3339();
    let schedule = serde_json::to_string(&CronScheduleInput::Every {
        interval_seconds: 3600,
    })
    .unwrap();
    let target = json!({"kind":"workflow_run", "workflow_id":"legacy"});
    sqlx::query(
        "INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,timezone,target_kind,target_payload,work_id,enabled,reentrant,state,last_run_at,next_run_at,last_error,created_at,updated_at) VALUES ('legacy-job','legacy','','every',?,'UTC','workflow_run',?,NULL,0,0,'paused',NULL,NULL,NULL,?,?)",
    )
    .bind(schedule)
    .bind(serde_json::to_string(&target).unwrap())
    .bind(&now)
    .bind(&now)
    .execute(pool.as_ref())
    .await
    .unwrap();

    let error = invoke(
        &tool,
        "external-chat",
        "provider-call-4",
        json!({"action":"run_now", "jobId":"legacy-job"}),
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("legacy workflow cron targets are archived"));
    let runs = manager.list_runs("legacy-job", 10).await.unwrap();
    assert_eq!(runs[0].status, CronRunStatus::Error);
    assert!(runs[0].completed_at.is_some());
    assert!(broker.plan_calls.lock().unwrap().is_empty());
    assert!(broker.starts.lock().unwrap().is_empty());
}
